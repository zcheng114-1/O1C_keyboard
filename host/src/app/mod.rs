//! O1C Studio application state and event loop.

mod actions;
mod crop;
mod pages;
mod pages_media;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Local;
use crossbeam_channel::{unbounded, Receiver, Sender};
use eframe::egui;
use eframe::egui::Context;

use crate::core::protocol::{self as proto, EncKnobAction, KeymapConfig, Telemetry, UI_TO_FW_SLOT};
use crate::core::{firmware, keycode, media};
use crate::service::{DeviceService, MediaCatalog, ServiceEvent, StatsSnapshot};
use crate::theme::*;
use crate::widgets::Waveform;

pub(crate) use crop::CropDialog;

pub const TAB_NAMES: [&str; 6] = [
    "总览与性能",
    "触发与 RT",
    "按键映射",
    "磁轴校准",
    "OLED 媒体",
    "诊断与配置",
];
pub const TAB_OVERVIEW: usize = 0;
pub const TAB_TRIGGER: usize = 1;
pub const TAB_KEYMAP: usize = 2;
pub const TAB_CAL: usize = 3;
pub const TAB_MEDIA: usize = 4;
pub const TAB_DIAG: usize = 5;

pub const DEFAULT_LABELS: [&str; 4] = ["Z", "X", "C", "V"];
pub const DEFAULT_USAGES: [u8; 4] = [0x1D, 0x1B, 0x06, 0x19];

#[derive(Clone, Debug)]
pub(crate) struct ChannelUi {
    pub press_mm: f32,
    pub release_mm: f32,
    pub rt_mm: f32,
    pub usage: u8,
    pub label: String,
}

