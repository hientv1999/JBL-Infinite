//! Dev tool: scan, read and change speaker settings, and send raw bytes.

use std::collections::HashSet;
use std::time::Duration;

use infinite_ble::proto::eq::{self, cat};
use infinite_ble::proto::legacy::link;
use infinite_ble::proto::{Action, EqKind, State};
use infinite_ble::{Ble, Found, Speaker};
use tokio::time::{Instant, timeout_at};

const USAGE: &str = "\
usage: infinite-cli [-v] [-d <name|pid|id>] [-t <scan secs>] <command>
  -v  log every write (>) and notification (<)

  scan                      list speakers
  adv                       dump every advertisement (any device)
  info                      connect and print everything
  monitor                   print state as the speaker reports changes
  eq                        print the EQ
  eq <preset>               signature | vocal | energetic | chill
  eq custom <g1,…,g7>       custom gains in dB (3 values on bass/mid/treble models)
  feedback on|off           feedback tones
  boost on|off              Playtime Boost
  volume <0-32>
  play | pause | next | prev
  identify                  beep / flash
  rename <name>
  link off|party|auracast   PartyBoost / Auracast mode
  standby on|off [secs]     auto standby (V5)
  poweroff on|off [secs]    auto power-off (V5)
  raw <hex>[;<hex>…]        send bytes, dump notifications (e.g. raw 'AA 11 00; AA 41 00')";

struct Opts {
    filter: Option<String>,
    trace: bool,
    scan_secs: u64,
    cmd: Vec<String>,
}

fn parse_opts() -> Result<Opts, String> {
    let mut a = std::env::args().skip(1);
    let mut o = Opts { filter: None, trace: false, scan_secs: 8, cmd: Vec::new() };
    while let Some(x) = a.next() {
        match x.as_str() {
            "-d" => o.filter = Some(a.next().ok_or("-d needs a value")?),
            "-v" => o.trace = true,
            "-t" => o.scan_secs = a.next().and_then(|v| v.parse().ok()).ok_or("-t needs seconds")?,
            "-h" | "--help" => return Err(USAGE.into()),
            _ => {
                o.cmd.push(x);
                o.cmd.extend(a.by_ref());
            }
        }
    }
    if o.cmd.is_empty() {
        return Err(USAGE.into());
    }
    Ok(o)
}

fn on_off(s: Option<&String>) -> Result<bool, String> {
    match s.map(String::as_str) {
        Some("on" | "1" | "true") => Ok(true),
        Some("off" | "0" | "false") => Ok(false),
        _ => Err("expected on or off".into()),
    }
}

fn hex(s: &str) -> Result<Vec<u8>, String> {
    let d: String = s.chars().filter(|c| !c.is_whitespace() && *c != ':' && *c != ',').collect();
    if !d.len().is_multiple_of(2) {
        return Err("odd number of hex digits".into());
    }
    (0..d.len()).step_by(2).map(|i| u8::from_str_radix(&d[i..i + 2], 16).map_err(|e| e.to_string())).collect()
}

fn dump(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02X}")).collect::<Vec<_>>().join(" ")
}

fn matches(f: &Found, filter: Option<&str>) -> bool {
    let Some(q) = filter else {
        return f.model.is_some_and(|m| m.proto != infinite_ble::proto::Proto::Unsupported);
    };
    let q = q.to_lowercase();
    let name = f.label().to_lowercase();
    let model = f.model.map(|m| m.name.to_lowercase()).unwrap_or_default();
    name.contains(&q)
        || model.contains(&q)
        || format!("{:04x}", f.adv.pid) == q
        || f.id.to_string().to_lowercase().starts_with(&q)
}

fn line(f: &Found) -> String {
    let model = f.model.map_or("?", |m| m.name);
    let batt = match (f.adv.battery, f.adv.battery_level) {
        (Some(b), _) => format!("{}%{}", b.percent, if b.charging { "+" } else { "" }),
        (None, Some(l)) => format!("lvl {l}/7"),
        _ => "-".into(),
    };
    let rssi = f.rssi.map_or("-".into(), |r| r.to_string());
    format!(
        "{:<24} {:<20} pid {:04X} {:?} batt {:<6} rssi {:<4} {}",
        f.label(),
        model,
        f.adv.pid,
        f.proto(),
        batt,
        rssi,
        f.id
    )
}

