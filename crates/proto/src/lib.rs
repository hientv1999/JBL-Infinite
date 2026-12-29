//! JBL portable speaker BLE protocol, as a pure state machine: bytes in, state and bytes out.
//! No I/O and no dependencies. See `docs/PROTOCOL.md`.

#![no_std]
extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod adv;
pub mod assist;
mod catalog;
pub mod eq;
pub mod frame;
pub mod info;
pub mod legacy;
pub mod light;
pub mod model;
pub mod paired;
pub mod session;
pub mod stereo;
pub mod v5;

pub use catalog::MODELS;
pub use model::{EqKind, Family, Model, Proto, feat, lookup};
pub use session::{Action, Commit, Incoming, Match, Reply, Request, Session, State};

/// Control service and characteristics.
pub mod gatt {
    pub const SERVICE: u128 = 0x65786365_6C70_6F69_6E74_2E636F6D0000;
    /// Speaker → app notifications.
    pub const NOTIFY: u128 = 0x65786365_6C70_6F69_6E74_2E636F6D0001;
    /// App → speaker writes.
    pub const WRITE: u128 = 0x65786365_6C70_6F69_6E74_2E636F6D0002;
    /// Bluetooth SIG company ID for Harman.
    pub const COMPANY_HARMAN: u16 = 0x0057;
    /// 16-bit service-data UUID of V5 advertisements.
    pub const SVC_DATA_V5: u16 = 0xFDDF;
}
