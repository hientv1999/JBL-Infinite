//! Tray app. The tray icon lives for the whole run; the window is built when opened and
//! dropped when closed, so an idle app holds no renderer or window memory.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

slint::include_modules!();

mod glyph;
mod view;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use glyph::{poly, seg};
use infinite_ble::proto;
use infinite_ble::proto::light;
use infinite_ble::proto::session::cap;
use infinite_ble::proto::stereo;
use infinite_ble::proto::{Action, EqKind, Model, Proto, State, feat};
use infinite_ble::{Client, Command, DeviceId, Event, Found};
use slint::{
    CloseRequestResponse, ComponentHandle, Image, Model as _, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString,
    Timer, TimerMode, VecModel,
};
use view::{
    BASS_BOOST, DEFAULT_TIMER_SECS, SLEEP_MINUTES, SUNSET_MINUTES, SWATCHES, assist_note, band_shape, broadcast_rows,
    broadcasts, info_rows, is_custom, light_color_off, light_effects, light_kit, paired_rows, preset_index, presets,
    sleep_left, source, stereo_view, timer_index, timer_labels,
};

/// Scan at startup to reconnect the last speaker.
const AUTOCONNECT_SCAN: Duration = Duration::from_secs(30);
/// Scan while the window shows the speaker list.
const WINDOW_SCAN: Duration = Duration::from_secs(60);
const MAX_FOUND: usize = 24;
/// Tray glyph: infinity sign, anti-aliased, neutral grey
/// (macOS gets no template image, so it must read on light and dark menu bars).
fn tray_icon() -> Image {
    const N: u32 = 44;
    let mut px = SharedPixelBuffer::<Rgba8Pixel>::new(N, N);
    let unit = 24.0 / N as f32;
    for (i, p) in px.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = (((i as u32 % N) as f32 + 0.5) * unit, ((i as u32 / N) as f32 + 0.5) * unit);
        let a = (0.5 - glyph::infinity(x, y, 1.4) / unit).clamp(0.0, 1.0);
        *p = Rgba8Pixel { r: 0x8E, g: 0x8E, b: 0x93, a: (a * 255.0) as u8 };
    }
    Image::from_rgba8(px)
}

/// Logical icon sizes; must match app.slint.
const ICON_SPEAKER: f32 = 72.0;
const ICON_PLAY: f32 = 24.0;
const ICON_SKIP: f32 = 18.0;
const ICON_SMALL: f32 = 14.0;
const ICON_BOLT: f32 = 13.0;

/// White alpha mask, `logical` px wide at `scale`, from a signed distance in a 24-unit box.
fn icon(logical: f32, scale: f32, sdf: impl Fn(f32, f32) -> f32) -> Image {
    let n = (logical * scale).round().max(1.0) as u32;
    let unit = 24.0 / n as f32;
    let mut px = SharedPixelBuffer::<Rgba8Pixel>::new(n, n);
    for (i, p) in px.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = (((i as u32 % n) as f32 + 0.5) * unit, ((i as u32 / n) as f32 + 0.5) * unit);
        let a = (0.5 - sdf(x, y) / unit).clamp(0.0, 1.0);
        *p = Rgba8Pixel { r: 255, g: 255, b: 255, a: (a * 255.0) as u8 };
    }
    Image::from_rgba8(px)
}

fn set_icons(ui: &Main, scale: f32) {
    let g = ui.global::<Icons>();
    g.set_speaker(icon(ICON_SPEAKER, scale, |x, y| glyph::speaker(x, y, 0.45)));
    g.set_play(icon(ICON_PLAY, scale, |x, y| poly(x, y, &[(7.0, 4.5), (7.0, 19.5), (20.0, 12.0)])));
    g.set_pause(icon(ICON_PLAY, scale, |x, y| {
        (seg(x, y, (8.0, 6.0), (8.0, 18.0)) - 2.2).min(seg(x, y, (16.0, 6.0), (16.0, 18.0)) - 2.2)
    }));
    let next = |x: f32, y: f32| {
        poly(x, y, &[(4.0, 5.0), (4.0, 19.0), (15.5, 12.0)]).min(seg(x, y, (18.5, 6.0), (18.5, 18.0)) - 1.6)
    };
    g.set_next(icon(ICON_SKIP, scale, next));
    g.set_prev(icon(ICON_SKIP, scale, move |x, y| next(24.0 - x, y)));
    g.set_chevrons(icon(ICON_SMALL, scale, |x, y| {
        let up = seg(x, y, (7.5, 10.0), (12.0, 5.5)).min(seg(x, y, (12.0, 5.5), (16.5, 10.0)));
        let down = seg(x, y, (7.5, 14.0), (12.0, 18.5)).min(seg(x, y, (12.0, 18.5), (16.5, 14.0)));
        up.min(down) - 1.3
    }));
    g.set_bolt(icon(ICON_BOLT, scale, |x, y| glyph::shape(x, y, &glyph::BOLT)));
    // Cut-out around the bolt, ~1 px.
    g.set_bolt_halo(icon(ICON_BOLT, scale, |x, y| glyph::shape(x, y, &glyph::BOLT) - 2.0));
    g.set_check(icon(ICON_SMALL, scale, |x, y| {
        seg(x, y, (5.0, 12.5), (10.0, 17.5)).min(seg(x, y, (10.0, 17.5), (19.0, 6.5))) - 1.4
    }));
}