impl ChannelUi {
    fn defaults() -> [Self; 4] {
        std::array::from_fn(|i| Self {
            press_mm: 2.0,
            release_mm: 1.5,
            rt_mm: 0.15,
            usage: DEFAULT_USAGES[i],
            label: DEFAULT_LABELS[i].to_string(),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ParamKind {
    Press,
    Release,
    Rt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeyRecordTarget {
    Channel(usize),
    EncoderKey,
}

pub(crate) struct MessageModal {
    pub title: String,
    pub text: String,
    pub is_error: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConfirmKind {
    ClearCalAll,
    FirmwareUpdate,
}

pub struct StudioApp {
    pub(crate) tab: usize,
    pub(crate) channels: [ChannelUi; 4],
    pub(crate) rt_enabled: bool,
    pub(crate) rate_hz: u32,
    rate_lock_until: Instant,
    pub(crate) connected: bool,
    synced_once: bool,
    pub(crate) dirty: bool,
    pub(crate) flash_saving: bool,
    pub(crate) status_text: String,
    pub(crate) pill_connected: bool,
    pub(crate) pill_text: String,
    last_pill_rate: Option<u16>,
    pub(crate) last_telemetry: Option<Telemetry>,
    pub(crate) waveform: Waveform,
    last_enc_net: Option<i32>,
    enc_flash_until: Option<Instant>,
    pub(crate) auto_cal_queue: Vec<usize>,
    pub(crate) auto_cal_active_ui: Option<usize>,
    pub(crate) bind_trig: [String; 4],
    pub(crate) bind_map: [String; 4],
    pub(crate) recording_channel: Option<KeyRecordTarget>,
    pub(crate) enc_key_usage: u8,
    pub(crate) enc_key_label: String,
    pub(crate) bind_enc_key: String,
    pub(crate) enc_cw_action: EncKnobAction,
    pub(crate) enc_ccw_action: EncKnobAction,

    // ---------------------------------------------------------------- media
    pub(crate) media_source_path: Option<PathBuf>,
    pub(crate) media_src_size: Option<(u32, u32)>,
    pub(crate) media_crop_box: Option<media::CropBox>,
    pub(crate) media_asset: Option<media::EncodedAsset>,
    pub(crate) media_preview_idx: usize,
    pub(crate) media_preview_playing: bool,
    preview_next: Option<Instant>,
    pub(crate) media_label: String,
    pub(crate) media_id: i32,
    pub(crate) media_fit: media::FitMode,
    pub(crate) media_loop: u16,
    pub(crate) media_threshold: u8,
    pub(crate) media_speed: f64,
    pub(crate) media_dither: bool,
    pub(crate) media_invert: bool,
    pub(crate) media_autoplay: bool,
    pub(crate) media_phosphor: usize,
    pub(crate) media_show_grid: bool,
    pub(crate) media_stats: String,
    pub(crate) media_progress_frac: f32,
    pub(crate) media_progress_text: String,
    pub(crate) media_busy: bool,
    pub(crate) media_catalog: Option<MediaCatalog>,
    pub(crate) selected_asset_id: Option<u8>,

    // ---------------------------------------------------------------- diagnostics
    pub(crate) parsed_fw: Option<firmware::ParsedFirmware>,
    pub(crate) fw_info: String,
    pub(crate) fw_info_error: bool,
    pub(crate) fw_updating: bool,
    pub(crate) fw_wait_reconnect: bool,
    pub(crate) fw_progress_frac: f32,
    pub(crate) fw_progress_text: String,
    pub(crate) diag_log: String,
    pub(crate) self_test_running: bool,

    // ---------------------------------------------------------------- overlays
    pub(crate) modal: Option<MessageModal>,
    pub(crate) confirm: Option<ConfirmKind>,
    pub(crate) crop_dialog: Option<CropDialog>,

    // ---------------------------------------------------------------- service
    pub(crate) service: Arc<DeviceService>,
    pub(crate) tx: Sender<ServiceEvent>,
    rx: Receiver<ServiceEvent>,
    pub(crate) last_stats: StatsSnapshot,
}

fn round2(v: f32) -> f32 {
    (v * 100.0).round() / 100.0
}

fn travel_mm_for_sim(ui: usize, k: usize) -> f32 {
    let base = [3.2f32, 0.4, 2.7, 0.0];
    let amp = [0.25f32, 0.25, 0.2, 0.0];
    (base[ui] + amp[ui] * (k as f32 * 0.2).sin()).clamp(0.0, 3.5)
}

/// QA-only synthetic telemetry used by visual parity captures. Enabled solely
/// through the hidden O1C_QA_SIM_TELEMETRY environment variable.
fn qa_sim_telemetry() -> Telemetry {
    let mut t = Telemetry {
        fmt_ver: 6,
        seq: 1234,
        tick_ms: 56000,
        rate_hz: 8000,
        keys_mask: 0,
        keys: [0; 6],
        adc_delta: [0; 4],
        adc_filter: [0; 4],
        travel_pos: [0; 4],
        enc_net_steps: 7,
        cal_valid_mask: 0,
        cal_status: 2,
        cal_active_slot: 2,
        press_abs: Some([2340; 4]),
        release_abs: Some([1755; 4]),
        rt_enable: 1,
        rt_release_delta: [0; 4],
        rt_press_delta: [0; 4],
        rt_sensitivity: [0; 4],
        slot_usage: None,
    };
    let travel_mm = [3.2f32, 0.4, 2.7, 0.0];
    let press_mm = [1.8f32, 0.8, 1.6, 2.2];
    let release_mm = [1.4f32, 0.5, 1.2, 1.7];
    let rt_mm = [0.20f32, 0.10, 0.12, 0.15];
    for ui in 0..4 {
        let fw = UI_TO_FW_SLOT[ui];
        t.travel_pos[fw] = proto::mm_to_travel_pos(travel_mm[ui] as f64);
        t.press_abs.as_mut().unwrap()[fw] = proto::mm_to_travel_pos(press_mm[ui] as f64);
        t.release_abs.as_mut().unwrap()[fw] = proto::mm_to_travel_pos(release_mm[ui] as f64);
        t.rt_release_delta[fw] = proto::mm_to_travel_pos(rt_mm[ui] as f64);
        t.rt_sensitivity[fw] = t.rt_release_delta[fw];
    }
    t.keys_mask = (1u8 << UI_TO_FW_SLOT[0]) | (1u8 << UI_TO_FW_SLOT[2]); // Z and C down
                                                                         // CH1..CH3 calibrated; CH4 is currently in the "请按到底…" phase.
    t.cal_valid_mask =
        (1u8 << UI_TO_FW_SLOT[0]) | (1u8 << UI_TO_FW_SLOT[1]) | (1u8 << UI_TO_FW_SLOT[2]);
    t
}

impl StudioApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        apply_theme(&cc.egui_ctx);
        let (tx, rx) = unbounded::<ServiceEvent>();
        let service = DeviceService::start(tx.clone());
        let mut app = Self::from_state(tx, rx, service);
        if std::env::var_os("O1C_QA_PAUSE_PREVIEW").is_some() {
            app.media_preview_playing = false;
            app.preview_next = None;
        }
        if let Ok(v) = std::env::var("O1C_START_TAB") {
            if let Ok(idx) = v.parse::<usize>() {
                if idx < TAB_NAMES.len() {
                    app.tab = idx;
                }
            }
        }
        if std::env::var_os("O1C_QA_SIM_TELEMETRY").is_some() {
            let p = qa_sim_telemetry();
            app.apply_telemetry_to_controls(&p);
            app.last_telemetry = Some(p.clone());
            app.synced_once = true;
            app.connected = true;
            app.rt_enabled = true;
            app.rate_hz = 8000;
            app.rate_lock_until = Instant::now() + Duration::from_secs(30);
            app.last_pill_rate = Some(p.rate_hz);
            app.pill_connected = true;
            app.pill_text = format!("已连接 · {} Hz", p.rate_hz);
            app.set_status("已同步设备当前参数");
            let mut samples = [0.0f32; 4];
            for k in 0..90 {
                for ui in 0..4 {
                    samples[ui] = travel_mm_for_sim(ui, k);
                }
                app.waveform.push(&samples);
            }
        }
        if let Ok(path) = std::env::var("O1C_QA_MEDIA_FILE") {
            app.load_media_file(PathBuf::from(path));
            app.tab = TAB_MEDIA;
        }
        if std::env::var_os("O1C_QA_OPEN_CROP").is_some() {
            app.open_crop_dialog();
        }

        app
    }

    fn from_state(
        tx: Sender<ServiceEvent>,
        rx: Receiver<ServiceEvent>,
        service: Arc<DeviceService>,
    ) -> Self {
        let channels = ChannelUi::defaults();
        let bind_trig = std::array::from_fn(|i| DEFAULT_LABELS[i].to_string());
        let bind_map = std::array::from_fn(|i| DEFAULT_LABELS[i].to_string());
        let mut app = Self {
            tab: TAB_OVERVIEW,
            channels,
            rt_enabled: false,
            rate_hz: 1000,
            rate_lock_until: Instant::now(),
            connected: false,
            synced_once: false,
            dirty: false,
            flash_saving: false,
            status_text: "就绪 · 等待 CH32V307WCU 接入…".to_string(),
            pill_connected: false,
            pill_text: "等待设备…".to_string(),
            last_pill_rate: None,
            last_telemetry: None,
            waveform: Waveform::new(180),
            last_enc_net: None,
            enc_flash_until: None,
            auto_cal_queue: Vec::new(),
            auto_cal_active_ui: None,
            bind_trig,
            bind_map,
            recording_channel: None,
            enc_key_usage: proto::DEFAULT_ENC_KEY_USAGE,
            enc_key_label: keycode::usage_to_text(proto::DEFAULT_ENC_KEY_USAGE),
            bind_enc_key: keycode::usage_to_text(proto::DEFAULT_ENC_KEY_USAGE),
            enc_cw_action: EncKnobAction::Down,
            enc_ccw_action: EncKnobAction::Up,
            media_source_path: None,
            media_src_size: None,
            media_crop_box: None,
            media_asset: None,
            media_preview_idx: 0,
            media_preview_playing: true,
            preview_next: None,
            media_label: "DEMO".to_string(),
            media_id: 1,
            media_fit: media::FitMode::Cover,
            media_loop: 0,
            media_threshold: 128,
            media_speed: 1.0,
            media_dither: false,
            media_invert: false,
            media_autoplay: true,
            media_phosphor: 0,
            media_show_grid: true,
            media_stats: "未加载资源".to_string(),
            media_progress_frac: 0.0,
            media_progress_text: "准备就绪".to_string(),
            media_busy: false,
            media_catalog: None,
            selected_asset_id: None,
            parsed_fw: None,
            fw_info: "未选择固件文件。支持 MounRiver Studio 生成的 CH32V307WCU.hex（仅限 64 KB 应用区）。".to_string(),
            fw_info_error: false,
            fw_updating: false,
            fw_wait_reconnect: false,
            fw_progress_frac: 0.0,
            fw_progress_text: "等待选择 .hex 文件".to_string(),
            diag_log: String::new(),
            self_test_running: false,
            modal: None,
            confirm: None,
            crop_dialog: None,
            service,
            tx,
            rx,
            last_stats: StatsSnapshot::default(),
        };
        app.load_demo_preview();
        app
    }

    // ------------------------------------------------------------ small helpers

    pub(crate) fn set_status(&mut self, msg: impl Into<String>) {
        self.status_text = msg.into();
    }

    pub(crate) fn show_message(
        &mut self,
        title: impl Into<String>,
        text: impl Into<String>,
        is_error: bool,
    ) {
        self.modal = Some(MessageModal {
            title: title.into(),
            text: text.into(),
            is_error,
        });
    }

    pub(crate) fn append_diag(&mut self, line: &str) {
        let ts = Local::now().format("%H:%M:%S");
        let line = format!("[{ts}] {line}");
        if !self.diag_log.is_empty() && !self.diag_log.ends_with('\n') {
            self.diag_log.push('\n');
        }
        self.diag_log.push_str(&line);
    }

    pub(crate) fn set_tab(&mut self, idx: usize) {
        if idx >= TAB_NAMES.len() {
            return;
        }
        self.tab = idx;
        self.recording_channel = None;
        if idx == TAB_MEDIA && self.connected {
            self.refresh_media_catalog();
        }
    }

    fn save_enabled(&self) -> bool {
        self.connected && !self.flash_saving
    }

    /// Telemetry indices are remapped by UI_TO_FW_SLOT; parameter OUT
    /// commands use the UI index directly, exactly as in the Python code.
    pub(crate) fn travel_mm_for_ui(&self, ui_idx: usize) -> f32 {
        let Some(p) = &self.last_telemetry else {
            return 0.0;
        };
        let fw = UI_TO_FW_SLOT[ui_idx];
        proto::travel_pos_to_mm(p.travel_pos[fw] as i64) as f32
    }

    pub(crate) fn pressed_for_ui(&self, ui_idx: usize) -> bool {
        let Some(p) = &self.last_telemetry else {
            return false;
        };
        let fw = UI_TO_FW_SLOT[ui_idx];
        (p.keys_mask & (1u8 << fw)) != 0
    }

    pub(crate) fn live_values(&self) -> ([f32; 4], [f32; 4], [f32; 4], [bool; 4], bool, u8) {
        let mut travels = [0.0f32; 4];
        let mut presses = [0.0f32; 4];
        let mut releases = [0.0f32; 4];
        let mut downs = [false; 4];
        let mut rt_on = self.rt_enabled;
        let mut cal_mask = 0u8;
        if let Some(p) = &self.last_telemetry {
            rt_on = p.rt_enable != 0;
            cal_mask = p.cal_valid_mask & 0x0F;
            for i in 0..4 {
                let fw = UI_TO_FW_SLOT[i];
                travels[i] = proto::travel_pos_to_mm(p.travel_pos[fw] as i64) as f32;
                presses[i] = p
                    .press_abs
                    .map(|a| proto::travel_pos_to_mm(a[fw] as i64) as f32)
                    .unwrap_or(self.channels[i].press_mm);
                releases[i] = p
                    .release_abs
                    .map(|a| proto::travel_pos_to_mm(a[fw] as i64) as f32)
                    .unwrap_or(self.channels[i].release_mm);
                downs[i] = (p.keys_mask & (1u8 << fw)) != 0;
            }
        } else {
            for i in 0..4 {
                presses[i] = self.channels[i].press_mm;
                releases[i] = self.channels[i].release_mm;
            }
        }
        (travels, presses, releases, downs, rt_on, cal_mask)
    }

    // ------------------------------------------------------------ event loop

    fn poll_events(&mut self, ctx: &Context) {
        let mut count = 0;
        while let Ok(ev) = self.rx.try_recv() {
            self.handle_event(ev);
            count += 1;
            if count > 4000 {
                break;
            }
        }
        // A dropped file is only useful on the media page; accept it anywhere
        // over the window, which is a slight convenience improvement over the
        // original drop-zone-only gesture.
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if self.tab == TAB_MEDIA && !dropped.is_empty() {
            for path in dropped {
                let ext = path
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if ["png", "jpg", "jpeg", "bmp", "gif", "webp"].contains(&ext.as_str()) {
                    self.load_media_file(path);
                    break;
                }
            }
        }
        self.handle_key_capture_input(ctx);
        self.update_preview_timer();
    }

    fn handle_event(&mut self, ev: ServiceEvent) {
        match ev {
            ServiceEvent::Connection { connected, info } => {
                self.on_connection_changed(connected, &info)
            }
            ServiceEvent::Telemetry(p) => self.on_telemetry(p),
            ServiceEvent::Stats(s) => self.last_stats = s,
            ServiceEvent::LogLine(line) => self.append_diag(&line),
            ServiceEvent::StatusMessage(msg) => self.set_status(msg),
            ServiceEvent::MediaCatalog(cat) => self.on_media_catalog(cat),
            ServiceEvent::KeymapLoaded(km) => self.apply_keymap_from_device(km),
            ServiceEvent::MediaProgress { cur, total, text } => {
                let total = total.max(1);
                let pct = ((100.0 * cur as f64 / total as f64).round() as i32).clamp(0, 100);
                self.media_progress_frac = (cur as f32 / total as f32).clamp(0.0, 1.0);
                self.media_progress_text = format!("{text} {pct}%");
            }
            ServiceEvent::MediaDone { ok, message } => {
                self.media_busy = false;
                self.set_status(message.clone());
                self.media_progress_text = if ok {
                    message
                } else {
                    "操作失败".to_string()
                };
                if ok {
                    self.refresh_media_catalog();
                }
            }
            ServiceEvent::SelfTestFinished(ok) => {
                self.self_test_running = false;
                self.set_status(if ok {
                    "USB 协议自检通过"
                } else {
                    "USB 协议自检失败，请查看日志"
                });
            }
            ServiceEvent::FlashSaveFinished { ok, message } => {
                self.flash_saving = false;
                if ok {
                    self.dirty = false;
                }
                self.set_status(message);
            }
            ServiceEvent::FwProgress { cur, total, text } => {
                let total = total.max(1);
                let pct = ((100.0 * cur as f64 / total as f64).round() as i32).clamp(0, 100);
                self.fw_progress_frac = (cur as f32 / total as f32).clamp(0.0, 1.0);
                self.fw_progress_text = format!(
                    "{text} {:.1}/{:.1} KB ({pct}%)",
                    cur as f64 / 1024.0,
                    total as f64 / 1024.0
                );
            }
            ServiceEvent::FwFinished { ok, message } => {
                if ok {
                    self.fw_wait_reconnect = true;
                    self.fw_progress_frac = 1.0;
                    self.fw_progress_text = "校验通过，等待设备刷写并重启…".to_string();
                    self.set_status(message);
                } else {
                    self.fw_updating = false;
                    self.fw_wait_reconnect = false;
                    self.fw_progress_text = "升级失败（原固件未改动）".to_string();
                    self.append_diag(&message);
                    self.set_status(message);
                }
            }
        }
    }

    fn on_connection_changed(&mut self, ok: bool, info: &str) {
        self.connected = ok;
        self.pill_connected = ok;
        if ok {
            self.last_pill_rate = None;
            self.pill_connected = true;
            self.pill_text = format!("已连接 · {info}");
            if self.fw_wait_reconnect {
                self.fw_wait_reconnect = false;
                self.fw_updating = false;
                self.fw_progress_frac = 1.0;
                self.fw_progress_text = "升级完成 · 设备已重新连接".to_string();
                self.append_diag("设备已重启并重新连接，USB 固件升级完成！");
                self.set_status("固件升级完成，设备已重新上线");
            } else {
                self.set_status("设备已连接，正在同步参数与媒体目录…");
            }
            self.synced_once = false;
            self.refresh_media_catalog();
            self.refresh_keymap_from_device();
        } else {
            self.pill_connected = false;
            self.pill_text = "等待设备…".to_string();
            if self.fw_wait_reconnect {
                self.set_status("设备正在重启刷写新固件，等待自动重连…");
            } else {
                self.set_status("设备已断开，后台自动重连中…");
            }
        }
    }

    fn on_telemetry(&mut self, p: Telemetry) {
        let rate_hz = p.rate_hz as u32;
        let norm = if rate_hz >= proto::REPORT_RATE_8K_HZ {
            proto::REPORT_RATE_8K_HZ
        } else {
            proto::REPORT_RATE_1K_HZ
        };
        if Instant::now() >= self.rate_lock_until && norm != self.rate_hz {
            self.rate_hz = norm;
        }
        if self.connected && Some(p.rate_hz) != self.last_pill_rate {
            self.last_pill_rate = Some(p.rate_hz);
            self.pill_connected = true;
            self.pill_text = format!("已连接 · {} Hz", p.rate_hz);
        }

        if !self.synced_once && p.press_abs.is_some() && p.release_abs.is_some() {
            self.apply_telemetry_to_controls(&p);
            self.synced_once = true;
        }

        let now = Instant::now();
        if let Some(last) = self.last_enc_net {
            if p.enc_net_steps != last {
                self.enc_flash_until = Some(now + Duration::from_millis(140));
            }
        }
        self.last_enc_net = Some(p.enc_net_steps);

        // Drive the sequential auto-calibration queue from telemetry state.
        if let Some(active_ui) = self.auto_cal_active_ui {
            let fw = UI_TO_FW_SLOT[active_ui] as u8;
            let cal_status = p.cal_status;
            if cal_status & proto::CAL_REPORT_ERR_FLAG != 0 && p.cal_active_slot == fw {
                self.auto_cal_queue.clear();
                self.auto_cal_active_ui = None;
                let msg = format!("校准失败：{}", proto::cal_status_text(cal_status));
                self.set_status(msg);
            } else if p.cal_active_slot != fw && (p.cal_valid_mask & (1u8 << fw)) != 0 {
                self.advance_auto_cal_queue();
            }
        }

        if self.tab == TAB_OVERVIEW {
            let mut travels = [0.0f32; 4];
            for i in 0..4 {
                travels[i] = proto::travel_pos_to_mm(p.travel_pos[UI_TO_FW_SLOT[i]] as i64) as f32;
            }
            self.waveform.push(&travels);
        }
        self.last_telemetry = Some(p);
    }

    fn apply_telemetry_to_controls(&mut self, p: &Telemetry) {
        let rt_on = p.rt_enable != 0;
        self.rt_enabled = rt_on;
        let press = p.press_abs.unwrap_or([2340; 4]);
        let release = p.release_abs.unwrap_or([1755; 4]);
        let rt_rel = p.rt_release_delta;
        let slots = UI_TO_FW_SLOT;
        for i in 0..4 {
            let fw = slots[i];
            let pm = round2(proto::travel_pos_to_mm(press[fw] as i64) as f32);
            let rm = round2(proto::travel_pos_to_mm(release[fw] as i64) as f32);
            let rtm = round2(proto::travel_pos_to_mm(rt_rel[fw] as i64) as f32);
            self.channels[i].press_mm = pm;
            self.channels[i].release_mm = rm;
            self.channels[i].rt_mm = rtm;
        }
        self.dirty = false;
        self.set_status("已同步设备当前参数");
    }

    pub(crate) fn apply_keymap_from_device(&mut self, km: KeymapConfig) {
        for i in 0..4 {
            let u = km.slot_usage[i];
            let label = keycode::usage_to_text(u);
            self.channels[i].usage = u;
            self.channels[i].label = label.clone();
            self.bind_trig[i] = label.clone();
            self.bind_map[i] = label;
        }
        self.enc_key_usage = km.enc_key_usage;
        let enc_label = keycode::usage_to_text(km.enc_key_usage);
        self.enc_key_label = enc_label.clone();
        self.bind_enc_key = enc_label;
        self.enc_cw_action = km.enc_cw_action;
        self.enc_ccw_action = km.enc_ccw_action;
    }

    // ------------------------------------------------------------ shell / overlays

    fn show_overlays(&mut self, ctx: &Context) {
        self.show_crop_dialog(ctx);
        self.show_message_modal(ctx);
        self.show_confirm_modal(ctx);
    }

    fn show_crop_dialog(&mut self, ctx: &Context) {
        let Some(mut dlg) = self.crop_dialog.take() else {
            return;
        };
        match dlg.show(ctx) {
            Some(crop::CropOutcome::Cancel) => {
                // closed without changing crop state
            }
            Some(crop::CropOutcome::Apply { result, cleared }) => {
                self.accept_crop_result(result, cleared);
            }
            None => {
                self.crop_dialog = Some(dlg);
            }
        }
    }

    fn show_message_modal(&mut self, ctx: &Context) {
        let Some(modal) = self.modal.take() else {
            return;
        };
        let mut close = false;
        let frame = egui::Frame::new()
            .fill(BG_CARD)
            .stroke(egui::Stroke::new(1.0_f32, BORDER_STRONG))
            .corner_radius(10)
            .inner_margin(egui::Margin::same(16));
        egui::Modal::new(egui::Id::new("o1c_message_modal"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(420.0);
                ui.label(
                    egui::RichText::new(&modal.title)
                        .size(14.0)
                        .color(if modal.is_error {
                            ACCENT_CORAL
                        } else {
                            TEXT_PRIMARY
                        }),
                );
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&modal.text)
                            .size(12.0)
                            .color(TEXT_SECONDARY),
                    )
                    .wrap(),
                );
                ui.add_space(12.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if crate::widgets::button(ui, "确定", crate::widgets::BtnKind::Primary, true)
                        .clicked()
                    {
                        close = true;
                    }
                });
            });
        if !close {
            self.modal = Some(modal);
        }
    }

