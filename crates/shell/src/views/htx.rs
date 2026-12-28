//! HomeTheaterX native glass control panel with interactive 5.1 / 2.0 Speaker Deck Stage.
//! Connects to the local HomeTheaterX backend for 5.1 channel levels, profiles, and DSP/APO toggles.
use super::bar::percent;
use crate::state::*;
use crate::ui::*;
use smooth_compose::Bitmap;
use smooth_core::color::Color;
use smooth_core::htx::{PROFILES, SUB_CUT_MAX, SUB_CUT_MIN, SUB_CUT_PRESETS, SWEEP_ORDER};
use smooth_core::i18n::tr;
use smooth_core::{rect, Rect};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

const W: f32 = 424.0;
const PAD: f32 = 16.0;
const STAGE_H: f32 = 148.0;

struct SpeakerSet<'a> {
    tower: Option<&'a Rc<Bitmap>>,
    center: Option<&'a Rc<Bitmap>>,
    subwoofer: Option<&'a Rc<Bitmap>>,
    surround: Option<&'a Rc<Bitmap>>,
}

struct StageSlot<'a> {
    ch: u8,
    label: &'static str,
    bmp: Option<&'a Rc<Bitmap>>,
    weight: f32,
    h_ratio: f32,
}

struct PreviewSlot<'a> {
    ch: u8,
    label: &'static str,
    bmp: Option<&'a Rc<Bitmap>>,
    weight: f32,
    h_ratio: f32,
    sample_peak: f32,
}

struct StageAssets {
    tower: Option<Rc<Bitmap>>,
    center: Option<Rc<Bitmap>>,
    subwoofer: Option<Rc<Bitmap>>,
    surround: Option<Rc<Bitmap>>,
    boombox: Option<Rc<Bitmap>>,
    tinted_key: Option<[u8; 3]>,
    tinted_tower: Option<Rc<Bitmap>>,
    tinted_center: Option<Rc<Bitmap>>,
    tinted_subwoofer: Option<Rc<Bitmap>>,
    tinted_surround: Option<Rc<Bitmap>>,
    /// Cached theme-recolored copies of dynamically synced HomeTheaterX SVGs.
    dynamic_tinted: HashMap<(String, [u8; 3]), Rc<Bitmap>>,
}

impl StageAssets {
    fn load() -> Self {
        let dec = |bytes: &[u8]| -> Option<Rc<Bitmap>> {
            let p = smooth_platform::image::decode(bytes, 0).ok()?;
            Some(Bitmap::new(p.w, p.h, p.bgra))
        };
        Self {
            tower: dec(include_bytes!("../../assets/htx/tower_speaker.png")),
            center: dec(include_bytes!("../../assets/htx/center_speaker.png")),
            subwoofer: dec(include_bytes!("../../assets/htx/subwoofer.png")),
            surround: dec(include_bytes!("../../assets/htx/surround_speaker.png")),
            boombox: dec(include_bytes!("../../assets/htx/party_boombox.png")),
            tinted_key: None,
            tinted_tower: None,
            tinted_center: None,
            tinted_subwoofer: None,
            tinted_surround: None,
            dynamic_tinted: HashMap::new(),
        }
    }

    fn resolve_svg(&mut self, st: &State, path: Option<&str>, accent: Option<Color>, fallback: Option<Rc<Bitmap>>) -> Option<Rc<Bitmap>> {
        if let Some(p) = path {
            if let Some(src) = st.htx_svgs.get(p) {
                return Some(match accent {
                    Some(target) => {
                        let key = (p.to_string(), color_key(target));
                        if self.dynamic_tinted.len() > 24 && !self.dynamic_tinted.contains_key(&key) {
                            self.dynamic_tinted.clear();
                        }
                        self.dynamic_tinted.entry(key).or_insert_with(|| recolor_amber(src, target)).clone()
                    }
                    None => src.clone(),
                });
            }
        }
        fallback
    }

    fn ensure_tint(&mut self, target: Color) {
        let key = color_key(target);
        if self.tinted_key == Some(key) {
            return;
        }
        self.tinted_tower = self.tower.as_deref().map(|b| recolor_amber(b, target));
        self.tinted_center = self.center.as_deref().map(|b| recolor_amber(b, target));
        self.tinted_subwoofer = self.subwoofer.as_deref().map(|b| recolor_amber(b, target));
        self.tinted_surround = self.surround.as_deref().map(|b| recolor_amber(b, target));
        self.tinted_key = Some(key);
    }

    fn speakers(&mut self, accent: Option<Color>) -> SpeakerSet<'_> {
        if let Some(target) = accent {
            self.ensure_tint(target);
            SpeakerSet { tower: self.tinted_tower.as_ref(), center: self.tinted_center.as_ref(), subwoofer: self.tinted_subwoofer.as_ref(), surround: self.tinted_surround.as_ref() }
        } else {
            SpeakerSet { tower: self.tower.as_ref(), center: self.center.as_ref(), subwoofer: self.subwoofer.as_ref(), surround: self.surround.as_ref() }
        }
    }
}

fn color_key(c: Color) -> [u8; 3] {
    [(c.r * 255.0).round() as u8, (c.g * 255.0).round() as u8, (c.b * 255.0).round() as u8]
}

/// Shift warm amber cone/ring pixels inside a premultiplied BGRA speaker bitmap
/// toward `target`'s hue while keeping dark neutral cabinets and cool ports untouched.
fn recolor_amber(src: &Bitmap, target: Color) -> Rc<Bitmap> {
    let (th, ts, _) = target.hsl();
    let out_s = if ts < 0.08 { ts } else { (ts * 0.98).max(0.55) };
    let mut out = Vec::with_capacity(src.bgra.len());
    for &[b, g, r, a] in src.bgra.as_chunks::<4>().0 {
        if a == 0 {
            out.extend_from_slice(&[0, 0, 0, 0]);
            continue;
        }
        let af = a as f32 / 255.0;
        let rf = (r as f32 / 255.0 / af).clamp(0.0, 1.0);
        let gf = (g as f32 / 255.0 / af).clamp(0.0, 1.0);
        let bf = (b as f32 / 255.0 / af).clamp(0.0, 1.0);
        let max = rf.max(gf).max(bf);
        let min = rf.min(gf).min(bf);
        let chroma = max - min;
        let sat = if max > 0.001 { chroma / max } else { 0.0 };
        if chroma > 0.08 && rf > bf && gf >= bf * 0.9 {
            let t = ((sat - 0.14) / 0.30).clamp(0.0, 1.0);
            if t > 0.0 {
                let lum = 0.5 * (max + min);
                let shifted = Color::from_hsl(th, out_s, lum);
                let nr = rf + (shifted.r - rf) * t;
                let ng = gf + (shifted.g - gf) * t;
                let nb = bf + (shifted.b - bf) * t;
                out.extend_from_slice(&[(nb * af * 255.0).round().clamp(0.0, 255.0) as u8, (ng * af * 255.0).round().clamp(0.0, 255.0) as u8, (nr * af * 255.0).round().clamp(0.0, 255.0) as u8, a]);
                continue;
            }
        }
        out.extend_from_slice(&[b, g, r, a]);
    }
    Bitmap::new(src.w, src.h, out)
}

