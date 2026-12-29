# JBL Infinite

Small tray app for Windows, macOS and Linux that controls JBL portable speakers over Bluetooth LE, speaking the same protocol as the official apps. Also runs as a single web page, no install: [web/index.html](web/index.html).

Independent open-source project. Not affiliated with or endorsed by HARMAN or JBL. "JBL" is a trademark of HARMAN International.

**Status: alpha.** Protocol and UI are written; hardware testing has not started yet.

## Features

- Battery % (next to the tray icon on macOS); "About this speaker": firmware, serial, Bluetooth address, audio source, linked devices, party role, Auracast support, total power-on and playing time
- EQ: presets + custom curve (7-band parametric, 7 levels, bass/mid/treble, V5)
- Playtime Boost, feedback tones, Auracast quality, auto standby / power-off (V5)
- Audio source (live while the window is open); play status, volume, play/pause and skip only where the speaker supports them (not Flip 7 / Xtreme 4: they report fixed values)
- PartyBoost / Auracast mode
- Stereo pair (two speakers of the same model): pair with Left/Right, switch channel, unpair. Legacy `A0` / V5 `2C07`
- Auracast broadcasts: the speaker searches for and joins a nearby broadcast (TV, phone), with access code
- V5, shown only when the speaker reports them: Bass Boost (Deep / Punchy), Smart EQ, sleep timer, now playing, Bluetooth pairing mode, remote power off/on, factory reset
- Lights (Grip, Go 5, Xtreme 5; not yet tested on hardware): on/off, effect, brightness / temperature / palette (Grip), colour / colour cycle (Xtreme 5); V5: charging light, Bass Boost light, sunset mode
- Paired devices (V5; not yet tested on hardware): name and status of each phone/computer paired with the speaker; connect, disconnect, forget. Older speakers (Flip 7, Xtreme 4) only report a count
- Rename, find (beep)
- Not tested on hardware yet: stereo pair, Auracast broadcasts and all V5 extras above
- Reconnects to the last speaker at startup

Target speakers: phase 1 Flip family (Flip 4–7, Flip Essential); phase 2 Charge, Xtreme, Go, Boombox, Clip, Pulse. Model table: [crates/proto/src/catalog.rs](crates/proto/src/catalog.rs).

Not supported yet: firmware updates, Xtreme 4 / Go 4 preset EQ (needs app-side filter coefficients), Flip 6 / Boombox 2–3 / Pulse 5 if the OS won't open their GATT over classic Bluetooth.

## Size and resources

macOS arm64, release:

| | |
|---|---|
| `infinite` (app) | 4.1 MB |
| Idle CPU | 0% |
| Memory (window open) | 28 MB footprint |

How: `opt-level = "z"`, fat LTO, `panic = "abort"`; Slint software renderer with custom controls (no std-widgets); no animations (each frame costs a full present); window freed when closed; while the window is open only: audio source/player polled every 3 s, usage every 60 s; one current-thread Tokio runtime; ICU dictionaries patched out ([vendor/README.md](vendor/README.md)).

## Build

```sh
cargo build --release -p infinite          # tray app
tools/bundle-macos.sh                      # dist/Infinite.app (needed for the Bluetooth permission prompt)
```

- Rust 1.95+.
- Linux: `pkg-config libdbus-1-dev libxkbcommon-dev libfontconfig1-dev`; BlueZ at runtime.
- macOS: grant Bluetooth to the app (or to your terminal when running from it): System Settings › Privacy & Security › Bluetooth.
- `infinite --tray` starts without opening the window if a speaker was used before.

### Web

- `tools/build-web.sh` → `web/index.html`: one self-contained file (~235 KB; the Rust core as inline wasm). Needs `rustup target add wasm32-unknown-unknown`.
- Host it anywhere over HTTPS (Web Bluetooth requires it; `localhost` also works).
- Chrome / Edge on Windows, macOS, Linux, ChromeOS, Android. Not Safari, Firefox or any iOS browser (no Web Bluetooth).
- No advert data in the browser, so it probes the speaker: legacy info (`AA 11`), then V5 product ID.
- Same controls as the app. No tray or auto-reconnect: the browser asks for the speaker on each visit.
- Stereo pair: the browser asks for the second speaker too; both are connected while pairing.
- Drops back to the connect screen when the speaker disconnects, or stops answering (legacy: 3 requests and 8 s of silence, ~10 s; V5: one unanswered read, ~3–7 s), since browsers can be slow to report a speaker that powered off.
- `index.html#demo`: simulated Xtreme 5, for previews without hardware.

### Windows

- Windows 10 1703+ with a Bluetooth LE adapter.
- Needs Rust (rustup, MSVC toolchain) and Visual Studio Build Tools with "Desktop development with C++" (MSVC + Windows SDK; `rc.exe` embeds the exe icon).
- `powershell -ExecutionPolicy Bypass -File tools\package-windows.ps1` → `dist\JBL-Infinite-windows-x64\JBL-Infinite.exe` (portable) + `.zip`, and `dist\JBL-Infinite-Setup-x64.exe` (installer; needs Inno Setup 6: `winget install JRSoftware.InnoSetup`).
- The installer is per-user (no admin rights) and adds a Start menu shortcut and an uninstaller.
- C runtime is linked statically (`.cargo/config.toml`): no VC++ redistributable needed.
- Unsigned, so SmartScreen warns on first run: More info › Run anyway.
- Lives in the notification area; closing the window keeps it running (Quit from the tray menu). Settings: `%APPDATA%\Infinite`.

## Layout

| Crate | What |
|---|---|
| `crates/proto` | `no_std`, no deps. Frames, model table, EQ, session state machine. |
| `crates/ble` | btleplug transport: scan, connect, one request in flight, background client. |
| `crates/app` | Slint window + native tray. |
| `crates/web` | Web app: wasm core (session, request runner, view JSON) + `page.html` (Web Bluetooth, UI). |

Protocol notes: [docs/PROTOCOL.md](docs/PROTOCOL.md).

## Credits

Protocol knowledge builds on these MIT projects:

- [JBLControl](https://github.com/ffrafat/JBLControl)
- [openjbl](https://github.com/NiceDayZc/openjbl)
- [jbl-charge5](https://github.com/hudsonbrendon/jbl-charge5)

[![Made with Slint](https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-whitebg.png)](https://slint.dev)

Slint is used under its royalty-free license 2.0; this badge is the required attribution (§2b), since the app has no About screen.

## License

MIT, see [LICENSE](LICENSE). `vendor/parley_engine` keeps its own Apache-2.0 OR MIT license.
