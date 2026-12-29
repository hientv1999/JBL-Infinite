//! V5 packets (JBL Portable "Protocol 4"):
//! `identifier:u16le | command:u16le | count:u8 | index:u8 | len:u16le | payload`.

use alloc::vec::Vec;

pub const DIRECT: u16 = 0xDD00;
/// Relayed to the stereo partner.
pub const FORWARD: u16 = 0xDD01;
pub const SUBWOOFER: u16 = 0xDD02;

pub const GET: u16 = 0x0001;
pub const SET: u16 = 0x0002;
pub const NOTIFY: u16 = 0x0003;
pub const TO_DEVICE: u16 = 0x0004;

const HDR: usize = 8;

/// Feature IDs (`V5DevInfoFeatID`).
pub mod feat {
    pub const HEARTBEAT: u16 = 0x0002;
    pub const PRODUCT_ID: u16 = 0x0004;
    pub const COLOR_ID: u16 = 0x0005;
    pub const DEVICE_NAME: u16 = 0x0006;
    pub const SERIAL: u16 = 0x0008;
    pub const MAC: u16 = 0x000A;
    pub const FIRMWARE: u16 = 0x000C;
    pub const BATTERY: u16 = 0x000D;
    pub const BATTERY_RIGHT: u16 = 0x000E;
    pub const FACTORY_RESET: u16 = 0x000F;
    /// u16le delay in seconds.
    pub const POWER_OFF: u16 = 0x0011;
    pub const AUTO_POWER_OFF: u16 = 0x0012;
    pub const AUTO_STANDBY: u16 = 0x0013;
    pub const POWER_STATUS: u16 = 0x0045;
    pub const POWER_ON: u16 = 0x004F;
    /// Stay reachable over BLE when off, so an app can turn it on.
    pub const REMOTE_POWER: u16 = 0x0056;
    /// Auracast assistant; see [`crate::assist`].
    pub const ASSIST_INFO: u16 = 0x0B80;
    pub const ASSIST_SCAN: u16 = 0x0B81;
    pub const ASSIST_GROUP: u16 = 0x0B82;
    pub const ASSIST_SELECT: u16 = 0x0B83;
    pub const ASSIST_PLAY: u16 = 0x0B85;
    pub const PAIRING_MODE: u16 = 0x0BA5;
    pub const FEEDBACK_TONE: u16 = 0x0C40;
    pub const SLEEP: u16 = 0x0CB1;
    pub const SLEEP_LEFT: u16 = 0x0CB3;
    pub const BASS_LIGHT: u16 = 0x0D45;
    pub const SUNSET: u16 = 0x0D61;
    pub const CHARGING_LIGHT: u16 = 0x0D62;
    pub const SMART_EQ: u16 = 0x0E80;
    pub const EQ_QUERY: u16 = 0x0E01;
    pub const EQ_INFO: u16 = 0x0E02;
    pub const EQ_PORTABLE_INFO: u16 = 0x0E7E;
    pub const EQ_PORTABLE_SET: u16 = 0x0E7F;
    pub const TOTAL_PLAYBACK: u16 = 0x1008;
    pub const LIGHT_STATUS: u16 = 0x0D00;
    pub const LIGHT_SHOW: u16 = 0x0D40;
    pub const LIGHT_BRIGHTNESS: u16 = 0x0D41;
    pub const LIGHT_TEMPERATURE: u16 = 0x0D42;
    pub const LIGHT_PRESET: u16 = 0x0D46;
    pub const LIGHT_COLOR: u16 = 0x0D80;
    /// Paired source devices; see [`crate::paired`].
    pub const PAIRED_DEVICES: u16 = 0x0BA3;
    pub const PAIRED_OPERATE: u16 = 0x0BA4;
    pub const AURACAST_MODE: u16 = 0x2004;
    pub const AURACAST_QUALITY: u16 = 0x2005;
    pub const PLAYTIME_BOOST: u16 = 0x2006;
    pub const BASS_BOOST: u16 = 0x2009;
    pub const IDENTIFY: u16 = 0x2011;
    pub const PARTY_STATUS: u16 = 0x2C00;
    pub const PARTY_GROUP_TYPE: u16 = 0x2C01;
    pub const PARTY_CONNECTION: u16 = 0x2C02;
    pub const PARTY_ROLE: u16 = 0x2C03;
    pub const PARTY_CHANNEL: u16 = 0x2C04;
    pub const PARTY_GROUP_NAME: u16 = 0x2C05;
    pub const PARTY_GROUP_ID: u16 = 0x2C06;
    /// `01` create, `00` remove.
    pub const PARTY_GROUP_ACTION: u16 = 0x2C07;
    pub const PARTY_PARTNER_MAC: u16 = 0x2C81;
    pub const AUDIO_OPERATION: u16 = 0x2D40;
    pub const AUDIO_MUTE: u16 = 0x2D41;
    pub const AUDIO_VOLUME: u16 = 0x2D42;
    pub const SONG: u16 = 0x2D43;
    pub const ARTIST: u16 = 0x2D44;
    pub const AUDIO_PLAYING: u16 = 0x2D49;
}

/// Reply status: bit15 = failure, bits14–8 category, bits7–0 error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status(pub u16);