struct BassEnvelope {
    level: f32,
    kick: f32,
    prev_bass: f32,
    ch_peaks: [f32; 6],
    started: std::time::Instant,
    last: std::time::Instant,
}

impl Default for BassEnvelope {
    fn default() -> Self {
        let now = std::time::Instant::now();
        Self { level: 0.0, kick: 0.0, prev_bass: 0.0, ch_peaks: [0.0; 6], started: now, last: now }
    }
}

impl BassEnvelope {
    /// Mirrors HomeTheaterX's `BassEnvelope` (12ms attack / 130ms release + 10ms/90ms kick onset).
    fn step(&mut self, levels: [f32; 5], muted: bool, bass_mgmt: bool) -> (f32, f32, f32, [f32; 6]) {
        let now = std::time::Instant::now();
        let dt = now.saturating_duration_since(self.last).as_secs_f32().clamp(0.004, 0.1);
        self.last = now;
        let elapsed = now.saturating_duration_since(self.started).as_secs_f32();

        if muted {
            self.level = 0.0;
            self.kick = 0.0;
            self.prev_bass = 0.0;
            self.ch_peaks = [0.0; 6];
            return (elapsed, 0.0, 0.0, self.ch_peaks);
        }

        let raw_bass = ((levels[0] * 1.15 + levels[1] * 0.25) * if bass_mgmt { 1.25 } else { 1.0 }).clamp(0.0, 1.0);
        let onset = ((raw_bass - self.prev_bass).max(0.0) * 2.4).clamp(0.0, 1.0);
        self.prev_bass = raw_bass;

        let tau = if raw_bass > self.level { 0.012 } else { 0.13 };
        self.level += (raw_bass - self.level) * (1.0 - (-dt / tau).exp());
        if self.level < 0.0005 {
            self.level = 0.0;
        }

        let k_tau = if onset > self.kick { 0.010 } else { 0.090 };
        self.kick += (onset - self.kick) * (1.0 - (-dt / k_tau).exp());
        if self.kick < 0.0005 {
            self.kick = 0.0;
        }

        let targets = [
            (levels[1] * 0.75 + levels[2] * 0.35).clamp(0.0, 1.0), // 0: FL
            (levels[2] * 0.70 + levels[1] * 0.40).clamp(0.0, 1.0), // 1: FR
            (levels[2] * 0.85 + levels[3] * 0.25).clamp(0.0, 1.0), // 2: C
            self.level,                                            // 3: SUB
            (levels[3] * 0.80 + levels[4] * 0.30).clamp(0.0, 1.0), // 4: SL
            (levels[4] * 0.80 + levels[3] * 0.30).clamp(0.0, 1.0), // 5: SR
        ];
        for i in 0..6 {
            let ct = if targets[i] > self.ch_peaks[i] { 0.018 } else { 0.11 };
            self.ch_peaks[i] += (targets[i] - self.ch_peaks[i]) * (1.0 - (-dt / ct).exp());
            if self.ch_peaks[i] < 0.0005 {
                self.ch_peaks[i] = 0.0;
            }
        }
        (elapsed, self.level, self.kick, self.ch_peaks)
    }
}

thread_local! {
    static ASSETS: RefCell<Option<StageAssets>> = const { RefCell::new(None) };
    static ENV: RefCell<BassEnvelope> = RefCell::new(BassEnvelope::default());
}

fn with_assets<R>(f: impl FnOnce(&mut StageAssets) -> R) -> R {
    ASSETS.with(|cell| {
        let mut slot = cell.borrow_mut();
        let assets = slot.get_or_insert_with(StageAssets::load);
        f(assets)
    })
}

#[allow(dead_code)]
pub fn embedded_height(st: &State) -> f32 {
    if !st.htx.online {
        // Stage (128) + gap (8) + status (22) + gap (8) + launch button (36)
        202.0
    } else {
        let sub_h = if st.htx.channel_volumes.len() > 3 { 34.0 + 6.0 } else { 0.0 };
        // Header (28) + gap (8) + Stage (140) + gap (10) + Master (36) + gap (8) + SUB + Profiles (34) + gap (10) + DSP tiles (54)
        328.0 + sub_h
    }
}

