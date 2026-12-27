//! Local loopback HTTP bridge to the HomeTheaterX Python backend (`http://127.0.0.1:5000/api/*`).
//! Runs on a dedicated background thread and posts normalized `HtxStatus` updates back to the shell.
use crate::image::Pixels;
use crate::Post;
use smooth_core::htx::{parse_status, HtxStatus};
use std::collections::{BTreeMap, HashMap};
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::E_INVALIDARG;
use windows::Win32::Media::Audio::*;
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::System::Com::*;

/// Status snapshot plus any dynamically fetched & rasterized stage SVGs from HomeTheaterX.
#[derive(Clone)]
pub struct HtxUpdate {
    pub status: HtxStatus,
    pub svgs: BTreeMap<String, Arc<Pixels>>,
}

#[derive(Clone, Debug)]
pub enum Cmd {
    Refresh,
    /// Poll rapidly while the HomeTheaterX panel is visible; slow down when idle.
    Watch(bool),
    /// Enable/disable background polling when the bar island is shown or hidden.
    Active(bool),
    SetUrl(String),
    MasterVolume(f32),
    ToggleMute,
    ChannelVolume(u8, f32),
    ResetBalance,
    Solo(Option<u8>),
    ApplyProfile(String),
    ToggleDdl,
    ToggleUpmix(bool),
    ToggleStereoPreset(String, bool),
    Toggle8d(bool),
    SetSubCut(u32),
    PlayVoice(u8),
    StopVoice,
    ShowWindow,
}