impl Status {
    pub const fn ok(self) -> bool {
        self.0 & 0x8000 == 0
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub ident: u16,
    pub cmd: u16,
    pub payload: Vec<u8>,
}

impl Message {
    pub fn status(&self) -> Option<Status> {
        self.payload.get(..2).map(|b| Status(u16::from_le_bytes([b[0], b[1]])))
    }

    /// Feature entries after the status word (GET replies and notifications).
    pub fn features(&self) -> Features<'_> {
        Features(self.payload.get(2..).unwrap_or(&[]))
    }
}

/// Iterates `feature:u16le | len:u16le | value`.
pub struct Features<'a>(pub &'a [u8]);

impl<'a> Iterator for Features<'a> {
    type Item = (u16, &'a [u8]);
    fn next(&mut self) -> Option<Self::Item> {
        let b = self.0;
        if b.len() < 4 {
            return None;
        }
        let id = u16::from_le_bytes([b[0], b[1]]);
        let n = u16::from_le_bytes([b[2], b[3]]) as usize;
        let v = b.get(4..4 + n)?;
        self.0 = &b[4 + n..];
        Some((id, v))
    }
}

/// GET payload: feature IDs.
pub fn get(ids: &[u16]) -> Vec<u8> {
    ids.iter().flat_map(|id| id.to_le_bytes()).collect()
}

/// SET / TO_DEVICE payload: `{feature len value}…`.
pub fn set(items: &[(u16, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for (id, v) in items {
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(&(v.len() as u16).to_le_bytes());
        out.extend_from_slice(v);
    }
    out
}

/// Splits a message into packets of at most `max_write` bytes.
pub fn packets(ident: u16, cmd: u16, payload: &[u8], max_write: usize) -> Vec<Vec<u8>> {
    let chunk = max_write.saturating_sub(HDR).max(1);
    let n = payload.len().div_ceil(chunk).max(1);
    (0..n)
        .map(|i| {
            let part = payload.get(i * chunk..((i + 1) * chunk).min(payload.len())).unwrap_or(&[]);
            let mut p = Vec::with_capacity(HDR + part.len());
            p.extend_from_slice(&ident.to_le_bytes());
            p.extend_from_slice(&cmd.to_le_bytes());
            p.extend_from_slice(&[n as u8, i as u8]);
            p.extend_from_slice(&(part.len() as u16).to_le_bytes());
            p.extend_from_slice(part);
            p
        })
        .collect()
}

/// Whether a notification is a V5 packet rather than a legacy frame.
pub fn is_packet(b: &[u8]) -> bool {
    b.len() >= HDR && b[1] == 0xDD && b[0] <= 0x02
}

/// Joins multi-packet messages.
#[derive(Default)]
pub struct Reassembler {
    payload: Vec<u8>,
    next: u8,
}

impl Reassembler {
    pub fn feed(&mut self, b: &[u8]) -> Option<Message> {
        if !is_packet(b) {
            return None;
        }
        let ident = u16::from_le_bytes([b[0], b[1]]);
        let cmd = u16::from_le_bytes([b[2], b[3]]);
        let (count, index) = (b[4].max(1), b[5]);
        let len = u16::from_le_bytes([b[6], b[7]]) as usize;
        let part = &b[HDR..(HDR + len).min(b.len())];
        if index == 0 {
            self.payload.clear();
        } else if index != self.next {
            self.payload.clear();
            self.next = 0;
            return None;
        }
        self.payload.extend_from_slice(part);
        self.next = index + 1;
        if self.next < count {
            return None;
        }
        self.next = 0;
        Some(Message { ident, cmd, payload: core::mem::take(&mut self.payload) })
    }
}

/// Auto standby / power-off value: bit15 on, bits0–14 seconds.
pub fn timer_value(on: bool, secs: u16) -> [u8; 2] {
    let v = if on { 0x8000 | (secs & 0x7FFF) } else { 0x7FFF };
    v.to_le_bytes()
}

pub fn parse_timer(v: &[u8]) -> Option<(bool, u16)> {
    let w = u16::from_le_bytes(v.get(..2)?.try_into().ok()?);
    Some((w & 0x8000 != 0, w & 0x7FFF))
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn split_and_join() {
        let payload: Vec<u8> = (0..30).collect();
        let pk = packets(DIRECT, SET, &payload, 20);
        assert_eq!(pk.len(), 3);
        assert_eq!(&pk[0][..8], &[0x00, 0xDD, 0x02, 0x00, 3, 0, 12, 0]);
        let mut r = Reassembler::default();
        assert!(r.feed(&pk[0]).is_none() && r.feed(&pk[1]).is_none());
        let m = r.feed(&pk[2]).unwrap();
        assert_eq!((m.ident, m.cmd, m.payload), (DIRECT, SET, payload));
    }

    #[test]
    fn get_reply_features() {
        let m =
            Message { ident: DIRECT, cmd: GET, payload: vec![0, 0, 0x0D, 0, 1, 0, 0x9E, 0x06, 0x20, 2, 0, b'G', b'o'] };
        assert!(m.status().unwrap().ok());
        let f: Vec<_> = m.features().collect();
        assert_eq!(f, vec![(feat::BATTERY, &[0x9E][..]), (0x2006, &b"Go"[..])]);
    }

    #[test]
    fn timers() {
        assert_eq!(timer_value(true, 1800), [0x08, 0x87]);
        assert_eq!(timer_value(false, 5), [0xFF, 0x7F]);
        assert_eq!(parse_timer(&[0x08, 0x87]), Some((true, 1800)));
    }
}
