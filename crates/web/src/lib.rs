//! Web app core, built for `wasm32-unknown-unknown`: the protocol session, the request runner
//! (as in `infinite-ble`, but driven by calls instead of async I/O) and the view as JSON.
//! `web/index.html` does the Web Bluetooth I/O and draws the view. See `tools/build-web.sh`.
//!
//! Without an advert the protocol is unknown, so a connection starts with a probe: legacy
//! device info (`AA 11 00`, which also carries the product ID), then V5 GET ProductID.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::mem::discriminant;

use infinite_proto as proto;
use proto::frame::Frame;
use proto::session::cap;
use proto::{Action, Incoming, Match, Proto, Reply, Request, Session, feat, legacy as op, v5};

mod json;
#[path = "../../app/src/view.rs"]
mod view;

use json::Json;
use view::*;

/// Re-sends after a timeout, as `infinite-ble`.
const RETRIES: u8 = 1;
const SETTLE_MAX: f64 = 2000.0;
const PROBE_LEGACY_MS: f64 = 2000.0;
const PROBE_V5_MS: f64 = 3000.0;
/// Quiet time that ends the legacy info burst during the probe.
const PROBE_SETTLE_MS: f64 = 300.0;
/// Link lost: this many requests in a row unanswered and nothing received for `LOST_MS`.
/// Browsers can be slow to report a speaker that powered off. Some speakers ignore
/// unsupported requests, so one or two silent requests alone aren't enough.
const LOST_REQUESTS: u8 = 3;
const LOST_MS: f64 = 8000.0;
/// V5 answers every read, so one silent try of a core GET (no [`cap`]) with nothing heard
/// for this long is enough: ~3–7 s after power-off with the page's 3 s player poll.
const LOST_V5_MS: f64 = 4000.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    ProbeLegacy,
    /// Legacy answered; collecting the info burst (product ID) before the first refresh.
    ProbeSettle,
    ProbeV5,
    Ready,
    Failed,
    /// The speaker went silent.
    Lost,
}

struct Wait {
    req: Request,
    tries: u8,
    deadline: f64,
    /// Replied; applying trailing frames until (quiet end, hard end).
    settle: Option<(f64, f64)>,
}

pub struct Core {
    pub s: Session,
    pub phase: Phase,
    probe_end: f64,
    inbox: Vec<Incoming>,
    queue: VecDeque<Action>,
    todo: VecDeque<Request>,
    cur: Option<Wait>,
    out: VecDeque<Vec<u8>>,
    changed: bool,
    last_rx: f64,
    /// Requests in a row that got no reply.
    silent: u8,
}

/// Setters where only the latest value matters (slider drags).
fn supersedes(old: &Action, new: &Action) -> bool {
    matches!(old, Action::EqCustom(_) | Action::Volume(_) | Action::LightBrightness(_) | Action::LightTemperature(_))
        && discriminant(old) == discriminant(new)
}

impl Core {
    /// Starts the probe. `max_write`: largest write the page will send.
    pub fn new(max_write: usize, now: f64) -> Self {
        let mut s = Session::new(None, Proto::Legacy);
        s.max_write = max_write;
        let mut c = Self {
            s,
            phase: Phase::ProbeLegacy,
            probe_end: now + PROBE_LEGACY_MS,
            inbox: Vec::new(),
            queue: VecDeque::new(),
            todo: VecDeque::new(),
            cur: None,
            out: VecDeque::new(),
            changed: true,
            last_rx: now,
            silent: 0,
        };
        c.out.push_back(Frame::new(op::REQ_DEV_INFO, []).encode());
        c
    }

    fn switch(&mut self, proto: Proto) {
        let max_write = self.s.max_write;
        self.s = Session::new(None, proto);
        self.s.max_write = max_write;
        self.inbox.clear();
    }

    fn ready(&mut self) {
        self.phase = Phase::Ready;
        self.changed = true;
        self.queue.push_back(Action::Refresh);
    }

