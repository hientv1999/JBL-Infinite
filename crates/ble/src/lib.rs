//! BLE transport: scan for speakers, connect, and run [`Session`] requests one at a time.
//! [`Client`] wraps it in a background thread for UIs.

mod client;

use std::collections::VecDeque;
use std::fmt;
use std::pin::Pin;
use std::time::Duration;

use btleplug::api::bleuuid::uuid_from_u16;
use btleplug::api::{
    Central, CentralEvent, CentralState, Characteristic, Manager as _, Peripheral as _, ScanFilter, ValueNotification,
    WriteType,
};
use btleplug::platform::{Adapter, Manager, Peripheral};
use futures_util::{Stream, StreamExt};
use infinite_proto::adv::{self, Adv, AdvKind};
use infinite_proto::session::{Incoming, Reply};
use infinite_proto::{Action, Match, Model, Proto, Request, Session, State, gatt, lookup};
use tokio::time::{Instant, timeout, timeout_at};

pub use btleplug::platform::PeripheralId as DeviceId;
pub use client::{Client, Command, Event};
pub use infinite_proto as proto;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// macOS blocks adapter creation while the permission prompt is up or access is denied.
const READY_TIMEOUT: Duration = Duration::from_secs(15);
/// Re-sends after a timeout. A silent speaker costs `(1 + RETRIES) × timeout`.
const RETRIES: u8 = 1;
/// Upper bound on a settle wait, whatever the speaker keeps sending.
const SETTLE_MAX: Duration = Duration::from_secs(2);

#[derive(Debug)]
pub enum Error {
    Ble(btleplug::Error),
    NoAdapter,
    /// Bluetooth is off, or the app has no Bluetooth permission (macOS waits silently).
    NotReady,
    /// Connected, but the control service isn't there.
    NoService,
    Timeout,
    Disconnected,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Ble(e) => write!(f, "bluetooth: {e}"),
            Error::NoAdapter => f.write_str("no bluetooth adapter"),
            Error::NotReady => f.write_str("bluetooth is off or permission was not granted"),
            Error::NoService => f.write_str("not a supported speaker (no control service)"),
            Error::Timeout => f.write_str("timed out"),
            Error::Disconnected => f.write_str("disconnected"),
        }
    }
}

impl std::error::Error for Error {}

impl From<btleplug::Error> for Error {
    fn from(e: btleplug::Error) -> Self {
        Error::Ble(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02X}")).collect::<Vec<_>>().join(" ")
}

/// A speaker seen while scanning.
#[derive(Clone, Debug)]
pub struct Found {
    pub id: DeviceId,
    pub name: Option<String>,
    pub rssi: Option<i16>,
    pub adv: Adv,
    pub model: Option<&'static Model>,
}

impl Found {
    pub fn proto(&self) -> Proto {
        proto_for(Some(&self.adv), self.model)
    }

    /// Display name: advertised name, else model name, else PID.
    pub fn label(&self) -> String {
        match (&self.name, self.model) {
            (Some(n), _) => n.clone(),
            (None, Some(m)) => format!("JBL {}", m.name),
            (None, None) => format!("Speaker {:04X}", self.adv.pid),
        }
    }
}

fn proto_for(adv: Option<&Adv>, model: Option<&Model>) -> Proto {
    match (model, adv) {
        (Some(m), _) => m.proto,
        (None, Some(a)) if a.kind == AdvKind::V5 => Proto::V5,
        _ => Proto::Legacy,
    }
}

pub struct Ble {
    adapter: Adapter,
}

impl Ble {
    /// Opens the first Bluetooth adapter.
    pub async fn new() -> Result<Self> {
        let open = async {
            let manager = Manager::new().await?;
            manager.adapters().await?.into_iter().next().ok_or(Error::NoAdapter)
        };
        let adapter = timeout(READY_TIMEOUT, open).await.map_err(|_| Error::NotReady)??;
        if adapter.adapter_state().await? == CentralState::PoweredOff {
            return Err(Error::NotReady);
        }
        Ok(Self { adapter })
    }

    /// Starts scanning. Results come from [`Scan::next`]; stop with [`Ble::stop_scan`].
    pub async fn scan(&self) -> Result<Scan> {
        let events = self.adapter.events().await?;
        self.adapter.start_scan(ScanFilter::default()).await?;
        Ok(Scan { events, adapter: self.adapter.clone() })
    }

    pub async fn stop_scan(&self) -> Result<()> {
        Ok(self.adapter.stop_scan().await?)
    }