    fn show_confirm_modal(&mut self, ctx: &Context) {
        let Some(kind) = self.confirm else { return };
        let mut run: Option<bool> = None;
        let (title, text) = match kind {
            ConfirmKind::ClearCalAll => (
                "确认".to_string(),
                "确定清除全部 4 通道的校准数据吗？".to_string(),
            ),
            ConfirmKind::FirmwareUpdate => {
                let (name, bytes, pages, crc) = self
                    .parsed_fw
                    .as_ref()
                    .map(|f| (f.name.clone(), f.data.len(), f.pages, f.crc32))
                    .unwrap_or_else(|| ("固件".to_string(), 0, 0, 0));
                (
                    "确认 USB 固件升级".to_string(),
                    format!(
                        "即将把 {name}（{bytes} B，{pages} 页，CRC32 0x{crc:08X}）通过 USB 下发到设备。\n\n• 传输期间仅写入空闲高位媒体页，原固件不受影响。\n• 校验通过后设备将在约 0.3 秒内刷写应用区并自动重启。\n• 升级期间请勿拔出 USB 线！\n\n确定开始升级？"
                    ),
                )
            }
        };
        let frame = egui::Frame::new()
            .fill(BG_CARD)
            .stroke(egui::Stroke::new(1.0_f32, BORDER_STRONG))
            .corner_radius(10)
            .inner_margin(egui::Margin::same(16));
        egui::Modal::new(egui::Id::new("o1c_confirm_modal"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(470.0);
                ui.label(egui::RichText::new(&title).size(14.0));
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(egui::RichText::new(&text).size(12.0).color(TEXT_SECONDARY))
                        .wrap(),
                );
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if crate::widgets::button(ui, "取消", crate::widgets::BtnKind::Normal, true)
                        .clicked()
                    {
                        run = Some(false);
                    }
                    if crate::widgets::button(
                        ui,
                        if kind == ConfirmKind::FirmwareUpdate {
                            "开始升级"
                        } else {
                            "确定"
                        },
                        crate::widgets::BtnKind::Primary,
                        true,
                    )
                    .clicked()
                    {
                        run = Some(true);
                    }
                });
            });
        match run {
            Some(true) => {
                self.confirm = None;
                match kind {
                    ConfirmKind::ClearCalAll => self.do_clear_all_calibration(),
                    ConfirmKind::FirmwareUpdate => self.start_fw_update(),
                }
            }
            Some(false) => self.confirm = None,
            None => self.confirm = Some(kind),
        }
    }

    pub fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.service.stop();
    }
}