    pub fn act(&mut self, a: Action, now: f64) {
        if self.phase != Phase::Ready {
            return;
        }
        match self.queue.back_mut() {
            Some(last) if supersedes(last, &a) => *last = a,
            _ => self.queue.push_back(a),
        }
        self.pump(now);
    }

    pub fn idle(&self) -> bool {
        self.phase == Phase::Ready && self.cur.is_none() && self.todo.is_empty() && self.queue.is_empty()
    }

    pub fn take_write(&mut self) -> Option<Vec<u8>> {
        self.out.pop_front()
    }

    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    /// When [`Core::tick`] next has work; `None` when only events matter.
    pub fn deadline(&self) -> Option<f64> {
        match self.phase {
            Phase::ProbeLegacy | Phase::ProbeSettle | Phase::ProbeV5 => Some(self.probe_end),
            Phase::Ready => self.cur.as_ref().map(|w| w.settle.map_or(w.deadline, |(q, h)| q.min(h))),
            Phase::Failed | Phase::Lost => None,
        }
    }

    pub fn feed(&mut self, data: &[u8], now: f64) {
        self.last_rx = now;
        self.silent = 0;
        match self.phase {
            Phase::ProbeLegacy if data.first() == Some(&0xAA) => {
                self.switch(Proto::Legacy);
                self.phase = Phase::ProbeSettle;
            }
            Phase::ProbeLegacy | Phase::ProbeV5 if v5::is_packet(data) => {
                if self.s.proto != Proto::V5 {
                    self.switch(Proto::V5);
                }
                self.apply(data);
                // A V5 reply to the ProductID GET, or anything V5 while waiting for one.
                if self.phase == Phase::ProbeV5 && self.s.state.pid.is_some() {
                    self.inbox.clear();
                    self.ready();
                    self.pump(now);
                    return;
                }
                if self.phase == Phase::ProbeLegacy {
                    self.probe_v5(now);
                }
                self.inbox.clear();
                return;
            }
            Phase::ProbeLegacy | Phase::ProbeV5 | Phase::Failed | Phase::Lost => return,
            _ => {}
        }
        self.apply(data);
        if self.phase == Phase::ProbeSettle {
            self.inbox.clear();
            self.probe_end = now + PROBE_SETTLE_MS;
            return;
        }
        let Some(w) = self.cur.as_mut() else {
            self.inbox.clear();
            self.pump(now);
            return;
        };
        if let Some((q, h)) = w.settle.as_mut() {
            *q = (now + f64::from(w.req.settle_ms)).min(*h);
            self.inbox.clear();
            return;
        }
        let reply = self.inbox.iter().find_map(|i| w.req.expect.check(i));
        self.inbox.clear();
        match reply {
            Some(Reply::Ok) => {
                self.changed |= self.s.commit(&w.req.commit);
                if w.req.settle_ms > 0 {
                    w.settle = Some((now + f64::from(w.req.settle_ms), now + SETTLE_MAX));
                } else {
                    self.finish(true, now);
                }
            }
            Some(Reply::Rejected) => {
                self.s.reject(w.req.cap);
                self.finish(false, now);
            }
            None => {}
        }
    }

    fn apply(&mut self, data: &[u8]) {
        let fed = self.s.feed(data, &mut self.inbox);
        self.out.extend(fed.write_back);
        if let Some(a) = fed.follow_up
            && !self.queue.contains(&a)
        {
            self.queue.push_back(a);
        }
        self.changed |= fed.changed;
    }

    fn probe_v5(&mut self, now: f64) {
        self.phase = Phase::ProbeV5;
        self.probe_end = now + PROBE_V5_MS;
        if self.s.proto != Proto::V5 {
            self.switch(Proto::V5);
        }
        let get = v5::get(&[v5::feat::PRODUCT_ID]);
        self.out.extend(v5::packets(v5::DIRECT, v5::GET, &get, self.s.max_write));
    }