    /// Connects to a speaker found by a scan in this process (CoreBluetooth needs that).
    pub async fn connect(&self, id: &DeviceId, adv: Option<&Adv>) -> Result<Speaker> {
        let p = self.adapter.peripheral(id).await?;
        if !p.is_connected().await? {
            timeout(CONNECT_TIMEOUT, p.connect()).await.map_err(|_| Error::Timeout)??;
        }
        match Speaker::open(p.clone(), adv).await {
            Ok(s) => Ok(s),
            Err(e) => {
                let _ = p.disconnect().await;
                Err(e)
            }
        }
    }
}

type Events = Pin<Box<dyn Stream<Item = CentralEvent> + Send>>;

pub struct Scan {
    events: Events,
    adapter: Adapter,
}

impl Scan {
    /// Next speaker advertisement (repeats for the same speaker as its data changes).
    /// `None` when the adapter's event stream ends.
    pub async fn next(&mut self) -> Option<Found> {
        let v5_uuid = uuid_from_u16(gatt::SVC_DATA_V5);
        loop {
            let (id, adv) = match self.events.next().await? {
                CentralEvent::ManufacturerDataAdvertisement { id, manufacturer_data } => {
                    match manufacturer_data.get(&gatt::COMPANY_HARMAN).and_then(|d| adv::parse_legacy(d)) {
                        Some(a) => (id, a),
                        None => continue,
                    }
                }
                CentralEvent::ServiceDataAdvertisement { id, service_data } => {
                    match service_data.get(&v5_uuid).and_then(|d| adv::parse_v5(d)) {
                        Some(a) => (id, a),
                        None => continue,
                    }
                }
                _ => continue,
            };
            let props = match self.adapter.peripheral(&id).await {
                Ok(p) => p.properties().await.ok().flatten(),
                Err(_) => None,
            };
            let (name, rssi) = props.map_or((None, None), |p| (p.local_name, p.rssi));
            return Some(Found { id, name, rssi, model: lookup(adv.pid), adv });
        }
    }
}

impl Scan {
    /// Debug: the next advertisement from any device, as one line (name, RSSI, manufacturer and service data).
    pub async fn next_debug(&mut self) -> Option<String> {
        use std::fmt::Write;
        loop {
            let id = match self.events.next().await? {
                CentralEvent::DeviceDiscovered(id)
                | CentralEvent::DeviceUpdated(id)
                | CentralEvent::ManufacturerDataAdvertisement { id, .. }
                | CentralEvent::ServiceDataAdvertisement { id, .. } => id,
                _ => continue,
            };
            let Ok(p) = self.adapter.peripheral(&id).await else { continue };
            let Ok(Some(pr)) = p.properties().await else { continue };
            let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02X}")).collect::<String>();
            let mut s = format!("{id} {:?} rssi {:?}", pr.local_name.as_deref().unwrap_or("-"), pr.rssi);
            for (k, v) in &pr.manufacturer_data {
                let _ = write!(s, " mfr[{k:04X}]={}", hex(v));
            }
            for (k, v) in &pr.service_data {
                let _ = write!(s, " svc[{k}]={}", hex(v));
            }
            if !pr.services.is_empty() {
                let _ = write!(s, " services={:?}", pr.services);
            }
            return Some(s);
        }
    }
}

type Notifications = Pin<Box<dyn Stream<Item = ValueNotification> + Send>>;

/// An unsolicited notification, from [`Speaker::notification`].
pub struct Notification(ValueNotification);

/// A connected speaker. Not `Clone`: one owner sends one request at a time.
pub struct Speaker {
    p: Peripheral,
    tx: Characteristic,
    rx: Notifications,
    session: Session,
    inbox: Vec<Incoming>,
    /// Follow-up actions the speaker asked for (e.g. re-read the EQ after a button press).
    queue: VecDeque<Action>,
    /// Log every write and notification to stderr.
    pub trace: bool,
}

impl Speaker {
    async fn open(p: Peripheral, adv: Option<&Adv>) -> Result<Self> {
        p.discover_services().await?;
        let chars = p.characteristics();
        let find = |u: u128| chars.iter().find(|c| c.uuid.as_u128() == u).cloned();
        let (Some(rx_char), Some(tx)) = (find(gatt::NOTIFY), find(gatt::WRITE)) else {
            return Err(Error::NoService);
        };
        // Take the stream before subscribing so nothing is missed.
        let rx = p.notifications().await?;
        p.subscribe(&rx_char).await?;

        let pid = adv.map(|a| a.pid);
        let mut session = Session::new(pid, proto_for(adv, pid.and_then(lookup)));
        // MTU minus the 3-byte ATT header; btleplug may report 23 before negotiation.
        session.max_write = (p.mtu() as usize).saturating_sub(3).clamp(20, 509);
        Ok(Self { p, tx, rx, session, inbox: Vec::new(), queue: VecDeque::new(), trace: false })
    }

    pub fn state(&self) -> &State {
        &self.session.state
    }

