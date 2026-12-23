//! EQ payloads for every family.

use alloc::vec::Vec;

/// Categories (`EnumEQCategory`).
pub mod cat {
    pub const BALANCE: u8 = 0x00;
    pub const VOCAL: u8 = 0x03;
    pub const SIGNATURE: u8 = 0x06;
    pub const RELAXING: u8 = 0x07;
    pub const ENERGETIC: u8 = 0x08;
    pub const EXTREME: u8 = 0x09;
    /// Chill is sent as reserved-2.
    pub const CHILL: u8 = 0x22;
    pub const PLAYTIME_BOOST: u8 = 0x21;
    /// Custom as band levels.
    pub const CUSTOM_LEVELS: u8 = 0xC1;
    /// Custom as full parametric bands.
    pub const CUSTOM: u8 = 0xC2;
}

pub const SAMPLE_RATE: u32 = 48_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Filter {
    LowShelf = 0,
    Peaking = 1,
    HighShelf = 2,
    LowPass = 3,
    HighPass = 4,
}

impl Filter {
    pub const fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::LowShelf,
            2 => Self::HighShelf,
            3 => Self::LowPass,
            4 => Self::HighPass,
            _ => Self::Peaking,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    pub filter: Filter,
    pub freq: f32,
    pub gain: f32,
    pub q: f32,
}

impl Band {
    pub const fn new(filter: Filter, freq: f32, gain: f32, q: f32) -> Self {
        Self { filter, freq, gain, q }
    }
}

pub struct Preset {
    pub name: &'static str,
    pub cat: u8,
    pub bands: [Band; 7],
}

use Filter::*;

/// Shape of the 7-band custom curve (Flip 7, Charge 6). Gains are what the user edits.
pub const CUSTOM_SHAPE: [Band; 7] = [
    Band::new(LowShelf, 125.0, 0.0, 0.707),
    Band::new(Peaking, 250.0, 0.0, 2.0),
    Band::new(Peaking, 500.0, 0.0, 2.0),
    Band::new(Peaking, 1000.0, 0.0, 2.0),
    Band::new(Peaking, 2000.0, 0.0, 2.0),
    Band::new(Peaking, 4000.0, 0.0, 2.0),
    Band::new(HighShelf, 8000.0, 0.0, 0.707),
];

/// Gain range of custom band `i`: band 1 −9…+6 dB, others ±6 dB.
pub const fn gain_range(i: usize) -> (f32, f32) {
    if i == 0 { (-9.0, 6.0) } else { (-6.0, 6.0) }
}

/// 7-band presets (JBL ONE portable table, 48 kHz).
pub static PRESETS_7: [Preset; 4] = [
    Preset { name: "Signature", cat: cat::SIGNATURE, bands: CUSTOM_SHAPE },
    Preset {
        name: "Vocal",
        cat: cat::VOCAL,
        bands: [
            Band::new(LowShelf, 80.0, -5.0, 0.5),
            Band::new(Peaking, 250.0, 0.0, 2.0),
            Band::new(Peaking, 500.0, 0.0, 2.0),
            Band::new(Peaking, 1000.0, 4.0, 1.0),
            Band::new(Peaking, 9000.0, -2.0, 0.7),
            Band::new(Peaking, 4000.0, 4.0, 1.0),
            Band::new(LowPass, 9000.0, 0.0, 0.7),
        ],
    },
    Preset {
        name: "Energetic",
        cat: cat::ENERGETIC,
        bands: [
            Band::new(LowShelf, 60.0, -2.0, 0.707),
            Band::new(Peaking, 200.0, 7.0, 1.5),
            Band::new(Peaking, 500.0, 0.0, 2.0),
            Band::new(Peaking, 1500.0, 3.0, 2.0),
            Band::new(Peaking, 2000.0, 0.0, 2.0),
            Band::new(Peaking, 7000.0, 2.0, 2.0),
            Band::new(HighShelf, 8000.0, 0.0, 0.707),
        ],
    },
    Preset {
        name: "Chill",
        cat: cat::CHILL,
        bands: [
            Band::new(LowShelf, 200.0, -4.0, 0.5),
            Band::new(Peaking, 250.0, 0.0, 2.0),
            Band::new(Peaking, 500.0, 0.0, 2.0),
            Band::new(Peaking, 1000.0, 0.0, 2.0),
            Band::new(Peaking, 1500.0, -3.0, 1.0),
            Band::new(LowPass, 10000.0, 0.0, 0.7),
            Band::new(HighShelf, 6000.0, -3.0, 0.5),
        ],
    },
];