    pub fn tick(&mut self, now: f64) {
        match self.phase {
            Phase::ProbeLegacy if now >= self.probe_end => self.probe_v5(now),
            Phase::ProbeSettle if now >= self.probe_end => {
                self.ready();
                self.pump(now);
            }
            Phase::ProbeV5 if now >= self.probe_end => {
                self.phase = Phase::Failed;
                self.changed = true;
            }
            Phase::Ready => {
                let Some(w) = self.cur.as_mut() else { return self.pump(now) };
                match w.settle {
                    Some((q, h)) if now >= q.min(h) => self.finish(true, now),
                    Some(_) => {}
                    None if now < w.deadline => {}
                    None if self.s.proto == Proto::V5
                        && w.req.cap == 0
                        && w.req.expect == (Match::V5 { cmd: v5::GET })
                        && now - self.last_rx >= LOST_V5_MS =>
                    {
                        self.phase = Phase::Lost;
                        self.changed = true;
                    }
                    None if w.tries < RETRIES => {
                        w.tries += 1;
                        w.deadline = now + f64::from(w.req.timeout_ms);
                        self.out.extend(w.req.writes.iter().cloned());
                    }
                    None => {
                        self.silent += 1;
                        if self.silent >= LOST_REQUESTS && now - self.last_rx >= LOST_MS {
                            self.phase = Phase::Lost;
                            self.changed = true;
                            return;
                        }
                        // Silent on every try: treat as unsupported so a refresh doesn't stall on it again.
                        self.s.reject(w.req.cap);
                        self.finish(false, now);
                    }
                }
            }
            _ => {}
        }
    }

    fn finish(&mut self, ok: bool, now: f64) {
        if let Some(w) = self.cur.take()
            && !ok
        {
            for f in w.req.fallback.into_iter().rev() {
                self.todo.push_front(f);
            }
        }
        self.changed = true;
        self.pump(now);
    }

    /// Starts the next request if none is in flight.
    fn pump(&mut self, now: f64) {
        while self.cur.is_none() {
            let Some(r) = self.todo.pop_front() else {
                let Some(a) = self.queue.pop_front() else { return };
                self.todo.extend(self.s.requests(&a));
                continue;
            };
            self.inbox.clear();
            self.out.extend(r.writes.iter().cloned());
            if r.expect == Match::None {
                self.changed |= self.s.commit(&r.commit);
                continue;
            }
            self.cur = Some(Wait { deadline: now + f64::from(r.timeout_ms), req: r, tries: 0, settle: None });
        }
    }

    // ---- UI commands ----

    fn eq_kind(&self) -> proto::EqKind {
        self.s.eq_kind()
    }

