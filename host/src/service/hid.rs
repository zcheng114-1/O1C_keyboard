//! USB Vendor HID transport (hidapi) and the background service thread.

use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crossbeam_channel::{bounded, Receiver as CbReceiver, Sender as CbSender};
use hidapi::{HidApi, HidDevice};
use rand::RngCore;

use crate::core::media::EncodedAsset;
use crate::core::protocol::{self as proto};

#[derive(Debug, Clone, Default)]
pub struct MediaAssetInfo {
    pub id: u8,
    pub asset_type: u8,
    pub start_page: u32,
    pub page_count: u32,
    pub frame_count: u32,
    pub loop_count: u16,
    pub asset_bytes: u32,
    pub crc32: u32,
    pub label: String,
}

#[derive(Debug, Clone, Default)]
pub struct MediaCatalog {
    pub selected_id: u8,
    pub autoplay: bool,
    pub asset_count: u8,
    pub free_pages: u32,
    pub max_contig: u32,
    pub total_pages: u32,
    pub max_assets: u32,
    pub player_state: u8,
    pub assets: Vec<MediaAssetInfo>,
}

#[derive(Debug, Clone, Default)]
pub struct MediaUploadResult {
    pub id: u8,
    pub pages: u8,
    pub frames: u16,
    pub bytes: usize,
    pub elapsed_s: f64,
}

#[derive(Debug, Clone, Default)]
pub struct StatsSnapshot {
    pub pps: f64,
    pub bps: f64,
    pub count: u64,
}

#[derive(Debug, Clone)]
pub enum ServiceEvent {
    Connection {
        connected: bool,
        info: String,
    },
    Telemetry(proto::Telemetry),
    Stats(StatsSnapshot),
    LogLine(String),
    StatusMessage(String),
    MediaCatalog(MediaCatalog),
    KeymapLoaded(proto::KeymapConfig),
    MediaProgress {
        cur: usize,
        total: usize,
        text: String,
    },
    MediaDone {
        ok: bool,
        message: String,
    },
    SelfTestFinished(bool),
    FlashSaveFinished {
        ok: bool,
        message: String,
    },
    FwProgress {
        cur: usize,
        total: usize,
        text: String,
    },
    FwFinished {
        ok: bool,
        message: String,
    },
}

struct MdWaiter {
    msg_type: u8,
    seq: u16,
    tx: CbSender<proto::MdFrame>,
}

struct Inner {
    tx: CbSender<ServiceEvent>,
    stop: AtomicBool,
    connected: AtomicBool,
    device_info: Mutex<String>,
    dev: Mutex<Option<HidDevice>>,
    rpc_lock: Mutex<()>,
    waiter: Mutex<Option<MdWaiter>>,
    seq: AtomicU16,
    last_telemetry: Mutex<Option<proto::Telemetry>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A cloneable handle to the device service. Blocking HID methods are called
/// from the UI's worker threads, as in the Python implementation.
pub struct DeviceService {
    inner: Arc<Inner>,
    handle: Mutex<Option<JoinHandle<()>>>,
}

impl DeviceService {
    pub fn start(tx: CbSender<ServiceEvent>) -> Arc<Self> {
        let inner = Arc::new(Inner {
            tx,
            stop: AtomicBool::new(false),
            connected: AtomicBool::new(false),
            device_info: Mutex::new(String::new()),
            dev: Mutex::new(None),
            rpc_lock: Mutex::new(()),
            waiter: Mutex::new(None),
            seq: AtomicU16::new(1),
            last_telemetry: Mutex::new(None),
        });
        let service = Arc::new(Self {
            inner,
            handle: Mutex::new(None),
        });
        let for_thread = service.inner.clone();
        let handle = thread::Builder::new()
            .name("O1C-HID-Loop".to_string())
            .spawn(move || run_loop(for_thread))
            .expect("spawn HID reader thread");
        *lock(&service.handle) = Some(handle);
        service
    }

