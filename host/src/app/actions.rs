//! User-triggered actions, worker-thread launches, media and diagnostics flows.

use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui;
use serde::{Deserialize, Serialize};

use super::{ConfirmKind, KeyRecordTarget, ParamKind, StudioApp};
use crate::core::firmware;
use crate::core::keycode;
use crate::core::media::{self, ConvertOptions, CropBox};
use crate::core::protocol::{self as proto, EncKnobAction, UI_TO_FW_SLOT};
use crate::service::{MediaCatalog, ServiceEvent};

fn file_stem_string(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default()
}

fn file_name_string(path: &Path) -> String {
    path.file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default()
}

fn round2_f32(v: f32) -> f32 {
    (v * 100.0).round() / 100.0
}

impl StudioApp {
    // ------------------------------------------------------------ report rate / RT

    pub(crate) fn send_report_rate(&mut self, rate_hz: u32) {
        let norm = if rate_hz >= proto::REPORT_RATE_8K_HZ {
            proto::REPORT_RATE_8K_HZ
        } else {
            proto::REPORT_RATE_1K_HZ
        };
        self.rate_hz = norm;
        self.rate_lock_until = Instant::now() + Duration::from_millis(350);
        if !self.connected {
            self.set_status(format!(
                "已选择回报率 {norm} Hz（连接设备后点击「保存到 Flash」下发）"
            ));
            return;
        }
        match self
            .service
            .send_legacy(&proto::build_vendor_out_report_rate(norm))
        {
            Ok(_) => {
                self.dirty = true;
                self.set_status(format!(
                    "已发送：回报率 {norm} Hz（点击「保存到 Flash」掉电保持）"
                ));
            }
            Err(e) => self.set_status(format!("发送回报率失败：{e}")),
        }
    }

    pub(crate) fn send_rt_switch(&mut self, on: bool) {
        self.rt_enabled = on;
        if !self.connected {
            return;
        }
        match self
            .service
            .send_legacy(&proto::build_vendor_out_rt_switch(on))
        {
            Ok(_) => {
                self.dirty = true;
                self.set_status(format!(
                    "已发送：Rapid Trigger {}",
                    if on { "开启" } else { "关闭" }
                ));
            }
            Err(e) => self.set_status(format!("发送 RT 失败：{e}")),
        }
    }

    // ------------------------------------------------------------ thresholds

    /// Called after a Press/Release/RT control has already written its new mm
    /// value into channels[ui_idx]. Sends immediately to RAM when connected.
    pub(crate) fn on_param_edited(&mut self, ui_idx: usize, kind: ParamKind) {
        let mut extra: Option<(u8, u16)> = None;
        let (cmd, mm): (u8, f32);
        match kind {
            ParamKind::Press => {
                let mm_p = round2_f32(self.channels[ui_idx].press_mm.max(0.05));
                self.channels[ui_idx].press_mm = mm_p;
                cmd = proto::CMD_PRESS_BY_SLOT[ui_idx];
                mm = mm_p;
                if self.channels[ui_idx].release_mm >= mm_p {
                    let new_rel = round2_f32((mm_p - 0.05).max(0.0));
                    self.channels[ui_idx].release_mm = new_rel;
                    extra = Some((
                        proto::CMD_RELEASE_BY_SLOT[ui_idx],
                        proto::mm_to_travel_pos(new_rel as f64),
                    ));
                }
            }
            ParamKind::Release => {
                let mut mm_r = self.channels[ui_idx].release_mm.max(0.0);
                if mm_r >= self.channels[ui_idx].press_mm {
                    mm_r = round2_f32((self.channels[ui_idx].press_mm - 0.05).max(0.0));
                    self.channels[ui_idx].release_mm = mm_r;
                }
                cmd = proto::CMD_RELEASE_BY_SLOT[ui_idx];
                mm = mm_r;
            }
            ParamKind::Rt => {
                let mm_rt = round2_f32(self.channels[ui_idx].rt_mm.max(0.05));
                self.channels[ui_idx].rt_mm = mm_rt;
                cmd = proto::CMD_RT_SENSITIVITY_BY_SLOT[ui_idx];
                mm = mm_rt;
            }
        }
        let val = proto::mm_to_travel_pos(mm as f64);
        self.dirty = true;
        if !self.connected {
            return;
        }
        if let Err(e) = self
            .service
            .send_legacy(&proto::build_vendor_out_threshold(cmd, val))
        {
            self.set_status(format!("发送参数失败：{e}"));
            return;
        }
        if let Some((ecmd, eval)) = extra {
            if let Err(e) = self
                .service
                .send_legacy(&proto::build_vendor_out_threshold(ecmd, eval))
            {
                self.set_status(format!("发送参数失败：{e}"));
            }
        }
    }