    /// A UI command (see `web/index.html`), mapped to an action with the current state.
    pub fn command(&mut self, code: u32, arg: i32, now: f64) {
        let s = &self.s.state;
        let m = self.s.model;
        let on = arg != 0;
        let a = match code {
            0 => Action::Refresh,
            1 => Action::Battery,
            2 => Action::ReadPlayer,
            3 => Action::ReadUsage,
            4 => Action::ReadInfo,
            5 => Action::Identify,
            10 => Action::Feedback(on),
            11 => Action::PlaytimeBoost(on),
            12 => Action::AuracastQuality(on),
            13 => {
                let secs = s.auto_standby.map(|t| t.1).filter(|&x| x > 0).unwrap_or(DEFAULT_TIMER_SECS);
                Action::AutoStandby(on, secs)
            }
            14 => {
                let secs = s.auto_power_off.map(|t| t.1).filter(|&x| x > 0).unwrap_or(DEFAULT_TIMER_SECS);
                Action::AutoPowerOff(on, secs)
            }
            15 => Action::LinkMode(arg.clamp(0, 2) as u8),
            20 => Action::Volume(arg.clamp(0, 32) as u8),
            21 => Action::Play(!s.playing.unwrap_or(false)),
            22 => Action::Next,
            23 => Action::Prev,
            30 => {
                let Some(&(_, c)) = presets(self.eq_kind()).get(arg as usize) else { return };
                if is_custom(c) {
                    let n = band_shape(self.eq_kind()).len();
                    let mut g = s.eq.as_ref().map(|e| e.custom.clone()).unwrap_or_default();
                    g.resize(n, 0.0);
                    Action::EqCustom(g)
                } else {
                    Action::EqPreset(c)
                }
            }
            40 => Action::LightOn(on),
            41 => {
                let Some(&e) = light_effects(m, s).get(arg as usize) else { return };
                Action::LightEffect(e)
            }
            42 => Action::LightBrightness(arg.clamp(0, 100) as u8),
            43 => Action::LightTemperature(arg.clamp(0, 100) as u8),
            44 => Action::LightPreset(arg.clamp(0, 3) as u8 + 1),
            45 => Action::LightColor(on, s.light.color.map_or(SWATCHES[0], |c| c.1)),
            46 => {
                let Some(&rgb) = SWATCHES.get(arg as usize) else { return };
                Action::LightColor(false, rgb)
            }
            // Paired device `arg`: 50 disconnect, 51 connect, 52 forget.
            50..=52 => {
                let Some(p) = s.paired.as_ref().and_then(|l| l.get(arg as usize)) else { return };
                Action::PairedDevice(p.mac, (code - 50) as u8)
            }
            _ => return,
        };
        self.act(a, now);
    }

