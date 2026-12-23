//! Model metadata: protocol generation, EQ family and feature flags per PID.

use crate::catalog::MODELS;

/// Control protocol generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Proto {
    /// `AA` frames over LE GATT.
    Legacy,
    /// `AA` frames, but the GATT runs over BR/EDR (Flip 6, Boombox 2/3, Pulse 5). May be unreachable.
    LegacyBrEdr,
    /// `DD` packets (JBL Portable "Protocol 4").
    V5,
    /// SPP-only or Wi-Fi models.
    Unsupported,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Flip,
    Charge,
    Xtreme,
    Go,
    Clip,
    Boombox,
    Pulse,
    Grip,
    Tuner,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EqKind {
    None,
    /// Bass/mid/treble (`6C`/`6E`).
    Simple3,
    /// Seven band levels + presets (`97` with `C1`).
    Levels7,
    /// Seven-band parametric + presets (`97` with `C2`).
    Parametric7,
    /// Outdoor/indoor mode only (`61`/`63`).
    OutdoorIndoor,
    /// V5 feature `0E02`.
    V5Parametric,
    /// V5 feature `0E7F`, quantized levels.
    V5Quantized,
    Unknown,
}

/// Feature flags, from the official app's per-model config.
pub mod feat {
    pub const FEEDBACK: u32 = 1 << 0;
    pub const PRESET_EQ: u32 = 1 << 1;
    pub const PLAYTIME_BOOST: u32 = 1 << 2;
    pub const AURACAST: u32 = 1 << 3;
    pub const AURACAST_QUALITY: u32 = 1 << 4;
    pub const USAGE: u32 = 1 << 5;
    pub const AUTO_POWER_OFF: u32 = 1 << 6;
    pub const LONG_LASTING_STEREO: u32 = 1 << 7;
    pub const NO_PARTYBOOST: u32 = 1 << 8;
    pub const FACTORY_RESET: u32 = 1 << 9;
    pub const LIGHT: u32 = 1 << 10;
    pub const BASS_BOOST: u32 = 1 << 11;
    pub const HORIZONTAL: u32 = 1 << 12;
}

#[derive(Debug)]
pub struct Model {
    pub pid: u16,
    pub name: &'static str,
    pub family: Family,
    pub proto: Proto,
    pub eq: EqKind,
    pub feat: u32,
}

impl Model {
    pub const fn has(&self, f: u32) -> bool {
        self.feat & f != 0
    }

    /// Play/volume can be set. Status can still be read where this is false.
    pub const fn player_control(&self) -> bool {
        matches!(self.proto, Proto::V5) || legacy_player_control(self.eq)
    }
}

/// Legacy `A7` set. JBL ONE-era models (7-band EQ) ignore it: JBL ONE never sends it,
/// and a Flip 7 (fw 0.7.6.0) doesn't reply. `A8` status reads work there.
pub(crate) const fn legacy_player_control(eq: EqKind) -> bool {
    !matches!(eq, EqKind::Parametric7 | EqKind::Levels7)
}

pub fn lookup(pid: u16) -> Option<&'static Model> {
    MODELS.binary_search_by_key(&pid, |m| m.pid).ok().map(|i| &MODELS[i])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_sorted_and_flip7() {
        assert!(MODELS.windows(2).all(|w| w[0].pid < w[1].pid));
        let m = lookup(0x2107).unwrap();
        assert_eq!((m.name, m.proto, m.eq), ("Flip 7", Proto::Legacy, EqKind::Parametric7));
        assert!(m.has(feat::PLAYTIME_BOOST));
        assert_eq!(lookup(0x2185).unwrap().proto, Proto::V5);
        assert!(lookup(0x1234).is_none());
    }
}