    pub(crate) fn copy_ch1_to_all(&mut self) {
        let p0 = self.channels[0].press_mm;
        let r0 = self.channels[0].release_mm;
        let rt0 = self.channels[0].rt_mm;
        for i in 1..4 {
            self.channels[i].press_mm = p0;
            self.on_param_edited(i, ParamKind::Press);
            self.channels[i].release_mm = r0;
            self.on_param_edited(i, ParamKind::Release);
            self.channels[i].rt_mm = rt0;
            self.on_param_edited(i, ParamKind::Rt);
        }
        self.set_status(format!(
            "已将 CH1 ({p0:.2}/{r0:.2}/RT {rt0:.2} mm) 同步至 CH2~CH4"
        ));
    }

    pub(crate) fn pull_params_from_device(&mut self) {
        if !self.connected {
            return;
        }
        match self
            .service
            .send_legacy(&proto::build_vendor_out_request_params())
        {
            Ok(_) => {
                self.synced_once = false;
                self.refresh_keymap_from_device();
                self.set_status("已请求回读设备参数与键位映射");
            }
            Err(e) => self.set_status(format!("回读失败：{e}")),
        }
    }

    pub(crate) fn refresh_keymap_from_device(&mut self) {
        if !self.connected {
            return;
        }
        let svc = self.service.clone();
        let tx = self.tx.clone();
        thread::spawn(move || {
            if let Ok(km) = svc.md_get_keymap() {
                let _ = tx.send(ServiceEvent::KeymapLoaded(km));
            }
        });
    }

    pub(crate) fn save_all_flash(&mut self) {
        if !self.connected || self.flash_saving {
            return;
        }
        let mut press_fw = [0u16; 4];
        let mut release_fw = [0u16; 4];
        let mut usage_fw = [0u8; 4];
        let mut rt_fw = [0u16; 4];
        for i in 0..4 {
            press_fw[i] = proto::mm_to_travel_pos(self.channels[i].press_mm as f64);
            release_fw[i] = proto::mm_to_travel_pos(self.channels[i].release_mm as f64);
            usage_fw[i] = self.channels[i].usage;
            rt_fw[i] = proto::mm_to_travel_pos(self.channels[i].rt_mm as f64);
        }
        let rt_on = self.rt_enabled;
        let rate = self.rate_hz;
        let enc_key = self.enc_key_usage;
        let enc_cw = self.enc_cw_action;
        let enc_ccw = self.enc_ccw_action;
        self.flash_saving = true;
        self.set_status("正在写入参数到 Flash…");
        let svc = self.service.clone();
        let tx = self.tx.clone();
        thread::spawn(move || {
            let result = svc.write_all_params(
                press_fw,
                release_fw,
                rt_on,
                usage_fw,
                rt_fw,
                Some(rate),
                enc_key,
                enc_cw,
                enc_ccw,
            );
            match result {
                Ok(()) => {
                    let _ = tx.send(ServiceEvent::FlashSaveFinished {
                        ok: true,
                        message: "全部参数已固化至 Flash".to_string(),
                    });
                }
                Err(e) => {
                    let _ = tx.send(ServiceEvent::FlashSaveFinished {
                        ok: false,
                        message: format!("写入 Flash 失败：{e}"),
                    });
                }
            }
        });
    }

    // ------------------------------------------------------------ key mapping

    fn sync_drafts(&mut self, ui_idx: usize) {
        let label = self.channels[ui_idx].label.clone();
        if ui_idx < 4 {
            self.bind_trig[ui_idx] = label.clone();
            self.bind_map[ui_idx] = label;
        }
    }

    pub(crate) fn set_channel_key(&mut self, ui_idx: usize, usage: u8, disp: String) {
        self.channels[ui_idx].usage = usage;
        self.channels[ui_idx].label = disp.clone();
        self.sync_drafts(ui_idx);
        self.dirty = true;
        if self.connected {
            match self
                .service
                .send_legacy(&proto::build_vendor_out_slot_usage(
                    proto::CMD_SET_USAGE_BY_SLOT[ui_idx],
                    self.channels[ui_idx].usage,
                )) {
                Ok(_) => self.set_status(format!(
                    "CH{} 键位已设为 {} (0x{:02X})",
                    ui_idx + 1,
                    disp,
                    self.channels[ui_idx].usage
                )),
                Err(e) => self.set_status(format!("发送键位失败：{e}")),
            }
        } else {
            self.set_status(format!(
                "CH{} 键位已设为 {} (0x{:02X}) · 未连接",
                ui_idx + 1,
                disp,
                usage
            ));
        }
    }

