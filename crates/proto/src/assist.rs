//! Auracast assistant: the speaker scans for nearby Auracast broadcasts and joins one.
//! Legacy `E7` → `E8` (one source per frame), `EC` join/leave → ACK with a result code.
//! V5 `0B80` status, `0B81` scan, `0B82` found group, `0B83` join/leave, `0B85` subgroup play.
//! From JBL ONE; not yet checked on hardware.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Broadcast {
    pub addr: [u8; 6],
    /// V5: 0 public, 1 random.
    pub addr_type: u8,
    pub name: String,
    /// Needs an access code.
    pub locked: bool,
    /// V5: offers high quality.
    pub hq: bool,
    pub subgroup: Option<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Joined,
    WrongCode,
    NeedsCode,
    Timeout,
    Failed,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Assist {
    pub scanning: bool,
    pub found: Vec<Broadcast>,
    pub joined: Option<Broadcast>,
    /// Last join attempt.
    pub outcome: Option<Outcome>,
}

impl Assist {
    fn found(&mut self, b: Broadcast) {
        match self.found.iter_mut().find(|x| x.addr == b.addr) {
            Some(x) => *x = b,
            None => self.found.push(b),
        }
    }

    pub fn get(&self, addr: &[u8; 6]) -> Option<&Broadcast> {
        self.joined.iter().chain(&self.found).find(|b| &b.addr == addr)
    }
}

// ---- legacy ----

pub const REQ: u8 = 0xE7;
pub const RET: u8 = 0xE8;
pub const CONNECT: u8 = 0xEC;

/// `E7` actions.
pub mod action {
    pub const STATUS: u8 = 0;
    pub const SCAN: u8 = 1;
    pub const STOP: u8 = 2;
}

mod key {
    pub const ADDRESS: u8 = 1;
    pub const NAME: u8 = 2;
    /// 0 none, 1 joined, 2 broadcasting.
    pub const ROLE: u8 = 3;
    pub const NEEDS_CODE: u8 = 4;
    pub const CODE: u8 = 6;
    pub const SUBGROUP: u8 = 0x20;
}

/// `E8`: `status | len | TLV…`. Status 0 none, 1 a source, 2 scan timed out.
pub fn apply_legacy(a: &mut Assist, p: &[u8]) {
    match p.first() {
        Some(0) => a.joined = None,
        Some(2) => a.scanning = false,
        Some(1) => {
            let mut b = Broadcast::default();
            let mut role = 0;
            let mut t = p.get(2..).unwrap_or_default();
            while let [k, n, rest @ ..] = t {
                let Some(v) = rest.get(..*n as usize) else { break };
                match (*k, v) {
                    (key::ADDRESS, _) => b.addr = v.try_into().unwrap_or_default(),
                    (key::NAME, _) => b.name = String::from_utf8_lossy(v).into_owned(),
                    (key::ROLE, [r, ..]) => role = *r,
                    (key::NEEDS_CODE, [x, ..]) => b.locked = *x == 1,
                    (key::SUBGROUP, [s, ..]) if b.subgroup.is_none() => b.subgroup = Some(*s),
                    _ => {}
                }
                t = &rest[*n as usize..];
            }
            match role {
                1 => {
                    a.found.retain(|x| x.addr != b.addr);
                    a.joined = Some(b);
                }
                2 => {}
                _ => a.found(b),
            }
        }
        _ => {}
    }
}

/// `EC` join payload.
pub fn join_legacy(b: &Broadcast, code: &str) -> Vec<u8> {
    let mut p = vec![1, key::ADDRESS, 6];
    p.extend_from_slice(&b.addr);
    if let Some(s) = b.subgroup {
        p.extend_from_slice(&[key::SUBGROUP, 1, s]);
    }
    if !code.is_empty() {
        p.extend_from_slice(&[key::CODE, code.len() as u8]);
        p.extend_from_slice(code.as_bytes());
    }
    p
}

/// `EC` ACK result.
pub fn legacy_outcome(r: u8) -> Outcome {
    match r {
        0 => Outcome::Joined,
        1 => Outcome::WrongCode,
        2 => Outcome::Timeout,
        _ => Outcome::Failed,
    }
}

// ---- V5 ----

/// `0B82` (also inside `0B80`): MAC 6, address type, flags (bit7 locked, bit5 HQ), name.
pub fn parse_group(v: &[u8]) -> Option<Broadcast> {
    let addr = v.get(..6)?.try_into().ok()?;
    let (&addr_type, &flags) = (v.get(6)?, v.get(7)?);
    let name = v.get(8..).unwrap_or_default();
    let name = &name[..name.iter().position(|&c| c == 0).unwrap_or(name.len())];
    let name = String::from_utf8_lossy(name).into_owned();
    Some(Broadcast { addr, addr_type, name, locked: flags & 0x80 != 0, hq: flags & 0x20 != 0, subgroup: None })
}

