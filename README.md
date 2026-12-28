# Infinite

Small tray app for Windows, macOS and Linux that controls JBL portable speakers over Bluetooth LE, speaking the same protocol as the official apps.

Independent open-source project. Not affiliated with or endorsed by HARMAN or JBL. "JBL" is a trademark of HARMAN International.

**Status: alpha.** Protocol and UI are written; hardware testing has not started yet.

## Features

- Battery % (next to the tray icon on macOS); "About this speaker": firmware, serial, Bluetooth address, audio source, linked devices, party role, Auracast support, total power-on and playing time
- EQ: presets + custom curve (7-band parametric, 7 levels, bass/mid/treble, V5)
- Playtime Boost, feedback tones, Auracast quality, auto standby / power-off (V5)
- Audio source (live while the window is open); play status, volume, play/pause and skip only where the speaker supports them (not Flip 7 / Xtreme 4: they report fixed values)
- PartyBoost / Auracast mode
- Lights (Grip, Go 5, Xtreme 5; not yet tested on hardware): on/off, effect, brightness / temperature / palette (Grip), colour / colour cycle (Xtreme 5)
- Rename, find (beep)
- Reconnects to the last speaker at startup

Target speakers: phase 1 Flip family (Flip 4–7, Flip Essential); phase 2 Charge, Xtreme, Go, Boombox, Clip, Pulse. Model table: [crates/proto/src/catalog.rs](crates/proto/src/catalog.rs).

Not supported yet: firmware updates, stereo pairing (`A0`), Xtreme 4 / Go 4 preset EQ (needs app-side filter coefficients), Flip 6 / Boombox 2–3 / Pulse 5 if the OS won't open their GATT over classic Bluetooth.

## Size and resources

macOS arm64, release:

| | |
|---|---|
| `infinite` (app) | 3.9 MB |
| Idle CPU | 0% |
| Memory (window open) | 28 MB footprint |

How: `opt-level = "z"`, fat LTO, `panic = "abort"`; Slint software renderer with custom controls (no std-widgets); no animations (each frame costs a full present); window freed when closed; while the window is open only: audio source/player polled every 3 s, usage every 60 s; one current-thread Tokio runtime; ICU dictionaries patched out ([vendor/README.md](vendor/README.md)).

## Build

```sh
cargo build --release -p infinite          # tray app
tools/bundle-macos.sh                      # dist/Infinite.app (needed for the Bluetooth permission prompt)
```

- Rust 1.95+.
- Linux: `pkg-config libdbus-1-dev libxkbcommon-dev`; BlueZ at runtime.
- macOS: grant Bluetooth to the app (or to your terminal when running from it): System Settings › Privacy & Security › Bluetooth.
- `infinite --tray` starts without opening the window if a speaker was used before.

### Windows

- Windows 10 1703+ with a Bluetooth LE adapter.
- Needs Rust (rustup, MSVC toolchain) and Visual Studio Build Tools with "Desktop development with C++" (MSVC + Windows SDK; `rc.exe` embeds the exe icon).
- `powershell -ExecutionPolicy Bypass -File tools\package-windows.ps1` → `dist\Infinite-windows-x64\Infinite.exe` + `.zip`.
- C runtime is linked statically (`.cargo/config.toml`): no VC++ redistributable needed.
- Unsigned, so SmartScreen warns on first run: More info › Run anyway.
- Lives in the notification area; closing the window keeps it running (Quit from the tray menu). Settings: `%APPDATA%\Infinite`.

## Layout

| Crate | What |
|---|---|
| `crates/proto` | `no_std`, no deps. Frames, model table, EQ, session state machine. |
| `crates/ble` | btleplug transport: scan, connect, one request in flight, background client. |
| `crates/app` | Slint window + native tray. |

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
