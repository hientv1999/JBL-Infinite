//! Advertisement parsing: legacy manufacturer data (company `0x0057`) and V5 service data `FDDF`.

use crate::info::Battery;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdvKind {
    Legacy,
    V5,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Party {
    pub on: bool,
    /// 0 normal, 1 party, 2 stereo.
    pub group: u8,
    /// 0 normal, 1 secondary, 2 primary, 3 subwoofer.
    pub role: u8,
    /// 0 full, 1 left, 2 right, 3 subwoofer.
    pub channel: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Adv {
    pub kind: AdvKind,
    pub pid: u16,
    pub color: Option<u8>,
    /// Exact on V5.
    pub battery: Option<Battery>,
    /// Coarse 0–7 level on legacy.
    pub battery_level: Option<u8>,
    pub connectable: Option<bool>,
    pub party: Option<Party>,
}

impl Adv {
    const fn new(kind: AdvKind, pid: u16) -> Self {
        Self { kind, pid, color: None, battery: None, battery_level: None, connectable: None, party: None }
    }
}

/// Manufacturer data for company `0x0057`, without the company ID.
pub fn parse_legacy(d: &[u8]) -> Option<Adv> {
    let mut a = Adv::new(AdvKind::Legacy, u16::from_le_bytes([*d.first()?, *d.get(1)?]));
    a.color = d.get(2).copied();
    if let Some(&b) = d.get(3) {
        a.connectable = Some(b & 0x80 != 0);
        a.battery_level = Some((b >> 2) & 0x07);
        let channel = match (b >> 5) & 0x03 {
            0b10 => 1,
            0b11 => 2,
            _ => 0,
        };
        let role = b & 0x03;
        if channel != 0 || role != 0 {
            a.party = Some(Party { on: true, group: 0, role, channel });
        }
    }
    Some(a)
}

/// V5 service data `FDDF`: `pid:u16le | mask:u16le | fields…` in mask-bit order 15 → 1.
pub fn parse_v5(d: &[u8]) -> Option<Adv> {
    let mut a = Adv::new(AdvKind::V5, u16::from_le_bytes([*d.first()?, *d.get(1)?]));
    let mask = u16::from_le_bytes([*d.get(2)?, *d.get(3)?]);
    let mut o = 4usize;
    // (bit, width) in order. Bit 0 (reserved extension) ends the walk.
    const FIELDS: [(u8, usize); 15] = [
        (15, 1),
        (14, 2),
        (13, 2),
        (12, 2),
        (11, 6),
        (10, 1),
        (9, 2),
        (8, 1),
        (7, 2),
        (6, 1),
        (5, 3),
        (4, 3),
        (3, 2),
        (2, 5),
        (1, 2),
    ];
    for (bit, w) in FIELDS {
        if mask & (1 << bit) == 0 {
            continue;
        }
        let Some(v) = d.get(o..o + w) else { break };
        o += w;
        match bit {
            15 => a.color = Some(v[0]),
            10 => a.battery = Some(Battery::from_byte(v[0])),
            9 => a.connectable = Some(u16::from_le_bytes([v[0], v[1]]) & 0x8000 != 0),
            7 => {
                let w = u16::from_le_bytes([v[0], v[1]]);
                a.party = Some(Party {
                    on: w & 0x8000 != 0,
                    group: ((w >> 13) & 3) as u8,
                    role: ((w >> 9) & 3) as u8,
                    channel: ((w >> 7) & 3) as u8,
                });
            }
            _ => {}
        }
    }
    Some(a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_flip7() {
        let a = parse_legacy(&[0x07, 0x21, 0x01, 0x80 | (5 << 2)]).unwrap();
        assert_eq!((a.pid, a.color, a.battery_level, a.connectable), (0x2107, Some(1), Some(5), Some(true)));
        assert!(a.party.is_none());
    }

    #[test]
    fn v5_battery_and_party() {
        // PID 2168, mask: colour(15) + battery(10) + party(7).
        let mask: u16 = (1 << 15) | (1 << 10) | (1 << 7);
        let party: u16 = 0x8000 | (2 << 13) | (2 << 9) | (1 << 7);
        let [m0, m1] = mask.to_le_bytes();
        let [p0, p1] = party.to_le_bytes();
        let a = parse_v5(&[0x68, 0x21, m0, m1, 0x03, 0x9E, p0, p1]).unwrap();
        assert_eq!(a.pid, 0x2168);
        assert_eq!(a.battery, Some(Battery { percent: 30, charging: true }));
        assert_eq!(a.party, Some(Party { on: true, group: 2, role: 2, channel: 1 }));
    }
}
