//! HomeTheaterX state models, JSON parsing, and channel layout helpers.
//! Pure logic with no Windows dependencies; fully unit-tested.
use serde::{Deserialize, Deserializer};

pub const PROFILES: &[&str] = &["User", "Movie", "Music", "Game", "Night"];
pub const SUB_CUT_MIN: u32 = 80;
pub const SUB_CUT_MAX: u32 = 350;
pub const SUB_CUT_PRESETS: [u32; 3] = [120, 200, 288];
/// Clockwise 5.1 speaker test sweep order: FL -> C -> FR -> SR -> SL -> SUB.
pub const SWEEP_ORDER: [u8; 6] = [0, 2, 1, 5, 4, 3];
/// Stereo 2.0 speaker test sweep order: L -> R.
pub const STEREO_SWEEP_ORDER: [u8; 2] = [0, 1];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StageDesign {
    pub id: String,
    pub name: String,
    pub mode: String,
    pub layout: String,
    pub svg: Option<String>,
    pub left_svg: Option<String>,
    pub center_svg: Option<String>,
    pub right_svg: Option<String>,
    pub tower_svg: Option<String>,
    pub subwoofer_svg: Option<String>,
    pub surround_svg: Option<String>,
}

impl StageDesign {
    /// Collects all unique non-empty `/svg/...` paths referenced by this stage design.
    pub fn svg_paths(&self) -> Vec<&str> {
        let mut out = Vec::new();
        for p in [&self.svg, &self.left_svg, &self.center_svg, &self.right_svg, &self.tower_svg, &self.subwoofer_svg, &self.surround_svg].into_iter().flatten() {
            if !p.is_empty() && !out.contains(&p.as_str()) {
                out.push(p.as_str());
            }
        }
        out
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HtxStatus {
    pub online: bool,
    pub active_device: String,
    pub channel_count: u8,
    /// Normalized 0.0..=1.0 for Smooth sliders.
    pub master_volume: f32,
    pub muted: bool,
    /// Normalized 0.0..=1.0 per channel.
    pub channel_volumes: Vec<f32>,
    pub solo_channel: Option<u8>,
    pub bass_management: bool,
    pub eightd_active: bool,
    pub sixteend_active: bool,
    pub ddl_active: bool,
    pub active_preset: Option<String>,
    pub active_profile: String,
    pub stereo_presets: Vec<String>,
    pub sub_cut_hz: u32,
    pub stage_design: Option<StageDesign>,
}

impl HtxStatus {
    pub fn offline() -> Self {
        Self::default()
    }

    pub fn upmixing_active(&self) -> bool {
        self.active_preset.as_deref().is_some_and(|p| p.eq_ignore_ascii_case("upmixing"))
    }

    pub fn stereo_preset_active(&self, key: &str) -> bool {
        self.stereo_presets.iter().any(|p| p.eq_ignore_ascii_case(key))
    }

    pub fn any_dsp_active(&self) -> bool {
        self.ddl_active || self.upmixing_active() || !self.stereo_presets.is_empty() || self.bass_management || self.eightd_active || self.sixteend_active
    }

    pub fn layout_badge(&self) -> &'static str {
        match self.channel_count {
            6 => "5.1",
            8 => "7.1",
            2 => "2.0",
            1 => "1.0",
            _ => "Audio",
        }
    }

    /// Subwoofer channel is now unlocked via Equalizer APO in HomeTheaterX.
    pub fn is_channel_locked(&self, _index: usize) -> bool {
        false
    }

    /// Whether a speaker is sleeping (dimmed with Zzz) when muted, zeroed, non-soloed, or inactive surround.
    pub fn is_speaker_sleeping(&self, ch: usize) -> bool {
        let vol = self.channel_volumes.get(ch).copied().unwrap_or(1.0);
        if self.muted || vol <= 0.01 {
            return true;
        }
        if let Some(s) = self.solo_channel {
            return s as usize != ch;
        }
        !self.ddl_active && !self.upmixing_active() && !self.eightd_active && !self.sixteend_active && matches!(ch, 2 | 4 | 5)
    }

    /// Short display label for a channel index.
    pub fn channel_label(&self, index: usize) -> &'static str {
        match (self.channel_count, index) {
            (6, 0) => "FL",
            (6, 1) => "FR",
            (6, 2) => "C",
            (6, 3) => "SUB",
            (6, 4) => "SL",
            (6, 5) => "SR",
            (8, 0) => "FL",
            (8, 1) => "FR",
            (8, 2) => "C",
            (8, 3) => "SUB",
            (8, 4) => "RL",
            (8, 5) => "RR",
            (8, 6) => "SL",
            (8, 7) => "SR",
            (2, 0) => "L",
            (2, 1) => "R",
            _ => "CH",
        }
    }
}