    pub(crate) fn apply_bind_trigger(&mut self, ui_idx: usize) {
        let raw = self.bind_trig[ui_idx].clone();
        match keycode::lookup_key_bind(&raw) {
            Ok((usage, disp)) => self.set_channel_key(ui_idx, usage, disp),
            Err(e) => self.show_message("键位格式错误", e.to_string(), true),
        }
    }

    pub(crate) fn apply_bind_map(&mut self, ui_idx: usize) {
        let raw = self.bind_map[ui_idx].clone();
        match keycode::lookup_key_bind(&raw) {
            Ok((usage, disp)) => self.set_channel_key(ui_idx, usage, disp),
            Err(e) => self.show_message("键位格式错误", e.to_string(), true),
        }
    }

    pub(crate) fn apply_key_preset(&mut self, labels: [&str; 4]) {
        let mut parsed: Vec<(u8, String)> = Vec::with_capacity(4);
        for lbl in labels {
            match keycode::lookup_key_bind(lbl) {
                Ok(v) => parsed.push(v),
                Err(_) => return,
            }
        }
        for i in 0..4 {
            let (u, d) = parsed[i].clone();
            self.set_channel_key(i, u, d);
        }
        self.set_status(format!(
            "已应用键位预设：{}（点击「保存到 Flash」掉电保持）",
            labels.join(" / ")
        ));
    }

    pub(crate) fn set_enc_key(&mut self, usage: u8, disp: String) {
        self.enc_key_usage = usage;
        self.enc_key_label = disp.clone();
        self.bind_enc_key = disp.clone();
        self.dirty = true;
        if self.connected {
            match self
                .service
                .send_legacy(&proto::build_vendor_out_enc_key(usage))
            {
                Ok(_) => self.set_status(format!(
                    "EC11 按键已设为 {disp} (0x{usage:02X})"
                )),
                Err(e) => self.set_status(format!("发送 EC11 按键失败：{e}")),
            }
        } else {
            self.set_status(format!("EC11 按键已设为 {disp} (0x{usage:02X}) · 未连接"));
        }
    }

    pub(crate) fn apply_bind_enc_key(&mut self) {
        let raw = self.bind_enc_key.clone();
        match keycode::lookup_key_bind(&raw) {
            Ok((usage, disp)) => self.set_enc_key(usage, disp),
            Err(e) => self.show_message("键位格式错误", e.to_string(), true),
        }
    }

    pub(crate) fn set_enc_knob_actions(&mut self, cw: EncKnobAction, ccw: EncKnobAction) {
        self.enc_cw_action = cw;
        self.enc_ccw_action = ccw;
        self.dirty = true;
        if self.connected {
            match self
                .service
                .send_legacy(&proto::build_vendor_out_enc_knob(cw, ccw))
            {
                Ok(_) => self.set_status(format!(
                    "EC11 旋钮已设为 逆时针 {} / 顺时针 {}",
                    ccw.label(),
                    cw.label()
                )),
                Err(e) => self.set_status(format!("发送 EC11 旋钮映射失败：{e}")),
            }
        } else {
            self.set_status(format!(
                "EC11 旋钮已设为 逆时针 {} / 顺时针 {} · 未连接",
                ccw.label(),
                cw.label()
            ));
        }
    }

    /// Read key events while a key-capture button is armed. Runs before page
    /// widgets so a previously focused text field cannot swallow the capture.
    pub(crate) fn handle_key_capture_input(&mut self, ctx: &egui::Context) {
        let Some(target) = self.recording_channel else {
            return;
        };
        let events = ctx.input(|i| i.events.clone());
        for ev in events {
            if let egui::Event::Key {
                key,
                pressed: true,
                repeat: false,
                ..
            } = ev
            {
                let token = format!("{key:?}");
                if let Some((usage, disp)) = keycode::lookup_captured_key(&token) {
                    self.recording_channel = None;
                    match target {
                        KeyRecordTarget::Channel(ui_idx) => {
                            self.set_channel_key(ui_idx, usage, disp);
                        }
                        KeyRecordTarget::EncoderKey => {
                            self.set_enc_key(usage, disp);
                        }
                    }
                    break;
                }
            }
        }
    }

    // ------------------------------------------------------------ calibration

    pub(crate) fn cal_start_one(&mut self, ui_idx: usize) {
        if !self.connected {
            return;
        }
        self.auto_cal_queue.clear();
        self.auto_cal_active_ui = Some(ui_idx);
        let fw = UI_TO_FW_SLOT[ui_idx] as u8;
        match self.service.send_legacy(&proto::build_vendor_out_calib(
            fw,
            proto::CAL_PHASE_AUTO_START,
        )) {
            Ok(_) => self.set_status(format!(
                "已启动 CH{} 自动校准：请保持松开 → 按到底 → 松开",
                ui_idx + 1
            )),
            Err(e) => {
                self.auto_cal_active_ui = None;
                self.set_status(format!("启动校准失败：{e}"));
            }
        }
    }