fn battery(s: &State) -> String {
    s.battery.map_or_else(String::new, |b| format!("{}%{}", b.percent, if b.charging { " charging" } else { "" }))
}

fn speaker_row(f: &Found) -> SpeakerRow {
    let mut detail = vec![f.model.map_or_else(|| format!("Unknown model {:04X}", f.adv.pid), |m| m.name.into())];
    match (f.adv.battery, f.adv.battery_level) {
        (Some(b), _) => detail.push(format!("{}%", b.percent)),
        (None, Some(l)) => detail.push(format!("battery {}/7", l)),
        _ => {}
    }
    let proto = f.proto();
    match proto {
        Proto::Unsupported => detail.push("not supported yet".into()),
        Proto::LegacyBrEdr => detail.push("may need a classic Bluetooth link".into()),
        _ => {}
    }
    SpeakerRow { name: f.label().into(), detail: detail.join(" · ").into(), supported: proto != Proto::Unsupported }
}

/// Updates a model in place so rows (and a pressed button) aren't rebuilt on every advert.
fn update_rows<T: Clone + PartialEq + 'static>(m: &VecModel<T>, rows: Vec<T>) {
    for (i, r) in rows.iter().enumerate() {
        if i >= m.row_count() {
            m.push(r.clone());
        } else if m.row_data(i).as_ref() != Some(r) {
            m.set_row_data(i, r.clone());
        }
    }
    while m.row_count() > rows.len() {
        m.remove(m.row_count() - 1);
    }
}

fn config_file() -> Option<PathBuf> {
    let env = |k| std::env::var_os(k).map(PathBuf::from);
    #[cfg(target_os = "macos")]
    let base = env("HOME").map(|h| h.join("Library/Application Support"));
    #[cfg(windows)]
    let base = env("APPDATA");
    #[cfg(all(unix, not(target_os = "macos")))]
    let base = env("XDG_CONFIG_HOME").or_else(|| env("HOME").map(|h| h.join(".config")));
    Some(base?.join("Infinite").join("last-speaker"))
}

fn load_last() -> Option<String> {
    let s = std::fs::read_to_string(config_file()?).ok()?;
    Some(s.trim().to_owned()).filter(|s| !s.is_empty())
}

fn save_last(id: &str) {
    if let Some(p) = config_file() {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(p, id);
    }
}

struct Win {
    ui: Main,
    speakers: Rc<VecModel<SpeakerRow>>,
    bands: Rc<VecModel<Band>>,
    presets: Rc<VecModel<SharedString>>,
    info: Rc<VecModel<InfoRow>>,
    effects: Rc<VecModel<SharedString>>,
    paired: Rc<VecModel<PairedDevice>>,
    broadcasts: Rc<VecModel<BroadcastRow>>,
    partners: Rc<VecModel<SpeakerRow>>,
    /// Last state pushed to the UI. Sliders only move when the speaker's value changes,
    /// so a battery update can't yank a slider the user is dragging.
    shown: Option<State>,
    /// Scale the icons were drawn at.
    icon_scale: f32,
}

struct App {
    client: Client,
    tray: Tray,
    win: Option<Win>,
    found: Vec<Found>,
    scanning: bool,
    scan_timer: Timer,
    connecting: bool,
    /// Speaker being connected, for its row in the list.
    target: Option<DeviceId>,
    /// `Some` while connected.
    model: Option<Option<&'static Model>>,
    state: State,
    busy: bool,
    error: String,
    last: Option<String>,
    link: i32,
    /// Picking the other speaker for a stereo pair.
    choosing: bool,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.borrow_mut().as_mut().map(f))
}