async fn find(ble: &Ble, o: &Opts, list_all: bool) -> Result<Option<Found>, Box<dyn std::error::Error>> {
    let mut scan = ble.scan().await?;
    eprintln!("scanning {} s…", o.scan_secs);
    let end = Instant::now() + Duration::from_secs(o.scan_secs);
    let mut seen = HashSet::new();
    let mut hit = None;
    while let Ok(Some(f)) = timeout_at(end, scan.next()).await {
        if list_all {
            if seen.insert(f.id.clone()) {
                println!("{}", line(&f));
            }
        } else if matches(&f, o.filter.as_deref()) {
            hit = Some(f);
            break;
        }
    }
    let _ = ble.stop_scan().await;
    Ok(hit)
}

fn print_state(s: &State, kind: EqKind) {
    let opt = |v: Option<String>| v.unwrap_or_else(|| "-".into());
    println!("name        {}", opt(s.name.clone()));
    println!("pid         {}", opt(s.pid.map(|p| format!("{p:04X}"))));
    println!("firmware    {}", opt(s.firmware.clone()));
    println!("serial      {}", opt(s.serial.clone()));
    println!("color       {}", opt(s.color.map(|c| c.to_string())));
    println!(
        "battery     {}",
        opt(s.battery.map(|b| format!("{}%{}", b.percent, if b.charging { " charging" } else { "" })))
    );
    println!("channel     {}", opt(s.channel.map(|c| c.to_string())));
    println!("source      {}", opt(s.audio_source.map(|c| c.to_string())));
    println!("feedback    {}", opt(s.feedback.map(|b| b.to_string())));
    println!("boost       {}", opt(s.playtime_boost.map(|b| b.to_string())));
    println!("quality     {}", opt(s.auracast_quality.map(|b| b.to_string())));
    println!("volume      {}", opt(s.volume.map(|v| v.to_string())));
    println!("playing     {}", opt(s.playing.map(|b| b.to_string())));
    println!("role        {}", opt(s.role.map(|r| r.to_string())));
    println!("standby     {}", opt(s.auto_standby.map(|t| format!("{t:?}"))));
    println!("power-off   {}", opt(s.auto_power_off.map(|t| format!("{t:?}"))));
    println!("usage       {}", opt(s.usage.map(|(on, play)| format!("{on} min on, {play} min playing"))));
    print_eq(s, kind);
    if s.unsupported != 0 {
        println!("unsupported {:#06x}", s.unsupported);
    }
}

fn print_eq(s: &State, kind: EqKind) {
    match &s.eq {
        None => println!("eq          - ({kind:?})"),
        Some(e) => {
            let name = match e.active {
                cat::CUSTOM | cat::CUSTOM_LEVELS => "Custom".into(),
                a => eq::preset(a).map_or_else(|| format!("{a:#04x}"), |p| p.name.into()),
            };
            let gains: Vec<String> = e.custom.iter().map(|g| format!("{g:+.1}")).collect();
            println!("eq          {name} ({kind:?}); custom [{}]", gains.join(", "));
        }
    }
}