    pub(crate) fn cal_all(&mut self) {
        if !self.connected {
            return;
        }
        self.auto_cal_queue = vec![0, 1, 2, 3];
        self.advance_auto_cal_queue();
    }

    pub(crate) fn advance_auto_cal_queue(&mut self) {
        if self.auto_cal_queue.is_empty() {
            self.auto_cal_active_ui = None;
            self.set_status("全部通道自动校准完成，请点击「保存到 Flash」");
            return;
        }
        let nxt = self.auto_cal_queue.remove(0);
        self.auto_cal_active_ui = Some(nxt);
        let fw = UI_TO_FW_SLOT[nxt] as u8;
        match self.service.send_legacy(&proto::build_vendor_out_calib(
            fw,
            proto::CAL_PHASE_AUTO_START,
        )) {
            Ok(_) => self.set_status(format!(
                "正在自动校准 CH{}（剩余 {} 个）",
                nxt + 1,
                self.auto_cal_queue.len()
            )),
            Err(e) => {
                self.auto_cal_active_ui = None;
                self.auto_cal_queue.clear();
                self.set_status(format!("校准失败：{e}"));
            }
        }
    }

    pub(crate) fn cal_abort(&mut self) {
        self.auto_cal_queue.clear();
        self.auto_cal_active_ui = None;
        if !self.connected {
            return;
        }
        // The original Qt app sends slot 0 here, regardless of the active channel.
        match self.service.send_legacy(&proto::build_vendor_out_calib(
            0,
            proto::CAL_PHASE_AUTO_ABORT,
        )) {
            Ok(_) => self.set_status("已中止自动校准"),
            Err(e) => self.set_status(format!("中止校准失败：{e}")),
        }
    }

    pub(crate) fn cal_clear_one(&mut self, ui_idx: usize) {
        if !self.connected {
            return;
        }
        let fw = UI_TO_FW_SLOT[ui_idx] as u8;
        match self
            .service
            .send_legacy(&proto::build_vendor_out_calib(fw, proto::CAL_PHASE_CLEAR))
        {
            Ok(_) => self.set_status(format!("已清除 CH{} 校准（记得保存到 Flash）", ui_idx + 1)),
            Err(e) => self.set_status(format!("清除校准失败：{e}")),
        }
    }

    pub(crate) fn do_clear_all_calibration(&mut self) {
        if !self.connected {
            return;
        }
        match self
            .service
            .send_legacy(&proto::build_vendor_out_calib_clear_all())
        {
            Ok(_) => self.set_status("已清除全部校准数据"),
            Err(e) => self.set_status(format!("清除失败：{e}")),
        }
    }

    // ------------------------------------------------------------ media: file loading & preview

    pub(crate) fn load_demo_preview(&mut self) {
        self.media_source_path = None;
        self.media_src_size = None;
        self.media_crop_box = None;
        let label = if self.media_label.is_empty() {
            "DEMO".to_string()
        } else {
            self.media_label.clone()
        };
        let asset = media::build_demo_asset(&label);
        self.set_encoded_asset(asset, "内置 16 帧测试动画 DEMO");
    }

    pub(crate) fn pick_media_file(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("选择图片或 GIF")
            .add_filter("图片/动画", &["png", "jpg", "jpeg", "bmp", "gif", "webp"])
            .add_filter("所有文件", &["*"])
            .pick_file()
        {
            self.load_media_file(path);
        }
    }

    pub(crate) fn load_media_file(&mut self, path: PathBuf) {
        self.media_source_path = Some(path.clone());
        self.media_crop_box = None;
        match media::load_source_image(&path) {
            Ok(src) => self.media_src_size = Some((src.width, src.height)),
            Err(_) => self.media_src_size = None,
        }
        let base = file_stem_string(&path).to_uppercase();
        let clean: String = base
            .chars()
            .filter(|c| (32..127).contains(&(*c as u32)))
            .take(8)
            .collect();
        self.media_label = if clean.is_empty() {
            "ASSET".to_string()
        } else {
            clean
        };
        self.reencode_media();
    }

    pub(crate) fn convert_options(&self) -> ConvertOptions {
        ConvertOptions {
            label: self.media_label.clone(),
            loop_count: self.media_loop,
            threshold: self.media_threshold,
            dither: self.media_dither,
            invert: self.media_invert,
            fit_mode: self.media_fit,
            speed_scale: self.media_speed,
            max_frames: media::MEDIA_MAX_FRAMES,
            crop_box: self.media_crop_box,
        }
    }

