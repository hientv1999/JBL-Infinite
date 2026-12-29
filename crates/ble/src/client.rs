//! Background BLE thread for UIs: send [`Command`]s, get [`Event`]s through a callback.
//! The thread owns one current-thread runtime and at most one connected speaker.

use std::collections::VecDeque;
use std::future::pending;
use std::mem::discriminant;
use std::time::Duration;

use infinite_proto::adv::Adv;
use infinite_proto::stereo;
use infinite_proto::{Action, Model, State};
use tokio::sync::mpsc;
use tokio::time::{Instant, MissedTickBehavior, interval_at, sleep, sleep_until};

use crate::{Ble, DeviceId, Found, Scan, Speaker};

const BATTERY_POLL: Duration = Duration::from_secs(60);
/// Player status poll while a UI shows it ([`Command::Watch`]).
const PLAYER_POLL: Duration = Duration::from_secs(3);

#[derive(Clone, Debug)]
pub enum Command {
    Scan(bool),
    Connect(DeviceId, Option<Adv>),
    Disconnect,
    Run(Action),
    /// Poll player status (volume, playing) while true.
    Watch(bool),
    /// Make a stereo pair with another speaker of the same model; this one plays the
    /// [`stereo`] channel and is the primary. The other is connected only meanwhile.
    Stereo(DeviceId, Option<Adv>, u8),
}

#[derive(Clone, Debug)]
pub enum Event {
    Found(Found),
    Connecting(DeviceId),
    Connected(DeviceId, Option<&'static Model>),
    State(Box<State>),
    /// A command is in flight.
    Busy(bool),
    Disconnected,
    Error(String),
}

/// Handle to the BLE thread. Dropping it ends the thread after its current command.
pub struct Client {
    tx: mpsc::UnboundedSender<Command>,
}

impl Client {
    /// Starts the thread. `sink` runs on it; hand events to the UI thread from there.
    pub fn spawn(sink: impl FnMut(Event) + Send + 'static) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::unbounded_channel();
        std::thread::Builder::new().name("ble".into()).spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build();
            match rt {
                Ok(rt) => rt.block_on(Worker::new(rx, sink).run()),
                Err(e) => {
                    let mut sink = sink;
                    sink(Event::Error(e.to_string()));
                }
            }
        })?;
        Ok(Self { tx })
    }

    pub fn send(&self, c: Command) {
        let _ = self.tx.send(c);
    }
}

/// Setters where only the latest value matters (slider drags).
fn supersedes(old: &Command, new: &Command) -> bool {
    match (old, new) {
        (Command::Run(a), Command::Run(b)) => {
            matches!(a, Action::EqCustom(_) | Action::Volume(_)) && discriminant(a) == discriminant(b)
        }
        _ => false,
    }
}

enum Wake {
    Cmd(Option<Command>),
    Found(Option<Found>),
    Note(Option<crate::Notification>),
    Poll,
    Player,
}

struct Worker<F> {
    rx: mpsc::UnboundedReceiver<Command>,
    pending: VecDeque<Command>,
    sink: F,
    spk: Option<Speaker>,
    watch: bool,
}

impl<F: FnMut(Event)> Worker<F> {
    fn new(rx: mpsc::UnboundedReceiver<Command>, sink: F) -> Self {
        Self { rx, pending: VecDeque::new(), sink, spk: None, watch: false }
    }

    /// Next command, dropping ones a later queued command supersedes. Cancel-safe.
    async fn next_cmd(rx: &mut mpsc::UnboundedReceiver<Command>, pending: &mut VecDeque<Command>) -> Option<Command> {
        let mut c = match pending.pop_front() {
            Some(c) => c,
            None => rx.recv().await?,
        };
        while let Ok(n) = rx.try_recv() {
            pending.push_back(n);
        }
        while pending.front().is_some_and(|n| supersedes(&c, n)) {
            c = pending.pop_front().unwrap();
        }
        Some(c)
    }