    /// The view as JSON: everything the page draws.
    pub fn view(&self) -> String {
        let s = &self.s.state;
        let m = self.s.model;
        let kind = self.eq_kind();
        let has = |f| m.is_some_and(|m| m.has(f));
        let mut j = Json::obj();
        j.str(
            "phase",
            match self.phase {
                Phase::ProbeLegacy | Phase::ProbeSettle | Phase::ProbeV5 => "probing",
                Phase::Ready => "ready",
                Phase::Failed => "failed",
                Phase::Lost => "lost",
            },
        );
        j.bool("busy", !self.idle());
        j.str("name", s.name.as_deref().unwrap_or(""));
        j.str("model", m.map_or("Unknown model", |m| m.name));
        j.int("battery", s.battery.map_or(-1, |b| b.percent.into()));
        j.bool("charging", s.battery.is_some_and(|b| b.charging));

        // Where play/volume can't be set, the speaker's values are fixed (Flip 7): don't show them.
        let control = m.is_some_and(|m| m.player_control()) && s.unsupported & cap::PLAYER == 0;
        j.bool("control", control);
        j.bool("hasPlayer", control && (s.volume.is_some() || s.playing.is_some()));
        j.bool("playing", s.playing.unwrap_or(false));
        j.int("volume", s.volume.unwrap_or(0).into());
        j.str("source", &source(s));

        let shape = band_shape(kind);
        let pre = presets(kind);
        j.bool("hasEq", !shape.is_empty() && (s.eq.is_some() || s.unsupported & cap::EQ == 0));
        j.bool("eqCustom", pre.is_empty() || s.eq.as_ref().is_some_and(|e| is_custom(e.active)));
        j.strs("presets", pre.iter().map(|p| p.0));
        j.int("preset", preset_index(kind, s).map_or(0, |i| i as i64));
        let gains = s.eq.as_ref().map(|e| e.custom.as_slice()).unwrap_or(&[]);
        j.key("bands");
        j.open('[');
        for (i, &(label, min, max, step)) in shape.iter().enumerate() {
            let mut b = Json::obj();
            b.str("label", label);
            b.num("value", gains.get(i).copied().unwrap_or(0.0));
            b.num("min", min);
            b.num("max", max);
            b.num("step", step);
            j.raw(&b.close());
        }
        j.close_in(']');
        j.num("eqMin", shape.iter().map(|b| b.1).fold(0.0, f32::min));
        j.num("eqMax", shape.iter().map(|b| b.2).fold(0.0, f32::max));

        j.opt_bool("feedback", s.feedback);
        j.opt_bool("boost", s.playtime_boost);
        let legacy_quality = self.s.proto != Proto::V5 && has(feat::AURACAST_QUALITY);
        j.bool("hasQuality", s.auracast_quality.is_some() || legacy_quality);
        j.bool("quality", s.auracast_quality.unwrap_or(false));
        j.bool("hasTimers", s.auto_standby.is_some() || s.auto_power_off.is_some());
        j.bool("standby", s.auto_standby.is_some_and(|t| t.0));
        j.bool("powerOff", s.auto_power_off.is_some_and(|t| t.0));
        let link = has(feat::AURACAST) || m.is_some_and(|m| !m.has(feat::NO_PARTYBOOST));
        j.bool("hasLink", self.s.proto != Proto::V5 && link);

        let l = &s.light;
        match light_kit(m).filter(|_| l.known()) {
            None => j.null("light"),
            Some(k) => {
                let fx = light_effects(m, s);
                let mut o = Json::obj();
                o.bool("on", l.on.unwrap_or(false));
                o.strs("effects", fx.iter().map(|&e| proto::light::effect_name(e).unwrap_or("Effect")));
                o.int("effect", l.effect.and_then(|e| fx.iter().position(|&x| x == e)).map_or(-1, |i| i as i64));
                o.bool("hasBrightness", k.brightness);
                o.int("brightness", l.brightness.unwrap_or(0).into());
                o.bool("hasTemp", k.temperature);
                o.int("temp", l.temperature.unwrap_or(0).into());
                o.bool("hasPreset", k.presets);
                o.int("preset", l.preset.map_or(-1, |p| i64::from(p) - 1));
                o.bool("hasColor", k.color);
                let (cycle, rgb) = l.color.unwrap_or((false, [0; 3]));
                o.bool("cycle", cycle);
                o.int("color", SWATCHES.iter().position(|&c| c == rgb).map_or(-1, |i| i as i64));
                o.bool("colorOff", light_color_off(s));
                j.key("light");
                j.raw(&o.close());
            }
        }
        let hex = |[r, g, b]: [u8; 3]| format!("#{r:02x}{g:02x}{b:02x}");
        j.strs("swatches", SWATCHES.iter().map(|&c| hex(c)));

        j.key("info");
        j.open('[');
        for r in info_rows(m, s) {
            let mut o = Json::obj();
            o.str("label", r.label);
            o.str("value", &r.value);
            o.bool("sub", r.sub);
            j.raw(&o.close());
        }
        j.close_in(']');

        j.key("paired");
        j.open('[');
        for r in paired_rows(s) {
            let mut o = Json::obj();
            o.str("name", &r.name);
            o.str("status", r.status);
            o.bool("connected", r.connected);
            j.raw(&o.close());
        }
        j.close_in(']');
        j.close()
    }
}

// ---- WebAssembly exports: one core per page, a shared byte buffer for transfers.
// Unmangled on wasm only: names like `rename` would clash with libc on a host build.

thread_local! {
    static CORE: RefCell<Option<Core>> = const { RefCell::new(None) };
    static BUF: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn with<R>(f: impl FnOnce(&mut Core) -> R) -> Option<R> {
    CORE.with_borrow_mut(|c| c.as_mut().map(f))
}

/// Puts bytes in the shared buffer; returns their length.
fn put(b: &[u8]) -> i32 {
    BUF.with_borrow_mut(|v| {
        v.clear();
        v.extend_from_slice(b);
    });
    b.len() as i32
}

/// The shared buffer, at least `n` bytes; the page writes input here.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn buf(n: usize) -> *mut u8 {
    BUF.with_borrow_mut(|v| {
        if v.len() < n {
            v.resize(n, 0);
        }
        v.as_mut_ptr()
    })
}