/// Compact HomeTheaterX speaker deck + controls embedded inside the Home / Music popup.
#[allow(dead_code)]
pub fn draw_embedded(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    let htx = &st.htx;

    if !htx.online {
        let stage = a.cut_top(128.0);
        a.cut_top(8.0);
        draw_stage(ui, stage, true);
        let foot = a.cut_bottom(36.0);
        a.cut_bottom(8.0);
        ui.center("HomeTheaterX is offline", a, 12.5, 500, c.dim);
        ui.button(foot, Some(g::PLAY), "Launch HomeTheaterX", Kind::Primary, Act::HtxLaunch);
        return;
    }

    // Compact header with device name, layout badge, and open button
    let mut head = a.cut_top(28.0);
    a.cut_top(8.0);
    let open_btn = head.cut_right(30.0).center(28.0, 28.0);
    ui.icon_button(open_btn, g::WINDOW, "Open HomeTheaterX", Act::HtxLaunch).tip = Some("Open HomeTheaterX".into());
    head.cut_right(6.0);

    let badge = htx.layout_badge();
    let bw = ui.p.measure(badge, 11.0, 600) + 14.0;
    let br = head.cut_right(bw).center(bw, 20.0);
    ui.p.fill(br, 10.0, c.accent.alpha(0.22));
    ui.center(badge, br, 11.0, 600, c.accent);
    head.cut_right(8.0);

    if htx.solo_channel.is_some() {
        let clear_w = ui.p.measure("Clear Solo", 11.0, 600) + 14.0;
        ui.button(head.cut_right(clear_w).center(clear_w, 22.0), None, "Clear Solo", Kind::Quiet, Act::HtxSolo(None));
        head.cut_right(6.0);
    }

    ui.p.icon(g::SPEAKER, head.cut_left(20.0), 15.0, c.accent);
    head.cut_left(6.0);
    let title = if !htx.active_device.is_empty() { htx.active_device.as_str() } else { "HomeTheaterX" };
    ui.text(title, head, 13.5, 600, c.text);

    // Interactive 5.1 / 2.0 Speaker Deck Stage
    let stage = a.cut_top(140.0);
    a.cut_top(10.0);
    draw_stage(ui, stage, false);

    // Master Volume Slider (locked in 5.1 mode — use Home Theater remote) + Mute Toggle
    let mut master = a.cut_top(36.0);
    a.cut_top(8.0);
    let mute_btn = master.cut_right(36.0);
    master.cut_right(6.0);
    if htx.channel_count >= 6 {
        draw_locked_master(ui, master);
    } else {
        let vol_val = if htx.muted { 0.0 } else { htx.master_volume };
        let vol_glyph = if htx.muted || vol_val < 0.01 {
            g::MUTE
        } else if vol_val < 0.33 {
            g::VOLUME[1]
        } else if vol_val < 0.66 {
            g::VOLUME[2]
        } else {
            g::VOLUME[3]
        };
        ui.slider(master, vol_val, Some(vol_glyph), "Master Volume", Slide::HtxMaster);
    }
    let m_spot = ui.icon_button(mute_btn, if htx.muted { g::MUTE } else { g::VOLUME[3] }, if htx.muted { tr("Unmute") } else { tr("Mute") }, Act::HtxMute);
    m_spot.role = Role::Toggle(htx.muted);

    // Quick Subwoofer Level Slider (unlocked via Equalizer APO)
    if htx.channel_volumes.get(3).is_some() {
        let sub_vol = st.htx_fader(3);
        let mut row = a.cut_top(34.0).inset(2.0, 1.0);
        let is_solo = htx.solo_channel == Some(3);
        let pill = row.cut_left(44.0).center(42.0, 24.0);
        ui.p.fill(pill, 8.0, if is_solo { c.accent } else { c.card });
        ui.center("SUB", pill, 11.0, 600, if is_solo { c.on_accent } else { c.text });
        let solo_act = if is_solo { Act::HtxSolo(None) } else { Act::HtxSolo(Some(3)) };
        ui.spot(pill, "Solo SUB", 8.0, solo_act).role = Role::Toggle(is_solo);

        row.cut_left(8.0);
        ui.right(&percent(sub_vol), row.cut_right(42.0), 11.5, 600, c.dim);
        row.cut_right(8.0);

        let v = sub_vol.clamp(0.0, 1.0);
        let fill_col = if is_solo { c.warn } else { c.accent };
        draw_studio_fader(ui, row, v, fill_col, false, "SUB Volume", Slide::HtxChannel(3));
        a.cut_top(6.0);
    }

    // Sound Profiles (Segmented Bar — locked in Stereo 2.0 mode)
    let stereo = htx.channel_count > 0 && htx.channel_count < 6;
    if stereo {
        draw_locked_profiles(ui, a.cut_top(34.0));
    } else {
        let profiles: Vec<(String, bool, Act)> = PROFILES.iter().map(|&p| (p.to_string(), htx.active_profile.eq_ignore_ascii_case(p), Act::HtxProfile(p.to_string()))).collect();
        ui.segments(a.cut_top(34.0), &profiles);
    }
    a.cut_top(10.0);

    // DSP / APO Quick Toggles
    let dsp_tiles: [(char, &str, bool, bool, Act); 4] = [
        (g::BOLT, "Dolby Digital", !stereo && htx.ddl_active, !stereo, Act::HtxToggleDdl),
        (g::APPS, "All-Ch Stereo", !stereo && htx.upmixing_active(), !stereo, Act::HtxToggleUpmix),
        (g::HEADPHONES, "8D Audio", !stereo && htx.eightd_active, !stereo, Act::HtxToggle8d),
        (g::VOLUME[3], "Speaker Test", st.htx_sweep.is_some(), true, Act::HtxSpeakerTest),
    ];
    for (tile_r, (gl, name, on, enabled, act)) in a.cut_top(54.0).columns(4, 8.0).into_iter().zip(dsp_tiles) {
        let bg = if !enabled {
            c.well
        } else if on {
            c.accent
        } else {
            c.card
        };
        let fg_icon = if !enabled {
            c.faint.alpha(0.55)
        } else if on {
            c.on_accent
        } else {
            c.text
        };
        let fg_lbl = if !enabled {
            c.faint.alpha(0.55)
        } else if on {
            c.on_accent
        } else {
            c.dim
        };
        ui.p.fill(tile_r, 13.0, bg);
        ui.p.icon(gl, rect(tile_r.x, tile_r.y + 6.0, tile_r.w, 20.0), 15.0, fg_icon);
        ui.center(name, rect(tile_r.x + 2.0, tile_r.bottom() - 20.0, tile_r.w - 4.0, 14.0), 10.5, 500, fg_lbl);
        if enabled {
            ui.spot(tile_r, name, 13.0, act).role = Role::Toggle(on);
        } else {
            let s = ui.spot(tile_r, name, 13.0, Act::None);
            s.glow = None;
            s.tip = Some(ONLY_51_TIP.into());
        }
    }
}