    pub(crate) fn reencode_media(&mut self) {
        let Some(path) = self.media_source_path.clone() else {
            let label = if self.media_label.is_empty() {
                "DEMO".to_string()
            } else {
                self.media_label.clone()
            };
            let asset = media::build_demo_asset(&label);
            self.set_encoded_asset(asset, "内置 16 帧测试动画 DEMO");
            return;
        };
        let opts = self.convert_options();
        match media::convert_media_file(&path, &opts) {
            Ok(asset) => {
                let mut name = file_name_string(&path);
                if let Some((x0, y0, x1, y1)) = self.media_crop_box {
                    name = format!("{name} [裁剪 {}×{}]", x1 - x0, y1 - y0);
                }
                self.set_encoded_asset(asset, &name);
            }
            Err(e) => self.media_stats = format!("转换失败：{e}"),
        }
    }

    pub(crate) fn set_encoded_asset(&mut self, asset: media::EncodedAsset, source_name: &str) {
        let ratio = (1.0 - asset.data.len() as f64 / asset.raw_bytes.max(1) as f64) * 100.0;
        self.media_stats = format!(
            "{source_name}  ·  {} 帧  ·  RLE {} / 差分 {} / RAW {}  ·  {} B ({} 页, 省 {:.0}%)  ·  CRC {:#010x}",
            asset.frame_count,
            asset.rle_frames,
            asset.delta_frames,
            asset.raw_frames,
            asset.data.len(),
            asset.pages,
            ratio,
            asset.crc32
        );
        let frame_count = asset.frame_count;
        let first_delay = asset
            .frame_delays_ms
            .first()
            .copied()
            .unwrap_or(100)
            .max(15);
        self.media_preview_idx = 0;
        self.media_asset = Some(asset);
        self.preview_next = if frame_count > 1 && self.media_preview_playing {
            Some(Instant::now() + Duration::from_millis(first_delay as u64))
        } else {
            None
        };
    }

    pub(crate) fn update_preview_timer(&mut self) {
        let Some(asset) = self.media_asset.as_ref() else {
            self.preview_next = None;
            return;
        };
        if !self.media_preview_playing || asset.frame_count <= 1 {
            self.preview_next = None;
            return;
        }
        let now = Instant::now();
        if let Some(t) = self.preview_next {
            if now >= t {
                let delay = {
                    let a = self.media_asset.as_ref().unwrap();
                    let n = a.frame_count.max(1);
                    self.media_preview_idx = (self.media_preview_idx + 1) % n;
                    a.frame_delays_ms[self
                        .media_preview_idx
                        .min(a.frame_delays_ms.len().saturating_sub(1))]
                    .max(15) as u64
                };
                self.preview_next = Some(now + Duration::from_millis(delay));
            }
        } else {
            let idx = self
                .media_preview_idx
                .min(asset.frame_delays_ms.len().saturating_sub(1));
            let delay = asset
                .frame_delays_ms
                .get(idx)
                .copied()
                .unwrap_or(100)
                .max(15) as u64;
            self.preview_next = Some(now + Duration::from_millis(delay));
        }
    }

    pub(crate) fn toggle_preview_playing(&mut self) {
        self.media_preview_playing = !self.media_preview_playing;
        if self.media_preview_playing {
            if let Some(a) = self.media_asset.as_ref() {
                if a.frame_count > 1 {
                    let idx = self
                        .media_preview_idx
                        .min(a.frame_delays_ms.len().saturating_sub(1));
                    let delay = a.frame_delays_ms.get(idx).copied().unwrap_or(100).max(15) as u64;
                    self.preview_next = Some(Instant::now() + Duration::from_millis(delay));
                }
            }
        } else {
            self.preview_next = None;
        }
    }

    pub(crate) fn current_media_frame(&self) -> Vec<u8> {
        self.media_asset
            .as_ref()
            .and_then(|a| {
                a.preview_frames
                    .get(
                        self.media_preview_idx
                            .min(a.preview_frames.len().saturating_sub(1)),
                    )
                    .cloned()
            })
            .unwrap_or_else(|| media::default_o1c_frame().to_vec())
    }

    pub(crate) fn overview_oled_frame(&self) -> Vec<u8> {
        let autoplay = self
            .media_catalog
            .as_ref()
            .map(|c| c.autoplay)
            .unwrap_or(false);
        if autoplay {
            self.current_media_frame()
        } else {
            media::default_o1c_frame().to_vec()
        }
    }

    // ------------------------------------------------------------ crop dialog