struct Handle(*mut c_void);
impl Handle {
    fn new(p: *mut c_void) -> Result<Handle> {
        if p.is_null() {
            Err(Error::from_thread())
        } else {
            Ok(Handle(p))
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

fn is_loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "::1" || host == "[::1]"
}

/// Performs a GET or POST request strictly against a loopback HomeTheaterX endpoint, returning raw bytes.
fn request_bytes(base_url: &str, path: &str, post_json: Option<&str>, max_bytes: usize) -> Result<Vec<u8>> {
    let full = format!("{}{}", base_url.trim_end_matches('/'), path);
    unsafe {
        let wide: Vec<u16> = full.encode_utf16().collect();
        let mut u = URL_COMPONENTS { dwStructSize: size_of::<URL_COMPONENTS>() as u32, dwHostNameLength: u32::MAX, dwUrlPathLength: u32::MAX, ..Default::default() };
        WinHttpCrackUrl(&wide, 0, &mut u)?;
        if u.nScheme != WINHTTP_INTERNET_SCHEME_HTTP && u.nScheme != WINHTTP_INTERNET_SCHEME_HTTPS {
            return Err(E_INVALIDARG.into());
        }
        let host_slice = std::slice::from_raw_parts(u.lpszHostName.0, u.dwHostNameLength as usize);
        let host_str = String::from_utf16_lossy(host_slice);
        if !is_loopback(&host_str) {
            return Err(E_INVALIDARG.into());
        }
        let host = HSTRING::from_wide(host_slice);
        let url_path = HSTRING::from_wide(std::slice::from_raw_parts(u.lpszUrlPath.0, wide.as_ptr_range().end.offset_from(u.lpszUrlPath.0) as usize));
        let agent = HSTRING::from(concat!("Smooth-HTX/", env!("CARGO_PKG_VERSION")));
        let s = Handle::new(WinHttpOpen(&agent, WINHTTP_ACCESS_TYPE_NO_PROXY, None, None, 0))?;
        let recv_ms = if path.contains("toggle_ddl") || path.contains("toggle_preset") { 12_000 } else { 1500 };
        WinHttpSetTimeouts(s.0, 400, 400, 1000, recv_ms)?;
        let c = Handle::new(WinHttpConnect(s.0, &host, u.nPort, 0))?;
        let flags = if u.nScheme == WINHTTP_INTERNET_SCHEME_HTTPS { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
        let method = if post_json.is_some() { w!("POST") } else { w!("GET") };
        let r = Handle::new(WinHttpOpenRequest(c.0, method, &url_path, None, None, std::ptr::null(), flags))?;

        if let Some(body) = post_json {
            let hdr: Vec<u16> = "Content-Type: application/json\r\n".encode_utf16().collect();
            let bytes = body.as_bytes();
            WinHttpSendRequest(r.0, Some(&hdr), Some(bytes.as_ptr() as _), bytes.len() as u32, bytes.len() as u32, 0)?;
        } else {
            WinHttpSendRequest(r.0, None, None, 0, 0, 0)?;
        }
        WinHttpReceiveResponse(r.0, std::ptr::null_mut())?;
        let (mut code, mut n) = (0u32, 4u32);
        WinHttpQueryHeaders(r.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, None, Some(&mut code as *mut _ as _), &mut n, std::ptr::null_mut())?;
        if !(200..300).contains(&code) {
            return Err(Error::new(HRESULT(0x8019_0000u32 as i32 | code as i32), format!("HTTP {code}")));
        }
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let mut read = 0;
            WinHttpReadData(r.0, buf.as_mut_ptr() as _, buf.len() as u32, &mut read)?;
            if read == 0 || out.len() >= max_bytes {
                break;
            }
            let take = (read as usize).min(max_bytes - out.len());
            out.extend_from_slice(&buf[..take]);
        }
        Ok(out)
    }
}

/// Performs a GET or POST JSON request strictly against a loopback HomeTheaterX endpoint.
fn request(base_url: &str, path: &str, post_json: Option<&str>) -> Result<String> {
    let bytes = request_bytes(base_url, path, post_json, 256 * 1024)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

static VOICE_GEN: AtomicU64 = AtomicU64::new(0);

fn voice_path(ch: u8) -> Option<&'static str> {
    match ch {
        0 => Some("/audio/voice_front_left.wav"),
        1 => Some("/audio/voice_front_right.wav"),
        2 => Some("/audio/voice_center.wav"),
        3 => Some("/audio/voice_subwoofer.wav"),
        4 => Some("/audio/voice_surround_left.wav"),
        5 => Some("/audio/voice_surround_right.wav"),
        _ => None,
    }
}

/// Parses a standard 16-bit PCM WAV file into `(sample_rate, mono_f32_samples)`.
fn parse_wav_pcm16(bytes: &[u8]) -> Option<(u32, Vec<f32>)> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let mut pos = 12usize;
    let (mut sr, mut ch, mut bps) = (0u32, 0u16, 0u16);
    let mut data: Option<&[u8]> = None;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let len = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().ok()?) as usize;
        pos += 8;
        let end = pos.saturating_add(len).min(bytes.len());
        if id == b"fmt " && end - pos >= 16 {
            let fmt = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]);
            if fmt != 1 {
                return None;
            }
            ch = u16::from_le_bytes([bytes[pos + 2], bytes[pos + 3]]);
            sr = u32::from_le_bytes([bytes[pos + 4], bytes[pos + 5], bytes[pos + 6], bytes[pos + 7]]);
            bps = u16::from_le_bytes([bytes[pos + 14], bytes[pos + 15]]);
        } else if id == b"data" {
            data = Some(&bytes[pos..end]);
        }
        pos = end + (len & 1);
    }
    let pcm = data?;
    if sr == 0 || ch == 0 || bps != 16 {
        return None;
    }
    let ch = ch as usize;
    let frame_bytes = ch * 2;
    let mut out = Vec::with_capacity(pcm.len() / frame_bytes);
    for frame in pcm.chunks_exact(frame_bytes) {
        let mut sum = 0.0f32;
        for c in 0..ch {
            let s = i16::from_le_bytes([frame[c * 2], frame[c * 2 + 1]]) as f32 / 32768.0;
            sum += s;
        }
        out.push(sum / ch as f32);
    }
    Some((sr, out))
}

fn stop_voice() {
    VOICE_GEN.fetch_add(1, Relaxed);
}

/// Plays a mono voice clip directly into discrete channel `ch` (0=FL, 1=FR, 2=C, 3=SUB, 4=SL, 5=SR)
/// on the default WASAPI render endpoint so soloed surround/center/sub channels are clearly heard.
fn play_voice(src_rate: u32, samples: Arc<Vec<f32>>, ch: u8) {
    if samples.is_empty() {
        return;
    }
    let gen = VOICE_GEN.fetch_add(1, Relaxed) + 1;
    crate::util::thread("htx-voice", move || unsafe {
        let _ = play_voice_wasapi(src_rate, &samples, ch, gen);
    });
}

