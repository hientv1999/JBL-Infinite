//! Legacy frames: `AA | cmd | len:u8 | payload`, or `AA | cmd | len:u16be | payload` for long commands.
//! No checksum, no sequence number.

use alloc::vec::Vec;

pub const SOF: u8 = 0xAA;

/// Commands whose length field is 2 bytes big-endian (advanced EQ, BR/EDR analytics, LED packages).
pub const fn is_long(cmd: u8) -> bool {
    matches!(cmd, 0x92 | 0x94 | 0x96 | 0x97 | 0x98 | 0x99)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub cmd: u8,
    pub payload: Vec<u8>,
}

impl Frame {
    pub fn new(cmd: u8, payload: impl Into<Vec<u8>>) -> Self {
        Self { cmd, payload: payload.into() }
    }

    pub fn encode(&self) -> Vec<u8> {
        let n = self.payload.len();
        let mut out = Vec::with_capacity(n + 4);
        out.extend_from_slice(&[SOF, self.cmd]);
        if is_long(self.cmd) {
            out.extend_from_slice(&(n as u16).to_be_bytes());
        } else {
            out.push(n as u8);
        }
        out.extend_from_slice(&self.payload);
        out
    }
}

/// Reassembles frames split across notifications, and splits several frames packed into one.
#[derive(Default)]
pub struct FrameDecoder {
    buf: Vec<u8>,
}

impl FrameDecoder {
    /// Feeds one notification. A notification over 127 bytes that starts a frame is long-form
    /// whatever its command (the official app's rule).
    pub fn feed(&mut self, data: &[u8], out: &mut Vec<Frame>) {
        let starts = self.buf.is_empty() && data.first() == Some(&SOF);
        let force_long = starts && data.len() > 127;
        self.buf.extend_from_slice(data);
        let mut first = true;
        loop {
            let Some(start) = self.buf.iter().position(|&b| b == SOF) else {
                self.buf.clear();
                return;
            };
            self.buf.drain(..start);
            if self.buf.len() < 3 {
                return;
            }
            let long = is_long(self.buf[1]) || (first && force_long);
            let hdr = if long { 4 } else { 3 };
            if self.buf.len() < hdr {
                return;
            }
            let mut len =
                if long { u16::from_be_bytes([self.buf[2], self.buf[3]]) as usize } else { self.buf[2] as usize };
            // Flip 7 fw 0.7.6.0 sends `A6` with length 0 and the payload after it: a zero-length
            // first frame followed by non-frame bytes owns the rest of the notification.
            if first && starts && !long && len == 0 && self.buf.get(3).is_some_and(|&b| b != SOF) {
                len = self.buf.len() - hdr;
            }
            if self.buf.len() < hdr + len {
                return;
            }
            out.push(Frame::new(self.buf[1], &self.buf[hdr..hdr + len]));
            self.buf.drain(..hdr + len);
            first = false;
        }
    }

    pub fn reset(&mut self) {
        self.buf.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn encodes_short_and_long() {
        assert_eq!(Frame::new(0x11, []).encode(), [0xAA, 0x11, 0x00]);
        assert_eq!(Frame::new(0x98, [0x00]).encode(), [0xAA, 0x98, 0x00, 0x01, 0x00]);
    }

    #[test]
    fn reassembles_split_and_packed() {
        let mut d = FrameDecoder::default();
        let mut out = vec![];
        // Charge 5 simple-EQ reply arrived split in two notifications.
        d.feed(&[0xAA, 0x6D, 0x04, 0x02, 0x01], &mut out);
        assert!(out.is_empty());
        d.feed(&[0x01, 0x03, 0xAA, 0x00, 0x02, 0x6E, 0x00], &mut out);
        assert_eq!(out, [Frame::new(0x6D, [2, 1, 1, 3]), Frame::new(0x00, [0x6E, 0])]);
    }

    #[test]
    fn zero_length_with_payload() {
        let mut d = FrameDecoder::default();
        let mut out = vec![];
        // Flip 7 reply to `A8 01 02 03`: play/pause 1, skip 1, volume 15.
        d.feed(&[0xAA, 0xA6, 0x00, 1, 1, 1, 2, 1, 1, 3, 1, 0x0F], &mut out);
        d.feed(&[0xAA, 0xA6, 0x00], &mut out);
        d.feed(&[0xAA, 0x66, 0x01, 0x01], &mut out);
        assert_eq!(
            out,
            [Frame::new(0xA6, [1, 1, 1, 2, 1, 1, 3, 1, 0x0F]), Frame::new(0xA6, []), Frame::new(0x66, [1])]
        );
    }

    #[test]
    fn long_reply_by_command() {
        let mut d = FrameDecoder::default();
        let mut out = vec![];
        d.feed(&[0xAA, 0x99, 0x00, 0x02, 0x06, 0xC2], &mut out);
        assert_eq!(out, [Frame::new(0x99, [0x06, 0xC2])]);
    }
}