    pub(crate) fn open_crop_dialog(&mut self) {
        let Some(path) = self.media_source_path.clone() else {
            return;
        };
        match media::load_source_image(&path) {
            Ok(src) => {
                self.media_src_size = Some((src.width, src.height));
                let opts = self.convert_options();
                self.crop_dialog = Some(super::crop::CropDialog::new(
                    src,
                    self.media_crop_box,
                    opts,
                    self.media_phosphor,
                ));
            }
            Err(e) => self.show_message("无法打开图片", e.to_string(), true),
        }
    }

    pub(crate) fn accept_crop_result(&mut self, result: Option<CropBox>, cleared: bool) {
        if cleared {
            self.media_crop_box = None;
        } else {
            self.media_crop_box = result;
        }
        self.reencode_media();
    }

    // ------------------------------------------------------------ media catalog & operations

    pub(crate) fn refresh_media_catalog(&mut self) {
        if !self.connected {
            return;
        }
        let svc = self.service.clone();
        let tx = self.tx.clone();
        thread::spawn(move || match svc.md_query_all() {
            Ok(cat) => {
                let _ = tx.send(ServiceEvent::MediaCatalog(cat));
            }
            Err(e) => {
                let _ = tx.send(ServiceEvent::StatusMessage(format!(
                    "读取媒体目录失败：{e}"
                )));
            }
        });
    }

    pub(crate) fn on_media_catalog(&mut self, cat: MediaCatalog) {
        if let Some(id) = self.selected_asset_id {
            if !cat.assets.iter().any(|a| a.id == id) {
                self.selected_asset_id = None;
            }
        }
        self.media_catalog = Some(cat);
    }

    pub(crate) fn upload_media(&mut self) {
        if !self.connected {
            self.set_status("请先连接设备");
            return;
        }
        let Some(asset) = self.media_asset.clone() else {
            return;
        };
        if self.media_busy {
            return;
        }
        let aid = self.media_id.clamp(1, 32) as u8;
        let autoplay = self.media_autoplay;
        self.media_busy = true;
        self.media_progress_frac = 0.0;
        self.media_progress_text = "开始上传…".to_string();
        let svc = self.service.clone();
        let tx = self.tx.clone();
        let progress_tx = self.tx.clone();
        thread::spawn(move || {
            let on_progress = move |cur: usize, total: usize, text: &str| {
                let _ = progress_tx.send(ServiceEvent::MediaProgress {
                    cur,
                    total,
                    text: text.to_string(),
                });
            };
            match svc.md_upload(&asset, aid, autoplay, &on_progress) {
                Ok(res) => {
                    let _ = tx.send(ServiceEvent::MediaProgress {
                        cur: res.bytes,
                        total: res.bytes,
                        text: "完成".to_string(),
                    });
                    let _ = tx.send(ServiceEvent::MediaDone {
                        ok: true,
                        message: format!(
                            "上传成功：ID={} · {} 帧 · {} 页 · {:.2}s",
                            res.id, res.frames, res.pages, res.elapsed_s
                        ),
                    });
                }
                Err(e) => {
                    let _ = tx.send(ServiceEvent::MediaDone {
                        ok: false,
                        message: format!("上传失败：{e}"),
                    });
                }
            }
        });
    }

    pub(crate) fn play_selected_asset(&mut self) {
        if !self.connected {
            return;
        }
        let aid = self.selected_asset_id.unwrap_or(0);
        let svc = self.service.clone();
        let tx = self.tx.clone();
        thread::spawn(move || match svc.md_play(aid) {
            Ok((sel, _, _)) => {
                let _ = tx.send(ServiceEvent::MediaDone {
                    ok: true,
                    message: format!("开始播放 ID={sel}"),
                });
            }
            Err(e) => {
                let _ = tx.send(ServiceEvent::MediaDone {
                    ok: false,
                    message: format!("播放失败：{e}"),
                });
            }
        });
    }

    pub(crate) fn stop_media(&mut self) {
        if !self.connected {
            return;
        }
        let svc = self.service.clone();
        let tx = self.tx.clone();
        thread::spawn(move || match svc.md_stop() {
            Ok(_) => {
                let _ = tx.send(ServiceEvent::MediaDone {
                    ok: true,
                    message: "已停止媒体播放，主界面已回退 O1C".to_string(),
                });
            }
            Err(e) => {
                let _ = tx.send(ServiceEvent::MediaDone {
                    ok: false,
                    message: format!("停止失败：{e}"),
                });
            }
        });
    }