/// `0B80`: status (0 idle, 1 scanning, 2/3 joined, 4/5 scanning + joined), playing subgroup,
/// group (40 or 41 bytes), subgroups.
pub fn apply_info(a: &mut Assist, v: &[u8]) {
    let Some(&status) = v.first() else { return };
    a.scanning = matches!(status, 1 | 4 | 5);
    if status < 2 {
        a.joined = None;
        return;
    }
    let rest = v.get(2..).unwrap_or_default();
    let n = if rest.len() >= 41 && (rest.len() - 41) % 4 == 0 { 41 } else { 40 };
    if let Some(mut b) = rest.get(..n).and_then(parse_group) {
        b.subgroup = v.get(1).copied();
        a.found.retain(|x| x.addr != b.addr);
        a.joined = Some(b);
    }
}

pub fn apply_found(a: &mut Assist, v: &[u8]) {
    if let Some(b) = parse_group(v) {
        a.found(b);
    }
}

/// `0B83` echo: `action | address type | MAC | status`.
pub fn apply_select(a: &mut Assist, v: &[u8]) {
    a.outcome = match v.get(8) {
        Some(1) => Some(Outcome::Joined),
        Some(2) => Some(Outcome::Timeout),
        Some(3) => Some(Outcome::WrongCode),
        Some(4) => Some(Outcome::NeedsCode),
        _ => a.outcome,
    };
}

/// `0B81`: `01` start / `00` stop, timeout in seconds.
pub fn scan_v5(on: bool) -> [u8; 2] {
    [on as u8, 60]
}

/// Join or leave: `0B85` subgroup play, then `0B83` group selection, in one SET.
pub fn select_v5(join: bool, b: &Broadcast, code: &str) -> (Vec<u8>, [u8; 3]) {
    let action = match (join, code.is_empty()) {
        (false, _) => 0,
        (true, true) => 1,
        (true, false) => 2,
    };
    let mut sel = vec![action, b.addr_type];
    sel.extend_from_slice(&b.addr);
    // Status: "ignore".
    sel.push(0xFF);
    if action == 2 {
        sel.extend(code.bytes().take(32));
    }
    (sel, [join as u8, b.subgroup.unwrap_or(0), b.hq as u8])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_sources() {
        let mut a = Assist::default();
        let mut p = vec![1, 0, key::ADDRESS, 6, 1, 2, 3, 4, 5, 6, key::NAME, 2, b'T', b'V', key::NEEDS_CODE, 1, 1];
        p.extend_from_slice(&[key::SUBGROUP, 1, 0]);
        p[1] = (p.len() - 2) as u8;
        apply_legacy(&mut a, &p);
        let b = &a.found[0];
        assert_eq!((b.name.as_str(), b.locked, b.subgroup), ("TV", true, Some(0)));
        let j = join_legacy(b, "1234");
        assert_eq!(j, [1, 1, 6, 1, 2, 3, 4, 5, 6, 0x20, 1, 0, 6, 4, b'1', b'2', b'3', b'4']);
        // Joined: role 1.
        p.extend_from_slice(&[key::ROLE, 1, 1]);
        apply_legacy(&mut a, &p);
        assert!(a.found.is_empty() && a.joined.is_some());
        apply_legacy(&mut a, &[0, 0]);
        assert!(a.joined.is_none());
    }

    #[test]
    fn v5_groups() {
        let mut g = vec![1, 2, 3, 4, 5, 6, 0, 0xA0];
        g.extend_from_slice(b"Living room\0\0");
        let mut a = Assist::default();
        apply_found(&mut a, &g);
        let b = a.found[0].clone();
        assert_eq!((b.name.as_str(), b.locked, b.hq), ("Living room", true, true));
        let (sel, play) = select_v5(true, &b, "0000");
        assert_eq!(&sel[..9], &[2, 0, 1, 2, 3, 4, 5, 6, 0xFF]);
        assert_eq!(play, [1, 0, 1]);
        // Status 3 = joined and playing; group padded to 40 bytes.
        let mut info = vec![3, 0];
        g.resize(40, 0);
        info.extend_from_slice(&g);
        apply_info(&mut a, &info);
        assert_eq!(a.joined.as_ref().map(|b| b.addr), Some([1, 2, 3, 4, 5, 6]));
        assert!(a.found.is_empty() && !a.scanning);
        apply_select(&mut a, &[2, 0, 1, 2, 3, 4, 5, 6, 3]);
        assert_eq!(a.outcome, Some(Outcome::WrongCode));
    }
}