    pub fn stop(&self) {
        self.inner.stop.store(true, Ordering::SeqCst);
        if let Some(h) = lock(&self.handle).take() {
            let _ = h.join();
        }
    }

    pub fn connected(&self) -> bool {
        self.inner.connected.load(Ordering::SeqCst)
    }

    pub fn latest_telemetry(&self) -> Option<proto::Telemetry> {
        lock(&self.inner.last_telemetry).clone()
    }

    pub fn emitter(&self) -> CbSender<ServiceEvent> {
        self.inner.tx.clone()
    }

    /// Low-level user-facing event emitter used by worker threads in the app.
    pub fn emit(emitter: &CbSender<ServiceEvent>, ev: ServiceEvent) {
        let _ = emitter.send(ev);
    }

    fn write_padded(dev: &HidDevice, payload: &[u8]) -> Result<usize, String> {
        let buf = proto::pad_vendor_out(payload).map_err(|e| e.to_string())?;
        let mut with_id = Vec::with_capacity(buf.len() + 1);
        with_id.push(0u8);
        with_id.extend_from_slice(&buf);
        match dev.write(&with_id) {
            Ok(n) => Ok(n),
            Err(_) => dev
                .write(&buf)
                .map_err(|e| format!("Vendor HID 写入失败：{e}")),
        }
    }

    /// Send one Vendor OUT report, trying Report ID 0 + 64 bytes first and
    /// falling back to a bare 64-byte payload, exactly like Python's helper.
    pub fn send_legacy(&self, payload: &[u8]) -> Result<usize, String> {
        let dev_guard = lock(&self.inner.dev);
        let dev = dev_guard.as_ref().ok_or_else(|| "设备未连接".to_string())?;
        Self::write_padded(dev, payload)
    }

    fn next_seq(&self) -> u16 {
        self.inner
            .seq
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |s| {
                Some(if s == u16::MAX { 1 } else { s + 1 })
            })
            .unwrap_or(1)
    }

    /// Serialized MD request/response with (msg_type, seq) waiter matching and
    /// CRC validation. Runs on the caller's worker thread.
    pub fn md_rpc<F>(
        &self,
        msg_type: u8,
        session: u8,
        timeout: Duration,
        build: F,
    ) -> Result<proto::MdFrame, String>
    where
        F: FnOnce(u8, u16) -> Vec<u8>,
    {
        let _rpc_guard = lock(&self.inner.rpc_lock);
        if !self.connected() {
            return Err("设备未连接".to_string());
        }
        let seq = self.next_seq();
        let (tx, rx): (CbSender<proto::MdFrame>, CbReceiver<proto::MdFrame>) = bounded(4);
        *lock(&self.inner.waiter) = Some(MdWaiter { msg_type, seq, tx });
        let frame = build(session, seq);
        let send_result = self.send_legacy(&frame);
        let result = match send_result {
            Err(e) => Err(e),
            Ok(_) => match rx.recv_timeout(timeout) {
                Ok(resp) => {
                    if !resp.crc_ok {
                        Err("MD 响应 CRC16 校验失败".to_string())
                    } else {
                        Ok(resp)
                    }
                }
                Err(_) => Err(format!(
                    "等待设备响应超时 (type=0x{msg_type:02X}, seq={seq})"
                )),
            },
        };
        *lock(&self.inner.waiter) = None;
        result
    }

    pub fn md_ping(&self) -> Result<proto::PingInfo, String> {
        let r = self.md_rpc(
            proto::MD_TYPE_PING,
            0,
            Duration::from_millis(2000),
            |s, q| proto::build_md_ping(s, q).to_vec(),
        )?;
        if r.is_err {
            return Err(format!("PING 错误: code={:?}", r.err_code));
        }
        r.ping.ok_or_else(|| "PING 响应载荷不足".to_string())
    }

    pub fn md_get_keymap(&self) -> Result<proto::KeymapConfig, String> {
        let r = self.md_rpc(
            proto::MD_TYPE_GET_KEYMAP,
            0,
            Duration::from_millis(1500),
            |s, q| proto::build_md_get_keymap(s, q).to_vec(),
        )?;
        if r.is_err {
            return Err(format!("回读键位失败: code={:?}", r.err_code));
        }
        proto::parse_keymap_payload(&r.payload).ok_or_else(|| "键位响应载荷不足".to_string())
    }