    pub(crate) fn delete_selected_asset(&mut self) {
        if !self.connected {
            return;
        }
        let Some(aid) = self.selected_asset_id else {
            self.set_status("请先在右侧列表选中要删除的资源");
            return;
        };
        let svc = self.service.clone();
        let tx = self.tx.clone();
        thread::spawn(move || match svc.md_delete(aid) {
            Ok((id, free, _)) => {
                let _ = tx.send(ServiceEvent::MediaDone {
                    ok: true,
                    message: format!("已删除 ID={id}，剩余空闲 {free} 页"),
                });
            }
            Err(e) => {
                let _ = tx.send(ServiceEvent::MediaDone {
                    ok: false,
                    message: format!("删除失败：{e}"),
                });
            }
        });
    }

    // ------------------------------------------------------------ diagnostics and OTA

    pub(crate) fn run_self_test(&mut self) {
        if !self.connected {
            self.append_diag("设备未连接，请先接入 USB。");
            return;
        }
        self.self_test_running = true;
        self.append_diag("=== 开始 USB 64 B / MD 协议自检 ===");
        let svc = self.service.clone();
        let tx = self.tx.clone();
        let log_tx = self.tx.clone();
        thread::spawn(move || {
            let on_log = move |s: String| {
                let _ = log_tx.send(ServiceEvent::LogLine(s));
            };
            let ok = svc.run_self_test(&on_log, 32);
            let _ = tx.send(ServiceEvent::SelfTestFinished(ok));
        });
    }

    pub(crate) fn pick_fw_hex(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("选择 CH32V307 固件 (.hex)")
            .add_filter("Intel HEX 固件", &["hex"])
            .add_filter("所有文件", &["*"])
            .pick_file()
        {
            self.load_fw_hex(&path);
        }
    }

    pub(crate) fn load_fw_hex(&mut self, path: &Path) {
        match firmware::parse_intel_hex(path) {
            Ok(fw) => {
                self.parsed_fw = Some(fw.clone());
                self.fw_info_error = false;
                self.fw_info = format!(
                    "✓ {}  ·  OTA v{} (0x{:04X}/≤{}KB)  ·  目标 0x{:08X}  ·  {} B ({} 页)  ·  CRC32 0x{:08X}",
                    fw.name, fw.ota_ver, fw.ota_chip_tag, fw.ota_max_kb, fw.base_addr,
                    fw.data.len(), fw.pages, fw.crc32
                );
                self.fw_progress_frac = 0.0;
                self.fw_progress_text = "已通过 OTA 标记校验，准备就绪".to_string();
                self.append_diag(&format!(
                    "已加载 HEX：{} | OTA v{} (chip=0x{:04X}, max={}KB) | 有效 {} B / 对齐 {} B ({} 页) | 入口 0x{:08X} | CRC32 0x{:08X}",
                    fw.name, fw.ota_ver, fw.ota_chip_tag, fw.ota_max_kb, fw.raw_bytes,
                    fw.data.len(), fw.pages, fw.first_word, fw.crc32
                ));
            }
            Err(e) => {
                self.parsed_fw = None;
                self.fw_info_error = true;
                self.fw_info = format!("解析失败：{e}");
                self.fw_progress_frac = 0.0;
                self.fw_progress_text = "固件校验未通过".to_string();
                self.append_diag(&format!("HEX 解析失败 ({}): {e}", file_name_string(path)));
            }
        }
    }

    pub(crate) fn fw_button_enabled(&self) -> bool {
        self.connected && self.parsed_fw.is_some() && !self.fw_updating
    }

    pub(crate) fn ask_fw_update(&mut self) {
        if self.fw_button_enabled() {
            self.confirm = Some(ConfirmKind::FirmwareUpdate);
        }
    }

    pub(crate) fn start_fw_update(&mut self) {
        if !self.connected || self.fw_updating {
            return;
        }
        let Some(fw) = self.parsed_fw.clone() else {
            return;
        };
        self.fw_updating = true;
        self.fw_wait_reconnect = false;
        self.fw_progress_frac = 0.0;
        self.fw_progress_text = "开始下发固件…".to_string();
        self.append_diag(&format!("=== 开始方案 C USB OTA 升级：{} ===", fw.name));
        let svc = self.service.clone();
        let tx = self.tx.clone();
        let progress_tx = self.tx.clone();
        let log_tx = self.tx.clone();
        thread::spawn(move || {
            let on_progress = move |cur: usize, total: usize, text: &str| {
                let _ = progress_tx.send(ServiceEvent::FwProgress {
                    cur,
                    total,
                    text: text.to_string(),
                });
            };
            let on_log = move |s: String| {
                let _ = log_tx.send(ServiceEvent::LogLine(s));
            };
            match svc.fw_upload_and_apply(&fw.data, fw.crc32, fw.base_addr, &on_progress, &on_log) {
                Ok(res) => {
                    let _ = tx.send(ServiceEvent::FwFinished {
                        ok: true,
                        message: format!(
                            "固件下发校验成功（{:.2}s），等待设备自动重启重连…",
                            res.4
                        ),
                    });
                }
                Err(e) => {
                    let _ = tx.send(ServiceEvent::FwFinished {
                        ok: false,
                        message: format!("升级失败：{e}"),
                    });
                }
            }
        });
    }