fn action(cmd: &[String]) -> Result<Option<Action>, String> {
    let arg = |i: usize| cmd.get(i);
    let secs = |i: usize| arg(i).map_or(Ok(600), |v| v.parse::<u16>().map_err(|e| e.to_string()));
    Ok(Some(match cmd[0].as_str() {
        "eq" => match arg(1).map(String::as_str) {
            None => return Ok(None),
            Some("custom") => {
                let g = arg(2).ok_or("eq custom needs gains")?;
                let g: Result<Vec<f32>, _> = g.split(',').map(|x| x.trim().parse::<f32>()).collect();
                Action::EqCustom(g.map_err(|e| e.to_string())?)
            }
            Some(p) => Action::EqPreset(match p {
                "signature" => cat::SIGNATURE,
                "vocal" => cat::VOCAL,
                "energetic" => cat::ENERGETIC,
                "chill" => cat::CHILL,
                _ => return Err(format!("unknown preset {p}")),
            }),
        },
        "feedback" => Action::Feedback(on_off(arg(1))?),
        "boost" => Action::PlaytimeBoost(on_off(arg(1))?),
        "volume" => Action::Volume(arg(1).and_then(|v| v.parse().ok()).ok_or("volume needs 0-32")?),
        "play" => Action::Play(true),
        "pause" => Action::Play(false),
        "next" => Action::Next,
        "prev" => Action::Prev,
        "identify" => Action::Identify,
        "rename" => Action::Rename(cmd[1..].join(" ")),
        "link" => Action::LinkMode(match arg(1).map(String::as_str) {
            Some("off") => link::OFF,
            Some("party") => link::PARTYBOOST,
            Some("auracast") => link::AURACAST,
            _ => return Err("link off|party|auracast".into()),
        }),
        "standby" => Action::AutoStandby(on_off(arg(1))?, secs(2)?),
        "poweroff" => Action::AutoPowerOff(on_off(arg(1))?, secs(2)?),
        "scan" | "adv" | "info" | "monitor" | "raw" => return Ok(None),
        c => return Err(format!("unknown command {c}\n\n{USAGE}")),
    }))
}

async fn session(spk: &mut Speaker, o: &Opts) -> Result<(), Box<dyn std::error::Error>> {
    let kind = spk.model().map_or(EqKind::Unknown, |m| m.eq);
    let cmd = o.cmd[0].as_str();
    if cmd == "raw" {
        // Several writes: separate with ';'.
        for part in o.cmd[1..].join(" ").split(';') {
            let bytes = hex(part)?;
            println!("> {}", dump(&bytes));
            for n in spk.probe(&bytes, Duration::from_millis(1500)).await? {
                println!("< {}", dump(&n));
            }
        }
        return Ok(());
    }
    let act = action(&o.cmd)?;
    spk.run(&Action::Refresh).await?;
    match act {
        None if cmd == "eq" => print_eq(spk.state(), kind),
        None if cmd == "monitor" => {
            print_state(spk.state(), kind);
            loop {
                let Some(n) = spk.notification().await else { break };
                if spk.apply(n).await? {
                    println!("---");
                    print_state(spk.state(), kind);
                }
            }
        }
        None => print_state(spk.state(), kind),
        Some(a) => {
            if !spk.can(&a) {
                return Err(format!("{a:?}: not available on this speaker").into());
            }
            let before = spk.state().unsupported;
            spk.run(&a).await?;
            if spk.state().unsupported != before {
                return Err(format!("{a:?}: rejected by the speaker").into());
            }
            println!("ok");
            if matches!(a, Action::EqPreset(_) | Action::EqCustom(_)) {
                spk.run(&Action::ReadEq).await?;
                print_eq(spk.state(), kind);
            }
        }
    }
    Ok(())
}

async fn main_async(o: Opts) -> Result<(), Box<dyn std::error::Error>> {
    action(&o.cmd)?;
    let ble = Ble::new().await?;
    if o.cmd[0] == "adv" {
        let mut scan = ble.scan().await?;
        eprintln!("all advertisements for {} s…", o.scan_secs);
        let end = Instant::now() + Duration::from_secs(o.scan_secs);
        let mut seen = HashSet::new();
        while let Ok(Some(l)) = timeout_at(end, scan.next_debug()).await {
            if seen.insert(l.clone()) {
                println!("{l}");
            }
        }
        let _ = ble.stop_scan().await;
        return Ok(());
    }
    if o.cmd[0] == "scan" {
        find(&ble, &o, true).await?;
        return Ok(());
    }
    let Some(f) = find(&ble, &o, false).await? else {
        return Err("no matching speaker found (try `scan`, -d, or a longer -t)".into());
    };
    eprintln!("connecting to {}", line(&f));
    let mut spk = ble.connect(&f.id, Some(&f.adv)).await?;
    spk.trace = o.trace;
    let r = session(&mut spk, &o).await;
    let _ = spk.disconnect().await;
    r
}

fn main() {
    let o = match parse_opts() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
    if let Err(e) = rt.block_on(main_async(o)) {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