pub fn preset(cat: u8) -> Option<&'static Preset> {
    PRESETS_7.iter().find(|p| p.cat == cat)
}

/// Selected category plus the curve the reply carries.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EqState {
    pub active: u8,
    /// Custom curve gains, one per band (parametric and level families).
    pub custom: Vec<f32>,
}

// ---- Legacy 7-band parametric (`97` / `99`) ----

/// `97` payload: `cat cat | n | sr:u32be | n × (type gain:f32be freq:f32be q:f32be)`.
pub fn parametric(cat: u8, bands: &[Band]) -> Vec<u8> {
    let mut p = Vec::with_capacity(7 + bands.len() * 13);
    p.extend_from_slice(&[cat, cat, bands.len() as u8]);
    p.extend_from_slice(&SAMPLE_RATE.to_be_bytes());
    for b in bands {
        p.push(b.filter as u8);
        p.extend_from_slice(&b.gain.to_be_bytes());
        p.extend_from_slice(&b.freq.to_be_bytes());
        p.extend_from_slice(&b.q.to_be_bytes());
    }
    p
}

/// Custom curve from gains, on the standard shape.
pub fn custom_bands(gains: &[f32]) -> Vec<Band> {
    CUSTOM_SHAPE.iter().zip(gains).map(|(b, &g)| Band { gain: g, ..*b }).collect()
}

/// `99` payload: `active | C2 | n | sr | bands`. Bands are the stored custom curve.
pub fn parse_parametric(p: &[u8]) -> Option<EqState> {
    let n = *p.get(2)? as usize;
    let bands = p.get(7..7 + n * 13)?;
    let custom = bands.as_chunks::<13>().0.iter().map(|b| f32::from_be_bytes(b[1..5].try_into().unwrap())).collect();
    Some(EqState { active: p[0], custom })
}

/// Nearest integer dB, saturating (`f32::round` is std-only).
pub fn round_i8(x: f32) -> i8 {
    (x + if x < 0.0 { -0.5 } else { 0.5 }) as i8
}

// ---- Legacy band levels (`97` with `C1`, Xtreme 4 / Go 4 / Clip 5) ----

const LEVEL_SCOPE: u8 = 6;

/// `97` payload: `active | C1 | scope | n | (band level:i8)…`.
pub fn levels(active: u8, gains: &[f32]) -> Vec<u8> {
    let mut p = Vec::with_capacity(4 + gains.len() * 2);
    p.extend_from_slice(&[active, cat::CUSTOM_LEVELS, LEVEL_SCOPE, gains.len() as u8]);
    for (i, g) in gains.iter().enumerate() {
        p.extend_from_slice(&[i as u8 + 1, round_i8(*g) as u8]);
    }
    p
}

/// `99` reply assumed to mirror the write. Unverified.
pub fn parse_levels(p: &[u8]) -> Option<EqState> {
    let n = *p.get(3)? as usize;
    let v = p.get(4..4 + n * 2)?;
    Some(EqState { active: p[0], custom: v.as_chunks::<2>().0.iter().map(|c| c[1] as i8 as f32).collect() })
}

// ---- Legacy bass/mid/treble (`6C` / `6D` / `6E`) ----

/// `6E` payload: `C1 | 3 | 01 bass 02 mid 03 treble`.
pub fn simple(bass: i8, mid: i8, treble: i8) -> Vec<u8> {
    alloc::vec![cat::CUSTOM_LEVELS, 3, 1, bass as u8, 2, mid as u8, 3, treble as u8]
}

/// `6D` payload: `scope | active | {cat n (type level)…}…`. Returns the custom levels.
pub fn parse_simple(p: &[u8]) -> Option<EqState> {
    let active = *p.get(1)?;
    let mut custom = Vec::new();
    let mut o = 2;
    while o + 2 <= p.len() {
        let (c, n) = (p[o], p[o + 1] as usize);
        o += 2;
        let Some(v) = p.get(o..o + n * 2) else { break };
        if c == cat::CUSTOM_LEVELS {
            let mut g = [0f32; 3];
            for pair in v.as_chunks::<2>().0 {
                if let Some(slot) = g.get_mut((pair[0] as usize).wrapping_sub(1)) {
                    *slot = pair[1] as i8 as f32;
                }
            }
            custom = g.into();
        }
        o += n * 2;
    }
    Some(EqState { active, custom })
}

// ---- V5 quantized (`0E7F`) ----

/// Index of the nearest step: band 1 +6…0 by 0.5 then −0.75…−9 by 0.75; others +6…−6 by 0.5.
fn quant_index(band: usize, gain: f32) -> u8 {
    let g = gain.clamp(if band == 0 { -9.0 } else { -6.0 }, 6.0);
    let i = if band == 0 && g < 0.0 { 12.0 + (-g / 0.75) } else { (6.0 - g) / 0.5 };
    (i + 0.5) as u8
}