impl App {
    fn eq_kind(&self) -> EqKind {
        self.model.flatten().map_or(EqKind::Unknown, |m| m.eq)
    }

    fn run(&mut self, a: Action) {
        self.error.clear();
        self.client.send(Command::Run(a));
    }

    fn start_scan(&mut self, d: Duration) {
        if !self.scanning {
            self.found.clear();
        }
        self.scanning = true;
        self.client.send(Command::Scan(true));
        self.scan_timer.start(TimerMode::SingleShot, d, || {
            with_app(|a| {
                a.stop_scan();
                a.sync();
            });
        });
    }

    fn stop_scan(&mut self) {
        self.scan_timer.stop();
        if self.scanning {
            self.scanning = false;
            self.client.send(Command::Scan(false));
        }
    }

    fn connect(&mut self, i: usize) {
        if let Some(f) = self.found.get(i) {
            self.client.send(Command::Connect(f.id.clone(), Some(f.adv)));
            self.target = Some(f.id.clone());
            self.connecting = true;
            self.error.clear();
        }
    }

    /// Found speakers of the connected model, other than it: stereo partner candidates.
    fn partners(&self) -> Vec<usize> {
        let Some(pid) = self.model.flatten().map(|m| m.pid) else { return Vec::new() };
        let me = self.last.as_deref();
        (0..self.found.len())
            .filter(|&i| self.found[i].adv.pid == pid && Some(&*self.found[i].id.to_string()) != me)
            .collect()
    }

    fn pair_with(&mut self, i: usize) {
        let Some(&k) = self.partners().get(i) else { return };
        let ch = self.win.as_ref().map_or(0, |w| w.ui.get_pair_channel());
        let ch = if ch == 1 { stereo::RIGHT } else { stereo::LEFT };
        let f = &self.found[k];
        self.client.send(Command::Stereo(f.id.clone(), Some(f.adv), ch));
        self.choosing = false;
        self.stop_scan();
        self.error.clear();
        self.sync();
    }

    fn on_event(&mut self, e: Event) {
        #[cfg(debug_assertions)]
        match &e {
            Event::Found(_) => {}
            e => eprintln!("ble: {e:?}"),
        }
        match e {
            Event::Found(f) => {
                let auto = self.model.is_none() && !self.connecting && self.last.as_deref() == Some(&f.id.to_string());
                match self.found.iter().position(|x| x.id == f.id) {
                    Some(i) => self.found[i] = f,
                    None if self.found.len() < MAX_FOUND => self.found.push(f),
                    None => {}
                }
                if auto && let Some(i) = self.found.iter().position(|x| Some(x.id.to_string()) == self.last) {
                    self.connect(i);
                }
            }
            Event::Connecting(id) => {
                self.target = Some(id);
                self.connecting = true;
                self.error.clear();
            }
            Event::Connected(id, model) => {
                self.connecting = false;
                self.model = Some(model);
                self.state = State::default();
                let id = id.to_string();
                save_last(&id);
                self.last = Some(id);
                self.stop_scan();
            }
            Event::State(s) => self.state = *s,
            Event::Busy(b) => self.busy = b,
            Event::Disconnected => {
                let was = self.model.take().is_some() || self.connecting;
                self.connecting = false;
                self.choosing = false;
                self.busy = false;
                self.state = State::default();
                if was && self.win.is_some() {
                    self.start_scan(WINDOW_SCAN);
                }
            }
            Event::Error(e) => self.error = e,
        }
        self.sync();
    }

    fn sync(&mut self) {
        self.sync_tray();
        self.sync_window();
    }

    fn sync_tray(&self) {
        let s = &self.state;
        let (status, label) = match self.model {
            Some(m) => {
                let name = s.name.clone().or(m.map(|m| m.name.to_owned())).unwrap_or_else(|| "Speaker".into());
                let b = battery(s);
                let short = s.battery.map_or_else(String::new, |b| format!("{}%", b.percent));
                (if b.is_empty() { name } else { format!("{name} · {b}") }, short)
            }
            None if self.connecting => ("Connecting…".into(), String::new()),
            None => ("No speaker".into(), String::new()),
        };
        self.tray.set_status(status.into());
        self.tray.set_label(label.into());
        self.tray.set_connected(self.model.is_some());
        self.tray.set_has_boost(s.playtime_boost.is_some());
        self.tray.set_boost(s.playtime_boost.unwrap_or(false));
    }