pub fn size(st: &State, ctx: Ctx) -> (f32, f32) {
    let h = if !st.htx.online {
        280.0
    } else {
        let ch_count = st.htx.channel_volumes.len().min(8) as f32;
        let channels_h = if ch_count > 0.0 { 30.0 + ch_count * 30.0 + 8.0 } else { 0.0 };
        let extra_h = if st.htx.channel_count >= 6 {
            64.0
        } else if st.htx.channel_count > 0 {
            68.0
        } else {
            0.0
        };
        // Header + Stage + Master + Profiles + Channels + (Sub Cut | Stereo Modes) + DSP grid + Footer
        PAD * 2.0 + 44.0 + STAGE_H + 12.0 + 48.0 + 66.0 + channels_h + extra_h + 92.0 + 38.0
    };
    (W, h.min(ctx.h - 48.0))
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let htx = &st.htx;
    let mut a = ui.p.area().inset(PAD, PAD);

    // Header: Receiver name, channel layout badge, and open full app button
    let mut head = a.cut_top(34.0);
    a.cut_top(10.0);
    let open_btn = head.cut_right(34.0).center(32.0, 32.0);
    ui.icon_button(open_btn, g::WINDOW, "Open HomeTheaterX", Act::HtxLaunch).tip = Some("Open HomeTheaterX".into());
    head.cut_right(6.0);

    if htx.online {
        let badge = htx.layout_badge();
        let bw = ui.p.measure(badge, 11.0, 600) + 16.0;
        let br = head.cut_right(bw).center(bw, 22.0);
        ui.p.fill(br, 11.0, c.accent.alpha(0.22));
        ui.center(badge, br, 11.0, 600, c.accent);
        head.cut_right(8.0);
    }

    ui.p.icon(g::SPEAKER, head.cut_left(22.0), 16.0, if htx.online { c.accent } else { c.faint });
    head.cut_left(8.0);
    let title = if htx.online && !htx.active_device.is_empty() { htx.active_device.as_str() } else { "HomeTheaterX" };
    ui.text(title, head, 14.5, 600, c.text);

    if !htx.online {
        // Show dimmed preview stage even when offline
        let stage = a.cut_top(122.0);
        a.cut_top(8.0);
        draw_stage(ui, stage, true);
        let foot = a.cut_bottom(36.0);
        a.cut_bottom(6.0);
        ui.center("HomeTheaterX is offline", a, 12.5, 500, c.dim);
        ui.button(foot, Some(g::PLAY), "Launch HomeTheaterX", Kind::Primary, Act::HtxLaunch);
        return;
    }

    // Interactive Speaker Deck Stage
    let stage = a.cut_top(STAGE_H);
    a.cut_top(12.0);
    draw_stage(ui, stage, false);

    // Master Volume Slider (locked in 5.1 mode — use Home Theater remote) + Mute Toggle
    let mut master = a.cut_top(38.0);
    a.cut_top(10.0);
    let mute_btn = master.cut_right(38.0);
    master.cut_right(6.0);
    if htx.channel_count >= 6 {
        draw_locked_master(ui, master);
    } else {
        let vol_val = if htx.muted { 0.0 } else { htx.master_volume };
        let vol_glyph = if htx.muted || vol_val < 0.01 {
            g::MUTE
        } else if vol_val < 0.33 {
            g::VOLUME[1]
        } else if vol_val < 0.66 {
            g::VOLUME[2]
        } else {
            g::VOLUME[3]
        };
        ui.slider(master, vol_val, Some(vol_glyph), "Master Volume", Slide::HtxMaster);
    }
    let m_spot = ui.icon_button(mute_btn, if htx.muted { g::MUTE } else { g::VOLUME[3] }, if htx.muted { tr("Unmute") } else { tr("Mute") }, Act::HtxMute);
    m_spot.role = Role::Toggle(htx.muted);

    // Sound Profiles (Segmented Bar — locked in Stereo 2.0 mode)
    let stereo = htx.channel_count > 0 && htx.channel_count < 6;
    ui.text("Sound Profile", a.cut_top(20.0).inset(2.0, 0.0), 12.0, 600, c.dim);
    a.cut_top(4.0);
    if stereo {
        draw_locked_profiles(ui, a.cut_top(34.0));
    } else {
        let profiles: Vec<(String, bool, Act)> = PROFILES.iter().map(|&p| (p.to_string(), htx.active_profile.eq_ignore_ascii_case(p), Act::HtxProfile(p.to_string()))).collect();
        ui.segments(a.cut_top(34.0), &profiles);
    }
    a.cut_top(10.0);

    // Per-Channel Faders (5.1 / 2.0)
    if !htx.channel_volumes.is_empty() {
        let mut ch_head = a.cut_top(26.0).inset(2.0, 0.0);
        if htx.solo_channel.is_some() {
            let clear_w = ui.p.measure("Clear Solo", 13.0, 600) + 24.0;
            ui.button(ch_head.cut_right(clear_w), None, "Clear Solo", Kind::Quiet, Act::HtxSolo(None));
        }
        ui.text("Channel Levels", ch_head, 12.0, 600, c.dim);
        a.cut_top(4.0);

        for idx in 0..htx.channel_volumes.len().min(8) {
            let vol = st.htx_fader(idx);
            let mut row = a.cut_top(30.0).inset(2.0, 1.0);
            let label = htx.channel_label(idx);
            let locked = htx.is_channel_locked(idx);
            let is_solo = htx.solo_channel == Some(idx as u8);

            let pill = row.cut_left(44.0).center(42.0, 22.0);
            ui.p.fill(pill, 7.0, if is_solo { c.accent } else { c.card });
            ui.center(label, pill, 10.5, 600, if is_solo { c.on_accent } else { c.text });
            let solo_act = if is_solo { Act::HtxSolo(None) } else { Act::HtxSolo(Some(idx as u8)) };
            let solo_spot = ui.spot(pill, &format!("Solo {label}"), 7.0, solo_act);
            solo_spot.role = Role::Toggle(is_solo);

            row.cut_left(8.0);
            let readout = if locked { "LOCK".to_string() } else { percent(vol) };
            ui.right(&readout, row.cut_right(42.0), 11.5, 600, if locked { c.faint } else { c.dim });
            row.cut_right(8.0);

            let v = vol.clamp(0.0, 1.0);
            let fill_col = if locked {
                c.faint
            } else if is_solo {
                c.warn
            } else {
                c.accent
            };
            draw_studio_fader(ui, row, v, fill_col, locked, &format!("{label} Volume"), Slide::HtxChannel(idx as u8));
        }
        a.cut_top(6.0);
    }

    // Subwoofer Cut Frequency Slider + Preset Chips (5.1 mode)
    if htx.channel_count >= 6 {
        let mut sub_row = a.cut_top(28.0).inset(2.0, 0.0);
        ui.text("Sub Cut", sub_row.cut_left(52.0), 11.5, 600, c.dim);
        let hz = htx.sub_cut_hz.clamp(SUB_CUT_MIN, SUB_CUT_MAX);
        ui.right(&format!("{hz} Hz"), sub_row.cut_right(50.0), 11.5, 600, c.accent);
        sub_row.cut_right(8.0);
        let frac = (hz - SUB_CUT_MIN) as f32 / (SUB_CUT_MAX - SUB_CUT_MIN) as f32;
        draw_studio_fader(ui, sub_row, frac, c.accent, false, "Subwoofer Cut Frequency", Slide::HtxSubCut);
        a.cut_top(4.0);

        let chips_row = a.cut_top(24.0).inset(54.0, 0.0);
        for (chip_r, preset_hz) in chips_row.columns(SUB_CUT_PRESETS.len(), 6.0).into_iter().zip(SUB_CUT_PRESETS) {
            let active = hz == preset_hz;
            ui.p.fill(chip_r, 8.0, if active { c.accent.alpha(0.24) } else { c.card });
            ui.center(&format!("{preset_hz}Hz"), chip_r, 10.5, 600, if active { c.accent } else { c.dim });
            ui.spot(chip_r, &format!("Sub Cut {preset_hz} Hz"), 8.0, Act::HtxSubCut(preset_hz)).role = Role::Radio(active);
        }
        a.cut_top(8.0);
    }

    // Stereo Modes (full round circular buttons above DSP & Effects when in 2.0 stereo mode)
    if stereo {
        ui.text("Stereo Modes", a.cut_top(20.0).inset(2.0, 0.0), 12.0, 600, c.dim);
        a.cut_top(4.0);
        let modes: [(&str, Option<char>, &str, &str); 8] = [
            ("stereo_wide", Some(g::GLOBE), "", "Stereo Wide"),
            ("stereo_bass", Some(g::SPEAKER), "", "Bass Boost"),
            ("stereo_vocal", Some(g::MIC), "", "Vocal Boost"),
            ("stereo_crossfeed", Some(g::HEADPHONES), "", "Headphone Crossfeed"),
            ("stereo_hall", Some(g::HOME), "", "Hall Reverb"),
            ("stereo_night", Some(g::MOON), "", "Night Mode"),
            ("stereo_bass_only_120", None, "120", "Sub Bass Only (120 Hz)"),
            ("stereo_bass_only_80", None, "80", "Sub Bass Only (80 Hz)"),
        ];
        let row_r = a.cut_top(38.0);
        for (cell, (key, glyph, short, tip)) in row_r.columns(modes.len(), 6.0).into_iter().zip(modes) {
            let d = cell.w.min(cell.h).min(36.0);
            let btn = cell.center(d, d);
            let rad = d * 0.5;
            let on = htx.stereo_preset_active(key);
            ui.p.fill(btn, rad, if on { c.accent } else { c.card });
            let fg = if on { c.on_accent } else { c.text };
            if let Some(gl) = glyph {
                ui.p.icon(gl, btn, 15.0, fg);
            } else {
                ui.center(short, btn, 10.5, 700, fg);
            }
            let s = ui.spot(btn, tip, rad, Act::HtxStereoPreset(key.to_string()));
            s.role = Role::Toggle(on);
            s.tip = Some(tip.into());
        }
        a.cut_top(6.0);
    }

    // DSP / APO Quick Toggles (4-column tiles — in Stereo mode only Speaker Test is active)
    ui.text("DSP & Effects", a.cut_top(20.0).inset(2.0, 0.0), 12.0, 600, c.dim);
    a.cut_top(4.0);
    let dsp_tiles: [(char, &str, bool, bool, Act); 4] = [
        (g::BOLT, "Dolby Digital", !stereo && htx.ddl_active, !stereo, Act::HtxToggleDdl),
        (g::APPS, "All-Ch Stereo", !stereo && htx.upmixing_active(), !stereo, Act::HtxToggleUpmix),
        (g::HEADPHONES, "8D Audio", !stereo && htx.eightd_active, !stereo, Act::HtxToggle8d),
        (g::VOLUME[3], "Speaker Test", st.htx_sweep.is_some(), true, Act::HtxSpeakerTest),
    ];
    for (tile_r, (gl, name, on, enabled, act)) in a.cut_top(58.0).columns(4, 8.0).into_iter().zip(dsp_tiles) {
        let bg = if !enabled {
            c.well
        } else if on {
            c.accent
        } else {
            c.card
        };
        let fg_icon = if !enabled {
            c.faint.alpha(0.55)
        } else if on {
            c.on_accent
        } else {
            c.text
        };
        let fg_lbl = if !enabled {
            c.faint.alpha(0.55)
        } else if on {
            c.on_accent
        } else {
            c.dim
        };
        ui.p.fill(tile_r, 14.0, bg);
        ui.p.icon(gl, rect(tile_r.x, tile_r.y + 7.0, tile_r.w, 22.0), 16.0, fg_icon);
        ui.center(name, rect(tile_r.x + 2.0, tile_r.bottom() - 22.0, tile_r.w - 4.0, 15.0), 10.5, 500, fg_lbl);
        if enabled {
            ui.spot(tile_r, name, 14.0, act).role = Role::Toggle(on);
        } else {
            let s = ui.spot(tile_r, name, 14.0, Act::None);
            s.glow = None;
            s.tip = Some(ONLY_51_TIP.into());
        }
    }
    a.cut_top(10.0);

    // Footer: Reset Balance
    ui.button(a.cut_top(34.0), Some(g::RESTART), "Reset Balance & Effects", Kind::Normal, Act::HtxResetBalance);
}

