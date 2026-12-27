//! Local loopback HTTP bridge to the HomeTheaterX Python backend (`http://127.0.0.1:5000/api/*`).
//! Runs on a dedicated background thread and posts normalized `HtxStatus` updates back to the shell.
use crate::Post;
use smooth_core::htx::{parse_status, HtxStatus};
use std::ffi::c_void;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::Duration;
use windows::core::*;
use windows::Win32::Foundation::E_INVALIDARG;
use windows::Win32::Media::Audio::{PlaySoundW, SND_MEMORY, SND_NODEFAULT, SND_PURGE, SND_SYNC};
use windows::Win32::Networking::WinHttp::*;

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
    ToggleBass(bool),
    Toggle8d(bool),
    Toggle16d(bool),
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
        WinHttpSetTimeouts(s.0, 400, 400, 1000, 1500)?;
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

fn stop_voice() {
    unsafe {
        let _ = PlaySoundW(PCWSTR::null(), None, SND_PURGE);
    }
}

fn play_voice(wav: Arc<Vec<u8>>) {
    if wav.len() < 44 {
        return;
    }
    stop_voice();
    crate::util::thread("htx-voice", move || unsafe {
        let _ = PlaySoundW(PCWSTR(wav.as_ptr() as *const u16), None, SND_MEMORY | SND_SYNC | SND_NODEFAULT);
    });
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
pub fn start(initial_url: String, initial_active: bool, post: Post<HtxStatus>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    crate::util::thread("htx", move || {
        let mut url = initial_url;
        let mut watch = false;
        let mut active = initial_active;
        let mut last = HtxStatus::offline();
        let mut voice_cache: [Option<Arc<Vec<u8>>>; 6] = Default::default();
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
                        should_poll = active || watch;
                    }
                }
                Cmd::MasterVolume(v) => {
                    let pct = (v.clamp(0.0, 1.0) * 100.0).round() as u32;
                    let _ = request(&url, "/api/master_volume", Some(&format!(r#"{{"volume":{pct}}}"#)));
                    should_poll = true;
                }
                Cmd::ToggleMute => {
                    let _ = request(&url, "/api/toggle_mute", Some("{}"));
                    should_poll = true;
                }
                Cmd::ChannelVolume(ch, v) => {
                    let pct = (v.clamp(0.0, 1.0) * 100.0).round() as u32;
                    let _ = request(&url, "/api/channel_volume", Some(&format!(r#"{{"channel":{ch},"volume":{pct}}}"#)));
                    should_poll = true;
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
                                voice_cache[idx] = Some(Arc::new(bytes));
                            }
                        }
                        if let Some(wav) = &voice_cache[idx] {
                            play_voice(Arc::clone(wav));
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
                Cmd::ToggleBass(on) => {
                    let _ = request(&url, "/api/apo/toggle_bass", Some(&format!(r#"{{"enabled":{on}}}"#)));
                    should_poll = true;
                }
                Cmd::Toggle8d(on) => {
                    let _ = request(&url, "/api/apo/toggle_8d", Some(&format!(r#"{{"enabled":{on}}}"#)));
                    should_poll = true;
                }
                Cmd::Toggle16d(on) => {
                    let _ = request(&url, "/api/apo/toggle_16d", Some(&format!(r#"{{"enabled":{on}}}"#)));
                    should_poll = true;
                }
            }

            if should_poll && !url.is_empty() {
                let now = fetch_status(&url);
                if now != last {
                    last = now.clone();
                    post(now);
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
                    (Cmd::Refresh, _) | (Cmd::MasterVolume(_), Cmd::MasterVolume(_)) => next = c,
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