    pub fn md_query_all(&self) -> Result<MediaCatalog, String> {
        let r = self.md_rpc(
            proto::MD_TYPE_QUERY,
            1,
            Duration::from_millis(2000),
            |s, q| proto::build_md_query(0xFF, s, q).to_vec(),
        )?;
        if r.is_err {
            return Err(format!("查询目录失败: err={:?}", r.err_code));
        }
        if r.payload.len() < 8 {
            return Err("查询目录响应载荷不足".to_string());
        }
        let p = &r.payload;
        let cnt = p[2];
        let mut cat = MediaCatalog {
            selected_id: p[0],
            autoplay: p[1] != 0,
            asset_count: cnt,
            free_pages: u32::from(p[3]),
            max_contig: u32::from(p[4]),
            total_pages: u32::from(p[5]),
            max_assets: u32::from(p[6]),
            player_state: p[7],
            assets: Vec::new(),
        };
        for i in 0..cnt {
            let er = self.md_rpc(
                proto::MD_TYPE_QUERY,
                1,
                Duration::from_millis(2000),
                |s, q| proto::build_md_query(i, s, q).to_vec(),
            )?;
            if er.is_err {
                continue;
            }
            if er.payload.len() < 24 {
                continue;
            }
            let d = &er.payload;
            let label_bytes = &d[16..24];
            let label_end = label_bytes.iter().position(|&b| b == 0).unwrap_or(8);
            let label = String::from_utf8_lossy(&label_bytes[..label_end]).to_string();
            cat.assets.push(MediaAssetInfo {
                id: d[0],
                asset_type: d[1],
                start_page: u32::from(d[2]),
                page_count: u32::from(d[3]),
                frame_count: u32::from(u16::from_le_bytes([d[4], d[5]])),
                loop_count: u16::from_le_bytes([d[6], d[7]]),
                asset_bytes: u32::from_le_bytes([d[8], d[9], d[10], d[11]]),
                crc32: u32::from_le_bytes([d[12], d[13], d[14], d[15]]),
                label,
            });
        }
        Ok(cat)
    }

    fn md_abort_quiet(&self, session: u8) {
        let _ = self.md_rpc(
            proto::MD_TYPE_ABORT,
            session,
            Duration::from_millis(1000),
            |s, q| proto::build_md_abort(s, q).to_vec(),
        );
    }