unsafe fn play_voice_wasapi(src_rate: u32, samples: &[f32], ch: u8, gen: u64) -> Result<()> {
    let co_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
    let res = (|| -> Result<()> {
        let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let mix_ptr = client.GetMixFormat()?;
        let res_inner = (|| -> Result<()> {
            let mix = &*mix_ptr;
            let dst_ch = mix.nChannels as usize;
            let dst_rate = mix.nSamplesPerSec;
            let is_f32 = mix.wBitsPerSample == 32;
            let is_i16 = mix.wBitsPerSample == 16;
            if dst_ch == 0 || dst_rate == 0 || (!is_f32 && !is_i16) {
                return Ok(());
            }

            client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 1_000_000, 0, mix_ptr, None)?;
            let buf_frames = client.GetBufferSize()? as usize;
            let render: IAudioRenderClient = client.GetService()?;

            let total_dst = ((samples.len() as u64 * dst_rate as u64) / src_rate as u64) as usize;
            let ratio = src_rate as f64 / dst_rate as f64;
            let mut cursor = 0usize;
            let mut started = false;

            while cursor < total_dst && VOICE_GEN.load(Relaxed) == gen {
                let pad = client.GetCurrentPadding()? as usize;
                let avail = buf_frames.saturating_sub(pad);
                if avail == 0 {
                    std::thread::sleep(Duration::from_millis(8));
                    continue;
                }
                let n = avail.min(total_dst - cursor);
                let ptr = render.GetBuffer(n as u32)?;
                if is_f32 {
                    let out = std::slice::from_raw_parts_mut(ptr as *mut f32, n * dst_ch);
                    out.fill(0.0);
                    for i in 0..n {
                        let pos = (cursor + i) as f64 * ratio;
                        let idx = (pos as usize).min(samples.len() - 1);
                        let next = (idx + 1).min(samples.len() - 1);
                        let frac = (pos - idx as f64) as f32;
                        let v = samples[idx] + (samples[next] - samples[idx]) * frac;
                        let base = i * dst_ch;
                        if dst_ch >= 6 && (ch as usize) < dst_ch {
                            out[base + ch as usize] = v;
                        } else if dst_ch >= 2 {
                            match ch {
                                0 | 4 => out[base] = v,
                                1 | 5 => out[base + 1] = v,
                                _ => {
                                    out[base] = v * 0.75;
                                    out[base + 1] = v * 0.75;
                                }
                            }
                        } else {
                            out[base] = v;
                        }
                    }
                } else {
                    let out = std::slice::from_raw_parts_mut(ptr as *mut i16, n * dst_ch);
                    out.fill(0);
                    for i in 0..n {
                        let pos = (cursor + i) as f64 * ratio;
                        let idx = (pos as usize).min(samples.len() - 1);
                        let next = (idx + 1).min(samples.len() - 1);
                        let frac = (pos - idx as f64) as f32;
                        let v = ((samples[idx] + (samples[next] - samples[idx]) * frac) * 32767.0).clamp(-32768.0, 32767.0) as i16;
                        let base = i * dst_ch;
                        if dst_ch >= 6 && (ch as usize) < dst_ch {
                            out[base + ch as usize] = v;
                        } else if dst_ch >= 2 {
                            match ch {
                                0 | 4 => out[base] = v,
                                1 | 5 => out[base + 1] = v,
                                _ => {
                                    out[base] = v;
                                    out[base + 1] = v;
                                }
                            }
                        } else {
                            out[base] = v;
                        }
                    }
                }
                render.ReleaseBuffer(n as u32, 0)?;
                cursor += n;
                if !started {
                    client.Start()?;
                    started = true;
                }
            }

            // Wait for remaining queued audio to drain unless interrupted.
            while started && VOICE_GEN.load(Relaxed) == gen {
                if client.GetCurrentPadding()? == 0 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            if started {
                let _ = client.Stop();
            }
            Ok(())
        })();
        CoTaskMemFree(Some(mix_ptr as *const _));
        res_inner
    })();
    if co_ok {
        CoUninitialize();
    }
    res
}

/// Rasterizes raw SVG bytes into a crisp premultiplied-BGRA `Pixels` scaled to `max_dim`.
fn render_svg(svg_bytes: &[u8], max_dim: u32) -> Option<Pixels> {
    let opt = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_data(svg_bytes, &opt).ok()?;
    let size = tree.size();
    let (sw, sh) = (size.width(), size.height());
    if sw <= 0.0 || sh <= 0.0 {
        return None;
    }
    let scale = max_dim as f32 / sw.max(sh);
    let pw = (sw * scale).round().clamp(1.0, max_dim as f32) as u32;
    let ph = (sh * scale).round().clamp(1.0, max_dim as f32) as u32;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(pw, ph)?;
    let sx = pw as f32 / sw;
    let sy = ph as f32 / sh;
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(sx, sy), &mut pixmap.as_mut());
    // tiny-skia stores premultiplied RGBA; convert to premultiplied BGRA for Direct2D Bitmap.
    let rgba = pixmap.data();
    let mut bgra = Vec::with_capacity(rgba.len());
    for &[r, g, b, a] in rgba.as_chunks::<4>().0 {
        bgra.extend_from_slice(&[b, g, r, a]);
    }
    Some(Pixels { w: pw, h: ph, bgra })
}