    // ------------------------------------------------------------ JSON profile

    pub(crate) fn profile_json(&self) -> ProfileJson {
        ProfileJson {
            version: 1,
            rt_enabled: self.rt_enabled,
            report_rate_hz: Some(self.rate_hz),
            channels: self
                .channels
                .iter()
                .map(|c| ProfileChannel {
                    press_mm: c.press_mm as f64,
                    release_mm: c.release_mm as f64,
                    rt_mm: c.rt_mm as f64,
                    usage: c.usage,
                    label: c.label.clone(),
                })
                .collect(),
            enc_key_usage: Some(self.enc_key_usage),
            enc_cw_action: Some(self.enc_cw_action),
            enc_ccw_action: Some(self.enc_ccw_action),
        }
    }

    pub(crate) fn export_profile(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("导出配置")
            .set_file_name("o1c_profile.json")
            .add_filter("JSON", &["json"])
            .save_file()
        {
            let json = match serde_json::to_string_pretty(&self.profile_json()) {
                Ok(s) => s,
                Err(e) => {
                    self.show_message("导出失败", e.to_string(), true);
                    return;
                }
            };
            match fs::write(&path, json) {
                Ok(_) => self.set_status(format!("配置已导出：{}", file_name_string(&path))),
                Err(e) => self.show_message("导出失败", e.to_string(), true),
            }
        }
    }

    pub(crate) fn import_profile(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("导入配置")
            .add_filter("JSON", &["json"])
            .pick_file()
        else {
            return;
        };
        let text = match fs::read_to_string(&path) {
            Ok(s) => s,
            Err(e) => {
                self.show_message("导入失败", e.to_string(), true);
                return;
            }
        };
        let parsed: Result<ProfileJson, _> = serde_json::from_str(&text);
        let data = match parsed {
            Ok(p) => p,
            Err(e) => {
                self.show_message("导入失败", e.to_string(), true);
                return;
            }
        };
        if data.channels.len() != 4 {
            self.show_message("导入失败", "配置文件必须包含 4 个通道", true);
            return;
        }
        self.rt_enabled = data.rt_enabled;
        if let Some(rate) = data.report_rate_hz {
            self.rate_hz = if rate >= proto::REPORT_RATE_8K_HZ {
                proto::REPORT_RATE_8K_HZ
            } else {
                proto::REPORT_RATE_1K_HZ
            };
        }
        for i in 0..4 {
            let c = &data.channels[i];
            let usage = c.usage;
            let label = if c.label.is_empty() {
                keycode::usage_to_text(usage)
            } else {
                c.label.clone()
            };
            self.channels[i].press_mm = (c.press_mm as f32).clamp(0.05, 3.5);
            self.channels[i].release_mm = (c.release_mm as f32).clamp(0.0, 3.5);
            self.channels[i].rt_mm = (c.rt_mm as f32).clamp(0.05, 2.0);
            self.channels[i].usage = usage;
            self.channels[i].label = label.clone();
            self.bind_trig[i] = label.clone();
            self.bind_map[i] = label;
        }
        if let Some(u) = data.enc_key_usage {
            let lbl = keycode::usage_to_text(u);
            self.enc_key_usage = u;
            self.enc_key_label = lbl.clone();
            self.bind_enc_key = lbl;
        }
        if let Some(cw) = data.enc_cw_action {
            self.enc_cw_action = cw;
        }
        if let Some(ccw) = data.enc_ccw_action {
            self.enc_ccw_action = ccw;
        }
        self.dirty = true;
        self.set_status("已导入 JSON 配置（点击「保存到 Flash」下发固化）");
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct ProfileJson {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    rt_enabled: bool,
    #[serde(default)]
    report_rate_hz: Option<u32>,
    channels: Vec<ProfileChannel>,
    #[serde(default)]
    enc_key_usage: Option<u8>,
    #[serde(default)]
    enc_cw_action: Option<EncKnobAction>,
    #[serde(default)]
    enc_ccw_action: Option<EncKnobAction>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
struct ProfileChannel {
    press_mm: f64,
    release_mm: f64,
    rt_mm: f64,
    usage: u8,
    #[serde(default)]
    label: String,
}