    pub fn md_upload(
        &self,
        asset: &EncodedAsset,
        asset_id: u8,
        auto_play: bool,
        on_progress: &(dyn Fn(usize, usize, &str) + Send + Sync),
    ) -> Result<MediaUploadResult, String> {
        let total = asset.data.len();
        let session_raw = (SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64
            & 0xFF) as u8;
        let session = if session_raw == 0 { 1 } else { session_raw };
        let t0 = Instant::now();
        let asset_bytes = total as u32;
        let r = self.md_rpc(
            proto::MD_TYPE_START_STORE,
            session,
            Duration::from_millis(2000),
            |s, q| {
                proto::build_md_start_store(
                    asset_id,
                    asset.asset_type,
                    asset_bytes,
                    asset.crc32,
                    s,
                    q,
                )
                .to_vec()
            },
        )?;
        if r.is_err {
            let code = r.err_code.unwrap_or(0);
            if code == proto::MD_ERR_NO_SPACE && r.payload.len() >= 3 {
                return Err(format!(
                    "Flash 空间不足（需要 {} 页，空闲 {} 页，最大连续 {} 页）",
                    asset.pages, r.payload[1], r.payload[2]
                ));
            }
            return Err(format!("START_STORE 失败: err={code}"));
        }
        let mut offset: usize = 0;
        while offset < total {
            let end = (offset + proto::MD_MAX_PAYLOAD_LEN).min(total);
            let chunk = asset.data[offset..end].to_vec();
            let off_now = offset as u32;
            let dr = self.md_rpc(
                proto::MD_TYPE_DATA,
                session,
                Duration::from_millis(3000),
                |s, q| {
                    proto::build_md_data(&chunk, off_now, s, q)
                        .map(|f| f.to_vec())
                        .unwrap_or_default()
                },
            )?;
            if dr.is_err {
                self.md_abort_quiet(session);
                return Err(format!("DATA 失败 @ {offset}: err={:?}", dr.err_code));
            }
            if dr.payload.len() < 4 {
                self.md_abort_quiet(session);
                return Err("DATA 响应载荷不足".to_string());
            }
            offset =
                u32::from_le_bytes([dr.payload[0], dr.payload[1], dr.payload[2], dr.payload[3]])
                    as usize;
            on_progress(offset.min(total), total, "正在上传资源包…");
        }
        on_progress(total, total, "正在校验并提交 Flash…");
        let cr = self.md_rpc(
            proto::MD_TYPE_COMMIT,
            session,
            Duration::from_millis(4000),
            |s, q| proto::build_md_commit(asset_bytes, s, q).to_vec(),
        )?;
        if cr.is_err {
            return Err(format!("COMMIT 失败: err={:?}", cr.err_code));
        }
        if cr.payload.len() < 4 {
            return Err("COMMIT 响应载荷不足".to_string());
        }
        let cid = cr.payload[0];
        let cpc = cr.payload[1];
        let cfc = u16::from_le_bytes([cr.payload[2], cr.payload[3]]);
        if auto_play {
            let _ = self.md_play(cid)?;
        }
        Ok(MediaUploadResult {
            id: cid,
            pages: cpc,
            frames: cfc,
            bytes: total,
            elapsed_s: t0.elapsed().as_secs_f64(),
        })
    }

    pub fn md_play(&self, asset_id: u8) -> Result<(u8, bool, u8), String> {
        let r = self.md_rpc(
            proto::MD_TYPE_PLAY,
            1,
            Duration::from_millis(2000),
            |s, q| proto::build_md_play(asset_id, s, q).to_vec(),
        )?;
        if r.is_err {
            return Err(format!("播放失败: err={:?}", r.err_code));
        }
        if r.payload.len() < 3 {
            return Err("PLAY 响应载荷不足".to_string());
        }
        Ok((r.payload[0], r.payload[1] != 0, r.payload[2]))
    }

    pub fn md_stop(&self) -> Result<(u8, bool, u8), String> {
        let r = self.md_rpc(
            proto::MD_TYPE_STOP,
            1,
            Duration::from_millis(2000),
            |s, q| proto::build_md_stop(s, q).to_vec(),
        )?;
        if r.is_err {
            return Err(format!("停止失败: err={:?}", r.err_code));
        }
        if r.payload.len() < 3 {
            return Err("STOP 响应载荷不足".to_string());
        }
        Ok((r.payload[0], r.payload[1] != 0, r.payload[2]))
    }

    pub fn md_delete(&self, asset_id: u8) -> Result<(u8, u8, u8), String> {
        let r = self.md_rpc(
            proto::MD_TYPE_DELETE,
            1,
            Duration::from_millis(2000),
            |s, q| proto::build_md_delete(asset_id, s, q).to_vec(),
        )?;
        if r.is_err {
            return Err(format!("删除失败: err={:?}", r.err_code));
        }
        if r.payload.len() < 3 {
            return Err("DELETE 响应载荷不足".to_string());
        }
        Ok((r.payload[0], r.payload[1], r.payload[2]))
    }

    fn md_fw_abort_quiet(&self, session: u8) {
        let _ = self.md_rpc(
            proto::MD_TYPE_FW_ABORT,
            session,
            Duration::from_millis(1000),
            |s, q| proto::build_md_fw_abort(s, q).to_vec(),
        );
    }

