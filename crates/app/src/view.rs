//! What the UI shows, independent of the toolkit. Shared with the web app (`crates/web`),
//! which includes this file by path; both crates bind `crate::proto` to `infinite-proto`.

use crate::proto::assist::{Broadcast, Outcome};
use crate::proto::eq::{self, cat};
use crate::proto::light::{self, Kit};
use crate::proto::{EqKind, Model, Proto, State, feat};

/// Default timer when turning auto standby / power-off on without a known value.
pub const DEFAULT_TIMER_SECS: u16 = 1800;

/// Light colours. Pure red: JBL Portable sends near-reds as `FF0000`.
pub const SWATCHES: [[u8; 3]; 9] = [
    [0xFF, 0x00, 0x00],
    [0xFF, 0x6A, 0x00],
    [0xFF, 0xD0, 0x00],
    [0x00, 0xFF, 0x40],
    [0x00, 0xE5, 0xFF],
    [0x00, 0x40, 0xFF],
    [0x8A, 0x00, 0xFF],
    [0xFF, 0x00, 0xA0],
    [0xFF, 0xFF, 0xFF],
];

const BANDS7: [&str; 7] = ["125", "250", "500", "1k", "2k", "4k", "8k"];
const BANDS3: [&str; 3] = ["Bass", "Mid", "Treble"];
const PRESETS7: [(&str, u8); 5] = [
    ("JBL Signature", cat::SIGNATURE),
    ("Vocal", cat::VOCAL),
    ("Energetic", cat::ENERGETIC),
    ("Chill", cat::CHILL),
    ("Custom", cat::CUSTOM),
];
const PRESETS3: [(&str, u8); 2] = [("JBL Signature", 0x01), ("Custom", cat::CUSTOM_LEVELS)];

pub fn presets(kind: EqKind) -> &'static [(&'static str, u8)] {
    match kind {
        EqKind::Parametric7 | EqKind::V5Parametric => &PRESETS7,
        EqKind::Simple3 => &PRESETS3,
        // Levels7 presets need app-computed filters; quantized V5 has none.
        _ => &[],
    }
}

/// Index of the active preset; any custom category maps to the "Custom" entry.
pub fn preset_index(kind: EqKind, s: &State) -> Option<usize> {
    let pre = presets(kind);
    let a = s.eq.as_ref()?.active;
    pre.iter().position(|(_, c)| *c == a).or_else(|| is_custom(a).then(|| pre.len().saturating_sub(1)))
}

pub fn is_custom(category: u8) -> bool {
    matches!(category, cat::CUSTOM | cat::CUSTOM_LEVELS)
}

/// Band labels and (min, max, step) per EQ family. Levels7 and Simple3 ranges are unverified.
pub fn band_shape(kind: EqKind) -> Vec<(&'static str, f32, f32, f32)> {
    match kind {
        EqKind::Parametric7 | EqKind::V5Parametric | EqKind::V5Quantized => {
            BANDS7.iter().enumerate().map(|(i, l)| (*l, eq::gain_range(i).0, eq::gain_range(i).1, 0.5)).collect()
        }
        EqKind::Levels7 => BANDS7.iter().map(|l| (*l, -6.0, 6.0, 1.0)).collect(),
        EqKind::Simple3 => BANDS3.iter().map(|l| (*l, -6.0, 6.0, 1.0)).collect(),
        _ => Vec::new(),
    }
}

pub fn source(s: &State) -> String {
    let names = ["None", "Bluetooth", "AUX", "Receiver", "FM radio", "DAB radio"];
    s.audio_source
        .map_or_else(String::new, |x| names.get(x as usize).map_or_else(|| format!("Other ({x})"), |n| (*n).into()))
}