    fn sync_window(&mut self) {
        let kind = self.eq_kind();
        let model = self.model;
        let partners: Vec<SpeakerRow> = if self.choosing {
            self.partners().into_iter().map(|i| speaker_row(&self.found[i])).collect()
        } else {
            Vec::new()
        };
        let Some(w) = self.win.as_mut() else { return };
        let scale = w.ui.window().scale_factor();
        if scale != w.icon_scale {
            set_icons(&w.ui, scale);
            w.icon_scale = scale;
        }
        let (ui, s) = (&w.ui, &self.state);
        ui.set_scanning(self.scanning);
        update_rows(&w.speakers, self.found.iter().map(speaker_row).collect());
        let target = self.target.as_ref().filter(|_| self.connecting);
        ui.set_connecting_row(target.and_then(|t| self.found.iter().position(|f| &f.id == t)).map_or(-1, |i| i as i32));
        ui.set_error(self.error.clone().into());
        ui.set_connected(model.is_some());
        ui.set_connecting(self.connecting);
        ui.set_busy(self.busy);
        let Some(m) = model else {
            w.shown = None;
            return;
        };
        let proto = m.map_or(Proto::Legacy, |m| m.proto);
        let has = |f| m.is_some_and(|m| m.has(f));
        let prev = w.shown.as_ref();
        let name: SharedString = s.name.clone().unwrap_or_default().into();
        if prev.is_none_or(|p| p.name != s.name) {
            ui.set_name_draft(name.clone());
        }
        ui.set_name(name);
        ui.set_model(m.map_or_else(|| "Unknown model".into(), |m| m.name.to_owned()).into());
        ui.set_battery(s.battery.map_or(-1, |b| b.percent.into()));
        ui.set_charging(s.battery.is_some_and(|b| b.charging));
        update_rows(
            &w.info,
            info_rows(m, s)
                .into_iter()
                .map(|r| InfoRow { label: r.label.into(), value: r.value.into(), sub: r.sub })
                .collect(),
        );
        update_rows(
            &w.paired,
            paired_rows(s)
                .into_iter()
                .map(|r| PairedDevice { name: r.name.into(), status: r.status.into(), connected: r.connected })
                .collect(),
        );

        // Where play/volume can't be set, the speaker's values are fixed (Flip 7): don't show them.
        let control = m.is_some_and(|m| m.player_control()) && s.unsupported & cap::PLAYER == 0;
        ui.set_has_player(control && (s.volume.is_some() || s.playing.is_some()));
        ui.set_source(source(s).into());
        ui.set_player_control(control);
        ui.set_playing(s.playing.unwrap_or(false));
        if prev.is_none_or(|p| p.volume != s.volume) {
            ui.set_volume(s.volume.unwrap_or(0).into());
        }

        let shape = band_shape(kind);
        let pre = presets(kind);
        ui.set_has_eq(!shape.is_empty() && (s.eq.is_some() || s.unsupported & cap::EQ == 0));
        let custom = s.eq.as_ref().is_some_and(|e| is_custom(e.active));
        ui.set_eq_custom(pre.is_empty() || custom);
        if prev.is_none_or(|p| p.eq != s.eq) || w.bands.row_count() != shape.len() {
            let gains = s.eq.as_ref().map(|e| e.custom.as_slice()).unwrap_or(&[]);
            let rows = shape
                .iter()
                .enumerate()
                .map(|(i, &(label, min, max, step))| Band {
                    label: label.into(),
                    value: gains.get(i).copied().unwrap_or(0.0),
                    min,
                    max,
                    step,
                })
                .collect();
            update_rows(&w.bands, rows);
            ui.set_eq_min(shape.iter().map(|b| b.1).fold(0.0, f32::min));
            ui.set_eq_max(shape.iter().map(|b| b.2).fold(0.0, f32::max));
            update_rows(&w.presets, pre.iter().map(|(n, _)| SharedString::from(*n)).collect());
            let idx = preset_index(kind, s);
            ui.set_preset(idx.map_or(0, |i| i as i32));
        }

        ui.set_has_feedback(s.feedback.is_some());
        ui.set_feedback(s.feedback.unwrap_or(false));
        ui.set_has_boost(s.playtime_boost.is_some());
        ui.set_boost(s.playtime_boost.unwrap_or(false));
        let legacy_quality = proto != Proto::V5 && has(feat::AURACAST_QUALITY);
        ui.set_has_quality(s.auracast_quality.is_some() || legacy_quality);
        ui.set_quality(s.auracast_quality.unwrap_or(false));
        ui.set_has_timers(s.auto_standby.is_some() || s.auto_power_off.is_some());
        ui.set_standby(s.auto_standby.is_some_and(|t| t.0));
        ui.set_power_off(s.auto_power_off.is_some_and(|t| t.0));
        ui.set_has_link(proto != Proto::V5 && (has(feat::AURACAST) || m.is_some_and(|m| !m.has(feat::NO_PARTYBOOST))));
        ui.set_link(self.link);

        let kit = light_kit(m);
        let l = &s.light;
        ui.set_has_light(kit.is_some() && l.known());
        if let Some(k) = kit {
            let fx = light_effects(m, s);
            update_rows(&w.effects, fx.iter().map(|&e| light::effect_name(e).unwrap_or("Effect").into()).collect());
            ui.set_light_on(l.on.unwrap_or(false));
            ui.set_light_effect(l.effect.and_then(|e| fx.iter().position(|&x| x == e)).map_or(-1, |i| i as i32));
            ui.set_has_light_brightness(k.brightness);
            ui.set_has_light_temp(k.temperature);
            ui.set_has_light_preset(k.presets);
            ui.set_light_preset(l.preset.map_or(-1, |p| i32::from(p) - 1));
            ui.set_has_light_color(k.color);
            let (cycle, rgb) = l.color.unwrap_or((false, [0; 3]));
            ui.set_light_cycle(cycle);
            ui.set_light_color(SWATCHES.iter().position(|&c| c == rgb).map_or(-1, |i| i as i32));
            ui.set_light_color_off(light_color_off(s));
            let pl = prev.map(|p| p.light);
            if pl.is_none_or(|p| p.brightness != l.brightness) {
                ui.set_light_brightness(l.brightness.unwrap_or(0).into());
            }
            if pl.is_none_or(|p| p.temperature != l.temperature) {
                ui.set_light_temp(l.temperature.unwrap_or(0).into());
            }
        }
        ui.set_has_charging_light(s.charging_light.is_some());
        ui.set_charging_light(s.charging_light.unwrap_or(false));
        ui.set_has_bass_light(s.bass_light.is_some());
        ui.set_bass_light(s.bass_light.unwrap_or(false));
        ui.set_has_sunset(s.sunset.is_some());
        let (on, t) = s.sunset.unwrap_or_default();
        ui.set_sunset(timer_index(&SUNSET_MINUTES, on, t.into()) as i32);

        ui.set_song(s.song.clone().unwrap_or_default().into());
        ui.set_artist(s.artist.clone().unwrap_or_default().into());
        ui.set_has_sleep(s.sleep.is_some());
        let (on, t) = s.sleep.unwrap_or_default();
        ui.set_sleep(timer_index(&SLEEP_MINUTES, on, t) as i32);
        ui.set_sleep_left(sleep_left(s).into());
        ui.set_has_bass(s.bass_boost.is_some());
        ui.set_bass(s.bass_boost.unwrap_or(0).into());
        ui.set_has_smart_eq(s.smart_eq.is_some());
        ui.set_smart_eq(s.smart_eq.unwrap_or(false));

        let st = stereo_view(s);
        ui.set_has_stereo(st.is_some());
        if let Some(v) = st {
            ui.set_stereo_paired(v.paired);
            ui.set_stereo_name(v.name.into());
            ui.set_stereo_channel(v.channel);
        }
        ui.set_choosing(self.choosing);
        update_rows(&w.partners, partners);

        ui.set_has_assist(s.assist.is_some());
        ui.set_assist_scanning(s.assist.as_ref().is_some_and(|a| a.scanning));
        let rows = broadcast_rows(s)
            .into_iter()
            .map(|r| BroadcastRow { name: r.name.into(), detail: r.detail.into(), joined: r.joined, locked: r.locked })
            .collect();
        update_rows(&w.broadcasts, rows);
        ui.set_assist_note(assist_note(s).into());

        ui.set_has_pairing(s.pairing.is_some());
        ui.set_pairing(s.pairing.unwrap_or(false));
        ui.set_has_remote_power(s.remote_power.is_some());
        ui.set_remote_power(s.remote_power.unwrap_or(false));
        ui.set_has_power(proto == Proto::V5);
        ui.set_powered(s.power != Some(false));
        ui.set_has_reset(proto == Proto::V5);
        w.shown = Some(s.clone());
    }