    /// Plan C firmware upload: stage into free high pages, validate, then let
    /// the device flash and reboot. Mirrors DeviceService.fw_upload_and_apply.
    #[allow(clippy::too_many_arguments)]
    pub fn fw_upload_and_apply(
        &self,
        fw_data: &[u8],
        fw_crc32: u32,
        target_base: u32,
        on_progress: &(dyn Fn(usize, usize, &str) + Send + Sync),
        on_log: &(dyn Fn(String) + Send + Sync),
    ) -> Result<(usize, u8, usize, u32, f64), String> {
        let session = 2u8;
        let total = fw_data.len();
        let t0 = Instant::now();
        on_log(format!(
            "FW_BEGIN: size={total} B, crc32=0x{fw_crc32:08X}, target=0x{target_base:08X}"
        ));
        on_progress(0, total, "申请暂存区…");
        let r = self.md_rpc(
            proto::MD_TYPE_FW_BEGIN,
            session,
            Duration::from_millis(2000),
            |s, q| proto::build_md_fw_begin(total as u32, fw_crc32, target_base, s, q).to_vec(),
        )?;
        if r.is_err {
            let code = r.err_code.unwrap_or(0);
            if code == proto::MD_ERR_NO_SPACE {
                return Err("媒体高位连续空闲页不足，请先删除部分大型动画资源后再试".to_string());
            }
            return Err(format!(
                "FW_BEGIN 失败: err={code}（请确认设备已刷入支持 OTA 的固件）"
            ));
        }
        if r.payload.len() < 6 {
            return Err("FW_BEGIN 响应载荷不足".to_string());
        }
        let start_page = r.payload[0] as usize;
        let page_count = r.payload[1];
        let max_kb = u16::from_le_bytes([r.payload[2], r.payload[3]]);
        on_log(format!(
            "暂存区就绪：高位页 {}..{}（{} 页 / 上限 {} KB）",
            start_page,
            start_page + page_count as usize - 1,
            page_count,
            max_kb
        ));
        let mut offset: usize = 0;
        let res: Result<(), String> = (|| {
            while offset < total {
                let end = (offset + proto::MD_MAX_PAYLOAD_LEN).min(total);
                let chunk = fw_data[offset..end].to_vec();
                let off_now = offset as u32;
                let dr = self.md_rpc(
                    proto::MD_TYPE_FW_DATA,
                    session,
                    Duration::from_millis(3000),
                    |s, q| {
                        proto::build_md_fw_data(&chunk, off_now, s, q)
                            .map(|f| f.to_vec())
                            .unwrap_or_default()
                    },
                )?;
                if dr.is_err {
                    return Err(format!("FW_DATA 失败 @ {offset}: err={:?}", dr.err_code));
                }
                if dr.payload.len() < 5 {
                    return Err("FW_DATA 响应载荷不足".to_string());
                }
                let next_off = u32::from_le_bytes([
                    dr.payload[0],
                    dr.payload[1],
                    dr.payload[2],
                    dr.payload[3],
                ]) as usize;
                let flushed = dr.payload[4] != 0;
                if next_off != offset + chunk.len() {
                    return Err(format!("偏移异常：{next_off} != {}", offset + chunk.len()));
                }
                offset = next_off;
                if offset % 192 == 0 || flushed || offset == total {
                    on_progress(
                        offset,
                        total,
                        if flushed {
                            "写入暂存区…"
                        } else {
                            "传输固件…"
                        },
                    );
                }
            }
            on_progress(total, total, "校验片内 CRC32…");
            on_log(format!(
                "FW_COMMIT: 传输完成（{:.2}s），等待片内 CRC32 校验…",
                t0.elapsed().as_secs_f64()
            ));
            let cr = self.md_rpc(
                proto::MD_TYPE_FW_COMMIT,
                session,
                Duration::from_millis(5000),
                |s, q| proto::build_md_fw_commit(total as u32, fw_crc32, s, q).to_vec(),
            )?;
            if cr.is_err {
                return Err(format!("FW_COMMIT 校验失败: err={:?}", cr.err_code));
            }
            if cr.payload.len() < 9 {
                return Err("FW_COMMIT 响应载荷不足".to_string());
            }
            let c_size =
                u32::from_le_bytes([cr.payload[0], cr.payload[1], cr.payload[2], cr.payload[3]])
                    as usize;
            let c_crc =
                u32::from_le_bytes([cr.payload[4], cr.payload[5], cr.payload[6], cr.payload[7]]);
            let c_pages = cr.payload[8];
            on_log(format!(
                "校验通过 (size={c_size} B, crc=0x{c_crc:08X}, {c_pages} 页)，设备正在刷写应用区并自动重启…"
            ));
            let _ = (page_count, max_kb);
            Ok(())
        })();
        if let Err(e) = res {
            self.md_fw_abort_quiet(session);
            return Err(e);
        }
        Ok((
            start_page,
            page_count,
            total,
            fw_crc32,
            t0.elapsed().as_secs_f64(),
        ))
    }

