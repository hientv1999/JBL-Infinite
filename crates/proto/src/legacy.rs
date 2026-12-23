//! Legacy opcodes (`PacketFormat`).

pub const DEV_ACK: u8 = 0x00;
pub const REQ_DEV_INFO: u8 = 0x11;
pub const RET_DEV_INFO: u8 = 0x12;
pub const REQ_DEV_INFO_TOKEN: u8 = 0x13;
pub const SET_DEV_INFO: u8 = 0x15;
pub const ROLE_INFO: u8 = 0x16;
pub const ROLE_CHECK: u8 = 0x17;
pub const IDENTIFY: u8 = 0x31;
pub const REQ_VER: u8 = 0x41;
pub const RET_VER: u8 = 0x42;
pub const EQ_CHANGED: u8 = 0x64;
pub const REQ_FEEDBACK: u8 = 0x65;
pub const RET_FEEDBACK: u8 = 0x66;
pub const SET_FEEDBACK: u8 = 0x67;
pub const SET_LINK_MODE: u8 = 0x6A;
pub const RET_LINK_MODE: u8 = 0x6B;
pub const REQ_SIMPLE_EQ: u8 = 0x6C;
pub const RET_SIMPLE_EQ: u8 = 0x6D;
pub const SET_SIMPLE_EQ: u8 = 0x6E;
pub const REQ_SERIAL: u8 = 0x7A;
pub const RET_SERIAL: u8 = 0x7B;
pub const SET_ADV_EQ: u8 = 0x97;
pub const REQ_ADV_EQ: u8 = 0x98;
pub const RET_ADV_EQ: u8 = 0x99;
pub const REQ_USAGE: u8 = 0x9D;
pub const RET_USAGE: u8 = 0x9E;
pub const RET_GROUP: u8 = 0xA2;
pub const RET_PLAYER: u8 = 0xA6;
pub const SET_PLAYER: u8 = 0xA7;
pub const REQ_PLAYER: u8 = 0xA8;
pub const SET_SQ: u8 = 0xAF;
pub const RET_SQ: u8 = 0xB0;
pub const REQ_BOOST: u8 = 0xB1;
pub const SET_BOOST: u8 = 0xB2;
pub const RET_BOOST: u8 = 0xB3;
pub const UNSUPPORTED: u8 = 0xEE;

/// Player setting IDs for `A7`/`A6`.
pub mod player {
    pub const PLAY_PAUSE: u8 = 1;
    pub const SKIP: u8 = 2;
    pub const VOLUME: u8 = 3;
}

/// Link modes for `6A`.
pub mod link {
    pub const OFF: u8 = 0;
    pub const PARTYBOOST: u8 = 1;
    pub const AURACAST: u8 = 2;
}

/// Usage IDs in `9E` (minutes, u32be).
pub mod usage {
    pub const POWER_ON: u8 = 0x0B;
    pub const PLAYBACK: u8 = 0x0C;
}