    fn open_window(&mut self) {
        if let Some(w) = &self.win {
            let _ = w.ui.show();
            focus(&w.ui);
            return;
        }
        let ui = match Main::new() {
            Ok(ui) => ui,
            Err(e) => return eprintln!("window: {e}"),
        };
        let w = Win {
            speakers: Rc::new(VecModel::default()),
            bands: Rc::new(VecModel::default()),
            presets: Rc::new(VecModel::default()),
            info: Rc::new(VecModel::default()),
            effects: Rc::new(VecModel::default()),
            paired: Rc::new(VecModel::default()),
            broadcasts: Rc::new(VecModel::default()),
            partners: Rc::new(VecModel::default()),
            ui,
            shown: None,
            icon_scale: 0.0,
        };
        w.ui.set_mac_titlebar(cfg!(target_os = "macos"));
        // Title bar / taskbar icon (macOS shows none for a menu-bar app).
        #[cfg(not(target_os = "macos"))]
        {
            const N: u32 = 64;
            w.ui.set_window_icon(Image::from_rgba8(SharedPixelBuffer::clone_from_slice(&glyph::app_icon(N), N, N)));
        }
        w.ui.set_speakers(ModelRc::from(w.speakers.clone()));
        w.ui.set_bands(ModelRc::from(w.bands.clone()));
        w.ui.set_presets(ModelRc::from(w.presets.clone()));
        w.ui.set_info(ModelRc::from(w.info.clone()));
        w.ui.set_light_effects(ModelRc::from(w.effects.clone()));
        w.ui.set_paired(ModelRc::from(w.paired.clone()));
        w.ui.set_broadcasts(ModelRc::from(w.broadcasts.clone()));
        w.ui.set_partners(ModelRc::from(w.partners.clone()));
        let labels = |o: &[u32]| {
            ModelRc::new(VecModel::from(timer_labels(o).into_iter().map(SharedString::from).collect::<Vec<_>>()))
        };
        w.ui.set_sleep_options(labels(&SLEEP_MINUTES));
        w.ui.set_sunset_options(labels(&SUNSET_MINUTES));
        w.ui.set_bass_options(ModelRc::new(VecModel::from(BASS_BOOST.map(SharedString::from).to_vec())));
        let swatches: Vec<slint::Color> =
            SWATCHES.iter().map(|&[r, g, b]| slint::Color::from_rgb_u8(r, g, b)).collect();
        w.ui.set_swatches(ModelRc::new(VecModel::from(swatches)));
        wire(&w.ui);
        w.ui.window().on_close_requested(|| {
            // Drop the window outside its own callback.
            Timer::single_shot(Duration::ZERO, || {
                with_app(App::close_window);
            });
            CloseRequestResponse::HideWindow
        });
        {
            use slint::winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent};
            // Redraw icons at the new pixel scale (moved to another display).
            w.ui.window().on_winit_window_event(|_, e| {
                if matches!(e, WindowEvent::ScaleFactorChanged { .. }) {
                    resync();
                }
                EventResult::Propagate
            });
        }
        let _ = w.ui.show();
        focus(&w.ui);
        self.win = Some(w);
        self.client.send(Command::Watch(true));
        if self.model.is_none() && !self.connecting {
            self.start_scan(WINDOW_SCAN);
        }
        self.sync_window();
        // The native window (and its scale) may only exist once the event loop runs.
        resync();
    }

    fn close_window(&mut self) {
        self.win = None;
        self.client.send(Command::Watch(false));
        // Keep a startup auto-connect scan going; stop a list scan.
        if self.model.is_none() && !self.connecting && self.last.is_none() {
            self.stop_scan();
        }
        self.sync_tray();
    }
}

