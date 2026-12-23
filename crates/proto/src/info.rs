//! Legacy device-info tokens (`12` payload: `dev_index | token | value …`).

use alloc::string::String;
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
}

impl Battery {
    /// bit7 = charging, bits0–6 = percent.
    pub const fn from_byte(b: u8) -> Self {
        Self { percent: b & 0x7F, charging: b & 0x80 != 0 }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Token {
    Name(String),
    Serial(String),
    Pid(u16),
    Color(u8),
    Battery(Battery),
    LinkedDevices(u8),
    Channel(u8),
    AudioSource(u8),
    Mac([u8; 6]),
    AuracastSupport(bool),
    Firmware(String),
    Other(u8, Vec<u8>),
}

/// Fixed widths, so several tokens packed in one frame can be walked (Charge 4).
const fn width(token: u8) -> Option<usize> {
    Some(match token {
        0x42 | 0x4A => 2,
        0x43 | 0x44 | 0x45 | 0x46 | 0x47 | 0x49 | 0x4C | 0x4F | 0x51 | 0x53 => 1,
        0x4D | 0x50 => 4,
        0x48 => 6,
        _ => return None,
    })
}

/// Parses a `12` payload. Returns the device index (0 = this speaker) and its tokens.
/// A token of unknown width takes the rest of the payload.
pub fn parse(payload: &[u8]) -> Option<(u8, Vec<Token>)> {
    let (&dev, mut rest) = payload.split_first()?;
    let mut out = Vec::new();
    while let Some((&t, r)) = rest.split_first() {
        rest = r;
        if t & 0x80 != 0 {
            let Some((&n, r)) = rest.split_first() else { break };
            let n = (n as usize).min(r.len());
            let s = String::from_utf8_lossy(&r[..n]).into_owned();
            out.push(match t {
                0xC1 => Token::Name(s),
                0xC2 => Token::Serial(s),
                _ => Token::Other(t, r[..n].into()),
            });
            rest = &r[n..];
            continue;
        }
        let n = width(t).filter(|&n| n <= rest.len()).unwrap_or(rest.len());
        let v = &rest[..n];
        rest = &rest[n..];
        out.push(match (t, v) {
            (0x42, [a, b]) => Token::Pid(u16::from_be_bytes([*a, *b])),
            (0x43, [c]) => Token::Color(*c),
            (0x44, [b]) => Token::Battery(Battery::from_byte(*b)),
            (0x45, [n]) => Token::LinkedDevices(*n),
            (0x46, [c]) => Token::Channel(*c),
            (0x47, [s]) => Token::AudioSource(*s),
            (0x48, m) if m.len() == 6 => Token::Mac(m.try_into().unwrap()),
            (0x4C, [s]) => Token::AuracastSupport(*s != 0),
            (0x4D, v) if !v.is_empty() => Token::Firmware(version(v)),
            _ => Token::Other(t, v.into()),
        });
    }
    Some((dev, out))
}

/// `00 07 02 00` → "0.7.2.0". ASCII digits (Go 4: `30 37 34 31`) → "0.7.4.1".
pub fn version(bytes: &[u8]) -> String {
    use core::fmt::Write;
    let ascii = bytes.iter().all(u8::is_ascii_digit);
    let mut s = String::new();
    for (i, b) in bytes.iter().enumerate() {
        if i > 0 {
            s.push('.');
        }
        if ascii {
            s.push(*b as char);
        } else {
            let _ = write!(s, "{b}");
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn flip7_tokens() {
        // Seen on a Flip 7: one token per frame.
        let name = [0x00, 0xC1, 0x05, b'F', b'l', b'i', b'p', b'7'];
        assert_eq!(parse(&name).unwrap().1, vec![Token::Name("Flip7".into())]);
        assert_eq!(parse(&[0, 0x42, 0x21, 0x07]).unwrap().1, vec![Token::Pid(0x2107)]);
        assert_eq!(parse(&[0, 0x44, 0x8A]).unwrap().1, vec![Token::Battery(Battery { percent: 10, charging: true })]);
        assert_eq!(parse(&[0, 0x4D, 0, 7, 2, 0]).unwrap().1, vec![Token::Firmware("0.7.2.0".into())]);
    }

    #[test]
    fn packed_tokens() {
        let p = [0, 0x44, 0x1E, 0x46, 0x01, 0x42, 0x1F, 0x17];
        let (_, t) = parse(&p).unwrap();
        assert_eq!(
            t,
            vec![Token::Battery(Battery { percent: 30, charging: false }), Token::Channel(1), Token::Pid(0x1F17)]
        );
    }

    #[test]
    fn ascii_version() {
        assert_eq!(version(b"0741"), "0.7.4.1");
    }
}