#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn start(max_write: i32, now: f64) {
    let c = Core::new(max_write.clamp(20, 509) as usize, now);
    CORE.with_borrow_mut(|x| *x = Some(c));
}

#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn stop() {
    CORE.with_borrow_mut(|x| *x = None);
}

/// Feeds `n` notification bytes from the shared buffer.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn feed(n: usize, now: f64) {
    let data = BUF.with_borrow(|v| v[..n.min(v.len())].to_vec());
    with(|c| c.feed(&data, now));
}

#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn tick(now: f64) {
    with(|c| c.tick(now));
}

#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn command(code: u32, arg: i32, now: f64) {
    with(|c| c.command(code, arg, now));
}

/// Custom EQ: `n` gains in tenths of a dB, i16 LE, from the shared buffer.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn eq_custom(n: usize, now: f64) {
    let g: Vec<f32> = BUF.with_borrow(|v| {
        v.as_chunks::<2>().0.iter().take(n).map(|b| f32::from(i16::from_le_bytes(*b)) / 10.0).collect()
    });
    with(|c| c.act(Action::EqCustom(g), now));
}

/// Rename to `n` UTF-8 bytes from the shared buffer.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn rename(n: usize, now: f64) {
    let name = BUF.with_borrow(|v| String::from_utf8_lossy(&v[..n.min(v.len())]).trim().to_owned());
    if !name.is_empty() {
        with(|c| c.act(Action::Rename(name), now));
    }
}

/// Next write into the shared buffer: its length, or -1.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn take_write() -> i32 {
    with(Core::take_write).flatten().map_or(-1, |w| put(&w))
}

/// Milliseconds (page clock) when `tick` next has work, or -1.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn deadline() -> f64 {
    with(|c| c.deadline()).flatten().unwrap_or(-1.0)
}

#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn idle() -> i32 {
    with(|c| c.idle()).unwrap_or(false).into()
}