pub fn duration(min: u32) -> String {
    match (min / 60, min % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// Timer choices in minutes; 0 = off.
pub const SLEEP_MINUTES: [u32; 6] = [0, 15, 30, 45, 60, 90];
pub const SUNSET_MINUTES: [u32; 4] = [0, 15, 30, 60];
pub const BASS_BOOST: [&str; 3] = ["Off", "Deep", "Punchy"];

pub fn timer_labels(opts: &[u32]) -> Vec<String> {
    opts.iter().map(|&m| if m == 0 { "Off".into() } else { duration(m) }).collect()
}

/// Option closest to a running timer; 0 when off.
pub fn timer_index(opts: &[u32], on: bool, secs: u32) -> usize {
    if !on {
        return 0;
    }
    let near = opts.iter().enumerate().skip(1).min_by_key(|&(_, &m)| (m * 60).abs_diff(secs));
    near.map_or(0, |(i, _)| i)
}

/// "12 min left" while the sleep timer runs.
pub fn sleep_left(s: &State) -> String {
    match (s.sleep, s.sleep_left) {
        (Some((true, _)), Some(t)) if t > 0 => format!("{} left", duration(t.div_ceil(60))),
        _ => String::new(),
    }
}

pub struct StereoView {
    pub paired: bool,
    pub name: String,
    /// 0 left, 1 right, -1 unknown.
    pub channel: i32,
}

pub fn stereo_view(s: &State) -> Option<StereoView> {
    let st = s.stereo.as_ref()?;
    let channel = match s.channel {
        Some(c @ 1..=2) => i32::from(c) - 1,
        _ => -1,
    };
    Some(StereoView { paired: st.paired, name: st.name.clone(), channel })
}

/// Joined broadcast first, then the others found.
pub fn broadcasts(s: &State) -> Vec<&Broadcast> {
    s.assist.as_ref().map_or_else(Vec::new, |a| a.joined.iter().chain(&a.found).collect())
}

pub struct BroadcastRow {
    pub name: String,
    pub detail: &'static str,
    pub joined: bool,
    pub locked: bool,
}

pub fn broadcast_rows(s: &State) -> Vec<BroadcastRow> {
    let joined = s.assist.as_ref().and_then(|a| a.joined.as_ref()).map(|b| b.addr);
    broadcasts(s)
        .into_iter()
        .map(|b| {
            let j = joined == Some(b.addr);
            BroadcastRow {
                name: if b.name.is_empty() { mac(&b.addr) } else { b.name.clone() },
                detail: if j {
                    "Listening"
                } else if b.locked {
                    "Needs an access code"
                } else {
                    ""
                },
                joined: j,
                locked: b.locked,
            }
        })
        .collect()
}

/// Last join attempt, when it didn't work.
pub fn assist_note(s: &State) -> &'static str {
    match s.assist.as_ref().and_then(|a| a.outcome) {
        Some(Outcome::WrongCode) => "Wrong access code.",
        Some(Outcome::NeedsCode) => "This broadcast needs an access code.",
        Some(Outcome::Timeout) => "Couldn't join: no answer from the broadcast.",
        Some(Outcome::Failed) => "Couldn't join the broadcast.",
        _ => "",
    }
}

/// What the model table says the model supports (from the official app's per-model config).
pub fn model_support(m: &Model) -> [(&'static str, String); 3] {
    let proto = match m.proto {
        Proto::Legacy => "Legacy (Bluetooth LE)",
        Proto::LegacyBrEdr => "Legacy over classic Bluetooth",
        Proto::V5 => "V5",
        Proto::Unsupported => "Not supported",
    };
    let eq = match m.eq {
        EqKind::Parametric7 => "7-band parametric",
        EqKind::Levels7 => "7-band levels",
        EqKind::Simple3 => "Bass / mid / treble",
        EqKind::OutdoorIndoor => "Outdoor / indoor",
        EqKind::V5Parametric => "V5 parametric",
        EqKind::V5Quantized => "V5 7-band",
        EqKind::None => "None",
        EqKind::Unknown => "Unknown",
    };
    let names = [
        (feat::FEEDBACK, "Feedback tones"),
        (feat::PRESET_EQ, "EQ presets"),
        (feat::PLAYTIME_BOOST, "Playtime Boost"),
        (feat::AURACAST, "Auracast"),
        (feat::AURACAST_QUALITY, "Auracast quality"),
        (feat::USAGE, "Usage time"),
        (feat::AUTO_POWER_OFF, "Auto power-off"),
        (feat::LONG_LASTING_STEREO, "Long-lasting stereo"),
        (feat::FACTORY_RESET, "Factory reset"),
        (feat::LIGHT, "Light show"),
        (feat::BASS_BOOST, "Bass boost"),
    ];
    let feats: Vec<_> = names.iter().filter(|(f, _)| m.has(*f)).map(|(_, n)| *n).collect();
    let feats = if feats.is_empty() { "None".into() } else { feats.join(", ") };
    [("Protocol", proto.into()), ("Equalizer", eq.into()), ("Features", feats)]
}

/// One "About this speaker" row.
pub struct Info {
    pub label: &'static str,
    pub value: String,
    /// Indented detail of the row above.
    pub sub: bool,
}

/// "About this speaker" rows, only for what the speaker reported.
pub fn info_rows(m: Option<&Model>, s: &State) -> Vec<Info> {
    let mut v = Vec::new();
    let row = |label, value| Info { label, value, sub: false };
    if let Some(m) = m {
        v.push(row("Model", m.name.into()));
    }
    if let Some(p) = s.pid.or(m.map(|m| m.pid)) {
        v.push(row("Product ID", format!("{p:04X}")));
        for (label, value) in m.map(model_support).into_iter().flatten() {
            v.push(Info { label, value, sub: true });
        }
    }
    if let Some(f) = &s.firmware {
        v.push(row("Firmware", f.clone()));
    }
    if let Some(x) = &s.serial {
        v.push(row("Serial number", x.clone()));
    }
    if let Some(a) = s.mac {
        v.push(row("Bluetooth address", mac(&a)));
    }
    // V5 has no count: use the connected devices in the paired list.
    let connected = || s.paired.as_ref().map(|l| l.iter().filter(|p| p.connected).count());
    if let Some(n) = s.linked.map(usize::from).or_else(connected) {
        v.push(row("Linked devices", n.to_string()));
    }
    if let Some(c @ 1..=2) = s.channel {
        v.push(row("Stereo channel", if c == 1 { "Left" } else { "Right" }.into()));
    }
    if let Some(r) = s.role {
        // Legacy and V5 number the roles differently.
        let names = match m.map(|m| m.proto) {
            Some(Proto::V5) => ["Normal", "Secondary", "Primary", "Subwoofer"],
            _ => ["Normal", "Primary", "Secondary", "Standby"],
        };
        v.push(row("Party role", names.get(r as usize).map_or_else(|| format!("Other ({r})"), |s| (*s).into())));
    }
    if let Some(b) = s.auracast_support {
        v.push(row("Auracast", if b { "Supported" } else { "Not supported" }.into()));
    }
    if let Some((on, play)) = s.usage {
        v.push(row("Total power-on time", duration(on)));
        v.push(row("Total playing time", duration(play)));
    }
    v
}

/// Light controls, for V5 models with lights.
pub fn light_kit(m: Option<&Model>) -> Option<Kit> {
    m.filter(|m| m.proto == Proto::V5 && m.has(feat::LIGHT)).and_then(|m| light::kit(m.pid))
}

pub fn light_effects(m: Option<&Model>, s: &State) -> &'static [u8] {
    m.map_or(&[], |m| light::effects(m.pid, s.firmware.as_deref()))
}

/// Colour can't be picked: colour cycle on, or an effect with its own colours.
pub fn light_color_off(s: &State) -> bool {
    s.light.color.is_some_and(|c| c.0) || s.light.effect == Some(light::effect::NEON)
}

fn mac(a: &[u8; 6]) -> String {
    a.map(|b| format!("{b:02X}")).join(":")
}

/// A paired source device as shown: name (MAC if unnamed) and status.
pub struct PairedRow {
    pub name: String,
    pub status: &'static str,
    pub connected: bool,
}

pub fn paired_rows(s: &State) -> Vec<PairedRow> {
    let list = s.paired.as_deref().unwrap_or_default();
    list.iter()
        .map(|p| PairedRow {
            name: if p.name.is_empty() { mac(&p.mac) } else { p.name.clone() },
            status: if p.active {
                "Active"
            } else if p.connected {
                "Connected"
            } else {
                "Not connected"
            },
            connected: p.connected,
        })
        .collect()
}