    pub fn model(&self) -> Option<&'static Model> {
        self.session.model
    }

    pub fn proto(&self) -> Proto {
        self.session.proto
    }

    /// Whether this speaker has a way to do `a` (it may still reject it).
    pub fn can(&self, a: &Action) -> bool {
        !self.session.requests(a).is_empty()
    }

    pub async fn disconnect(&self) -> Result<()> {
        Ok(self.p.disconnect().await?)
    }

    async fn write(&self, data: &[u8]) -> Result<()> {
        if self.trace {
            eprintln!("> {}", hex(data));
        }
        Ok(self.p.write(&self.tx, data, WriteType::WithResponse).await?)
    }

    /// Waits for one notification until `deadline`. `None` on timeout, else whether state changed.
    async fn recv(&mut self, deadline: Instant) -> Result<Option<bool>> {
        match timeout_at(deadline, self.rx.next()).await {
            Err(_) => Ok(None),
            Ok(None) => Err(Error::Disconnected),
            Ok(Some(n)) => self.feed(n).await.map(Some),
        }
    }

    /// Waits for the next unsolicited notification; `None` once disconnected.
    /// Cancel-safe (for `select!`); pass the result to [`Speaker::apply`].
    pub async fn notification(&mut self) -> Option<Notification> {
        self.rx.next().await.map(Notification)
    }

    /// Applies a notification from [`Speaker::notification`] and runs any follow-ups.
    pub async fn apply(&mut self, n: Notification) -> Result<bool> {
        let mut changed = self.feed(n.0).await?;
        self.inbox.clear();
        if let Some(a) = self.queue.pop_front() {
            changed |= self.run(&a).await?;
        }
        Ok(changed)
    }

    async fn feed(&mut self, n: ValueNotification) -> Result<bool> {
        if n.uuid.as_u128() != gatt::NOTIFY {
            return Ok(false);
        }
        if self.trace {
            eprintln!("< {}", hex(&n.value));
        }
        let fed = self.session.feed(&n.value, &mut self.inbox);
        for w in &fed.write_back {
            self.write(w).await?;
        }
        if let Some(a) = fed.follow_up
            && !self.queue.contains(&a)
        {
            self.queue.push_back(a);
        }
        Ok(fed.changed)
    }

    /// Applies notifications until quiet for `quiet`.
    async fn settle(&mut self, quiet: Duration) -> Result<bool> {
        let end = Instant::now() + SETTLE_MAX;
        let mut changed = false;
        while let Some(c) = self.recv((Instant::now() + quiet).min(end)).await? {
            changed |= c;
            self.inbox.clear();
        }
        Ok(changed)
    }

    /// Sends one request and waits for its reply. Returns (state changed, reply or `None` on timeout).
    async fn request(&mut self, r: &Request) -> Result<(bool, Option<Reply>)> {
        let mut changed = false;
        for _ in 0..=RETRIES {
            self.inbox.clear();
            for w in &r.writes {
                self.write(w).await?;
            }
            if r.expect == Match::None {
                return Ok((self.session.commit(&r.commit), Some(Reply::Ok)));
            }
            let deadline = Instant::now() + Duration::from_millis(r.timeout_ms.into());
            while let Some(c) = self.recv(deadline).await? {
                changed |= c;
                let reply = self.inbox.iter().find_map(|i| r.expect.check(i));
                self.inbox.clear();
                match reply {
                    Some(Reply::Ok) => {
                        changed |= self.session.commit(&r.commit);
                        if r.settle_ms > 0 {
                            changed |= self.settle(Duration::from_millis(r.settle_ms.into())).await?;
                        }
                        return Ok((changed, Some(Reply::Ok)));
                    }
                    Some(Reply::Rejected) => {
                        self.session.reject(r.cap);
                        return Ok((changed, Some(Reply::Rejected)));
                    }
                    None => {}
                }
            }
        }
        // Silent on every try: treat as unsupported so a refresh doesn't stall on it again.
        self.session.reject(r.cap);
        Ok((changed, None))
    }

    /// Runs an action and any follow-ups. Returns whether the state changed.
    /// A rejected or unanswered request doesn't fail the action; check [`State::unsupported`].
    pub async fn run(&mut self, a: &Action) -> Result<bool> {
        let mut todo: VecDeque<Request> = self.session.requests(a).into();
        let mut changed = false;
        loop {
            while let Some(r) = todo.pop_front() {
                let (c, reply) = self.request(&r).await?;
                changed |= c;
                if reply != Some(Reply::Ok) {
                    for f in r.fallback.into_iter().rev() {
                        todo.push_front(f);
                    }
                }
            }
            let Some(next) = self.queue.pop_front() else { return Ok(changed) };
            todo.extend(self.session.requests(&next));
        }
    }

    /// Writes raw bytes and returns every notification until quiet for `quiet` (protocol probing).
    /// Notifications are still applied to the state.
    pub async fn probe(&mut self, data: &[u8], quiet: Duration) -> Result<Vec<Vec<u8>>> {
        self.write(data).await?;
        let end = Instant::now() + SETTLE_MAX.max(quiet * 2);
        let mut out = Vec::new();
        while let Ok(n) = timeout_at((Instant::now() + quiet).min(end), self.rx.next()).await {
            let n = n.ok_or(Error::Disconnected)?;
            out.push(n.value.clone());
            self.feed(n).await?;
            self.inbox.clear();
        }
        Ok(out)
    }

    /// Applies unsolicited notifications for up to `d`, then runs any follow-ups.
    pub async fn listen(&mut self, d: Duration) -> Result<bool> {
        let deadline = Instant::now() + d;
        let mut changed = false;
        while let Some(c) = self.recv(deadline).await? {
            changed |= c;
            self.inbox.clear();
            if !self.queue.is_empty() {
                break;
            }
        }
        if let Some(a) = self.queue.pop_front() {
            changed |= self.run(&a).await?;
        }
        Ok(changed)
    }
}
