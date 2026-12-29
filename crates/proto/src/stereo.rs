//! Stereo pairs. Legacy: `A0` makes or removes a pair, `A1` → `A2` reads it (same TLV).
//! V5: party features `2C01`–`2C07`, `2C81`; `2C07` = `01` on both speakers makes a pair.
//! JBL ONE makes a pair by telling both speakers: primary first, secondary ~1 s later.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

pub const REQ_CREATE: u8 = 0xA0;
pub const REQ_INFO: u8 = 0xA1;
pub const RET_INFO: u8 = 0xA2;

/// Channels (legacy token `46`, `A0`/`A2` key 4, V5 `2C04`): 0 none, 1 left, 2 right.
pub const LEFT: u8 = 1;
pub const RIGHT: u8 = 2;

pub const fn opposite(ch: u8) -> u8 {
    if ch == LEFT { RIGHT } else { LEFT }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stereo {
    /// In a stereo pair.
    pub paired: bool,
    pub id: [u8; 4],
    pub name: String,
    pub partner: Option<[u8; 6]>,
}

/// One speaker's part in making a pair.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Join {
    pub primary: bool,
    pub channel: u8,
    /// Same on both speakers.
    pub id: [u8; 4],
    pub name: String,
    /// The other speaker's Bluetooth address.
    pub partner: [u8; 6],
}

/// Both speakers' parts: (primary, secondary). `channel` is the primary's.
pub fn joins(channel: u8, id: [u8; 4], name: &str, primary: [u8; 6], secondary: [u8; 6]) -> (Join, Join) {
    let name = String::from(name);
    let a = Join { primary: true, channel, id, name: name.clone(), partner: secondary };
    (a, Join { primary: false, channel: opposite(channel), id, name, partner: primary })
}

/// Name a new pair gets.
pub fn pair_name(model: Option<&crate::Model>) -> String {
    alloc::format!("JBL {} Stereo", model.map_or("Speaker", |m| m.name))
}

/// A group ID from a seed (time, random): splitmix64.
pub fn group_id(seed: u64) -> [u8; 4] {
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    let b = (z ^ (z >> 31)).to_le_bytes();
    [b[0], b[1], b[2], b[3]]
}

/// Legacy group types (`A2` key 2).
const TYPE_STEREO: u8 = 1;
/// Name limit in `A0`.
const NAME_MAX: usize = 30;

/// `A0` payload (JBL ONE `CreateStereoCommand`): action (1 group, 2 ungroup), type, role
/// (1 primary, 2 secondary), channel, group ID, name, partner MAC, then `08 01 14`.
pub fn create(group: bool, primary: bool, channel: u8, id: [u8; 4], name: &str, partner: &[u8]) -> Vec<u8> {
    let mut n = name.len().min(NAME_MAX);
    while !name.is_char_boundary(n) {
        n -= 1;
    }
    let action = if group { 1 } else { 2 };
    let role = if primary { 1 } else { 2 };
    let mut p = vec![1, 1, action, 2, 1, TYPE_STEREO, 3, 1, role, 4, 1, channel, 5, 4];
    p.extend_from_slice(&id);
    p.extend_from_slice(&[6, n as u8]);
    p.extend_from_slice(&name.as_bytes()[..n]);
    p.extend_from_slice(&[7, partner.len() as u8]);
    p.extend_from_slice(partner);
    p.extend_from_slice(&[8, 1, 20]);
    p
}

/// `A2` contents.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Info {
    pub stereo: Stereo,
    pub role: Option<u8>,
    pub channel: Option<u8>,
}

pub fn parse(p: &[u8]) -> Info {
    let mut i = Info::default();
    let mut b = p;
    while let [k, n, rest @ ..] = b {
        let Some(v) = rest.get(..*n as usize) else { break };
        match (*k, v) {
            (2, [t, ..]) => i.stereo.paired = *t == TYPE_STEREO,
            (3, [r, ..]) => i.role = Some(*r),
            (4, [c, ..]) => i.channel = Some(*c),
            (5, _) => i.stereo.id = v.try_into().unwrap_or_default(),
            (6, _) => i.stereo.name = String::from_utf8_lossy(v).into_owned(),
            (7, _) => i.stereo.partner = v.try_into().ok(),
            _ => {}
        }
        b = &rest[*n as usize..];
    }
    i
}

/// V5 group type (`2C01`): 2–5 are stereo (Auracast, TWS, long-lasting, AirTouch).
pub fn v5_paired(group_type: u8) -> bool {
    (2..=5).contains(&group_type)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_and_read_back() {
        let p = create(true, true, LEFT, [1, 2, 3, 4], "JBL Flip 7 Stereo", &[9; 6]);
        assert_eq!(&p[..14], &[1, 1, 1, 2, 1, 1, 3, 1, 1, 4, 1, 1, 5, 4]);
        assert!(p.ends_with(&[7, 6, 9, 9, 9, 9, 9, 9, 8, 1, 20]));
        let i = parse(&p);
        assert_eq!((i.role, i.channel), (Some(1), Some(LEFT)));
        assert_eq!(
            i.stereo,
            Stereo { paired: true, id: [1, 2, 3, 4], name: "JBL Flip 7 Stereo".into(), partner: Some([9; 6]) }
        );
        // Names are cut to 30 bytes on a character boundary.
        let long = "é".repeat(20);
        assert_eq!(parse(&create(false, true, LEFT, [0; 4], &long, &[])).stereo.name.len(), 30);
    }
}