/// Syncs the window on the next event-loop turn (safe from inside Slint/winit callbacks).
fn resync() {
    Timer::single_shot(Duration::ZERO, || {
        with_app(App::sync_window);
    });
}

fn focus(ui: &Main) {
    use slint::winit_030::WinitWindowAccessor;
    ui.window().with_winit_window(|w| w.focus_window());
}

/// Connects window callbacks to the app.
fn wire(ui: &Main) {
    fn act(a: Action) {
        with_app(|app| app.run(a));
    }
    ui.on_connect(|i| {
        with_app(|a| {
            a.connect(i as usize);
            a.sync();
        });
    });
    ui.on_rescan(|| {
        with_app(|a| {
            a.start_scan(WINDOW_SCAN);
            a.sync();
        });
    });
    ui.on_disconnect(|| {
        with_app(|a| {
            // Don't auto-reconnect to a speaker the user just left.
            a.last = None;
            a.client.send(Command::Disconnect);
        });
    });
    ui.on_identify(|| act(Action::Identify));
    ui.on_rename(|n| {
        let n = n.trim();
        if !n.is_empty() {
            act(Action::Rename(n.into()));
        }
    });
    ui.on_play_pause(|| {
        with_app(|a| {
            let on = !a.state.playing.unwrap_or(false);
            a.run(Action::Play(on));
        });
    });
    ui.on_next(|| act(Action::Next));
    ui.on_prev(|| act(Action::Prev));
    ui.on_volume_set(|v| act(Action::Volume(v.clamp(0, 32) as u8)));
    ui.on_preset_chosen(|i| {
        with_app(|a| {
            let Some(&(_, c)) = presets(a.eq_kind()).get(i as usize) else { return };
            if is_custom(c) {
                let gains = a.win.as_ref().map(|w| w.bands.iter().map(|b| b.value).collect()).unwrap_or_default();
                a.run(Action::EqCustom(gains));
            } else {
                a.run(Action::EqPreset(c));
            }
        });
    });
    ui.on_band_set(|_, _| {
        with_app(|a| {
            let gains: Vec<f32> = a.win.as_ref().map(|w| w.bands.iter().map(|b| b.value).collect()).unwrap_or_default();
            a.run(Action::EqCustom(gains));
        });
    });
    ui.on_feedback_set(|b| act(Action::Feedback(b)));
    ui.on_boost_set(|b| act(Action::PlaytimeBoost(b)));
    ui.on_quality_set(|b| act(Action::AuracastQuality(b)));
    ui.on_standby_set(|on| {
        with_app(|a| {
            let secs = a.state.auto_standby.map(|t| t.1).filter(|&s| s > 0).unwrap_or(DEFAULT_TIMER_SECS);
            a.run(Action::AutoStandby(on, secs));
        });
    });
    ui.on_power_off_set(|on| {
        with_app(|a| {
            let secs = a.state.auto_power_off.map(|t| t.1).filter(|&s| s > 0).unwrap_or(DEFAULT_TIMER_SECS);
            a.run(Action::AutoPowerOff(on, secs));
        });
    });
    ui.on_light_set(|b| act(Action::LightOn(b)));
    ui.on_light_effect_chosen(|i| {
        with_app(|a| {
            if let Some(&e) = light_effects(a.model.flatten(), &a.state).get(i as usize) {
                a.run(Action::LightEffect(e));
            }
        });
    });
    ui.on_light_brightness_set(|v| act(Action::LightBrightness(v.clamp(0.0, 100.0) as u8)));
    ui.on_light_temp_set(|v| act(Action::LightTemperature(v.clamp(0.0, 100.0) as u8)));
    ui.on_light_preset_chosen(|i| act(Action::LightPreset(i.clamp(0, 3) as u8 + 1)));
    ui.on_light_cycle_set(|on| {
        with_app(|a| {
            let rgb = a.state.light.color.map_or(SWATCHES[0], |c| c.1);
            a.run(Action::LightColor(on, rgb));
        });
    });
    ui.on_light_color_chosen(|i| {
        if let Some(&rgb) = SWATCHES.get(i as usize) {
            act(Action::LightColor(false, rgb));
        }
    });
    ui.on_paired_op(|i, op| {
        with_app(|a| {
            let mac = a.state.paired.as_ref().and_then(|l| l.get(i as usize)).map(|p| p.mac);
            if let Some(mac) = mac {
                a.run(Action::PairedDevice(mac, op as u8));
            }
        });
    });
    ui.on_sleep_chosen(|i| {
        if let Some(&m) = SLEEP_MINUTES.get(i as usize) {
            act(Action::Sleep(m * 60));
        }
    });
    ui.on_bass_chosen(|i| act(Action::BassBoost(i.clamp(0, 2) as u8)));
    ui.on_smart_eq_set(|b| act(Action::SmartEq(b)));
    ui.on_charging_light_set(|b| act(Action::ChargingLight(b)));
    ui.on_bass_light_set(|b| act(Action::BassLight(b)));
    ui.on_sunset_chosen(|i| {
        if let Some(&m) = SUNSET_MINUTES.get(i as usize) {
            act(Action::Sunset((m * 60) as u16));
        }
    });
    ui.on_stereo_channel_chosen(|i| act(Action::StereoChannel(if i == 1 { stereo::RIGHT } else { stereo::LEFT })));
    ui.on_unpair(|| act(Action::StereoUngroup));
    ui.on_choose(|on| {
        with_app(|a| {
            a.choosing = on;
            if on {
                a.start_scan(WINDOW_SCAN);
            } else {
                a.stop_scan();
            }
            a.sync();
        });
    });
    ui.on_pair_with(|i| {
        with_app(|a| a.pair_with(i as usize));
    });
    ui.on_assist_scan(|on| act(Action::BroadcastScan(on)));
    ui.on_assist_join(|i, code| {
        with_app(|a| {
            if let Some(addr) = broadcasts(&a.state).get(i as usize).map(|b| b.addr) {
                a.run(Action::BroadcastJoin(addr, code.trim().into()));
            }
        });
    });
    ui.on_assist_leave(|| act(Action::BroadcastLeave));
    ui.on_pairing_mode(|| act(Action::PairingMode));
    ui.on_remote_power_set(|b| act(Action::RemotePower(b)));
    ui.on_power_set(|on| act(if on { Action::PowerOn } else { Action::PowerOff }));
    ui.on_factory_reset(|| act(Action::FactoryReset));
    ui.on_link_set(|i| {
        with_app(|a| {
            a.link = i;
            a.run(Action::LinkMode(i as u8));
        });
    });
}

