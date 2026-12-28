//! V5 light controls (Grip, Go 5, Xtreme 5). Encoding per JBL ONE; per-model controls and
//! effect lists per JBL Portable. Not yet checked on hardware. See `docs/PROTOCOL.md`.

/// `LightShow` effect IDs (same in both apps).
pub mod effect {
    pub const NEON: u8 = 0x81;
    pub const LOOP: u8 = 0x88;
    pub const BOUNCE: u8 = 0x89;
    pub const TRIM: u8 = 0x8A;
    pub const SWITCH: u8 = 0x8B;
    pub const FREEZE: u8 = 0x8C;
    pub const WARNING: u8 = 0x91;
}

pub fn effect_name(id: u8) -> Option<&'static str> {
    use effect::*;
    Some(match id {
        NEON => "Neon",
        LOOP => "Loop",
        BOUNCE => "Bounce",
        TRIM => "Trim",
        SWITCH => "Switch",
        FREEZE => "Freeze",
        WARNING => "Warning",
        _ => return None,
    })
}

pub const GRIP: u16 = 0x2132;
pub const GO_5: u16 = 0x2168;
pub const XTREME_5: u16 = 0x2169;

/// What a model's light can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Kit {
    /// On/off is bit 7 of `LightBrightness` (Grip); else `LightingStatus`.
    pub on_via_brightness: bool,
    /// Brightness 0–100.
    pub brightness: bool,
    /// Colour temperature 0–100.
    pub temperature: bool,
    /// Colour palettes 1–4.
    pub presets: bool,
    /// Custom colour or colour cycle.
    pub color: bool,
}

pub const fn kit(pid: u16) -> Option<Kit> {
    let none = Kit { on_via_brightness: false, brightness: false, temperature: false, presets: false, color: false };
    match pid {
        GRIP => Some(Kit { on_via_brightness: true, brightness: true, temperature: true, presets: true, ..none }),
        GO_5 => Some(none),
        XTREME_5 => Some(Kit { color: true, ..none }),
        _ => None,
    }
}

/// Effects a model offers, in JBL Portable's order.
pub fn effects(pid: u16, firmware: Option<&str>) -> &'static [u8] {
    use effect::*;
    match pid {
        XTREME_5 => &[BOUNCE, LOOP, TRIM, SWITCH, FREEZE, NEON],
        GO_5 => &[BOUNCE, LOOP, SWITCH, FREEZE],
        GRIP if firmware.is_none_or(grip_new_firmware) => &[FREEZE, BOUNCE, TRIM, SWITCH, NEON],
        GRIP => &[FREEZE, TRIM, BOUNCE, WARNING],
        _ => &[],
    }
}

/// JBL Portable's test, as written: `a > 25 || b > 23 || (b == 23 && c >= 11)`.
fn grip_new_firmware(v: &str) -> bool {
    let mut it = v.split('.').map(|p| p.parse::<u32>().ok());
    match (it.next().flatten(), it.next().flatten(), it.next().flatten()) {
        (Some(a), Some(b), Some(c)) => a > 25 || b > 23 || (b == 23 && c >= 11),
        _ => false,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Light {
    pub on: Option<bool>,
    pub effect: Option<u8>,
    pub brightness: Option<u8>,
    pub temperature: Option<u8>,
    pub preset: Option<u8>,
    /// Colour cycle, RGB.
    pub color: Option<(bool, [u8; 3])>,
}

impl Light {
    pub fn known(&self) -> bool {
        self.on.is_some() || self.effect.is_some()
    }
}

/// `LightingStatus` value: bit 7 on, bits 5–4 syncing (JBL ONE sends 1).
pub const fn status_byte(on: bool) -> u8 {
    if on { 0x90 } else { 0x10 }
}

/// `LightingStatus` read; `1F` = no status.
pub fn parse_status(b: u8) -> Option<bool> {
    (b != 0x1F).then_some(b & 0x80 != 0)
}

/// `LightBrightness` / `LightingTemperature` value: bit 7 on, bits 6–0 level 0–100 (`7F` = keep).
pub fn level_byte(on: bool, level: Option<u8>) -> u8 {
    (u8::from(on) << 7) | level.map_or(0x7F, |l| l.min(100))
}

/// (on, level) from a level byte.
pub fn parse_level(b: u8) -> (bool, Option<u8>) {
    let l = b & 0x7F;
    (b & 0x80 != 0, (l <= 100).then_some(l))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes() {
        assert_eq!(level_byte(true, Some(40)), 0xA8);
        assert_eq!(level_byte(false, None), 0x7F);
        assert_eq!(parse_level(0xFF), (true, None));
        assert_eq!(parse_level(0x32), (false, Some(50)));
        assert_eq!(parse_status(0x1F), None);
        assert_eq!(parse_status(status_byte(true)), Some(true));
        assert_eq!(parse_status(status_byte(false)), Some(false));
    }

    #[test]
    fn grip_firmware_lists() {
        assert_eq!(effects(GRIP, Some("25.23.11"))[1], effect::BOUNCE);
        assert_eq!(effects(GRIP, Some("25.23.10"))[1], effect::TRIM);
        assert_eq!(effects(GRIP, Some("1.24.0")).len(), 5);
        assert_eq!(effects(GO_5, None).len(), 4);
        assert!(effects(0x2107, None).is_empty());
    }
}