/// Cute compact studio mixing-console fader (recessed groove + scale ticks + ridged fader cap).
/// Hit-box height is 24px (<= 26px) so `input.rs` tracks the cursor linearly 1:1 across the track.
fn draw_studio_fader(ui: &mut Ui, row: Rect, value: f32, fill_col: Color, locked: bool, label: &str, slide: Slide) {
    let c = ui.c;
    let v = value.clamp(0.0, 1.0);
    let cap_w = 16.0;
    let cap_h = 18.0;
    let track_r = rect(row.x, row.cy() - 12.0, row.w, 24.0);
    let cy = track_r.cy();

    // Subtle console scale ticks above & below the groove
    let tick_col = c.text.alpha(if c.dark { 0.14 } else { 0.18 });
    let ticks = 10;
    for i in 0..=ticks {
        let tx = track_r.x + cap_w * 0.5 + (track_r.w - cap_w) * (i as f32 / ticks as f32);
        let major = i % 5 == 0;
        let th = if major { 3.0 } else { 2.0 };
        ui.p.fill(rect(tx - 0.5, cy - 7.5 - th, 1.0, th), 0.5, tick_col);
        ui.p.fill(rect(tx - 0.5, cy + 7.5, 1.0, th), 0.5, tick_col);
    }

    // Recessed dark groove + active accent fill
    let groove = rect(track_r.x + 2.0, cy - 2.5, track_r.w - 4.0, 5.0);
    ui.p.fill(groove, 2.5, c.well);
    let cap_cx = track_r.x + cap_w * 0.5 + (track_r.w - cap_w) * v;
    let fill_w = (cap_cx - groove.x).clamp(4.0, groove.w);
    ui.p.fill(rect(groove.x, groove.y, fill_w, groove.h), 2.5, fill_col.alpha(if locked { 0.45 } else { 0.92 }));

    // Cute compact studio fader cap (dark beveled body + grip ridges + crisp center indicator line)
    let cap = rect(cap_cx - cap_w * 0.5, cy - cap_h * 0.5, cap_w, cap_h);
    ui.p.fill(rect(cap.x + 1.0, cap.y + 1.5, cap.w, cap.h), 4.0, Color { r: 0.0, g: 0.0, b: 0.0, a: 0.40 });
    let body_col = if c.dark { Color { r: 0.16, g: 0.17, b: 0.20, a: 1.0 } } else { Color { r: 0.88, g: 0.89, b: 0.92, a: 1.0 } };
    let rim_col = if c.dark { Color { r: 0.34, g: 0.36, b: 0.42, a: 0.85 } } else { Color { r: 0.65, g: 0.67, b: 0.72, a: 0.90 } };
    ui.p.fill(cap, 4.0, rim_col);
    ui.p.fill(cap.inset(1.0, 1.0), 3.2, body_col);

    // Subtle horizontal grip ridges on left & right of center line
    let ridge_col = if c.dark { Color { r: 1.0, g: 1.0, b: 1.0, a: 0.14 } } else { Color { r: 0.0, g: 0.0, b: 0.0, a: 0.14 } };
    for dx in [-4.5f32, -2.5, 2.5, 4.5] {
        ui.p.fill(rect(cap_cx + dx - 0.5, cap.y + 3.0, 1.0, cap.h - 6.0), 0.5, ridge_col);
    }

    // Crisp center indicator line on the fader cap
    ui.p.fill(rect(cap_cx - 1.0, cap.y + 2.0, 2.0, cap.h - 4.0), 1.0, if locked { c.faint } else { fill_col.mix(c.text, 0.35) });

    if !locked {
        let sl = ui.spot(track_r, label, 6.0, Act::Slide(slide));
        sl.role = Role::Slider;
        sl.glow = None;
        sl.value = v;
    }
}

const ONLY_51_TIP: &str = "This feature works on 5.1 surround systems only";