fn de_boolish<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Boolish {
        Bool(bool),
        Int(i64),
    }
    match Boolish::deserialize(d)? {
        Boolish::Bool(b) => Ok(b),
        Boolish::Int(n) => Ok(n != 0),
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawSolo {
    #[serde(deserialize_with = "de_boolish")]
    active: bool,
    channel: Option<u8>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawStageDesign {
    id: String,
    name: String,
    mode: String,
    layout: String,
    svg: Option<String>,
    left_svg: Option<String>,
    center_svg: Option<String>,
    right_svg: Option<String>,
    tower_svg: Option<String>,
    subwoofer_svg: Option<String>,
    surround_svg: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawStatus {
    active_device: Option<String>,
    channel_count: u8,
    master_volume: f32,
    #[serde(deserialize_with = "de_boolish")]
    muted: bool,
    channel_volumes: Vec<f32>,
    solo: RawSolo,
    #[serde(deserialize_with = "de_boolish")]
    bass_management: bool,
    #[serde(deserialize_with = "de_boolish")]
    eightd_apo_active: bool,
    #[serde(deserialize_with = "de_boolish")]
    sixteend_apo_active: bool,
    #[serde(deserialize_with = "de_boolish")]
    ddl_active: bool,
    active_preset: Option<String>,
    active_profile: Option<String>,
    stereo_presets: Vec<String>,
    sub_cut_hz: u32,
    stage_design: Option<RawStageDesign>,
}

/// Parses HomeTheaterX `GET /api/status` JSON into normalized `HtxStatus`.
pub fn parse_status(json: &str) -> Option<HtxStatus> {
    let raw: RawStatus = serde_json::from_str(json).ok()?;
    let stage_design = raw.stage_design.filter(|d| !d.id.is_empty()).map(|d| StageDesign {
        id: d.id,
        name: d.name,
        mode: d.mode,
        layout: d.layout,
        svg: d.svg,
        left_svg: d.left_svg,
        center_svg: d.center_svg,
        right_svg: d.right_svg,
        tower_svg: d.tower_svg,
        subwoofer_svg: d.subwoofer_svg,
        surround_svg: d.surround_svg,
    });
    Some(HtxStatus {
        online: true,
        active_device: raw.active_device.unwrap_or_default(),
        channel_count: raw.channel_count,
        master_volume: (raw.master_volume / 100.0).clamp(0.0, 1.0),
        muted: raw.muted,
        channel_volumes: raw.channel_volumes.into_iter().map(|v| (v / 100.0).clamp(0.0, 1.0)).collect(),
        solo_channel: if raw.solo.active { raw.solo.channel } else { None },
        bass_management: raw.bass_management,
        eightd_active: raw.eightd_apo_active,
        sixteend_active: raw.sixteend_apo_active,
        ddl_active: raw.ddl_active,
        active_preset: raw.active_preset,
        active_profile: raw.active_profile.unwrap_or_else(|| "User".to_string()),
        stereo_presets: raw.stereo_presets,
        sub_cut_hz: if raw.sub_cut_hz == 0 { 288 } else { raw.sub_cut_hz.clamp(SUB_CUT_MIN, SUB_CUT_MAX) },
        stage_design,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_51_status_payload() {
        let json = r#"{
            "status": "success",
            "active_device": "Samsung Home Theater 5.1",
            "channel_count": 6,
            "master_volume": 85,
            "muted": 0,
            "channel_volumes": [90, 90, 100, 100, 80, 80],
            "solo": {"active": true, "channel": 2},
            "bass_management": true,
            "eightd_apo_active": false,
            "sixteend_apo_active": false,
            "ddl_active": true,
            "active_profile": "Movie",
            "sub_cut_hz": 80
        }"#;
        let st = parse_status(json).expect("valid status json");
        assert!(st.online);
        assert_eq!(st.active_device, "Samsung Home Theater 5.1");
        assert_eq!(st.channel_count, 6);
        assert_eq!(st.layout_badge(), "5.1");
        assert!((st.master_volume - 0.85).abs() < 0.001);
        assert!(!st.muted);
        assert_eq!(st.channel_volumes.len(), 6);
        assert_eq!(st.solo_channel, Some(2));
        assert!(st.ddl_active);
        assert!(st.bass_management);
        assert!(st.any_dsp_active());
        assert!(!st.is_channel_locked(3));
        assert!(!st.is_channel_locked(0));
        assert_eq!(st.channel_label(3), "SUB");
        assert_eq!(st.active_profile, "Movie");
    }

    #[test]
    fn handles_partial_and_invalid_json() {
        assert!(parse_status("not json").is_none());
        let st = parse_status(r#"{"channel_count": 2, "master_volume": 50, "muted": true}"#).unwrap();
        assert!(st.online);
        assert_eq!(st.layout_badge(), "2.0");
        assert!(st.muted);
        assert_eq!(st.active_profile, "User");
        assert_eq!(st.sub_cut_hz, 288);
        assert_eq!(st.channel_label(0), "L");
        assert_eq!(st.channel_label(1), "R");
    }
}