impl eframe::App for StudioApp {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        // QA-only self screenshot: O1C_QA_SHOT_FILE plus optional O1C_QA_SHOT_PASS.
        if let Some(path) = std::env::var_os("O1C_QA_SHOT_FILE") {
            let events = ctx.input(|i| i.events.clone());
            for ev in events {
                if let egui::Event::Screenshot { image, .. } = ev {
                    let _ = image::save_buffer(
                        std::path::Path::new(&path),
                        image.as_raw(),
                        image.width() as u32,
                        image.height() as u32,
                        image::ColorType::Rgba8,
                    );
                    std::process::exit(0);
                }
            }
        }
        self.poll_events(ctx);

        egui::TopBottomPanel::top("o1c_header")
            .exact_height(54.0)
            .frame(
                egui::Frame::new()
                    .fill(BG_PANEL)
                    .inner_margin(egui::Margin::symmetric(16, 0)),
            )
            .show_separator_line(false)
            .show(ctx, |ui| self.header_ui(ui));

        egui::TopBottomPanel::bottom("o1c_footer")
            .exact_height(26.0)
            .frame(
                egui::Frame::new()
                    .fill(BG_PANEL)
                    .inner_margin(egui::Margin::symmetric(16, 0)),
            )
            .show_separator_line(false)
            .show(ctx, |ui| self.footer_ui(ui));

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(BG_WINDOW)
                    .inner_margin(egui::Margin {
                        left: 16,
                        right: 16,
                        top: 14,
                        bottom: 14,
                    }),
            )
            .show(ctx, |ui| self.page_ui(ui));

        self.show_overlays(ctx);

        if std::env::var_os("O1C_QA_SHOT_FILE").is_some() {
            let target_pass: u64 = std::env::var("O1C_QA_SHOT_PASS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(2);
            if ctx.cumulative_pass_nr() == target_pass {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
            }
        }
        let wait_ms = if self.connected || self.media_preview_playing {
            16
        } else {
            40
        };
        ctx.request_repaint_after(Duration::from_millis(wait_ms));
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        BG_WINDOW.to_normalized_gamma_f32()
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        self.service.stop();
        let _ = gl;
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    fn make_app() -> (StudioApp, Arc<DeviceService>) {
        let (tx, rx) = unbounded::<ServiceEvent>();
        let service = DeviceService::start(tx.clone());
        let app = StudioApp::from_state(tx, rx, service.clone());
        (app, service)
    }

    #[test]
    fn telemetry_sync_keeps_the_python_slot_mapping() {
        let (mut app, service) = make_app();
        let p = qa_sim_telemetry();
        app.apply_telemetry_to_controls(&p);
        app.last_telemetry = Some(p.clone());

        assert_eq!(app.channels[0].press_mm, 1.8);
        assert_eq!(app.channels[1].press_mm, 0.8);
        assert_eq!(app.channels[2].press_mm, 1.6);
        assert_eq!(app.channels[3].press_mm, 2.2);
        assert_eq!(app.channels[0].release_mm, 1.4);
        assert_eq!(app.channels[1].release_mm, 0.5);
        assert_eq!(app.channels[2].release_mm, 1.2);
        assert_eq!(app.channels[3].release_mm, 1.7);
        assert_eq!(app.channels[0].rt_mm, 0.20);
        assert_eq!(app.channels[2].rt_mm, 0.12);
        assert!(app.rt_enabled);
        assert!(!app.dirty);
        assert_eq!(app.status_text, "已同步设备当前参数");

        let (travels, presses, _releases, downs, rt_on, cal_mask) = app.live_values();
        assert_eq!(travels, [3.2, 0.4, 2.7, 0.0]);
        assert_eq!(presses, [1.8, 0.8, 1.6, 2.2]);
        assert_eq!(downs, [true, false, true, false]);
        assert!(rt_on);
        assert_eq!(cal_mask, 0b1011);
        assert_eq!(
            app.overview_metrics(),
            [
                "8000 Hz".to_string(),
                "开启".to_string(),
                "3 / 4".to_string(),
                "Z C".to_string()
            ]
        );

        let value = serde_json::to_value(app.profile_json()).unwrap();
        assert_eq!(value["version"], 1);
        assert_eq!(value["report_rate_hz"], 1000);
        assert_eq!(value["rt_enabled"], true);
        assert_eq!(value["channels"].as_array().unwrap().len(), 4);
        service.stop();
    }

    #[test]
    fn press_release_and_rt_values_obey_the_same_clamps_offline() {
        let (mut app, service) = make_app();
        app.channels[0].press_mm = 0.8;
        app.channels[0].release_mm = 1.2;
        app.on_param_edited(0, ParamKind::Press);
        assert_eq!(app.channels[0].press_mm, 0.8);
        assert_eq!(app.channels[0].release_mm, 0.75);
        assert!(app.dirty);

        app.channels[1].press_mm = 1.0;
        app.channels[1].release_mm = 1.3;
        app.on_param_edited(1, ParamKind::Release);
        assert_eq!(app.channels[1].release_mm, 0.95);

        app.channels[2].rt_mm = 0.0;
        app.on_param_edited(2, ParamKind::Rt);
        assert_eq!(app.channels[2].rt_mm, 0.05);

        app.channels[3].press_mm = 0.05;
        app.channels[3].release_mm = 0.05;
        app.on_param_edited(3, ParamKind::Press);
        assert_eq!(app.channels[3].release_mm, 0.0);

        app.dirty = false;
        app.copy_ch1_to_all();
        assert_eq!(app.channels[3].press_mm, 0.8);
        assert_eq!(app.channels[3].release_mm, 0.75);
        assert_eq!(app.channels[3].rt_mm, 0.15);
        assert!(app.dirty);
        service.stop();
    }

    #[test]
    fn key_binding_validation_and_manual_extension_work_offline() {
        let (mut app, service) = make_app();
        app.bind_map[1] = "F1".to_string();
        app.apply_bind_map(1);
        assert_eq!(app.channels[1].usage, 0x3A);
        assert_eq!(app.channels[1].label, "F1");
        assert_eq!(app.bind_trig[1], "F1");
        assert!(app.dirty);

        let before = app.channels[2].usage;
        app.bind_map[2] = "??".to_string();
        app.apply_bind_map(2);
        assert_eq!(app.channels[2].usage, before);
        assert_eq!(
            app.modal.as_ref().map(|m| m.title.as_str()),
            Some("键位格式错误")
        );

        app.modal = None;
        app.apply_key_preset(["D", "F", "J", "K"]);
        let labels: Vec<_> = app.channels.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, ["D", "F", "J", "K"]);
        service.stop();
    }

    #[test]
    fn auto_calibration_error_from_telemetry_stops_the_queue() {
        let (mut app, service) = make_app();
        app.synced_once = true;
        app.auto_cal_queue = vec![1, 2, 3];
        app.auto_cal_active_ui = Some(0);
        let mut p = qa_sim_telemetry();
        p.cal_status = 0x80 | 3; // error flag + "行程过小"
        p.cal_active_slot = UI_TO_FW_SLOT[0] as u8;
        app.on_telemetry(p);
        assert!(app.auto_cal_queue.is_empty());
        assert_eq!(app.auto_cal_active_ui, None);
        assert_eq!(
            app.status_text,
            format!("校准失败：{}", proto::cal_status_text(0x83))
        );
        assert!(app.status_text.contains("行程过小"));
        service.stop();
    }

    #[test]
    fn media_loading_and_conversion_update_preview_and_stats() {
        let (mut app, service) = make_app();
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("media_sample_rgb.png");
        app.load_media_file(path);
        let asset = app.media_asset.as_ref().expect("encoded media asset");
        assert!(asset.frame_count >= 1);
        assert_eq!(asset.preview_frames.len(), asset.frame_count);
        assert_eq!(app.media_label, "MEDIA_SA");
        assert!(app.media_stats.contains("帧"));
        assert!(app.media_stats.contains("CRC"));
        assert!(app.media_src_size.is_some());
        assert!(app.media_crop_box.is_none());
        assert!(app.preview_next.is_none()); // a static PNG has one frame and no preview timer

        let gif = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("media_anim_pillow.gif");
        app.load_media_file(gif);
        assert!(app.media_asset.as_ref().unwrap().frame_count > 1);
        assert!(app.preview_next.is_some());

        app.media_dither = true;
        app.media_invert = true;
        app.reencode_media();
        assert!(app.media_asset.as_ref().unwrap().data.len() > 0);
        app.media_label = "DEMO".to_string();
        app.load_demo_preview();
        assert_eq!(app.media_asset.as_ref().unwrap().crc32, 0x23336F5A);
        assert_eq!(app.media_asset.as_ref().unwrap().data.len(), 1175);
        service.stop();
    }
}