fn quant_gain(band: usize, i: u8) -> f32 {
    let i = i as f32;
    if band == 0 && i > 12.0 { -0.75 * (i - 12.0) } else { 6.0 - 0.5 * i }
}

/// `0E7F` value: `C1 | 7 indices`.
pub fn v5_quantized(gains: &[f32]) -> Vec<u8> {
    let mut v = Vec::with_capacity(8);
    v.push(cat::CUSTOM_LEVELS);
    v.extend(gains.iter().enumerate().map(|(i, &g)| quant_index(i, g)));
    v
}

pub fn parse_v5_quantized(v: &[u8]) -> Option<EqState> {
    let idx = v.get(1..8)?;
    Some(EqState { active: v[0], custom: idx.iter().enumerate().map(|(i, &x)| quant_gain(i, x)).collect() })
}

// ---- V5 parametric (`0E02`) ----

/// Legacy category → V5 category.
pub const fn v5_cat(c: u8) -> u8 {
    match c {
        0x01 => 0x50,
        cat::VOCAL => 0x02,
        cat::SIGNATURE => 0x80,
        cat::RELAXING => 0x81,
        cat::ENERGETIC => 0x82,
        cat::EXTREME => 0x83,
        cat::CHILL => 0x85,
        _ => 0xC1,
    }
}

pub const fn legacy_cat(v5: u8) -> u8 {
    match v5 {
        0x50 => 0x01,
        0x02 => cat::VOCAL,
        0x80 => cat::SIGNATURE,
        0x81 => cat::RELAXING,
        0x82 => cat::ENERGETIC,
        0x83 => cat::EXTREME,
        0x85 => cat::CHILL,
        _ => cat::CUSTOM,
    }
}

/// `0E02` value: `cat | 01 | n | 0:u32 | sr:u32be | 0:u32 | 0:u32 | n × (type freq gain q)`.
pub fn v5_parametric(c: u8, bands: &[Band]) -> Vec<u8> {
    let mut v = Vec::with_capacity(19 + bands.len() * 13);
    v.extend_from_slice(&[v5_cat(c), 1, bands.len() as u8, 0, 0, 0, 0]);
    v.extend_from_slice(&SAMPLE_RATE.to_be_bytes());
    v.extend_from_slice(&[0; 8]);
    for b in bands {
        v.push(b.filter as u8);
        v.extend_from_slice(&b.freq.to_be_bytes());
        v.extend_from_slice(&b.gain.to_be_bytes());
        v.extend_from_slice(&b.q.to_be_bytes());
    }
    v
}

pub fn parse_v5_parametric(v: &[u8]) -> Option<EqState> {
    let n = *v.get(2)? as usize;
    let bands = v.get(19..19 + n * 13)?;
    let custom = bands.as_chunks::<13>().0.iter().map(|b| f32::from_be_bytes(b[5..9].try_into().unwrap())).collect();
    Some(EqState { active: legacy_cat(v[0]), custom })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parametric_roundtrip() {
        let bands = custom_bands(&[1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 4.5]);
        let p = parametric(cat::CUSTOM, &bands);
        assert_eq!(p.len(), 98);
        assert_eq!(&p[..7], &[0xC2, 0xC2, 7, 0, 0, 0xBB, 0x80]);
        let st = parse_parametric(&p).unwrap();
        assert_eq!(st.active, 0xC2);
        assert_eq!(st.custom, [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 4.5]);
    }

    #[test]
    fn simple_reply() {
        // Charge 5: scope 2, active 01, cat 01 (3 params), cat C1 (3 params).
        let p = [2, 1, 1, 3, 1, 0, 2, 0, 3, 0, 0xC1, 3, 1, 0xFE, 2, 1, 3, 2];
        let st = parse_simple(&p).unwrap();
        assert_eq!((st.active, st.custom.as_slice()), (1, &[-2.0, 1.0, 2.0][..]));
    }

    #[test]
    fn quantized_steps() {
        let v = v5_quantized(&[6.0, -9.0, 0.0, -6.0, 0.5, 6.0, 0.0]);
        // Band 2 clamps to −6 → 24.
        assert_eq!(v, [0xC1, 0, 24, 12, 24, 11, 0, 12]);
        assert_eq!(parse_v5_quantized(&[0xC1, 24, 0, 12, 24, 11, 0, 12]).unwrap().custom[0], -9.0);
    }
}
