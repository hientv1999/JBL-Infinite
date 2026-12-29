//! V5 paired source devices (phones, computers): `0BA3` list, `0BA4` connect / disconnect / forget.
//! Encoding per JBL ONE (its Auracast assistant screen). Not yet checked on hardware.

use alloc::string::String;
use alloc::vec::Vec;

/// `0BA4` operations.
pub mod op {
    pub const DISCONNECT: u8 = 0;
    pub const CONNECT: u8 = 1;
    pub const FORGET: u8 = 2;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paired {
    /// Display order.
    pub mac: [u8; 6],
    pub name: String,
    pub connected: bool,
    /// The current audio source.
    pub active: bool,
}

/// One item: MAC 6 (display order) | name 32 (UTF-8, NUL-padded) | flags (bit7 connected, bit6 active).
const ITEM: usize = 39;

pub fn parse(v: &[u8]) -> Vec<Paired> {
    v.as_chunks::<ITEM>()
        .0
        .iter()
        .map(|b| {
            let name = &b[6..38];
            let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
            Paired {
                mac: b[..6].try_into().unwrap(),
                name: String::from_utf8_lossy(&name[..end]).into_owned(),
                connected: b[38] & 0x80 != 0,
                active: b[38] & 0x40 != 0,
            }
        })
        .collect()
}

/// `0BA4` value.
pub fn operate(mac: [u8; 6], op: u8) -> [u8; 7] {
    let mut v = [op; 7];
    v[..6].copy_from_slice(&mac);
    v
}

/// The list as it will be once `op` on `mac` succeeds; connecting is left to the next read.
pub fn after(list: &[Paired], mac: [u8; 6], op: u8) -> Vec<Paired> {
    let mut l: Vec<Paired> = list.iter().filter(|p| !(op == op::FORGET && p.mac == mac)).cloned().collect();
    if op == op::DISCONNECT {
        for p in l.iter_mut().filter(|p| p.mac == mac) {
            p.connected = false;
            p.active = false;
        }
    }
    l
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn list_and_ops() {
        let mut v = vec![1, 2, 3, 4, 5, 6];
        v.extend(b"iPhone");
        v.resize(38, 0);
        v.push(0xC0);
        v.extend([9, 9, 9, 9, 9, 9]);
        v.resize(38 + 39, 0);
        v.push(0);
        v.push(0xFF); // trailing partial item: ignored
        let l = parse(&v);
        assert_eq!(l.len(), 2);
        assert_eq!(
            (l[0].mac, l[0].name.as_str(), l[0].connected, l[0].active),
            ([1, 2, 3, 4, 5, 6], "iPhone", true, true)
        );
        assert_eq!((l[1].name.as_str(), l[1].connected), ("", false));
        assert_eq!(operate([1, 2, 3, 4, 5, 6], op::FORGET), [1, 2, 3, 4, 5, 6, 2]);
        let d = after(&l, [1, 2, 3, 4, 5, 6], op::DISCONNECT);
        assert!(!d[0].connected && !d[0].active);
        assert_eq!(after(&l, [1, 2, 3, 4, 5, 6], op::FORGET).len(), 1);
    }
}
