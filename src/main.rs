mod button;
mod capture;
mod config;
mod device;
mod fusion;
mod gui;
mod headmouse;
mod mcp;
mod mutter;
mod player;
mod space;
mod steam;

use config::Config;
use device::{Glasses, Status};
use serde_json::{json, Value};

const HELP: &str = "RayNeo-Videobrille steuern

  rayneo [gui monitore|film|spiel]   Menü
  rayneo 3d | 2d | toggle     umschalten (--notify: Meldung auf dem Desktop)
  rayneo info [--json]        Zustand
  rayneo brightness 0-7
  rayneo volume 0-12
  rayneo hz 60|120
  rayneo play DATEI|URL [sbs|ou]
  rayneo raum [1-5]           virtuelle Bildschirme fest im Raum
  rayneo raum mitte | groesser | kleiner | folgen | status | umschalten
  rayneo film [sbs|voll|ou|flach]    Laptop-Bild in 3D auf die Brille
  rayneo spiel [sbs|voll|ou|flach]   dasselbe mit Mauszeiger
  rayneo raum kopf            im Spiel: Kopfsteuerung an/aus (groesser/kleiner = Empfindlichkeit)
  rayneo vr                   SteamVR mit der Brille starten
  rayneo spiele               installierte Steam-Spiele
  rayneo ende                 Raum, Film, Spiel oder VR beenden
  rayneo mcp                  MCP-Server (stdio)";

pub fn to_json(s: &Status) -> Value {
    json!({"connected": true, "mode": if s.mode_3d { "3d" } else { "2d" }, "refresh_hz": s.hz,
           "board": format!("0x{:02x}", s.board), "firmware": s.firmware})
}

pub fn ack(confirmed: bool) -> String {
    if confirmed { "OK, von der Brille bestätigt" } else { "Gesendet, die Brille hat aber nicht bestätigt" }.into()
}

fn describe(s: &Status) -> String {
    format!("{} | {} Hz | Firmware {}", if s.mode_3d { "3D ist AN" } else { "3D ist aus (2D)" }, s.hz, s.firmware)
}

fn run(args: &[&str]) -> Result<String, String> {
    let num = |s: &str| s.parse::<u8>().map_err(|_| format!("Keine gültige Zahl: {s}"));
    match args {
        [] | ["gui"] => gui::run(None, gui::Tab::Screens).map(|_| String::new()),
        ["gui", "monitore"] => gui::run(None, gui::Tab::Screens).map(|_| String::new()),
        ["gui", "film"] => gui::run(None, gui::Tab::Film).map(|_| String::new()),
        ["gui", "spiel"] => gui::run(None, gui::Tab::Game).map(|_| String::new()),
        ["gui", x, y] => {
            let pos = |s: &str| s.parse::<f32>().map_err(|_| format!("Keine gültige Zahl: {s}"));
            gui::run(Some([pos(x)?, pos(y)?]), gui::Tab::Screens).map(|_| String::new())
        }
        ["3d"] => space::set_mode(true).map(|s| describe(&s)),
        ["2d"] => space::set_mode(false).map(|s| describe(&s)),
        ["toggle"] => space::toggle().map(|s| describe(&s)),
        ["info"] => device::status().map(|s| describe(&s)),
        ["info", "--json"] => device::status().map(|s| to_json(&s).to_string()),
        ["brightness", v] => Glasses::open()?.brightness(num(v)?).map(ack),
        ["volume", v] => Glasses::open()?.volume(num(v)?).map(ack),
        ["hz", v] => Glasses::open()?.refresh(num(v)?).map(ack),
        ["play", src] => play(src, "sbs"),
        ["play", src, layout] => play(src, layout),
        ["raum"] => space::start_room(Config::load().screens),
        ["raum", "umschalten"] if space::stop() => Ok("Beendet".into()),
        ["raum", "umschalten"] => space::start_room(Config::load().screens),
        ["raum", "knopf"] => button::run().map(|_| String::new()),
        ["sitzung", mode] => space::run(mode, None).map(|_| String::new()),
        ["sitzung", mode, layout] => space::run(mode, Some(layout)).map(|_| String::new()),
        ["raum", n] if n.parse::<u8>().is_ok() => space::start_room(num(n)? as usize),
        ["raum", cmd] => space::control(cmd),
        ["film"] => space::start_film(&Config::load().layout, false),
        ["film", layout] => space::start_film(layout, false),
        ["spiel"] => space::start_film(&Config::load().layout, true),
        ["spiel", layout] => space::start_film(layout, true),
        ["vr"] => space::start_vr(),
        ["spiele"] => Ok(steam::games().iter().map(|g| format!("{:>8}  {}", g.id, g.name)).collect::<Vec<_>>().join("\n")),
        ["ende"] => space::control("ende"),
        ["mcp"] => mcp::serve().map(|_| String::new()),
        ["help" | "-h" | "--help"] => Ok(HELP.into()),
        _ => Err(HELP.into()),
    }
}

fn play(src: &str, layout: &str) -> Result<String, String> {
    player::finish(player::play(src, layout)?).map(|_| "Film zu Ende".into())
}

fn main() {
    let all: Vec<String> = std::env::args().skip(1).collect();
    let notify = all.iter().any(|a| a == "--notify");
    let args: Vec<&str> = all.iter().map(String::as_str).filter(|a| *a != "--notify").collect();
    let result = run(&args);
    let text = match &result { Ok(t) | Err(t) => t };
    if notify {
        let _ = std::process::Command::new("notify-send")
            .args(["-a", "RayNeo", "-i", "rayneo", "RayNeo-Brille", text])
            .status();
    }
    match &result {
        Ok(t) if t.is_empty() => {}
        Ok(t) => println!("{t}"),
        Err(t) => {
            eprintln!("{t}");
            std::process::exit(1);
        }
    }
}