fn fetch_status(base_url: &str) -> HtxStatus {
    request(base_url, "/api/status", None).ok().and_then(|body| parse_status(&body)).unwrap_or_else(HtxStatus::offline)
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            _ => out.push(c),
        }
    }
    out
}

/// Starts the HomeTheaterX background worker. Runs until the returned `Sender` is dropped.
pub fn start(initial_url: String, initial_active: bool, post: Post<HtxUpdate>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    crate::util::thread("htx", move || {
        let mut url = initial_url;
        let mut watch = false;
        let mut active = initial_active;
        let mut last = HtxStatus::offline();
        let mut last_svg_keys: Vec<String> = Vec::new();
        let mut voice_cache: [Option<(u32, Arc<Vec<f32>>)>; 6] = Default::default();
        let mut svg_cache: HashMap<String, Option<Arc<Pixels>>> = HashMap::new();
        let mut settle_until: Option<Instant> = None;
        let mut next = if active {
            Cmd::Refresh
        } else {
            match rx.recv() {
                Ok(c) => c,
                Err(_) => return,
            }
        };
        let mut kept: Option<Cmd> = None;

        loop {
            let mut should_poll = false;
            match &next {
                Cmd::Refresh => should_poll = true,
                Cmd::Watch(w) => {
                    watch = *w;
                    if watch {
                        should_poll = true;
                    }
                }
                Cmd::Active(a) => {
                    active = *a;
                    if active {
                        should_poll = true;
                    }
                }
                Cmd::SetUrl(u) => {
                    if *u != url {
                        url = u.clone();
                        voice_cache = Default::default();
                        svg_cache.clear();
                        last_svg_keys.clear();
                        should_poll = active || watch;
                    }
                }
                Cmd::MasterVolume(v) => {
                    let pct = (v.clamp(0.0, 1.0) * 100.0).round() as u32;
                    let _ = request(&url, "/api/master_volume", Some(&format!(r#"{{"volume":{pct}}}"#)));
                    last.master_volume = pct as f32 / 100.0;
                    settle_until = Some(Instant::now() + Duration::from_millis(800));
                }
                Cmd::ToggleMute => {
                    let _ = request(&url, "/api/toggle_mute", Some("{}"));
                    should_poll = true;
                }
                Cmd::ChannelVolume(ch, v) => {
                    let pct = (v.clamp(0.0, 1.0) * 100.0).round() as u32;
                    let _ = request(&url, "/api/channel_volume", Some(&format!(r#"{{"channel":{ch},"volume":{pct}}}"#)));
                    if let Some(slot) = last.channel_volumes.get_mut(*ch as usize) {
                        *slot = pct as f32 / 100.0;
                    }
                    settle_until = Some(Instant::now() + Duration::from_millis(800));
                }
                Cmd::ResetBalance => {
                    let _ = request(&url, "/api/reset_balance", Some("{}"));
                    should_poll = true;
                }
                Cmd::Solo(Some(ch)) => {
                    let ch = *ch;
                    let _ = request(&url, "/api/solo/start", Some(&format!(r#"{{"channel":{ch}}}"#)));
                    if ch == 3 {
                        let _ = request(&url, "/api/apo/toggle_bass", Some(r#"{"enabled":true}"#));
                    }
                    if let Some(path) = voice_path(ch) {
                        let idx = ch as usize;
                        if voice_cache[idx].is_none() {
                            if let Ok(bytes) = request_bytes(&url, path, None, 2 * 1024 * 1024) {
                                if let Some((sr, samples)) = parse_wav_pcm16(&bytes) {
                                    voice_cache[idx] = Some((sr, Arc::new(samples)));
                                }
                            }
                        }
                        if let Some((sr, samples)) = &voice_cache[idx] {
                            play_voice(*sr, Arc::clone(samples), ch);
                        }
                    }
                    should_poll = true;
                }
                Cmd::Solo(None) => {
                    stop_voice();
                    let _ = request(&url, "/api/solo/stop", Some("{}"));
                    should_poll = true;
                }
                Cmd::ApplyProfile(p) => {
                    let esc = json_escape(p);
                    let _ = request(&url, "/api/profile/apply", Some(&format!(r#"{{"profile":"{esc}"}}"#)));
                    should_poll = true;
                }
                Cmd::ToggleDdl => {
                    let _ = request(&url, "/api/apo/toggle_ddl", Some("{}"));
                    should_poll = true;
                }
                Cmd::ToggleUpmix(on) => {
                    let _ = request(&url, "/api/apo/toggle_preset", Some(&format!(r#"{{"preset":"upmixing","enabled":{on}}}"#)));
                    should_poll = true;
                }
                Cmd::ToggleStereoPreset(preset, on) => {
                    let esc = json_escape(preset);
                    let _ = request(&url, "/api/apo/toggle_stereo_preset", Some(&format!(r#"{{"preset":"{esc}","enabled":{on}}}"#)));
                    should_poll = true;
                }
                Cmd::Toggle8d(on) => {
                    let _ = request(&url, "/api/apo/toggle_8d", Some(&format!(r#"{{"enabled":{on}}}"#)));
                    should_poll = true;
                }
                Cmd::SetSubCut(hz) => {
                    let _ = request(&url, "/api/apo/sub_cut_hz", Some(&format!(r#"{{"hz":{hz}}}"#)));
                    settle_until = Some(Instant::now() + Duration::from_millis(500));
                }
                Cmd::PlayVoice(ch) => {
                    let ch = *ch;
                    if let Some(path) = voice_path(ch) {
                        let idx = ch as usize;
                        if voice_cache[idx].is_none() {
                            if let Ok(bytes) = request_bytes(&url, path, None, 2 * 1024 * 1024) {
                                if let Some((sr, samples)) = parse_wav_pcm16(&bytes) {
                                    voice_cache[idx] = Some((sr, Arc::new(samples)));
                                }
                            }
                        }
                        if let Some((sr, samples)) = &voice_cache[idx] {
                            play_voice(*sr, Arc::clone(samples), ch);
                        }
                    }
                }
                Cmd::StopVoice => {
                    stop_voice();
                }
                Cmd::ShowWindow => {
                    let _ = request(&url, "/api/window/show", Some("{}"));
                }
            }

            let settled = settle_until.is_none_or(|t| Instant::now() >= t);
            if should_poll && settled && !url.is_empty() {
                settle_until = None;
                let now = fetch_status(&url);
                let mut active_svgs = BTreeMap::new();
                if let Some(design) = &now.stage_design {
                    for path in design.svg_paths() {
                        let entry = svg_cache.entry(path.to_string()).or_insert_with(|| request_bytes(&url, path, None, 512 * 1024).ok().and_then(|bytes| render_svg(&bytes, 280)).map(Arc::new));
                        if let Some(pic) = entry {
                            active_svgs.insert(path.to_string(), Arc::clone(pic));
                        }
                    }
                }
                let svg_keys: Vec<String> = active_svgs.keys().cloned().collect();
                if now != last || svg_keys != last_svg_keys {
                    last = now.clone();
                    last_svg_keys = svg_keys;
                    post(HtxUpdate { status: now, svgs: active_svgs });
                }
            }

            next = match kept.take() {
                Some(c) => c,
                None => {
                    let wait = if watch {
                        Some(Duration::from_millis(650))
                    } else if active {
                        Some(Duration::from_secs(4))
                    } else {
                        None
                    };
                    match wait {
                        Some(d) => match rx.recv_timeout(d) {
                            Ok(c) => c,
                            Err(RecvTimeoutError::Timeout) => Cmd::Refresh,
                            Err(_) => break,
                        },
                        None => match rx.recv() {
                            Ok(c) => c,
                            Err(_) => break,
                        },
                    }
                }
            };

            // Coalesce dragged slider updates so only the latest value is sent.
            while let Ok(c) = rx.try_recv() {
                match (&next, &c) {
                    (_, Cmd::Refresh) => {}
                    (Cmd::Refresh, _) | (Cmd::MasterVolume(_), Cmd::MasterVolume(_)) | (Cmd::SetSubCut(_), Cmd::SetSubCut(_)) => next = c,
                    (Cmd::ChannelVolume(a, _), Cmd::ChannelVolume(b, _)) if a == b => next = c,
                    _ => {
                        kept = Some(c);
                        break;
                    }
                }
            }
        }
    });
    tx
}