fn draw_locked_profiles(ui: &mut Ui, r: Rect) {
    let c = ui.c;
    ui.p.fill(r, 12.0, c.well);
    let cells = r.inset(3.0, 3.0).columns(PROFILES.len(), 3.0);
    for (label, cell) in PROFILES.iter().zip(cells) {
        ui.center(label, cell.inset(4.0, 0.0), 12.0, 400, c.faint.alpha(0.50));
    }
    let s = ui.spot(r, "Sound Profile (5.1 only)", 12.0, Act::None);
    s.glow = None;
    s.tip = Some(ONLY_51_TIP.into());
}

fn draw_locked_master(ui: &mut Ui, r: Rect) {
    let c = ui.c;
    let q = r.h / 2.0;
    ui.p.fill(r, q, c.well);
    ui.p.icon(g::LOCK, rect(r.x + 12.0, r.y, 18.0, r.h), 13.0, c.faint);
    ui.center("Control volume on your Home Theater", rect(r.x + 28.0, r.y, r.w - 40.0, r.h), 12.0, 500, c.dim);
}

/// Aspect-preserving rect whose bottom sits flush on `floor_y`.
fn fit_bottom(b: &Bitmap, bounds: Rect, floor_y: f32) -> Rect {
    let scale = (bounds.w / b.w.max(1) as f32).min(bounds.h / b.h.max(1) as f32);
    let dw = b.w as f32 * scale;
    let dh = b.h as f32 * scale;
    rect(bounds.cx() - dw * 0.5, floor_y - dh, dw, dh)
}