    async fn run(mut self) {
        let ble = match Ble::new().await {
            Ok(b) => b,
            Err(e) => return (self.sink)(Event::Error(e.to_string())),
        };
        let mut scan: Option<Scan> = None;
        let mut poll = interval_at(Instant::now() + BATTERY_POLL, BATTERY_POLL);
        poll.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut player_at: Option<Instant> = None;

        loop {
            if !self.watch || self.spk.is_none() {
                player_at = None;
            } else if player_at.is_none() {
                player_at = Some(Instant::now() + PLAYER_POLL);
            }
            let spk = &mut self.spk;
            let wake = tokio::select! {
                c = Self::next_cmd(&mut self.rx, &mut self.pending) => Wake::Cmd(c),
                f = async { match scan.as_mut() { Some(s) => s.next().await, None => pending().await } } => Wake::Found(f),
                n = async { match spk.as_mut() { Some(s) => s.notification().await, None => pending().await } } => Wake::Note(n),
                _ = poll.tick() => Wake::Poll,
                _ = async { match player_at { Some(t) => sleep_until(t).await, None => pending().await } } => Wake::Player,
            };
            match wake {
                Wake::Cmd(None) => break,
                Wake::Cmd(Some(c)) => match c {
                    Command::Scan(true) if scan.is_none() => match ble.scan().await {
                        Ok(s) => scan = Some(s),
                        Err(e) => (self.sink)(Event::Error(e.to_string())),
                    },
                    Command::Scan(false) if scan.is_some() => {
                        scan = None;
                        let _ = ble.stop_scan().await;
                    }
                    Command::Scan(_) => {}
                    Command::Connect(id, adv) => {
                        self.drop_speaker().await;
                        (self.sink)(Event::Connecting(id.clone()));
                        match ble.connect(&id, adv.as_ref()).await {
                            Ok(s) => {
                                (self.sink)(Event::Connected(id, s.model()));
                                self.spk = Some(s);
                                self.act(&Action::Refresh, true).await;
                                if self.watch {
                                    self.act(&Action::ReadInfo, false).await;
                                }
                            }
                            Err(e) => {
                                (self.sink)(Event::Error(e.to_string()));
                                (self.sink)(Event::Disconnected);
                            }
                        }
                    }
                    Command::Disconnect => self.drop_speaker().await,
                    Command::Run(a) => self.act(&a, true).await,
                    Command::Watch(on) => {
                        self.watch = on;
                        if on {
                            self.act(&Action::ReadInfo, false).await;
                        }
                    }
                    Command::Stereo(id, adv, channel) if self.spk.is_some() => {
                        (self.sink)(Event::Busy(true));
                        let r = self.stereo(&ble, &id, adv.as_ref(), channel).await;
                        (self.sink)(Event::Busy(false));
                        if let Err(e) = r {
                            (self.sink)(Event::Error(e));
                        }
                        self.act(&Action::ReadInfo, false).await;
                    }
                    Command::Stereo(..) => {}
                },
                Wake::Found(Some(f)) => (self.sink)(Event::Found(f)),
                Wake::Found(None) => scan = None,
                Wake::Note(None) => self.lost(),
                Wake::Note(Some(n)) => {
                    let Some(s) = self.spk.as_mut() else { continue };
                    match s.apply(n).await {
                        Ok(true) => (self.sink)(Event::State(Box::new(s.state().clone()))),
                        Ok(false) => {}
                        Err(_) => self.lost(),
                    }
                }
                Wake::Poll => {
                    self.act(&Action::Battery, false).await;
                    // Usage counters tick each minute; only a UI shows them.
                    if self.watch {
                        self.act(&Action::ReadUsage, false).await;
                    }
                }
                Wake::Player => {
                    player_at = None;
                    self.act(&Action::ReadPlayer, false).await;
                }
            }
        }
        self.drop_speaker().await;
    }

    /// Runs an action; `busy` reports it to the UI (not for background polls).
    async fn act(&mut self, a: &Action, busy: bool) {
        let Some(s) = self.spk.as_mut() else { return };
        if busy {
            (self.sink)(Event::Busy(true));
        }
        let r = s.run(a).await;
        let state = s.state().clone();
        if busy {
            (self.sink)(Event::Busy(false));
        }
        match r {
            Ok(true) => (self.sink)(Event::State(Box::new(state))),
            Ok(false) => {}
            Err(e) => {
                (self.sink)(Event::Error(e.to_string()));
                self.lost();
            }
        }
    }

    /// Tells both speakers, as JBL ONE does: primary first, the other ~1 s later.
    async fn stereo(&mut self, ble: &Ble, id: &DeviceId, adv: Option<&Adv>, channel: u8) -> Result<(), String> {
        let Some(main) = self.spk.as_mut() else { return Ok(()) };
        let main_mac = main.state().mac.ok_or("This speaker's Bluetooth address isn't known yet.")?;
        let name = stereo::pair_name(main.model());
        let mut other =
            ble.connect(id, adv).await.map_err(|e| format!("Couldn't connect to the other speaker: {e}"))?;
        let r = async {
            if other.proto() != main.proto() {
                return Err("Pick a speaker of the same model.".to_owned());
            }
            other.run(&Action::ReadMac).await.map_err(|e| e.to_string())?;
            let other_mac = other.state().mac.ok_or("The other speaker didn't report its Bluetooth address.")?;
            let seed =
                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
            let (a, b) = stereo::joins(channel, stereo::group_id(seed), &name, main_mac, other_mac);
            main.run(&Action::StereoGroup(a)).await.map_err(|e| e.to_string())?;
            sleep(Duration::from_secs(1)).await;
            other.run(&Action::StereoGroup(b)).await.map_err(|e| e.to_string())?;
            // Give the pair time to link before dropping the other speaker.
            sleep(Duration::from_secs(2)).await;
            Ok(())
        }
        .await;
        let _ = other.disconnect().await;
        r
    }

    fn lost(&mut self) {
        if self.spk.take().is_some() {
            (self.sink)(Event::Disconnected);
        }
    }

    async fn drop_speaker(&mut self) {
        if let Some(s) = self.spk.take() {
            let _ = s.disconnect().await;
            (self.sink)(Event::Disconnected);
        }
    }
}
