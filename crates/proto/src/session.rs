//! One speaker's protocol session: high-level actions → requests, notifications → state.
//! The I/O layer sends one request at a time and uses [`Match`] to find its reply.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::assist::{self, Assist};
use crate::eq::{self, EqState, cat};
use crate::frame::{Frame, FrameDecoder};
use crate::info::{self, Battery, Token};
use crate::legacy as op;
use crate::light::{self, Kit, Light};
use crate::model::{EqKind, Model, Proto, feat, legacy_player_control, lookup};
use crate::paired::{self, Paired};
use crate::stereo::{self, Join, Stereo};
use crate::v5;

/// Capabilities the speaker can turn out not to have.
pub mod cap {
    pub const FEEDBACK: u16 = 1 << 0;
    pub const BOOST: u16 = 1 << 1;
    pub const EQ: u16 = 1 << 2;
    pub const PLAYER: u16 = 1 << 3;
    pub const USAGE: u16 = 1 << 4;
    pub const SERIAL: u16 = 1 << 5;
    pub const LINK: u16 = 1 << 6;
    pub const QUALITY: u16 = 1 << 7;
    pub const STANDBY: u16 = 1 << 8;
    pub const POWER_OFF: u16 = 1 << 9;
    pub const SOURCE: u16 = 1 << 10;
    pub const PAIRED: u16 = 1 << 11;
    pub const STEREO: u16 = 1 << 12;
    pub const ASSIST: u16 = 1 << 13;
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub pid: Option<u16>,
    pub name: Option<String>,
    pub serial: Option<String>,
    pub firmware: Option<String>,
    pub color: Option<u8>,
    pub battery: Option<Battery>,
    /// 0 none, 1 left, 2 right.
    pub channel: Option<u8>,
    /// 0 none, 1 Bluetooth, 2 AUX, 3 receiver, 4 FM, 5 DAB.
    pub audio_source: Option<u8>,
    pub mac: Option<[u8; 6]>,
    /// Linked source devices.
    pub linked: Option<u8>,
    pub auracast_support: Option<bool>,
    pub feedback: Option<bool>,
    pub playtime_boost: Option<bool>,
    pub auracast_quality: Option<bool>,
    pub eq: Option<EqState>,
    pub volume: Option<u8>,
    pub playing: Option<bool>,
    /// Party/stereo role: 0 normal, 1 primary, 2 secondary, 3 standby (legacy numbering).
    pub role: Option<u8>,
    pub auto_standby: Option<(bool, u16)>,
    pub auto_power_off: Option<(bool, u16)>,
    /// Minutes powered on, minutes playing.
    pub usage: Option<(u32, u32)>,
    pub light: Light,
    /// Paired source devices (V5).
    pub paired: Option<Vec<Paired>>,
    pub stereo: Option<Stereo>,
    /// Auracast assistant; `None` until the speaker answers.
    pub assist: Option<Assist>,
    // V5 only, each `None` until reported.
    /// 0 off, 1 deep, 2 punchy.
    pub bass_boost: Option<u8>,
    pub smart_eq: Option<bool>,
    /// Sleep timer: on, seconds.
    pub sleep: Option<(bool, u32)>,
    pub sleep_left: Option<u32>,
    /// Discoverable for a new phone.
    pub pairing: Option<bool>,
    pub song: Option<String>,
    pub artist: Option<String>,
    /// Off = standby, still reachable (remote power on).
    pub power: Option<bool>,
    pub remote_power: Option<bool>,
    pub charging_light: Option<bool>,
    pub bass_light: Option<bool>,
    /// Sunset mode (lights fade out): on, duration in seconds.
    pub sunset: Option<(bool, u16)>,
    /// [`cap`] bits the speaker rejected.
    pub unsupported: u16,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Refresh,
    /// Battery only; cheap enough to poll.
    Battery,
    ReadEq,
    Rename(String),
    Identify,
    Feedback(bool),
    PlaytimeBoost(bool),
    AuracastQuality(bool),
    /// A preset category from [`eq::cat`].
    EqPreset(u8),
    /// Custom gains, one per band.
    EqCustom(Vec<f32>),
    /// Player status (playing, volume, audio source); cheap enough to poll.
    ReadPlayer,
    /// Info that changes while connected (source, linked devices, usage), for when a UI opens.
    ReadInfo,
    /// Power-on and playing time; cheap enough to poll each minute.
    ReadUsage,
    Volume(u8),
    Play(bool),
    Next,
    Prev,
    /// [`op::link`] mode.
    LinkMode(u8),
    AutoStandby(bool, u16),
    AutoPowerOff(bool, u16),
    LightOn(bool),
    /// A [`light::effect`] ID.
    LightEffect(u8),
    /// 0–100.
    LightBrightness(u8),
    /// 0–100.
    LightTemperature(u8),
    /// Palette 1–4.
    LightPreset(u8),
    /// Colour cycle, RGB.
    LightColor(bool, [u8; 3]),
    /// A [`paired::op`] on the paired device with this MAC.
    PairedDevice([u8; 6], u8),
    /// Bluetooth address only (a stereo partner's).
    ReadMac,
    /// 0 off, 1 deep, 2 punchy.
    BassBoost(u8),
    SmartEq(bool),
    /// Sleep timer in seconds; 0 = off.
    Sleep(u32),
    /// Discoverable for a new phone.
    PairingMode,
    PowerOff,
    PowerOn,
    RemotePower(bool),
    FactoryReset,
    ChargingLight(bool),
    BassLight(bool),
    /// Sunset mode in seconds; 0 = off.
    Sunset(u16),
    /// [`stereo::LEFT`] / [`stereo::RIGHT`]; the partner follows.
    StereoChannel(u8),
    StereoGroup(Join),
    StereoUngroup,
    BroadcastScan(bool),
    /// Join the found broadcast with this address; access code, empty if none.
    BroadcastJoin([u8; 6], String),
    BroadcastLeave,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Match {
    None,
    /// A frame with one of `replies`, or an ACK / `EE` echoing `cmd`.
    Legacy {
        cmd: u8,
        replies: &'static [u8],
    },
    V5 {
        cmd: u16,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Incoming {
    Legacy(Frame),
    V5(v5::Message),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    Ok,
    Rejected,
}

impl Match {
    pub fn check(&self, i: &Incoming) -> Option<Reply> {
        match (self, i) {
            (Match::Legacy { cmd, replies }, Incoming::Legacy(f)) => {
                if replies.contains(&f.cmd) {
                    return Some(Reply::Ok);
                }
                match (f.cmd, f.payload.as_slice()) {
                    (op::DEV_ACK, [c, s, ..]) if c == cmd => Some(if *s == 0 { Reply::Ok } else { Reply::Rejected }),
                    (op::UNSUPPORTED, [c, ..]) if c == cmd => Some(Reply::Rejected),
                    _ => None,
                }
            }
            (Match::V5 { cmd }, Incoming::V5(m)) if m.cmd == *cmd => {
                Some(if m.status().is_some_and(v5::Status::ok) { Reply::Ok } else { Reply::Rejected })
            }
            _ => None,
        }
    }
}

/// State change to apply once a request succeeds, when the reply doesn't carry the value.
#[derive(Clone, Debug, PartialEq)]
pub enum Commit {
    None,
    Name(String),
    Feedback(bool),
    Boost(bool),
    Volume(u8),
    Playing(bool),
    Eq(EqState),
    AutoStandby(bool, u16),
    AutoPowerOff(bool, u16),
    Light(Light),
    Paired(Vec<Paired>),
    Channel(u8),
    Unpaired,
    /// Scan started (found list cleared) or stopped.
    Scan(bool),
    Joining,
    Left,
    BassBoost(u8),
    SmartEq(bool),
    Sleep(bool, u32),
    Pairing,
    Power(bool),
    RemotePower(bool),
    ChargingLight(bool),
    BassLight(bool),
    Sunset(bool, u16),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub writes: Vec<Vec<u8>>,
    pub expect: Match,
    pub timeout_ms: u32,
    /// [`cap`] bit to mark unsupported if rejected (0 = none).
    pub cap: u16,
    pub commit: Commit,
    /// Quiet time to wait after the reply for trailing frames (info bursts).
    pub settle_ms: u32,
    /// Sent instead if this one is rejected (V5 grouped GET → one GET per feature).
    pub fallback: Vec<Request>,
}

/// What a notification produced.
#[derive(Default)]
pub struct Fed {
    pub changed: bool,
    /// Must be written back right away (V5 heartbeat answers).
    pub write_back: Vec<Vec<u8>>,
    pub follow_up: Option<Action>,
}

pub struct Session {
    pub proto: Proto,
    pub model: Option<&'static Model>,
    pub state: State,
    /// Largest single ATT write; V5 messages are split to fit.
    pub max_write: usize,
    frames: FrameDecoder,
    v5: v5::Reassembler,
}

/// Name limit: 16 characters, as JBL ONE cuts it (sent as UTF-8, so up to 64 bytes).
const NAME_MAX_CHARS: usize = 16;

fn trunc_name(s: &str) -> String {
    s.chars().take(NAME_MAX_CHARS).collect()
}

const LEGACY_TIMEOUT: u32 = 1500;

/// V5 features read on refresh and when a UI opens; each shows only once reported.
const V5_EXTRAS: [u16; 18] = {
    use v5::feat as f;
    [
        f::BASS_BOOST,
        f::SMART_EQ,
        f::SLEEP,
        f::SLEEP_LEFT,
        f::PAIRING_MODE,
        f::SONG,
        f::ARTIST,
        f::POWER_STATUS,
        f::REMOTE_POWER,
        f::CHARGING_LIGHT,
        f::BASS_LIGHT,
        f::SUNSET,
        f::ASSIST_INFO,
        f::PARTY_GROUP_TYPE,
        f::PARTY_CHANNEL,
        f::PARTY_GROUP_NAME,
        f::PARTY_GROUP_ID,
        f::PARTY_PARTNER_MAC,
    ]
};
const V5_TIMEOUT: u32 = 3000;

impl Session {
    pub fn new(pid: Option<u16>, proto: Proto) -> Self {
        let model = pid.and_then(lookup);
        let state = State { pid, ..State::default() };
        Self { proto, model, state, max_write: 180, frames: FrameDecoder::default(), v5: v5::Reassembler::default() }
    }

    fn is_v5(&self) -> bool {
        self.proto == Proto::V5
    }

    pub fn eq_kind(&self) -> EqKind {
        match self.model {
            Some(m) => m.eq,
            // Unknown legacy models: try the 7-band read; `EE` will mark EQ unsupported.
            None if !self.is_v5() => EqKind::Parametric7,
            None => EqKind::Unknown,
        }
    }

    /// Whether a model flag is set; unknown models are assumed to have it (the speaker will say no).
    fn may(&self, f: u32) -> bool {
        self.model.is_none_or(|m| m.has(f))
    }

    fn supported(&self, c: u16) -> bool {
        self.state.unsupported & c == 0
    }

    /// Light controls, for V5 models with lights.
    pub fn light_kit(&self) -> Option<Kit> {
        self.model.filter(|m| self.is_v5() && m.has(feat::LIGHT)).and_then(|m| light::kit(m.pid))
    }

    /// Whether play/volume can be read and set. Where false, `A8` replies are fixed values.
    pub fn player_control(&self) -> bool {
        self.supported(cap::PLAYER) && (self.is_v5() || legacy_player_control(self.eq_kind()))
    }

    // ---- outgoing ----

    fn legacy(&self, cmd: u8, payload: &[u8], replies: &'static [u8], cap: u16, commit: Commit) -> Request {
        let writes = vec![Frame::new(cmd, payload).encode()];
        let expect = Match::Legacy { cmd, replies };
        Request { writes, expect, timeout_ms: LEGACY_TIMEOUT, cap, commit, settle_ms: 0, fallback: Vec::new() }
    }

    fn v5_req(&self, cmd: u16, payload: &[u8], cap: u16, commit: Commit) -> Request {
        Request {
            writes: v5::packets(v5::DIRECT, cmd, payload, self.max_write),
            expect: Match::V5 { cmd },
            timeout_ms: V5_TIMEOUT,
            cap,
            commit,
            settle_ms: 0,
            fallback: Vec::new(),
        }
    }

    fn v5_get(&self, ids: &[u16]) -> Request {
        let mut r = self.v5_req(v5::GET, &v5::get(ids), 0, Commit::None);
        if ids.len() > 1 {
            r.fallback = ids.iter().map(|id| self.v5_get(&[*id])).collect();
        }
        r
    }

    fn v5_set(&self, id: u16, value: &[u8], cap: u16, commit: Commit) -> Request {
        self.v5_req(v5::SET, &v5::set(&[(id, value)]), cap, commit)
    }

    /// Requests for an action, in order. Empty if this speaker can't do it.
    pub fn requests(&self, a: &Action) -> Vec<Request> {
        if self.is_v5() { self.v5_requests(a) } else { self.legacy_requests(a) }
    }

    fn read_eq_legacy(&self) -> Option<Request> {
        if !self.supported(cap::EQ) {
            return None;
        }
        match self.eq_kind() {
            EqKind::Parametric7 | EqKind::Levels7 => {
                Some(self.legacy(op::REQ_ADV_EQ, &[], &[op::RET_ADV_EQ], cap::EQ, Commit::None))
            }
            EqKind::Simple3 => Some(self.legacy(op::REQ_SIMPLE_EQ, &[0], &[op::RET_SIMPLE_EQ], cap::EQ, Commit::None)),
            _ => None,
        }
    }

    /// All info tokens (one `12` per token, so wait for the stragglers).
    fn dev_info_legacy(&self) -> Request {
        let mut r = self.legacy(op::REQ_DEV_INFO, &[], &[op::RET_DEV_INFO], 0, Commit::None);
        r.settle_ms = 250;
        r
    }

    fn usage_legacy(&self) -> Option<Request> {
        let p = [2, op::usage::PLAYBACK, op::usage::POWER_ON];
        (self.may(feat::USAGE) && self.supported(cap::USAGE))
            .then(|| self.legacy(op::REQ_USAGE, &p, &[op::RET_USAGE], cap::USAGE, Commit::None))
    }

    fn read_player_legacy(&self) -> Option<Request> {
        let p = [op::player::PLAY_PAUSE, op::player::SKIP, op::player::VOLUME];
        self.player_control().then(|| self.legacy(op::REQ_PLAYER, &p, &[op::RET_PLAYER], cap::PLAYER, Commit::None))
    }

    fn eq_commit(&self, active: u8, custom: Option<Vec<f32>>) -> Commit {
        let keep = self.state.eq.as_ref().map(|e| e.custom.clone()).unwrap_or_default();
        Commit::Eq(EqState { active, custom: custom.unwrap_or(keep) })
    }

    fn legacy_requests(&self, a: &Action) -> Vec<Request> {
        let mut v = Vec::new();
        match a {
            Action::Refresh => {
                v.push(self.dev_info_legacy());
                v.push(self.legacy(op::REQ_VER, &[], &[op::RET_VER], 0, Commit::None));
                if self.state.serial.is_none() && self.supported(cap::SERIAL) {
                    v.push(self.legacy(op::REQ_SERIAL, &[], &[op::RET_SERIAL], cap::SERIAL, Commit::None));
                }
                if self.may(feat::FEEDBACK) && self.supported(cap::FEEDBACK) {
                    v.push(self.legacy(op::REQ_FEEDBACK, &[], &[op::RET_FEEDBACK], cap::FEEDBACK, Commit::None));
                }
                v.extend(self.read_eq_legacy());
                if self.may(feat::PLAYTIME_BOOST) && self.supported(cap::BOOST) {
                    v.push(self.legacy(op::REQ_BOOST, &[], &[op::RET_BOOST], cap::BOOST, Commit::None));
                }
                v.extend(self.read_player_legacy());
                v.extend(self.usage_legacy());
            }
            Action::ReadInfo => {
                v.push(self.dev_info_legacy());
                v.extend(self.usage_legacy());
                v.extend(self.read_stereo_legacy());
                v.extend(self.read_assist_legacy());
            }
            Action::ReadMac => v.push(self.dev_info_legacy()),
            Action::ReadUsage => v.extend(self.usage_legacy()),
            Action::Battery => {
                v.push(self.legacy(op::REQ_DEV_INFO_TOKEN, &[0, 0x44], &[op::RET_DEV_INFO], 0, Commit::None));
            }
            Action::ReadEq => v.extend(self.read_eq_legacy()),
            Action::ReadPlayer => {
                v.extend(self.read_player_legacy());
                // Changes with playback but isn't pushed (Flip 7), so poll the one token.
                if self.state.audio_source.is_some() && self.supported(cap::SOURCE) {
                    let token = [0, 0x47];
                    v.push(self.legacy(op::REQ_DEV_INFO_TOKEN, &token, &[op::RET_DEV_INFO], cap::SOURCE, Commit::None));
                }
            }
            Action::Rename(name) => {
                let name = trunc_name(name);
                let mut p = vec![0, 0xC1, name.len() as u8];
                p.extend_from_slice(name.as_bytes());
                v.push(self.legacy(op::SET_DEV_INFO, &p, &[], 0, Commit::Name(name)));
            }
            Action::Identify => {
                let mut r = self.legacy(op::IDENTIFY, &[0], &[], 0, Commit::None);
                r.expect = Match::None;
                v.push(r);
            }
            Action::Feedback(on) => {
                v.push(self.legacy(
                    op::SET_FEEDBACK,
                    &[*on as u8],
                    &[op::RET_FEEDBACK],
                    cap::FEEDBACK,
                    Commit::Feedback(*on),
                ));
            }
            Action::PlaytimeBoost(on) => {
                v.push(self.legacy(op::SET_BOOST, &[*on as u8], &[op::RET_BOOST], cap::BOOST, Commit::Boost(*on)));
            }
            Action::AuracastQuality(on) => {
                v.push(self.legacy(op::SET_SQ, &[*on as u8], &[op::RET_SQ], cap::QUALITY, Commit::None));
            }
            Action::EqPreset(c) => match self.eq_kind() {
                EqKind::Parametric7 => {
                    if let Some(p) = eq::preset(*c) {
                        let body = eq::parametric(p.cat, &p.bands);
                        let commit = self.eq_commit(p.cat, None);
                        v.push(self.legacy(op::SET_ADV_EQ, &body, &[op::RET_ADV_EQ], cap::EQ, commit));
                    }
                }
                EqKind::Simple3 => {
                    // One preset, category 01 (flat); written like the custom one. Unverified.
                    let commit = self.eq_commit(0x01, None);
                    let body = [0x01, 3, 1, 0, 2, 0, 3, 0];
                    v.push(self.legacy(op::SET_SIMPLE_EQ, &body, &[op::RET_SIMPLE_EQ], cap::EQ, commit));
                }
                // Levels7 presets need app-computed biquads (docs/PROTOCOL.md): not yet.
                _ => {}
            },
            Action::EqCustom(g) => match self.eq_kind() {
                EqKind::Parametric7 => {
                    let body = eq::parametric(cat::CUSTOM, &eq::custom_bands(g));
                    let commit = self.eq_commit(cat::CUSTOM, Some(g.clone()));
                    v.push(self.legacy(op::SET_ADV_EQ, &body, &[op::RET_ADV_EQ], cap::EQ, commit));
                }
                EqKind::Levels7 => {
                    let commit = self.eq_commit(cat::CUSTOM_LEVELS, Some(g.clone()));
                    let body = eq::levels(cat::CUSTOM_LEVELS, g);
                    v.push(self.legacy(op::SET_ADV_EQ, &body, &[op::RET_ADV_EQ], cap::EQ, commit));
                }
                EqKind::Simple3 if g.len() == 3 => {
                    let i = eq::round_i8;
                    let commit = self.eq_commit(cat::CUSTOM_LEVELS, Some(g.clone()));
                    let body = eq::simple(i(g[0]), i(g[1]), i(g[2]));
                    v.push(self.legacy(op::SET_SIMPLE_EQ, &body, &[op::RET_SIMPLE_EQ], cap::EQ, commit));
                }
                _ => {}
            },
            Action::Volume(_) | Action::Play(_) | Action::Next | Action::Prev if !self.player_control() => {}
            Action::Volume(x) => {
                let x = (*x).min(32);
                v.push(self.legacy(
                    op::SET_PLAYER,
                    &[op::player::VOLUME, 1, x],
                    &[op::RET_PLAYER],
                    cap::PLAYER,
                    Commit::Volume(x),
                ));
            }
            Action::Play(on) => {
                let p = [op::player::PLAY_PAUSE, 1, *on as u8];
                v.push(self.legacy(op::SET_PLAYER, &p, &[op::RET_PLAYER], cap::PLAYER, Commit::Playing(*on)));
            }
            Action::Next | Action::Prev => {
                let p = [op::player::SKIP, 1, matches!(a, Action::Next) as u8];
                v.push(self.legacy(op::SET_PLAYER, &p, &[op::RET_PLAYER], cap::PLAYER, Commit::None));
            }
            Action::LinkMode(m) => {
                v.push(self.legacy(op::SET_LINK_MODE, &[*m], &[op::RET_LINK_MODE], cap::LINK, Commit::None));
            }
            Action::StereoChannel(c) => {
                let p = [0, 0x46, *c];
                v.push(self.legacy(op::SET_DEV_INFO, &p, &[], 0, Commit::Channel(*c)));
            }
            Action::StereoGroup(j) => {
                let p = stereo::create(true, j.primary, j.channel, j.id, &j.name, &j.partner);
                v.push(self.stereo_legacy(&p, Commit::None));
            }
            Action::StereoUngroup => {
                if let Some(st) = &self.state.stereo {
                    let partner = st.partner.as_ref().map_or(&[][..], |m| &m[..]);
                    let p = stereo::create(false, true, stereo::LEFT, st.id, &st.name, partner);
                    v.push(self.stereo_legacy(&p, Commit::Unpaired));
                }
            }
            Action::BroadcastScan(on) if self.state.assist.is_some() => {
                let act = if *on { assist::action::SCAN } else { assist::action::STOP };
                let mut r = self.legacy(assist::REQ, &[act], &[], 0, Commit::Scan(*on));
                r.expect = Match::None;
                v.push(r);
            }
            Action::BroadcastJoin(addr, code) => {
                if let Some(b) = self.state.assist.as_ref().and_then(|a| a.get(addr)) {
                    let mut r = self.legacy(assist::CONNECT, &assist::join_legacy(b, code), &[], 0, Commit::Joining);
                    r.timeout_ms = 10_000;
                    v.push(r);
                    v.extend(self.read_assist_legacy());
                }
            }
            Action::BroadcastLeave if self.state.assist.is_some() => {
                v.push(self.legacy(assist::CONNECT, &[0], &[], 0, Commit::Left));
                v.extend(self.read_assist_legacy());
            }
            // Not available over BLE on legacy speakers.
            Action::AutoStandby(..) | Action::AutoPowerOff(..) | Action::FactoryReset => {}
            Action::LightOn(_)
            | Action::LightEffect(_)
            | Action::LightBrightness(_)
            | Action::LightTemperature(_)
            | Action::LightPreset(_)
            | Action::LightColor(..)
            | Action::PairedDevice(..)
            | Action::BassBoost(_)
            | Action::SmartEq(_)
            | Action::Sleep(_)
            | Action::PairingMode
            | Action::PowerOff
            | Action::PowerOn
            | Action::RemotePower(_)
            | Action::ChargingLight(_)
            | Action::BassLight(_)
            | Action::Sunset(_)
            | Action::BroadcastScan(_)
            | Action::BroadcastLeave => {}
        }
        v
    }

    fn read_stereo_legacy(&self) -> Option<Request> {
        let r = self.legacy(stereo::REQ_INFO, &[], &[stereo::RET_INFO], cap::STEREO, Commit::None);
        self.supported(cap::STEREO).then_some(r)
    }

    /// `A0`, then the group read back.
    fn stereo_legacy(&self, p: &[u8], commit: Commit) -> Request {
        let mut r = self.legacy(stereo::REQ_CREATE, p, &[stereo::RET_INFO], 0, commit);
        r.timeout_ms = 3000;
        r
    }

    /// Only Auracast models; others would just stay silent.
    fn read_assist_legacy(&self) -> Option<Request> {
        let r = self.legacy(assist::REQ, &[assist::action::STATUS], &[assist::RET], cap::ASSIST, Commit::None);
        (self.may(feat::AURACAST) && self.supported(cap::ASSIST)).then_some(r)
    }

    fn v5_requests(&self, a: &Action) -> Vec<Request> {
        use v5::feat as f;
        let mut v = Vec::new();
        match a {
            Action::Refresh => {
                v.push(self.v5_get(&[f::DEVICE_NAME, f::FIRMWARE, f::SERIAL, f::BATTERY, f::COLOR_ID, f::MAC]));
                let ids = [
                    f::FEEDBACK_TONE,
                    f::PLAYTIME_BOOST,
                    f::AUTO_STANDBY,
                    f::AUTO_POWER_OFF,
                    f::AUDIO_VOLUME,
                    f::AUDIO_PLAYING,
                    f::AURACAST_QUALITY,
                    f::PARTY_ROLE,
                ];
                v.push(self.v5_get(&ids));
                v.extend(self.v5_requests(&Action::ReadEq));
                v.extend(self.read_light());
                v.extend(self.read_paired());
                v.push(self.v5_get(&V5_EXTRAS));
            }
            Action::Battery => v.push(self.v5_get(&[f::BATTERY])),
            Action::ReadPlayer => {
                let mut ids = vec![f::AUDIO_VOLUME, f::AUDIO_PLAYING];
                // Only what the speaker has shown it has, so the poll stays one GET.
                if self.state.song.is_some() {
                    ids.extend([f::SONG, f::ARTIST]);
                }
                if self.state.sleep.is_some_and(|t| t.0) {
                    ids.push(f::SLEEP_LEFT);
                }
                v.push(self.v5_get(&ids));
            }
            Action::ReadInfo => {
                v.push(self.v5_get(&[f::DEVICE_NAME, f::BATTERY, f::PARTY_ROLE]));
                v.extend(self.read_paired());
                v.push(self.v5_get(&V5_EXTRAS));
            }
            Action::ReadMac => v.push(self.v5_get(&[f::MAC])),
            // TotalPlaybackTime (`1008`) unit unknown; the paired list rides on this poll instead.
            Action::ReadUsage => v.extend(self.read_paired()),
            // The EQ comes back as a notification.
            Action::ReadEq => v.push(self.v5_set(f::EQ_QUERY, &[0xFF], cap::EQ, Commit::None)),
            Action::Rename(name) => {
                let name = trunc_name(name);
                v.push(self.v5_set(f::DEVICE_NAME, name.as_bytes(), 0, Commit::Name(name.clone())));
            }
            Action::Identify => v.push(self.v5_set(f::IDENTIFY, &[0], 0, Commit::None)),
            Action::Feedback(on) => {
                v.push(self.v5_set(
                    f::FEEDBACK_TONE,
                    &[if *on { 0x80 } else { 0 }],
                    cap::FEEDBACK,
                    Commit::Feedback(*on),
                ));
            }
            Action::PlaytimeBoost(on) => {
                v.push(self.v5_set(f::PLAYTIME_BOOST, &[*on as u8], cap::BOOST, Commit::Boost(*on)))
            }
            Action::AuracastQuality(on) => {
                v.push(self.v5_set(f::AURACAST_QUALITY, &[*on as u8], cap::QUALITY, Commit::None))
            }
            Action::EqPreset(c) => {
                if self.eq_kind() == EqKind::V5Parametric
                    && let Some(p) = eq::preset(*c)
                {
                    let commit = self.eq_commit(p.cat, None);
                    v.push(self.v5_set(f::EQ_INFO, &eq::v5_parametric(p.cat, &p.bands), cap::EQ, commit));
                }
            }
            Action::EqCustom(g) => {
                let commit = self.eq_commit(cat::CUSTOM, Some(g.clone()));
                match self.eq_kind() {
                    EqKind::V5Quantized => {
                        v.push(self.v5_set(f::EQ_PORTABLE_SET, &eq::v5_quantized(g), cap::EQ, commit))
                    }
                    EqKind::V5Parametric => {
                        let value = eq::v5_parametric(cat::CUSTOM, &eq::custom_bands(g));
                        v.push(self.v5_set(f::EQ_INFO, &value, cap::EQ, commit));
                    }
                    _ => {}
                }
            }
            Action::Volume(x) => v.push(self.v5_set(f::AUDIO_VOLUME, &[*x], cap::PLAYER, Commit::Volume(*x))),
            Action::Play(on) => {
                v.push(self.v5_set(f::AUDIO_OPERATION, &[if *on { 2 } else { 1 }], cap::PLAYER, Commit::Playing(*on)));
            }
            Action::Next => v.push(self.v5_set(f::AUDIO_OPERATION, &[4], cap::PLAYER, Commit::None)),
            Action::Prev => v.push(self.v5_set(f::AUDIO_OPERATION, &[3], cap::PLAYER, Commit::None)),
            Action::LinkMode(_) => {}
            Action::AutoStandby(on, s) => {
                v.push(self.v5_set(
                    f::AUTO_STANDBY,
                    &v5::timer_value(*on, *s),
                    cap::STANDBY,
                    Commit::AutoStandby(*on, *s),
                ));
            }
            Action::AutoPowerOff(on, s) => {
                let commit = Commit::AutoPowerOff(*on, *s);
                v.push(self.v5_set(f::AUTO_POWER_OFF, &v5::timer_value(*on, *s), cap::POWER_OFF, commit));
            }
            Action::LightOn(_)
            | Action::LightEffect(_)
            | Action::LightBrightness(_)
            | Action::LightTemperature(_)
            | Action::LightPreset(_)
            | Action::LightColor(..) => v.extend(self.set_light(a)),
            Action::PairedDevice(mac, op) => {
                if let Some(list) = &self.state.paired {
                    let commit = Commit::Paired(paired::after(list, *mac, *op));
                    let mut r = self.v5_set(f::PAIRED_OPERATE, &paired::operate(*mac, *op), 0, commit);
                    // (Dis)connecting takes a moment: let it settle before reading the list back.
                    r.settle_ms = 1500;
                    v.push(r);
                    v.extend(self.read_paired());
                }
            }
            Action::BassBoost(x) => {
                // Bit 7 on, bits 0–6 the kind (1 deep, 2 punchy); off keeps the last kind.
                let kind = if *x == 0 { self.state.bass_boost.filter(|&k| k > 0).unwrap_or(1) } else { *x };
                let b = if *x == 0 { kind } else { 0x80 | kind };
                v.push(self.v5_set(f::BASS_BOOST, &[b], 0, Commit::BassBoost(*x)));
            }
            Action::SmartEq(on) => {
                v.push(self.v5_set(f::SMART_EQ, &[if *on { 0x80 } else { 0 }], 0, Commit::SmartEq(*on)))
            }
            Action::Sleep(t) => {
                let on = *t > 0;
                let w = if on { 0x8000_0000 | (t & 0x7FFF_FFFF) } else { 0 };
                v.push(self.v5_set(f::SLEEP, &w.to_le_bytes(), 0, Commit::Sleep(on, *t)));
            }
            Action::PairingMode => v.push(self.v5_set(f::PAIRING_MODE, &[1, 120], 0, Commit::Pairing)),
            Action::PowerOff => v.push(self.v5_set(f::POWER_OFF, &[0, 0], 0, Commit::Power(false))),
            Action::PowerOn => v.push(self.v5_set(f::POWER_ON, &[0, 0], 0, Commit::Power(true))),
            Action::RemotePower(on) => v.push(self.v5_set(f::REMOTE_POWER, &[*on as u8], 0, Commit::RemotePower(*on))),
            Action::FactoryReset => v.push(self.v5_set(f::FACTORY_RESET, &[], 0, Commit::None)),
            Action::ChargingLight(on) => {
                v.push(self.v5_set(f::CHARGING_LIGHT, &[*on as u8], 0, Commit::ChargingLight(*on)))
            }
            Action::BassLight(on) => v.push(self.v5_set(f::BASS_LIGHT, &[*on as u8], 0, Commit::BassLight(*on))),
            Action::Sunset(t) => {
                let on = *t > 0;
                let d = if on { *t } else { 0xFFFF };
                let [a, b] = d.to_le_bytes();
                v.push(self.v5_set(f::SUNSET, &[on as u8, a, b, a, b], 0, Commit::Sunset(on, *t)));
            }
            Action::StereoChannel(c) => v.push(self.v5_set(f::PARTY_CHANNEL, &[*c], 0, Commit::Channel(*c))),
            Action::StereoGroup(j) => {
                v.push(self.v5_set(f::PARTY_GROUP_ACTION, &[1], 0, Commit::None));
                if j.primary {
                    v.push(self.v5_set(f::PARTY_CHANNEL, &[j.channel], 0, Commit::Channel(j.channel)));
                }
            }
            Action::StereoUngroup => v.push(self.v5_set(f::PARTY_GROUP_ACTION, &[0], 0, Commit::Unpaired)),
            Action::BroadcastScan(on) => {
                v.push(self.v5_set(f::ASSIST_SCAN, &assist::scan_v5(*on), 0, Commit::Scan(*on)))
            }
            Action::BroadcastJoin(addr, code) => {
                if let Some(b) = self.state.assist.as_ref().and_then(|a| a.get(addr)) {
                    v.push(self.v5_select(true, b, code, Commit::Joining));
                }
            }
            Action::BroadcastLeave => {
                if let Some(b) = self.state.assist.as_ref().and_then(|a| a.joined.as_ref()) {
                    v.push(self.v5_select(false, b, "", Commit::Left));
                }
            }
        }
        v
    }

    fn v5_select(&self, join: bool, b: &assist::Broadcast, code: &str, commit: Commit) -> Request {
        let (sel, play) = assist::select_v5(join, b, code);
        let body = v5::set(&[(v5::feat::ASSIST_PLAY, &play), (v5::feat::ASSIST_SELECT, &sel)]);
        self.v5_req(v5::SET, &body, 0, commit)
    }

    fn read_paired(&self) -> Option<Request> {
        self.supported(cap::PAIRED).then(|| Request { cap: cap::PAIRED, ..self.v5_get(&[v5::feat::PAIRED_DEVICES]) })
    }

    fn read_light(&self) -> Option<Request> {
        use v5::feat as f;
        let k = self.light_kit()?;
        let mut ids = Vec::new();
        ids.push(if k.on_via_brightness { f::LIGHT_BRIGHTNESS } else { f::LIGHT_STATUS });
        ids.push(f::LIGHT_SHOW);
        if k.brightness && !k.on_via_brightness {
            ids.push(f::LIGHT_BRIGHTNESS);
        }
        if k.temperature {
            ids.push(f::LIGHT_TEMPERATURE);
        }
        if k.presets {
            ids.push(f::LIGHT_PRESET);
        }
        if k.color {
            ids.push(f::LIGHT_COLOR);
        }
        Some(self.v5_get(&ids))
    }

    fn set_light(&self, a: &Action) -> Option<Request> {
        use v5::feat as f;
        let k = self.light_kit()?;
        let mut l = self.state.light;
        let (id, value) = match *a {
            Action::LightOn(on) => {
                l.on = Some(on);
                if k.on_via_brightness {
                    (f::LIGHT_BRIGHTNESS, light::level_byte(on, l.brightness))
                } else {
                    (f::LIGHT_STATUS, light::status_byte(on))
                }
            }
            Action::LightEffect(e) => {
                l.effect = Some(e);
                (f::LIGHT_SHOW, e)
            }
            Action::LightBrightness(b) if k.brightness => {
                l.brightness = Some(b.min(100));
                if k.on_via_brightness {
                    l.on = Some(true);
                }
                (f::LIGHT_BRIGHTNESS, light::level_byte(true, l.brightness))
            }
            Action::LightTemperature(t) if k.temperature => {
                l.temperature = Some(t.min(100));
                (f::LIGHT_TEMPERATURE, light::level_byte(true, l.temperature))
            }
            Action::LightPreset(p) if k.presets => {
                l.preset = Some(p);
                (f::LIGHT_PRESET, p)
            }
            Action::LightColor(cycle, rgb) if k.color => {
                l.color = Some((cycle, rgb));
                let [r, g, b] = rgb;
                return Some(self.v5_set(f::LIGHT_COLOR, &[cycle as u8, r, g, b], 0, Commit::Light(l)));
            }
            _ => return None,
        };
        Some(self.v5_set(id, &[value], 0, Commit::Light(l)))
    }

    // ---- incoming ----

    /// Feeds one notification. Parsed messages are appended to `out` for reply matching.
    pub fn feed(&mut self, data: &[u8], out: &mut Vec<Incoming>) -> Fed {
        let mut fed = Fed::default();
        if self.is_v5() && v5::is_packet(data) {
            if let Some(m) = self.v5.feed(data) {
                self.apply_v5(&m, &mut fed);
                out.push(Incoming::V5(m));
            }
            return fed;
        }
        let mut frames = Vec::new();
        self.frames.feed(data, &mut frames);
        for f in frames {
            self.apply_legacy(&f, &mut fed);
            out.push(Incoming::Legacy(f));
        }
        fed
    }

    pub fn commit(&mut self, c: &Commit) -> bool {
        let s = &mut self.state;
        match c.clone() {
            Commit::None => return false,
            Commit::Name(n) => s.name = Some(n),
            Commit::Feedback(b) => s.feedback = Some(b),
            Commit::Boost(b) => s.playtime_boost = Some(b),
            Commit::Volume(x) => s.volume = Some(x),
            Commit::Playing(b) => s.playing = Some(b),
            Commit::Eq(e) => s.eq = Some(e),
            Commit::AutoStandby(on, t) => s.auto_standby = Some((on, t)),
            Commit::AutoPowerOff(on, t) => s.auto_power_off = Some((on, t)),
            Commit::Light(l) => s.light = l,
            Commit::Paired(l) => s.paired = Some(l),
            Commit::Channel(c) => s.channel = Some(c),
            Commit::Unpaired => {
                if let Some(st) = s.stereo.as_mut() {
                    st.paired = false;
                }
            }
            Commit::Scan(on) => {
                let a = s.assist.get_or_insert_default();
                a.scanning = on;
                if on {
                    a.found.clear();
                    a.outcome = None;
                }
            }
            Commit::Joining => {
                if let Some(a) = s.assist.as_mut() {
                    a.outcome = None;
                }
            }
            Commit::Left => {
                if let Some(a) = s.assist.as_mut() {
                    a.joined = None;
                    a.outcome = None;
                }
            }
            Commit::BassBoost(b) => s.bass_boost = Some(b),
            Commit::SmartEq(b) => s.smart_eq = Some(b),
            Commit::Sleep(on, t) => {
                s.sleep = Some((on, t));
                s.sleep_left = Some(if on { t } else { 0 });
            }
            Commit::Pairing => s.pairing = Some(true),
            Commit::Power(b) => s.power = Some(b),
            Commit::RemotePower(b) => s.remote_power = Some(b),
            Commit::ChargingLight(b) => s.charging_light = Some(b),
            Commit::BassLight(b) => s.bass_light = Some(b),
            Commit::Sunset(on, t) => s.sunset = Some((on, t)),
        }
        true
    }

    pub fn reject(&mut self, c: u16) {
        self.state.unsupported |= c;
    }

    fn apply_legacy(&mut self, f: &Frame, fed: &mut Fed) {
        let p = f.payload.as_slice();
        let s = &mut self.state;
        let before = s.clone();
        match f.cmd {
            op::RET_DEV_INFO => {
                if let Some((0, tokens)) = info::parse(p) {
                    for t in tokens {
                        match t {
                            Token::Name(n) => s.name = Some(n),
                            Token::Serial(x) => s.serial = Some(x),
                            Token::Pid(pid) => {
                                if s.pid.is_none() {
                                    s.pid = Some(pid);
                                    self.model = lookup(pid);
                                }
                            }
                            Token::Color(c) => s.color = Some(c),
                            Token::Battery(b) => s.battery = Some(b),
                            Token::Channel(c) => s.channel = Some(c),
                            Token::AudioSource(x) => s.audio_source = Some(x),
                            Token::Firmware(v) => s.firmware = Some(v),
                            Token::Mac(m) => s.mac = Some(m),
                            Token::LinkedDevices(n) => s.linked = Some(n),
                            Token::AuracastSupport(b) => s.auracast_support = Some(b),
                            _ => {}
                        }
                    }
                }
            }
            op::RET_VER if !p.is_empty() => s.firmware = Some(info::version(p)),
            op::RET_SERIAL if !p.is_empty() => s.serial = Some(String::from_utf8_lossy(p).into_owned()),
            op::RET_FEEDBACK => s.feedback = p.first().map(|&b| b != 0),
            op::RET_BOOST => s.playtime_boost = p.first().map(|&b| b != 0),
            op::RET_SQ => s.auracast_quality = p.first().map(|&b| b != 0),
            op::RET_LINK_MODE | op::ROLE_INFO => s.role = p.first().copied(),
            op::RET_ADV_EQ => {
                let parsed = match self.model.map(|m| m.eq) {
                    Some(EqKind::Levels7) => eq::parse_levels(p),
                    _ if p.get(1) == Some(&cat::CUSTOM_LEVELS) => eq::parse_levels(p),
                    _ => eq::parse_parametric(p),
                };
                if parsed.is_some() {
                    s.eq = parsed;
                }
            }
            op::RET_SIMPLE_EQ => {
                if let Some(e) = eq::parse_simple(p) {
                    s.eq = Some(e);
                }
            }
            op::EQ_CHANGED => fed.follow_up = Some(Action::ReadEq),
            op::RET_PLAYER => {
                for c in p.chunks(3).filter(|c| c.len() == 3 && c[1] == 1) {
                    match c[0] {
                        op::player::PLAY_PAUSE => s.playing = Some(c[2] != 0),
                        op::player::VOLUME => s.volume = Some(c[2]),
                        _ => {}
                    }
                }
            }
            op::RET_USAGE => {
                let (mut on, mut play) = s.usage.unwrap_or_default();
                for c in p.chunks(6).filter(|c| c.len() == 6 && c[1] == 4) {
                    let m = u32::from_be_bytes([c[2], c[3], c[4], c[5]]);
                    match c[0] {
                        op::usage::POWER_ON => on = m,
                        op::usage::PLAYBACK => play = m,
                        _ => {}
                    }
                }
                s.usage = Some((on, play));
            }
            stereo::RET_INFO => {
                let i = stereo::parse(p);
                s.stereo = Some(i.stereo);
                s.role = i.role.or(s.role);
                s.channel = i.channel.or(s.channel);
            }
            assist::RET => assist::apply_legacy(s.assist.get_or_insert_default(), p),
            op::DEV_ACK if p.first() == Some(&assist::CONNECT) => {
                if let (Some(a), Some(&r)) = (s.assist.as_mut(), p.get(1)) {
                    a.outcome = Some(assist::legacy_outcome(r));
                }
            }
            _ => {}
        }
        fed.changed |= *s != before;
    }

    fn apply_v5(&mut self, m: &v5::Message, fed: &mut Fed) {
        use v5::feat as f;
        if !matches!(m.cmd, v5::GET | v5::NOTIFY) || !m.status().is_some_and(v5::Status::ok) {
            return;
        }
        let on_via_brightness = self.light_kit().is_some_and(|k| k.on_via_brightness);
        let mut pid = None;
        let s = &mut self.state;
        let before = s.clone();
        for (id, v) in m.features() {
            let b0 = v.first().copied();
            match id {
                // Bytes in display order (`21 68` = 2168).
                f::PRODUCT_ID if v.len() >= 2 => pid = Some(u16::from_be_bytes([v[0], v[1]])),
                f::HEARTBEAT if m.cmd == v5::NOTIFY => {
                    let body = v5::set(&[(f::HEARTBEAT, &[][..])]);
                    fed.write_back.extend(v5::packets(v5::DIRECT, v5::TO_DEVICE, &body, self.max_write));
                }
                f::DEVICE_NAME => s.name = Some(String::from_utf8_lossy(v).into_owned()),
                f::SERIAL => s.serial = Some(String::from_utf8_lossy(v).into_owned()),
                f::FIRMWARE if !v.is_empty() => s.firmware = Some(info::version(v)),
                f::COLOR_ID => s.color = b0,
                f::MAC => s.mac = v.try_into().ok(),
                f::BATTERY => s.battery = b0.map(Battery::from_byte),
                f::FEEDBACK_TONE => s.feedback = b0.map(|b| b & 0x80 != 0),
                f::PLAYTIME_BOOST => s.playtime_boost = b0.map(|b| b == 1),
                f::AURACAST_QUALITY => s.auracast_quality = b0.map(|b| b != 0),
                f::AUTO_STANDBY => s.auto_standby = v5::parse_timer(v),
                f::AUTO_POWER_OFF => s.auto_power_off = v5::parse_timer(v),
                f::AUDIO_VOLUME => s.volume = b0,
                f::AUDIO_PLAYING => s.playing = b0.map(|b| b != 0),
                f::PARTY_ROLE => s.role = b0,
                f::EQ_INFO => s.eq = eq::parse_v5_parametric(v).or(s.eq.take()),
                f::EQ_PORTABLE_SET => s.eq = eq::parse_v5_quantized(v).or(s.eq.take()),
                f::LIGHT_STATUS if !on_via_brightness => {
                    if let Some(on) = b0.and_then(light::parse_status) {
                        s.light.on = Some(on);
                    }
                }
                f::LIGHT_SHOW => s.light.effect = b0,
                f::LIGHT_BRIGHTNESS => {
                    if let Some((on, level)) = b0.map(light::parse_level) {
                        if on_via_brightness {
                            s.light.on = Some(on);
                        }
                        s.light.brightness = level.or(s.light.brightness);
                    }
                }
                f::LIGHT_TEMPERATURE => {
                    s.light.temperature = b0.and_then(|b| light::parse_level(b).1).or(s.light.temperature)
                }
                f::LIGHT_PRESET => s.light.preset = b0,
                f::PAIRED_DEVICES => s.paired = Some(paired::parse(v)),
                f::LIGHT_COLOR => {
                    if let [c, r, g, b, ..] = *v {
                        s.light.color = Some((c == 1, [r, g, b]));
                    }
                }
                f::BASS_BOOST => {
                    s.bass_boost = b0.map(|b| {
                        if b & 0x80 == 0 {
                            0
                        } else if b & 0x7F == 2 {
                            2
                        } else {
                            1
                        }
                    })
                }
                f::SMART_EQ => s.smart_eq = b0.map(|b| b & 0x80 != 0),
                f::SLEEP => s.sleep = u32_le(v).map(|w| (w >> 31 == 1, w & 0x7FFF_FFFF)),
                f::SLEEP_LEFT => s.sleep_left = u32_le(v).map(|w| if w >> 31 == 1 { w & 0x7FFF_FFFF } else { 0 }),
                f::PAIRING_MODE => s.pairing = b0.map(|b| b == 1),
                f::SONG => s.song = Some(text(v)),
                f::ARTIST => s.artist = Some(text(v)),
                f::POWER_STATUS => s.power = b0.map(|b| b != 0),
                f::REMOTE_POWER => s.remote_power = b0.map(|b| b != 0),
                f::CHARGING_LIGHT => s.charging_light = b0.map(|b| b == 1),
                f::BASS_LIGHT => s.bass_light = b0.map(|b| b == 1),
                // On, duration, countdown (s, `FFFF` = none); the duration picks the option.
                f::SUNSET => {
                    if let [on, d0, d1, ..] = *v {
                        let d = u16::from_le_bytes([d0, d1]);
                        s.sunset = Some((on == 1, if d == 0xFFFF { 0 } else { d }));
                    }
                }
                f::ASSIST_INFO => assist::apply_info(s.assist.get_or_insert_default(), v),
                f::ASSIST_GROUP => assist::apply_found(s.assist.get_or_insert_default(), v),
                f::ASSIST_SELECT => assist::apply_select(s.assist.get_or_insert_default(), v),
                f::ASSIST_SCAN => s.assist.get_or_insert_default().scanning = b0 == Some(1),
                f::PARTY_GROUP_TYPE => s.stereo.get_or_insert_default().paired = b0.is_some_and(stereo::v5_paired),
                f::PARTY_CHANNEL => s.channel = b0,
                f::PARTY_GROUP_NAME => s.stereo.get_or_insert_default().name = text(v),
                f::PARTY_GROUP_ID => s.stereo.get_or_insert_default().id = v.try_into().unwrap_or_default(),
                f::PARTY_PARTNER_MAC => s.stereo.get_or_insert_default().partner = v.try_into().ok(),
                _ => {}
            }
        }
        if pid.is_some() {
            s.pid = pid;
        }
        fed.changed |= *s != before;
        // Speakers found without an advert (web) learn their model here.
        if let Some(p) = pid
            && self.model.is_none_or(|m| m.pid != p)
        {
            self.model = lookup(p);
        }
    }
}

fn u32_le(v: &[u8]) -> Option<u32> {
    Some(u32::from_le_bytes(v.get(..4)?.try_into().ok()?))
}

/// UTF-8, NUL padding dropped.
fn text(v: &[u8]) -> String {
    String::from_utf8_lossy(v).trim_end_matches('\0').into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(s: &mut Session, b: &[u8]) -> (Fed, Vec<Incoming>) {
        let mut out = Vec::new();
        (s.feed(b, &mut out), out)
    }

    #[test]
    fn flip7_refresh_and_state() {
        let mut s = Session::new(Some(0x2107), Proto::Legacy);
        let r = s.requests(&Action::Refresh);
        assert_eq!(r[0].writes[0], [0xAA, 0x11, 0x00]);
        assert!(r.iter().any(|q| q.writes[0] == [0xAA, 0x98, 0x00, 0x00]));
        let (fed, inc) = feed(&mut s, &[0xAA, 0x12, 0x03, 0x00, 0x44, 0x9E]);
        assert!(fed.changed);
        assert_eq!(r[0].expect.check(&inc[0]), Some(Reply::Ok));
        assert_eq!(s.state.battery, Some(Battery { percent: 30, charging: true }));
    }

    /// Replies captured from a Flip 7 on fw 0.7.6.0.
    #[test]
    fn flip7_captured() {
        let mut s = Session::new(Some(0x2107), Proto::Legacy);
        let mut inc = Vec::new();
        let name = b"\xAA\x12\x16\x00\xC1\x13Dustin's JBL Flip 7";
        for n in [
            &name[..],
            &[0xAA, 0x12, 0x03, 0x00, 0x44, 0x32],
            &[0xAA, 0x12, 0x06, 0x00, 0x4D, 0x00, 0x07, 0x06, 0x00],
            &[0xAA, 0x66, 0x01, 0x01],
            &[0xAA, 0xB3, 0x01, 0x00],
            &[0xAA, 0xA6, 0x00, 1, 1, 1, 2, 1, 1, 3, 1, 0x0F],
            &[0xAA, 0x9E, 0x0C, 0x0C, 0x04, 0x00, 0x00, 0x04, 0x02, 0x0B, 0x04, 0x00, 0x00, 0x0A, 0xC4],
        ] {
            s.feed(n, &mut inc);
        }
        let st = &s.state;
        assert_eq!(st.name.as_deref(), Some("Dustin's JBL Flip 7"));
        assert_eq!(st.battery, Some(Battery { percent: 50, charging: false }));
        assert_eq!(st.firmware.as_deref(), Some("0.7.6.0"));
        assert_eq!((st.feedback, st.playtime_boost), (Some(true), Some(false)));
        assert_eq!((st.playing, st.volume), (Some(true), Some(15)));
        assert_eq!(st.usage, Some((2756, 1026)));

        let mut eq = vec![0xAA, 0x99, 0x00, 0x62, 0x06, 0xC2, 0x07];
        eq.resize(4 + 0x62, 0);
        s.feed(&eq, &mut inc);
        assert_eq!(s.state.eq, Some(EqState { active: cat::SIGNATURE, custom: vec![0.0; 7] }));
    }

    #[test]
    fn flip7_has_no_player_control() {
        let s = Session::new(Some(0x2107), Proto::Legacy);
        assert!(!s.player_control());
        assert!(s.requests(&Action::Volume(10)).is_empty());
        // Its `A6` is fixed (`01 01 01 02 01 01 03 01 0F` whatever the phone's volume), so it isn't read.
        assert!(!s.requests(&Action::Refresh).iter().any(|r| r.writes[0][1] == op::REQ_PLAYER));
        assert!(s.requests(&Action::ReadPlayer).is_empty());
    }

    #[test]
    fn source_polled_once_known() {
        let mut s = Session::new(Some(0x2107), Proto::Legacy);
        assert!(s.requests(&Action::ReadPlayer).is_empty());
        // Captured from a Flip 7 playing over Bluetooth.
        s.feed(&[0xAA, 0x12, 0x03, 0x00, 0x47, 0x01], &mut Vec::new());
        assert_eq!(s.state.audio_source, Some(1));
        let r = s.requests(&Action::ReadPlayer);
        assert_eq!(r[0].writes[0], [0xAA, op::REQ_DEV_INFO_TOKEN, 2, 0, 0x47]);
        // Charge 5 (bass/mid/treble era) still gets it.
        assert_eq!(Session::new(Some(0x2040), Proto::Legacy).requests(&Action::Volume(10)).len(), 1);
    }

    #[test]
    fn info_tokens_and_read_info() {
        let mut s = Session::new(Some(0x2107), Proto::Legacy);
        let mut inc = Vec::new();
        for n in [
            &[0xAA, 0x12, 0x08, 0x00, 0x48, 1, 2, 3, 4, 5, 6][..],
            &[0xAA, 0x12, 0x03, 0x00, 0x45, 0x02],
            &[0xAA, 0x12, 0x03, 0x00, 0x4C, 0x01],
            &[0xAA, 0x12, 0x03, 0x00, 0x47, 0x01],
        ] {
            s.feed(n, &mut inc);
        }
        let st = &s.state;
        assert_eq!(st.mac, Some([1, 2, 3, 4, 5, 6]));
        assert_eq!((st.linked, st.auracast_support, st.audio_source), (Some(2), Some(true), Some(1)));
        let r = s.requests(&Action::ReadInfo);
        let ops = [op::REQ_DEV_INFO, op::REQ_USAGE, stereo::REQ_INFO, assist::REQ];
        assert_eq!(r.iter().map(|q| q.writes[0][1]).collect::<Vec<_>>(), ops);
    }

    #[test]
    fn rename_counts_characters() {
        let s = Session::new(Some(0x2107), Proto::Legacy);
        let r = &s.requests(&Action::Rename("Loa Phòng Khách Nhà Tôi".into()))[0];
        let name = "Loa Phòng Khách ";
        assert_eq!(&r.writes[0][..6], &[0xAA, 0x15, 3 + name.len() as u8, 0x00, 0xC1, name.len() as u8]);
        assert_eq!(&r.writes[0][6..], name.as_bytes());
    }

    #[test]
    fn ack_and_reject() {
        let s = Session::new(Some(0x2107), Proto::Legacy);
        let r = &s.requests(&Action::Feedback(false))[0];
        assert_eq!(r.writes[0], [0xAA, 0x67, 0x01, 0x00]);
        let ack = Incoming::Legacy(Frame::new(0x00, [0x67, 0x00]));
        let nak = Incoming::Legacy(Frame::new(0xEE, [0x67]));
        let other = Incoming::Legacy(Frame::new(0x00, [0x6A, 0x00]));
        assert_eq!(r.expect.check(&ack), Some(Reply::Ok));
        assert_eq!(r.expect.check(&nak), Some(Reply::Rejected));
        assert_eq!(r.expect.check(&other), None);
    }

    #[test]
    fn preset_keeps_custom_curve() {
        let mut s = Session::new(Some(0x2107), Proto::Legacy);
        s.state.eq = Some(EqState { active: cat::CUSTOM, custom: vec![1.0; 7] });
        let r = &s.requests(&Action::EqPreset(cat::ENERGETIC))[0];
        assert_eq!(&r.writes[0][..6], &[0xAA, 0x97, 0x00, 0x62, 0x08, 0x08]);
        assert_eq!(r.commit, Commit::Eq(EqState { active: cat::ENERGETIC, custom: vec![1.0; 7] }));
    }

    #[test]
    fn v5_heartbeat_answered() {
        let mut s = Session::new(Some(0x2168), Proto::V5);
        let body = [0, 0, 0x02, 0x00, 0, 0];
        let pk = v5::packets(v5::DIRECT, v5::NOTIFY, &body, 180);
        let (fed, _) = feed(&mut s, &pk[0]);
        assert_eq!(fed.write_back, v5::packets(v5::DIRECT, v5::TO_DEVICE, &[0x02, 0x00, 0, 0], 180));
    }

    /// A V5 GET reply: status OK, then features.
    fn v5_reply(items: &[(u16, &[u8])]) -> Vec<u8> {
        let mut body = vec![0, 0];
        body.extend(v5::set(items));
        v5::packets(v5::DIRECT, v5::GET, &body, 500).remove(0)
    }

    #[test]
    fn xtreme5_light() {
        use v5::feat as f;
        let mut s = Session::new(Some(light::XTREME_5), Proto::V5);
        let r = s.requests(&Action::Refresh);
        let want = v5::get(&[f::LIGHT_STATUS, f::LIGHT_SHOW, f::LIGHT_COLOR]);
        assert!(r.iter().any(|q| q.writes[0].ends_with(&want)));
        let pk = v5_reply(&[(f::LIGHT_STATUS, &[0x90]), (f::LIGHT_SHOW, &[0x89]), (f::LIGHT_COLOR, &[1, 0xFF, 0, 0])]);
        feed(&mut s, &pk);
        let l = s.state.light;
        assert_eq!((l.on, l.effect, l.color), (Some(true), Some(0x89), Some((true, [0xFF, 0, 0]))));
        let r = s.requests(&Action::LightOn(false));
        assert!(r[0].writes[0].ends_with(&v5::set(&[(f::LIGHT_STATUS, &[0x10])])));
        let r = s.requests(&Action::LightColor(false, [0, 0x80, 0xFF]));
        assert!(r[0].writes[0].ends_with(&v5::set(&[(f::LIGHT_COLOR, &[0, 0, 0x80, 0xFF])])));
        // No brightness on Xtreme 5.
        assert!(s.requests(&Action::LightBrightness(50)).is_empty());
    }

    #[test]
    fn grip_light_on_via_brightness() {
        use v5::feat as f;
        let mut s = Session::new(Some(light::GRIP), Proto::V5);
        feed(&mut s, &v5_reply(&[(f::LIGHT_BRIGHTNESS, &[0xB2]), (f::LIGHT_STATUS, &[0x00])]));
        assert_eq!((s.state.light.on, s.state.light.brightness), (Some(true), Some(50)));
        let r = s.requests(&Action::LightOn(false));
        assert!(r[0].writes[0].ends_with(&v5::set(&[(f::LIGHT_BRIGHTNESS, &[0x32])])));
        let r = s.requests(&Action::LightPreset(3));
        assert!(r[0].writes[0].ends_with(&v5::set(&[(f::LIGHT_PRESET, &[3])])));
    }

    #[test]
    fn paired_devices() {
        use v5::feat as f;
        let mut s = Session::new(Some(light::GO_5), Proto::V5);
        let want = v5::get(&[f::PAIRED_DEVICES]);
        let r = s.requests(&Action::ReadUsage);
        assert_eq!((r.len(), r[0].cap), (1, cap::PAIRED));
        assert!(r[0].writes[0].ends_with(&want));
        // No list yet: nothing to operate on.
        assert!(s.requests(&Action::PairedDevice([1; 6], paired::op::FORGET)).is_empty());
        let mut item = [0u8; 39];
        item[..6].copy_from_slice(&[1; 6]);
        item[6..12].copy_from_slice(b"iPhone");
        item[38] = 0xC0;
        feed(&mut s, &v5_reply(&[(f::PAIRED_DEVICES, &item)]));
        assert_eq!(s.state.paired.as_ref().map(|l| (l.len(), l[0].active)), Some((1, true)));
        let r = s.requests(&Action::PairedDevice([1; 6], paired::op::DISCONNECT));
        assert!(r[0].writes[0].ends_with(&v5::set(&[(f::PAIRED_OPERATE, &[1, 1, 1, 1, 1, 1, 0])])));
        assert!(r[0].settle_ms > 0 && r[1].writes[0].ends_with(&want));
        assert!(s.commit(&r[0].commit));
        assert_eq!(s.state.paired.as_ref().map(|l| l[0].connected), Some(false));
        // Rejected once: never asked again.
        s.reject(cap::PAIRED);
        assert!(s.requests(&Action::ReadUsage).is_empty());
    }

    #[test]
    fn v5_product_id_sets_model() {
        let mut s = Session::new(None, Proto::V5);
        feed(&mut s, &v5_reply(&[(v5::feat::PRODUCT_ID, &[0x21, 0x68])]));
        assert_eq!((s.state.pid, s.model.map(|m| m.name)), (Some(0x2168), Some("Go 5")));
    }

    #[test]
    fn legacy_stereo() {
        let mut s = Session::new(Some(0x2107), Proto::Legacy);
        let r = s.requests(&Action::ReadInfo);
        assert!(r.iter().any(|q| q.writes[0] == [0xAA, 0xA1, 0x00] && q.cap == cap::STEREO));
        assert!(r.iter().any(|q| q.writes[0] == [0xAA, 0xE7, 0x01, 0x00] && q.cap == cap::ASSIST));
        let mut a2 = vec![0xAA, 0xA2, 0];
        a2.extend(stereo::create(true, true, stereo::LEFT, [1, 2, 3, 4], "Pair", &[9; 6]));
        a2[2] = (a2.len() - 3) as u8;
        feed(&mut s, &a2);
        let st = s.state.stereo.clone().unwrap();
        assert!(st.paired && st.partner == Some([9; 6]));
        assert_eq!((s.state.channel, s.state.role), (Some(stereo::LEFT), Some(1)));
        let r = s.requests(&Action::StereoChannel(stereo::RIGHT));
        assert_eq!(r[0].writes[0], [0xAA, 0x15, 3, 0, 0x46, 2]);
        let r = s.requests(&Action::StereoUngroup);
        assert_eq!(&r[0].writes[0][..5], &[0xAA, 0xA0, r[0].writes[0][2], 1, 1]);
        assert_eq!(r[0].writes[0][5], 2);
        assert!(s.commit(&r[0].commit) && !s.state.stereo.as_ref().unwrap().paired);
        let j = Join { primary: false, channel: 2, id: [5; 4], name: "x".into(), partner: [7; 6] };
        let r = s.requests(&Action::StereoGroup(j));
        assert_eq!(&r[0].writes[0][3..12], &[1, 1, 1, 2, 1, 1, 3, 1, 2]);
    }

    #[test]
    fn legacy_broadcast_join() {
        let mut s = Session::new(Some(0x2107), Proto::Legacy);
        assert!(s.requests(&Action::BroadcastScan(true)).is_empty());
        // A found source: address, name.
        feed(&mut s, &[0xAA, 0xE8, 14, 1, 12, 1, 6, 1, 2, 3, 4, 5, 6, 2, 2, b'T', b'V']);
        let r = s.requests(&Action::BroadcastScan(true));
        assert_eq!((r[0].writes[0].as_slice(), &r[0].expect), (&[0xAA, 0xE7, 1, 1][..], &Match::None));
        let r = s.requests(&Action::BroadcastJoin([1, 2, 3, 4, 5, 6], String::new()));
        assert_eq!(r[0].writes[0], [0xAA, 0xEC, 9, 1, 1, 6, 1, 2, 3, 4, 5, 6]);
        // Wrong code.
        let (_, inc) = feed(&mut s, &[0xAA, 0x00, 2, 0xEC, 1]);
        assert_eq!(r[0].expect.check(&inc[0]), Some(Reply::Rejected));
        assert_eq!(s.state.assist.as_ref().unwrap().outcome, Some(assist::Outcome::WrongCode));
    }

    #[test]
    fn v5_extras() {
        use v5::feat as f;
        let mut s = Session::new(Some(0x2169), Proto::V5);
        let r = s.requests(&Action::Refresh);
        assert!(r.iter().any(|q| q.writes[0].ends_with(&v5::get(&V5_EXTRAS)) && q.fallback.len() == 18));
        let sleep = (0x8000_0000u32 | 1800).to_le_bytes();
        feed(
            &mut s,
            &v5_reply(&[
                (f::BASS_BOOST, &[0x82]),
                (f::SMART_EQ, &[0x80]),
                (f::SLEEP, &sleep),
                (f::SONG, b"Song\0\0"),
                (f::POWER_STATUS, &[1]),
                (f::SUNSET, &[1, 0x08, 0x07, 0x10, 0x00]),
                (f::PARTY_GROUP_TYPE, &[2]),
                (f::PARTY_CHANNEL, &[2]),
            ]),
        );
        let st = &s.state;
        assert_eq!((st.bass_boost, st.smart_eq, st.sleep), (Some(2), Some(true), Some((true, 1800))));
        assert_eq!((st.song.as_deref(), st.power, st.sunset), (Some("Song"), Some(true), Some((true, 1800))));
        assert_eq!((st.stereo.as_ref().map(|x| x.paired), st.channel), (Some(true), Some(2)));
        // Player poll picks up song and sleep countdown.
        let r = s.requests(&Action::ReadPlayer);
        assert!(r[0].writes[0].ends_with(&v5::get(&[
            f::AUDIO_VOLUME,
            f::AUDIO_PLAYING,
            f::SONG,
            f::ARTIST,
            f::SLEEP_LEFT
        ])));
        // Bass boost off keeps the kind.
        let r = s.requests(&Action::BassBoost(0));
        assert!(r[0].writes[0].ends_with(&v5::set(&[(f::BASS_BOOST, &[2])])));
        let r = s.requests(&Action::Sleep(0));
        assert!(r[0].writes[0].ends_with(&v5::set(&[(f::SLEEP, &[0, 0, 0, 0])])));
        let r = s.requests(&Action::Sunset(900));
        assert!(r[0].writes[0].ends_with(&v5::set(&[(f::SUNSET, &[1, 0x84, 0x03, 0x84, 0x03])])));
        let r = s.requests(&Action::StereoGroup(Join {
            primary: true,
            channel: 1,
            id: [0; 4],
            name: "x".into(),
            partner: [0; 6],
        }));
        assert!(r[0].writes[0].ends_with(&v5::set(&[(f::PARTY_GROUP_ACTION, &[1])])));
        // A found broadcast, then join: subgroup play and group selection in one SET.
        let mut g = vec![1, 2, 3, 4, 5, 6, 1, 0x40];
        g.extend_from_slice(b"TV\0");
        let mut body = vec![0, 0];
        body.extend(v5::set(&[(f::ASSIST_GROUP, &g)]));
        feed(&mut s, &v5::packets(v5::DIRECT, v5::NOTIFY, &body, 500)[0]);
        let r = s.requests(&Action::BroadcastJoin([1, 2, 3, 4, 5, 6], String::new()));
        let sel = [1, 1, 1, 2, 3, 4, 5, 6, 0xFF];
        assert!(r[0].writes[0].ends_with(&v5::set(&[(f::ASSIST_PLAY, &[1, 0, 0]), (f::ASSIST_SELECT, &sel)])));
    }

    #[test]
    fn no_light_requests_without_lights() {
        let s = Session::new(Some(0x2107), Proto::Legacy);
        assert!(s.requests(&Action::LightOn(true)).is_empty());
        let s = Session::new(Some(0x214E), Proto::V5);
        assert!(s.light_kit().is_none());
    }
}