fn draw_stage(ui: &mut Ui, stage: Rect, offline: bool) {
    let (st, c) = (ui.st, ui.c);
    let htx = &st.htx;
    ui.p.fill(stage, 16.0, c.well);

    // Subtle HomeTheaterX dot-matrix acoustic grid inside the stage card
    let dot_col = Color { r: 1.0, g: 1.0, b: 1.0, a: if c.dark { 0.055 } else { 0.10 } };
    let mut gy = stage.y + 14.0;
    while gy < stage.bottom() - 22.0 {
        let mut gx = stage.x + 14.0;
        while gx < stage.right() - 10.0 {
            ui.p.circle(gx, gy, 0.9, dot_col);
            gx += 18.0;
        }
        gy += 18.0;
    }

    // Subtle stage floor accent line
    ui.p.fill(rect(stage.x + 14.0, stage.bottom() - 22.0, stage.w - 28.0, 1.0), 0.5, c.accent.alpha(if offline { 0.12 } else { 0.25 }));

    // HomeTheaterX `BassEnvelope` physics (12ms attack / 130ms release + bass kick onset)
    let (t_sec, bass_level, bass_kick, ch_peaks) = ENV.with(|env| env.borrow_mut().step(st.levels, offline || htx.muted, htx.bass_management));

    with_assets(|assets| {
        let follow = st.cfg.htx.follow_accent;
        let accent_opt = follow.then_some(c.accent);
        let amber = Color { r: 0.96, g: 0.62, b: 0.04, a: 1.0 }; // #f59e0b (HomeTheaterX neon amber)
        let glow_base = if follow { c.accent } else { amber };
        let glow_k = st.cfg.htx.glow_strength;
        let floor_y = stage.bottom() - 23.0;

        if !offline && htx.channel_count > 0 && htx.channel_count < 6 {
            // Stereo layout: render synced HomeTheaterX SVG design (split 3-piece, pair, or single) with fallback to boombox
            let l_vol = htx.channel_volumes.first().copied().unwrap_or(1.0);
            let r_vol = htx.channel_volumes.get(1).copied().unwrap_or(1.0);
            let p_l = (ch_peaks[0].max(bass_level * 0.8) * htx.master_volume * l_vol).clamp(0.0, 1.0);
            let p_r = (ch_peaks[1].max(bass_level * 0.8) * htx.master_volume * r_vol).clamp(0.0, 1.0);
            let p = (bass_level * htx.master_volume).clamp(0.0, 1.0);
            let op = if htx.muted { 0.35 } else { 0.96 };

            let design = htx.stage_design.as_ref();
            let has_lr = design.is_some_and(|d| d.left_svg.is_some() || d.right_svg.is_some());
            let left_bmp = assets.resolve_svg(st, design.and_then(|d| d.left_svg.as_deref()), accent_opt, None);
            let center_path = design.and_then(|d| if has_lr { d.center_svg.as_deref() } else { d.center_svg.as_deref().or(d.svg.as_deref()) });
            let center_bmp = assets.resolve_svg(st, center_path, accent_opt, None);
            let right_bmp = assets.resolve_svg(st, design.and_then(|d| d.right_svg.as_deref()), accent_opt, None);

            if left_bmp.is_some() || center_bmp.is_some() || right_bmp.is_some() {
                let inner = stage.inset(14.0, 8.0);
                let max_h = (floor_y - inner.y - 2.0).max(24.0);
                let is_wide_single = matches!((&left_bmp, &center_bmp, &right_bmp), (Some(l), None, Some(r)) if Rc::ptr_eq(l, r) && l.w as f32 > l.h as f32 * 1.35);
                let pieces: Vec<(&Rc<Bitmap>, f32, f32, f32)> = if is_wide_single {
                    vec![(left_bmp.as_ref().unwrap(), 0.90, 0.96, p)]
                } else {
                    match (&left_bmp, &center_bmp, &right_bmp) {
                        (Some(l), Some(m), Some(r)) => vec![(l, 0.30, 0.96, p_l), (m, 0.40, 0.80, p), (r, 0.30, 0.96, p_r)],
                        (Some(l), None, Some(r)) => vec![(l, 0.48, 0.96, p_l), (r, 0.48, 0.96, p_r)],
                        (None, Some(m), None) => vec![(m, 0.88, 0.96, p)],
                        (Some(s), _, _) | (_, _, Some(s)) => vec![(s, 0.84, 0.96, p)],
                        _ => vec![],
                    }
                };
                let gap = 10.0;
                let total_w = inner.w - gap * (pieces.len().saturating_sub(1) as f32);
                let sum_w: f32 = pieces.iter().map(|p| p.1).sum();
                let mut cx = inner.x + (total_w * (1.0 - sum_w).max(0.0)) * 0.5;
                for (bmp, w_frac, h_frac, peak) in pieces {
                    let col_w = total_w * w_frac;
                    let h = max_h * h_frac;
                    let base = fit_bottom(bmp, rect(cx, floor_y - h, col_w, h), floor_y);
                    let scale = 1.0 + peak * 0.028;
                    let sw = base.w * scale;
                    let sh = base.h * scale;
                    let img_r = rect(base.cx() - sw * 0.5, base.bottom() - sh, sw, sh);
                    if peak > 0.02 && glow_k > 0.001 {
                        let radius_boost = 1.0 + (glow_k - 1.0).max(0.0) * 0.22;
                        let glow_a = ((0.10 + 0.24 * peak) * glow_k).min(0.95);
                        ui.p.radial_glow(img_r.cx(), img_r.cy(), img_r.w * 0.58 * radius_boost, img_r.h * 0.48 * radius_boost, glow_base.alpha(glow_a));
                    }
                    ui.p.image_fit(bmp, img_r, op);
                    cx += col_w + gap;
                }
            } else {
                let grow = p * 1.4;
                let rx_jit = (t_sec * 34.0).sin() * p * 0.45;
                let ry_jit = (t_sec * 42.0).sin() * p * 0.25;
                let img_r = rect(stage.x + 16.0 - grow + rx_jit, stage.y + 8.0 - grow + ry_jit, stage.w - 32.0 + grow * 2.0, stage.h - 32.0 + grow * 2.0);
                if p > 0.03 && glow_k > 0.001 {
                    let radius_boost = 1.0 + (glow_k - 1.0).max(0.0) * 0.22;
                    ui.p.radial_glow(img_r.cx(), img_r.cy(), img_r.w * 0.42 * radius_boost, img_r.h * 0.52 * radius_boost, glow_base.alpha(((0.14 + 0.24 * p) * glow_k).min(0.95)));
                }
                if let Some(bmp) = &assets.boombox {
                    ui.p.image_fit(bmp, img_r, op);
                }
            }
            let foot = rect(stage.x + 14.0, stage.bottom() - 20.0, stage.w - 28.0, 18.0);
            ui.text(&format!("L {}", percent(l_vol)), foot, 11.0, 600, c.dim);
            ui.right(&format!("R {}", percent(r_vol)), foot, 11.0, 600, c.dim);
            return;
        }

        // Exact HomeTheaterX 6-column 5.1 layout (no DVD receiver), bottom-aligned flush to the stage floor:
        // [SL] [FL] [SUB] [C] [FR] [SR]
        let inner = stage.inset(10.0, 8.0);
        let gap = 5.0;
        let avail_w = inner.w - gap * 5.0;
        let max_stage_h = (floor_y - inner.y - 2.0).max(24.0);
        let warm_hi = if follow { c.accent.mix(c.text, 0.35) } else { Color { r: 1.0, g: 0.92, b: 0.55, a: 1.0 } };

        // Prefer synced HomeTheaterX stage SVGs when available, falling back seamlessly to built-in Samsung 5.1 PNGs.
        let (fb_tower, fb_center, fb_sub, fb_sur) = {
            let spk = assets.speakers(accent_opt);
            (spk.tower.cloned(), spk.center.cloned(), spk.subwoofer.cloned(), spk.surround.cloned())
        };
        let design = htx.stage_design.as_ref();
        let tower = assets.resolve_svg(st, design.and_then(|d| d.tower_svg.as_deref()), accent_opt, fb_tower);
        let center = assets.resolve_svg(st, design.and_then(|d| d.center_svg.as_deref()), accent_opt, fb_center);
        let subwoofer = assets.resolve_svg(st, design.and_then(|d| d.subwoofer_svg.as_deref()), accent_opt, fb_sub);
        let surround = assets.resolve_svg(st, design.and_then(|d| d.surround_svg.as_deref()), accent_opt, fb_sur);

        // Proportional weights (sum = 6.0) + max heights so every cabinet sits flush on the floor line.
        let slots = [
            StageSlot { ch: 4, label: "SL", bmp: surround.as_ref(), weight: 0.95, h_ratio: 0.56 },
            StageSlot { ch: 0, label: "FL", bmp: tower.as_ref(), weight: 0.85, h_ratio: 1.00 },
            StageSlot { ch: 3, label: "SUB", bmp: subwoofer.as_ref(), weight: 1.05, h_ratio: 0.80 },
            StageSlot { ch: 2, label: "C", bmp: center.as_ref(), weight: 1.35, h_ratio: 0.42 },
            StageSlot { ch: 1, label: "FR", bmp: tower.as_ref(), weight: 0.85, h_ratio: 1.00 },
            StageSlot { ch: 5, label: "SR", bmp: surround.as_ref(), weight: 0.95, h_ratio: 0.56 },
        ];

        let mut cur_x = inner.x;
        for slot in slots {
            let StageSlot { ch, label, bmp, weight, h_ratio } = slot;
            let col_w = avail_w * (weight / 6.0);
            let r = rect(cur_x, inner.y, col_w, inner.h);
            cur_x += col_w + gap;
            let sleeping = !offline && htx.is_speaker_sleeping(ch as usize);
            let is_sweep = !offline && st.htx_sweep.is_some_and(|i| SWEEP_ORDER.get(i).copied() == Some(ch));
            let is_solo = !offline && (htx.solo_channel == Some(ch) || is_sweep);
            let vol = htx.channel_volumes.get(ch as usize).copied().unwrap_or(1.0);
            let gain = if offline || sleeping || htx.master_volume <= 0.01 { 0.0 } else { htx.master_volume * vol };
            let ch_peak = if gain <= 0.001 { 0.0 } else { ch_peaks[ch as usize] * gain };

            if is_solo {
                ui.p.fill(r.inset(1.0, 0.0), 10.0, c.accent.alpha(0.18));
            }

            let max_h = (max_stage_h * h_ratio).max(20.0);
            let bounds = rect(r.x + 2.0, floor_y - max_h, (r.w - 4.0).max(16.0), max_h);
            let base_r = match bmp {
                Some(b) => fit_bottom(b, bounds, floor_y),
                None => bounds,
            };
            // Fine-tuned hi-fi cabinet dynamics (subtle, realistic pulse anchored to the floor line):
            let (dx, dy, scale_mul) = if ch == 3 {
                let s = if bass_level > 0.015 { bass_level * gain } else { 0.0 };
                let jx = (t_sec * 34.0).sin() * s * 0.55;
                let jy = (t_sec * 42.0).sin() * s * 0.28;
                (jx, jy, 1.0 + s * 0.030)
            } else {
                let mult = if matches!(ch, 4 | 5) { 0.022 } else { 0.028 };
                (0.0, 0.0, 1.0 + ch_peak * mult)
            };
            let sw = base_r.w * scale_mul;
            let sh = base_r.h * scale_mul;
            let img_r = rect(base_r.cx() - sw * 0.5 + dx, base_r.bottom() - sh + dy, sw, sh);

            // 1. Subtle ambient radial backlight strictly BEHIND active speakers
            if !offline && !sleeping && glow_k > 0.001 && (ch_peak > 0.01 || is_solo) {
                let glow_col = if is_solo { c.accent } else { glow_base };
                let raw_a = if is_solo { (0.20 + 0.24 * ch_peak).min(0.46) } else { (vol * 0.07 + ch_peak * 0.24).min(0.32) };
                let glow_a = (raw_a * glow_k).min(0.95);
                let radius_boost = 1.0 + (glow_k - 1.0).max(0.0) * 0.22;
                let glow_scale = (0.80 + vol * 0.14 + ch_peak * 0.16) * radius_boost;
                let rx = (img_r.w * 0.56 * glow_scale).max(14.0);
                let ry = (img_r.h * 0.46 * glow_scale).max(16.0);
                ui.p.radial_glow(img_r.cx(), img_r.cy(), rx, ry, glow_col.alpha(glow_a));
            }

            // 2. Speaker Cabinet Render (drawn ON TOP of the ambient backlight so details stay crisp)
            let opacity = if offline {
                0.35
            } else if sleeping {
                0.26
            } else if is_solo {
                1.0
            } else {
                0.56 + 0.44 * vol
            };
            if let Some(b) = bmp {
                ui.p.image_fit(b, img_r, opacity);
            }

            // 3. Delicate subwoofer neon ring & subtle bass-port air ripples
            if !offline && !sleeping && gain > 0.01 && ch == 3 {
                let sub_e = (bass_level * gain).clamp(0.0, 1.0);
                let kick_e = (bass_kick * gain).clamp(0.0, 1.0);
                let cone_cx = img_r.cx();
                let cone_cy = img_r.y + img_r.h * (72.0 / 260.0);
                let cone_r = img_r.w * (51.0 / 160.0);

                if sub_e > 0.015 {
                    let stroke_w = 0.55 + sub_e * 0.85;
                    ui.p.arc(cone_cx, cone_cy, cone_r, stroke_w, 0.0, 1.0, glow_base.alpha((0.18 + sub_e * 0.52).min(0.72)));
                }

                if kick_e > 0.03 && glow_k > 0.001 {
                    let port_y = img_r.y + img_r.h * 0.72;
                    let r1_w = img_r.w * 0.22;
                    let r2_w = img_r.w * 0.30;
                    ui.p.radial_glow(cone_cx, port_y + kick_e * 4.5, r1_w, 2.2 + kick_e * 1.4, warm_hi.alpha((kick_e * 0.38 * glow_k).min(0.75)));
                    ui.p.radial_glow(cone_cx, port_y + kick_e * 9.0, r2_w, 2.6 + kick_e * 1.8, glow_base.alpha((kick_e * 0.24 * glow_k).min(0.55)));
                }
            }

            let lbl_r = rect(r.x, r.bottom() - 18.0, r.w, 16.0);
            ui.center(
                label,
                lbl_r,
                10.5,
                600,
                if is_solo {
                    c.accent
                } else if sleeping {
                    c.faint
                } else {
                    c.dim
                },
            );

            if !offline {
                let act = if is_solo { Act::HtxSolo(None) } else { Act::HtxSolo(Some(ch)) };
                let s = ui.spot(r, &format!("Solo {label}"), 10.0, act);
                s.role = Role::Toggle(is_solo);
                s.tip = Some(format!("{label}: {} (click to solo)", percent(vol)));
            }
        }
    });
}