fn select_backend() -> Result<(), slint::PlatformError> {
    let sel = slint::BackendSelector::new().backend_name("winit".into()).renderer_name("software".into());
    // Dark window chrome. macOS: content runs under a transparent title bar (see `mac-titlebar`).
    let sel = sel.with_winit_window_attributes_hook(|a| {
        let a = a.with_theme(Some(slint::winit_030::winit::window::Theme::Dark));
        #[cfg(target_os = "macos")]
        let a = {
            use slint::winit_030::winit::platform::macos::WindowAttributesExtMacOS;
            a.with_titlebar_transparent(true).with_title_hidden(true).with_fullsize_content_view(true)
        };
        a
    });
    // Menu-bar app: no Dock icon.
    #[cfg(target_os = "macos")]
    let sel = {
        use slint::winit_030::SlintEvent;
        use slint::winit_030::winit::event_loop::EventLoop;
        use slint::winit_030::winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
        let mut b = EventLoop::<SlintEvent>::with_user_event();
        b.with_activation_policy(ActivationPolicy::Accessory);
        sel.with_winit_event_loop_builder(b)
    };
    sel.select()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    select_backend()?;
    let tray_only = std::env::args().any(|a| a == "--tray");

    let client = Client::spawn(|e| {
        let _ = slint::invoke_from_event_loop(move || {
            with_app(|a| a.on_event(e));
        });
    })?;

    let tray = Tray::new()?;
    tray.set_glyph(tray_icon());
    tray.on_open(|| {
        with_app(App::open_window);
    });
    tray.on_toggle_boost(|| {
        with_app(|a| {
            let on = !a.state.playtime_boost.unwrap_or(false);
            a.run(Action::PlaytimeBoost(on));
        });
    });
    tray.on_quit(|| {
        let _ = slint::quit_event_loop();
    });
    tray.show()?;

    let last = load_last();
    let app = App {
        client,
        tray,
        win: None,
        found: Vec::new(),
        scanning: false,
        scan_timer: Timer::default(),
        connecting: false,
        target: None,
        model: None,
        state: State::default(),
        busy: false,
        error: String::new(),
        last,
        link: 0,
        choosing: false,
    };
    APP.with(|a| *a.borrow_mut() = Some(app));
    with_app(|a| {
        if a.last.is_some() {
            a.start_scan(AUTOCONNECT_SCAN);
        }
        if !tray_only || a.last.is_none() {
            a.open_window();
        }
        a.sync();
    });

    slint::run_event_loop_until_quit()?;
    // Drops the client; the BLE thread disconnects and exits.
    APP.with(|a| a.borrow_mut().take());
    Ok(())
}