    pub fn run_self_test(&self, on_log: &(dyn Fn(String) + Send + Sync), burst: usize) -> bool {
        let result = (|| -> Result<(), String> {
            on_log("[1/5] 发送 MD_PING 检查 64 B 协议能力…".to_string());
            let ping = self.md_ping()?;
            on_log(format!(
                "  OK  proto=v{} OUT={}B IN={}B payload={}B queue={} rate={}Hz",
                ping.proto_ver,
                ping.out_len,
                ping.in_len,
                ping.max_payload,
                ping.out_queue_usable,
                ping.rate_hz
            ));

            on_log("[2/5] 传感器流开启状态下发送 48 B 随机 ECHO…".to_string());
            let mut pat = [0u8; 48];
            rand::rng().fill_bytes(&mut pat);
            let r = self.md_rpc(
                proto::MD_TYPE_ECHO,
                0,
                Duration::from_millis(2000),
                |s, q| {
                    proto::build_md_echo(&pat, s, q, 0xCAFEBABE)
                        .map(|f| f.to_vec())
                        .unwrap_or_default()
                },
            )?;
            if r.is_err || r.payload != pat || r.offset != 0xCAFEBABE {
                return Err("ECHO 响应载荷不一致".to_string());
            }
            on_log("  OK  优先级响应通道正常，字节完全一致".to_string());

            on_log("[3/5] 暂停传感器流并执行突发压力测试…".to_string());
            let _ = self.md_rpc(
                proto::MD_TYPE_STREAM_CTRL,
                0,
                Duration::from_millis(2000),
                |s, q| proto::build_md_stream_ctrl(false, s, q).to_vec(),
            )?;
            let t0 = Instant::now();
            for i in 0..burst {
                let mut p = [0u8; 48];
                rand::rng().fill_bytes(&mut p);
                let rr = self.md_rpc(
                    proto::MD_TYPE_ECHO,
                    0,
                    Duration::from_millis(2000),
                    |s, q| {
                        proto::build_md_echo(&p, s, q, (i * 48) as u32)
                            .map(|f| f.to_vec())
                            .unwrap_or_default()
                    },
                )?;
                if rr.is_err || rr.payload != p {
                    return Err(format!("突发 ECHO 第 {i} 包不一致"));
                }
            }
            let dt = t0.elapsed().as_secs_f64();
            on_log(format!(
                "  OK  {burst} 包 × 48 B 耗时 {:.1} ms（{:.0} pkt/s）",
                dt * 1000.0,
                burst as f64 / dt.max(1e-4)
            ));

            on_log("[4/5] 发送故意破坏 CRC 的帧验证错误码…".to_string());
            let br = self.md_rpc(
                proto::MD_TYPE_ECHO,
                0,
                Duration::from_millis(2000),
                |s, q| {
                    let mut b = proto::build_md_echo(b"BADCRC", s, q, 0).unwrap_or([0u8; 64]);
                    b[16] ^= 0xFF;
                    b.to_vec()
                },
            )?;
            if !(br.is_err && br.err_code == Some(proto::MD_ERR_BAD_CRC)) {
                return Err(format!(
                    "坏 CRC 未返回 MD_ERR_BAD_CRC（err={:?}）",
                    br.err_code
                ));
            }
            on_log("  OK  已正确拒绝并回传 MD_ERR_BAD_CRC".to_string());

            on_log("[5/5] 恢复 4F 55 传感器流…".to_string());
            let rr2 = self.md_rpc(
                proto::MD_TYPE_STREAM_CTRL,
                0,
                Duration::from_millis(2000),
                |s, q| proto::build_md_stream_ctrl(true, s, q).to_vec(),
            )?;
            if rr2.stream_paused {
                return Err("传感器流未恢复".to_string());
            }
            on_log("  OK  全部测试通过！".to_string());
            Ok(())
        })();
        match result {
            Ok(()) => true,
            Err(e) => {
                on_log(format!("  [FAIL] {e}"));
                let _ = self.md_rpc(
                    proto::MD_TYPE_STREAM_CTRL,
                    0,
                    Duration::from_millis(500),
                    |s, q| proto::build_md_stream_ctrl(true, s, q).to_vec(),
                );
                false
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn write_all_params(
        &self,
        press_fw: [u16; 4],
        release_fw: [u16; 4],
        rt_on: bool,
        usage_fw: [u8; 4],
        rt_sens_fw: [u16; 4],
        report_rate_hz: Option<u32>,
        enc_key_usage: u8,
        enc_cw: proto::EncKnobAction,
        enc_ccw: proto::EncKnobAction,
    ) -> Result<(), String> {
        let mut frames = proto::build_all_params_and_commit_frames(
            &press_fw,
            &release_fw,
            rt_on,
            Some(&usage_fw),
            Some(&rt_sens_fw),
            None,
            None,
            report_rate_hz,
        )
        .map_err(|e| e.to_string())?;
        // Insert EC11 encoder button + knob frames right before the final COMMIT_FLASH frame.
        let commit = frames.pop();
        frames.push(proto::build_vendor_out_enc_key(enc_key_usage));
        frames.push(proto::build_vendor_out_enc_knob(enc_cw, enc_ccw));
        if let Some(c) = commit {
            frames.push(c);
        }
        for (i, f) in frames.iter().enumerate() {
            self.send_legacy(f)?;
            if i + 1 < frames.len() {
                thread::sleep(Duration::from_millis(6));
            }
        }
        Ok(())
    }
}

impl Drop for DeviceService {
    fn drop(&mut self) {
        self.inner.stop.store(true, Ordering::SeqCst);
        if let Some(h) = lock(&self.handle).take() {
            let _ = h.join();
        }
    }
}

fn push_waiter(inner: &Inner, md: proto::MdFrame) {
    let waiter = lock(&inner.waiter);
    if let Some(w) = waiter.as_ref() {
        if w.msg_type == md.msg_type && w.seq == md.seq {
            let _ = w.tx.try_send(md);
        }
    }
}

fn run_loop(inner: Arc<Inner>) {
    let mut stat_t0 = Instant::now();
    let mut stat_pkts: u64 = 0;
    let mut stat_bytes: u64 = 0;
    let mut last_ui_push: Option<Instant> = None;

    while !inner.stop.load(Ordering::SeqCst) {
        if lock(&inner.dev).is_none() {
            // Try opening in the same spirit as DeviceService._try_open.
            let mut opened = false;
            if let Ok(mut api) = HidApi::new() {
                if api.refresh_devices().is_ok() {
                    let candidate = api
                        .device_list()
                        .find(|d| {
                            d.vendor_id() == proto::DEFAULT_VID
                                && d.product_id() == proto::DEFAULT_PID
                                && d.usage_page() == proto::DEFAULT_USAGE_PAGE
                                && d.usage() == proto::DEFAULT_USAGE
                        })
                        .cloned();
                    if let Some(cand) = candidate {
                        let info = cand.product_string().unwrap_or("CH32V307WCU").to_string();
                        if let Ok(dev) = cand.open_device(&api) {
                            if dev.set_blocking_mode(false).is_ok() {
                                *lock(&inner.dev) = Some(dev);
                                let prev = inner.connected.swap(true, Ordering::SeqCst);
                                *lock(&inner.device_info) = info.clone();
                                if !prev {
                                    let _ = inner.tx.send(ServiceEvent::Connection {
                                        connected: true,
                                        info,
                                    });
                                }
                                // Request parameter snapshot through the shared helper path.
                                if let Some(d) = lock(&inner.dev).as_ref() {
                                    let _ = DeviceService::write_padded(
                                        d,
                                        &proto::build_vendor_out_request_params(),
                                    );
                                }
                                opened = true;
                                last_ui_push = None;
                            }
                        }
                    }
                }
            }
            if !opened {
                // Interruptible 350 ms auto-connect poll.
                let until = Instant::now() + Duration::from_millis(350);
                while Instant::now() < until && !inner.stop.load(Ordering::SeqCst) {
                    thread::sleep(Duration::from_millis(15));
                }
                continue;
            }
        }

        let mut drained: usize = 0;
        let mut latest_buf = [0u8; 65];
        let mut latest_len: usize = 0;
        let mut md_frames: Vec<proto::MdFrame> = Vec::new();
        let mut read_failed = false;
        {
            let guard = lock(&inner.dev);
            if let Some(dev) = guard.as_ref() {
                let mut buf = [0u8; 65];
                for _ in 0..64 {
                    match dev.read(&mut buf) {
                        Ok(n) if n > 0 => {
                            drained += 1;
                            stat_pkts += 1;
                            stat_bytes += n as u64;
                            let slice = &buf[..n];
                            if proto::is_md_frame(slice) {
                                if let Some(md) = proto::parse_md_frame(slice) {
                                    md_frames.push(md);
                                }
                            } else {
                                latest_buf[..n].copy_from_slice(slice);
                                latest_len = n;
                            }
                        }
                        Ok(_) => break,
                        Err(_) => {
                            read_failed = true;
                            break;
                        }
                    }
                }
            }
        }
        if read_failed {
            let old = lock(&inner.dev).take();
            drop(old);
            let prev = inner.connected.swap(false, Ordering::SeqCst);
            if prev {
                let _ = inner.tx.send(ServiceEvent::Connection {
                    connected: false,
                    info: String::new(),
                });
            }
            *lock(&inner.device_info) = String::new();
            let until = Instant::now() + Duration::from_millis(250);
            while Instant::now() < until && !inner.stop.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(10));
            }
            continue;
        }

        for md in md_frames {
            push_waiter(&inner, md);
        }

        let now = Instant::now();
        if latest_len > 0 {
            if let Some(p) = proto::parse_vendor_in_report(&latest_buf[..latest_len]) {
                *lock(&inner.last_telemetry) = Some(p.clone());
                let should_push = last_ui_push
                    .map(|t| now.duration_since(t).as_secs_f64() >= 1.0 / 60.0)
                    .unwrap_or(true);
                if should_push {
                    last_ui_push = Some(now);
                    let _ = inner.tx.send(ServiceEvent::Telemetry(p));
                }
            }
        }

        let md_waiting = lock(&inner.waiter).is_some();
        if !md_waiting && drained < 64 {
            thread::sleep(Duration::from_millis(1));
        } else if drained == 0 {
            thread::sleep(Duration::from_micros(250));
        }

        let dt = now.duration_since(stat_t0).as_secs_f64();
        if dt >= 0.5 {
            let _ = inner.tx.send(ServiceEvent::Stats(StatsSnapshot {
                pps: stat_pkts as f64 / dt,
                bps: stat_bytes as f64 / dt,
                count: stat_pkts,
            }));
            stat_t0 = now;
            stat_pkts = 0;
            stat_bytes = 0;
        }
    }

    let old = lock(&inner.dev).take();
    drop(old);
    if inner.connected.swap(false, Ordering::SeqCst) {
        let _ = inner.tx.send(ServiceEvent::Connection {
            connected: false,
            info: String::new(),
        });
    }
}