/// Live 5.1 speaker preview card for Settings -> Bar -> HomeTheaterX so the user
/// sees glow strength and theme colour matching immediately while adjusting controls.
pub fn draw_preview(ui: &mut Ui, stage: Rect) {
    let (st, c) = (ui.st, ui.c);
    ui.p.fill(stage, 14.0, c.well);

    let dot_col = Color { r: 1.0, g: 1.0, b: 1.0, a: if c.dark { 0.055 } else { 0.10 } };
    let mut gy = stage.y + 14.0;
    while gy < stage.bottom() - 22.0 {
        let mut gx = stage.x + 14.0;
        while gx < stage.right() - 10.0 {
            ui.p.circle(gx, gy, 0.9, dot_col);
            gx += 18.0;
        }
        gy += 18.0;
    }

    let follow = st.cfg.htx.follow_accent;
    let amber = Color { r: 0.96, g: 0.62, b: 0.04, a: 1.0 };
    let glow_base = if follow { c.accent } else { amber };
    let glow_k = st.cfg.htx.glow_strength;

    ui.p.fill(rect(stage.x + 14.0, stage.bottom() - 22.0, stage.w - 28.0, 1.0), 0.5, glow_base.alpha(0.28));

    with_assets(|assets| {
        let deck_w = (stage.w - 20.0).min(416.0);
        let inner = rect(stage.cx() - deck_w * 0.5, stage.y + 8.0, deck_w, stage.h - 16.0);
        let gap = 5.0;
        let avail_w = inner.w - gap * 5.0;
        let floor_y = stage.bottom() - 23.0;
        let max_stage_h = (floor_y - inner.y - 2.0).max(24.0);
        let spk = assets.speakers(follow.then_some(c.accent));

        let slots = [
            PreviewSlot { ch: 4, label: "SL", bmp: spk.surround, weight: 0.95, h_ratio: 0.56, sample_peak: 0.64 },
            PreviewSlot { ch: 0, label: "FL", bmp: spk.tower, weight: 0.85, h_ratio: 1.00, sample_peak: 0.72 },
            PreviewSlot { ch: 3, label: "SUB", bmp: spk.subwoofer, weight: 1.05, h_ratio: 0.80, sample_peak: 0.78 },
            PreviewSlot { ch: 2, label: "C", bmp: spk.center, weight: 1.35, h_ratio: 0.42, sample_peak: 0.70 },
            PreviewSlot { ch: 1, label: "FR", bmp: spk.tower, weight: 0.85, h_ratio: 1.00, sample_peak: 0.72 },
            PreviewSlot { ch: 5, label: "SR", bmp: spk.surround, weight: 0.95, h_ratio: 0.56, sample_peak: 0.64 },
        ];

        let mut cur_x = inner.x;
        for slot in slots {
            let PreviewSlot { ch, label, bmp, weight, h_ratio, sample_peak } = slot;
            let col_w = avail_w * (weight / 6.0);
            let r = rect(cur_x, inner.y, col_w, inner.h);
            cur_x += col_w + gap;
            let max_h = (max_stage_h * h_ratio).max(20.0);
            let bounds = rect(r.x + 2.0, floor_y - max_h, (r.w - 4.0).max(16.0), max_h);
            let img_r = match bmp {
                Some(b) => fit_bottom(b, bounds, floor_y),
                None => bounds,
            };

            if glow_k > 0.001 {
                let raw_a = (0.07 + sample_peak * 0.24).min(0.32);
                let glow_a = (raw_a * glow_k).min(0.95);
                let radius_boost = 1.0 + (glow_k - 1.0).max(0.0) * 0.22;
                let glow_scale = (0.94 + sample_peak * 0.16) * radius_boost;
                let rx = (img_r.w * 0.56 * glow_scale).max(14.0);
                let ry = (img_r.h * 0.46 * glow_scale).max(16.0);
                ui.p.radial_glow(img_r.cx(), img_r.cy(), rx, ry, glow_base.alpha(glow_a));
            }

            if let Some(b) = bmp {
                ui.p.image_fit(b, img_r, 0.98);
            }

            if ch == 3 {
                let cone_cx = img_r.cx();
                let cone_cy = img_r.y + img_r.h * (72.0 / 260.0);
                let cone_r = img_r.w * (51.0 / 160.0);
                ui.p.arc(cone_cx, cone_cy, cone_r, 1.05, 0.0, 1.0, glow_base.alpha(0.56));
            }

            ui.center(label, rect(r.x, r.bottom() - 18.0, r.w, 16.0), 10.5, 600, c.dim);
        }
    });
}