/// The view JSON into the shared buffer if it changed: its length, or -1.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn view() -> i32 {
    with(|c| c.take_changed().then(|| c.view())).flatten().map_or(-1, |v| put(v.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drain(c: &mut Core) -> Vec<Vec<u8>> {
        std::iter::from_fn(|| c.take_write()).collect()
    }

    #[test]
    fn legacy_probe_then_refresh() {
        let mut c = Core::new(180, 0.0);
        assert_eq!(drain(&mut c), [vec![0xAA, 0x11, 0x00]]);
        // Product ID token 42 = 2107 (Flip 7), then battery.
        c.feed(&[0xAA, 0x12, 0x04, 0x00, 0x42, 0x21, 0x07], 10.0);
        c.feed(&[0xAA, 0x12, 0x03, 0x00, 0x44, 0x32], 20.0);
        c.feed(&[0xAA, 0x12, 0x03, 0x00, 0x45, 0x02], 30.0);
        assert_eq!(c.phase, Phase::ProbeSettle);
        c.tick(400.0);
        assert_eq!(c.phase, Phase::Ready);
        assert_eq!(c.s.model.map(|m| m.name), Some("Flip 7"));
        // Refresh starts with device info.
        assert_eq!(drain(&mut c)[0], [0xAA, 0x11, 0x00]);
        let v = c.view();
        assert!(v.contains("\"model\":\"Flip 7\""), "{v}");
        assert!(v.contains("\"battery\":50"), "{v}");
        assert!(v.contains(r#"{"label":"Linked devices","value":"2","sub":false}"#), "{v}");
    }

    #[test]
    fn silent_speaker_is_lost() {
        let mut c = Core::new(180, 0.0);
        drain(&mut c);
        c.feed(&[0xAA, 0x12, 0x04, 0x00, 0x42, 0x21, 0x07], 10.0);
        c.tick(400.0);
        assert_eq!(c.phase, Phase::Ready);
        // Two silent requests (1.5 s × 2 tries each) aren't enough...
        let mut t = 400.0;
        while c.silent < 2 {
            t += 100.0;
            c.tick(t);
        }
        assert_eq!(c.phase, Phase::Ready);
        // ...a reply resets the count; then three in a row with nothing received is.
        c.feed(&[0xAA, 0x12, 0x03, 0x00, 0x44, 0x32], t);
        assert_eq!(c.silent, 0);
        while c.phase == Phase::Ready && t < 60_000.0 {
            t += 100.0;
            c.tick(t);
        }
        assert_eq!(c.phase, Phase::Lost);
        assert!(c.view().contains(r#""phase":"lost""#));
    }

    #[test]
    fn silent_v5_is_lost_fast() {
        let mut c = Core::new(180, 0.0);
        drain(&mut c);
        c.tick(2500.0);
        let mut body = vec![0, 0];
        body.extend(v5::set(&[(v5::feat::PRODUCT_ID, &[0x21, 0x69])]));
        c.feed(&v5::packets(v5::DIRECT, v5::GET, &body, 500)[0], 2600.0);
        assert_eq!(c.phase, Phase::Ready);
        // The refresh GET goes unanswered: one retry, then lost.
        let mut t = 2600.0;
        while c.phase == Phase::Ready && t < 30_000.0 {
            t += 100.0;
            c.tick(t);
        }
        assert_eq!(c.phase, Phase::Lost);
        assert!(t - 2600.0 <= 7000.0, "{t}");
    }

    #[test]
    fn v5_probe_after_silence() {
        let mut c = Core::new(180, 0.0);
        drain(&mut c);
        c.tick(2500.0);
        assert_eq!(c.phase, Phase::ProbeV5);
        let w = drain(&mut c);
        assert!(w[0].ends_with(&v5::get(&[v5::feat::PRODUCT_ID])));
        let mut body = vec![0, 0];
        body.extend(v5::set(&[(v5::feat::PRODUCT_ID, &[0x21, 0x69])]));
        c.feed(&v5::packets(v5::DIRECT, v5::GET, &body, 500)[0], 2600.0);
        assert_eq!(c.phase, Phase::Ready);
        assert_eq!(c.s.model.map(|m| m.name), Some("Xtreme 5"));
        assert!(!drain(&mut c).is_empty());
        // A paired list, as a notification.
        let mut item = [0u8; 39];
        item[6..12].copy_from_slice(b"iPhone");
        item[38] = 0x80;
        let mut body = vec![0, 0];
        body.extend(v5::set(&[(v5::feat::PAIRED_DEVICES, &item)]));
        c.feed(&v5::packets(v5::DIRECT, v5::NOTIFY, &body, 500)[0], 2700.0);
        let v = c.view();
        assert!(v.contains(r#""paired":[{"name":"iPhone","status":"Connected","connected":true}]"#), "{v}");
        assert!(v.contains(r#"{"label":"Linked devices","value":"1","sub":false}"#), "{v}");
    }

    #[test]
    fn retries_then_fallback_and_supersede() {
        let mut c = Core::new(180, 0.0);
        c.feed(&[0xAA, 0x12, 0x04, 0x00, 0x42, 0x21, 0x07], 0.0);
        c.tick(400.0);
        drain(&mut c);
        // Silent speaker: one retry, then the next request.
        c.tick(400.0 + 1600.0);
        assert_eq!(drain(&mut c)[0], [0xAA, 0x11, 0x00]);
        c.tick(400.0 + 3200.0);
        assert!(!drain(&mut c).is_empty());
        c.act(Action::Volume(3), 4000.0);
        c.act(Action::Volume(9), 4000.0);
        assert_eq!(c.queue.iter().filter(|a| matches!(a, Action::Volume(_))).count(), 1);
    }

    #[test]
    fn failed_probe() {
        let mut c = Core::new(180, 0.0);
        c.tick(2500.0);
        c.tick(6000.0);
        assert_eq!(c.phase, Phase::Failed);
        assert!(c.view().contains("\"phase\":\"failed\""));
    }
}
