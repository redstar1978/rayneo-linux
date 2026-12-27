//! MCP-Server ueber stdin/stdout (JSON-RPC, eine Nachricht pro Zeile).
use crate::config::{Config, BARS};
use crate::{device, player, space, steam};
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::process::Child;

fn tools() -> Value {
    let int = |lo: u8, hi: u8| json!({"type": "integer", "minimum": lo, "maximum": hi});
    let tool = |name: &str, desc: &str, props: Value, req: Value| {
        json!({"name": name, "description": desc,
               "inputSchema": {"type": "object", "properties": props, "required": req}})
    };
    json!([
        tool("glasses_status", "Zustand der RayNeo-Videobrille: angesteckt, 2D/3D, Bildrate, Firmware.", json!({}), json!([])),
        tool("set_mode", "Brille auf 3D (3840x1080, halbe Breite je Auge) oder 2D stellen. In 3D sieht nur Side-by-Side-Material richtig aus.",
             json!({"mode": {"type": "string", "enum": ["3d", "2d", "toggle"]}}), json!(["mode"])),
        tool("set_brightness", "Helligkeit der Brille, 0 (dunkel) bis 7 (hell).", json!({"level": int(0, device::MAX_BRIGHTNESS)}), json!(["level"])),
        tool("set_volume", "Lautstärke der Brille, 0 bis 12.", json!({"level": int(0, device::MAX_VOLUME)}), json!(["level"])),
        tool("set_refresh_rate", "Bildrate der Brille in Hz.", json!({"hz": {"type": "integer", "enum": [60, 120]}}), json!(["hz"])),
        tool("play_3d_video", "Schaltet auf 3D und spielt ein 3D-Video randlos auf der Brille. Quelle: lokaler Pfad oder direkte http(s)-Videoadresse (keine YouTube-Seite).",
             json!({"source": {"type": "string"},
                    "layout": {"type": "string", "enum": ["sbs", "ou"], "description": "sbs = nebeneinander (Standard), ou = übereinander"}}),
             json!(["source"])),
        tool("start_spatial_desktop", "Legt 1 bis 5 virtuelle Bildschirme an, die in der Brille fest im Raum stehen, während man den Kopf dreht (3DoF). Es sind echte GNOME-Bildschirme rechts neben dem Laptop, Fenster lassen sich hineinziehen. Startet neu, falls schon aktiv.",
             json!({"screens": int(1, space::MAX_SCREENS as u8),
                    "taskbar": {"type": "string", "enum": ["mitte", "links", "rechts", "laptop"], "description": "Bildschirm mit Startleiste und Startmenü; ohne Angabe wie zuletzt"},
                    "taskbar_everywhere": {"type": "boolean", "description": "Leiste zusätzlich auf allen anderen Bildschirmen"}}),
             json!(["screens"])),
        tool("control_spatial_desktop", "Virtuelle Bildschirme steuern: recenter = Blickrichtung wird Mitte, bigger/smaller = Größe, follow = mit dem Kopf mitführen an/aus, status = Kopflage und Zustand, stop = beenden.",
             json!({"action": {"type": "string", "enum": ["recenter", "bigger", "smaller", "follow", "status", "stop"]}}), json!(["action"])),
        tool("send_laptop_3d", "Zeigt das, was auf dem Laptop läuft (Film im Browser oder Player, 3D-Spiel), in 3D auf der Brille. Das Bild muss auf dem Laptop im Vollbild laufen und die beiden Halbbilder schon enthalten.",
             json!({"kind": {"type": "string", "enum": ["film", "spiel"]},
                    "layout": {"type": "string", "enum": ["sbs", "voll", "ou", "flach"], "description": "sbs = nebeneinander gestaucht (üblich), voll = nebeneinander als breiter Streifen, ou = übereinander, flach = ohne 3D"}}),
             json!(["kind"])),
        tool("list_steam_games", "Installierte Steam-Spiele mit Nummer.", json!({}), json!([])),
        tool("start_steam_game", "Startet ein Steam-Spiel. view: 2d = gespiegelt in Brille und Laptop, 3d = Spiel gibt nebeneinander liegende Halbbilder aus, vr = über SteamVR (dort danach das Spiel wählen).",
             json!({"id": {"type": "integer"}, "view": {"type": "string", "enum": ["2d", "3d", "vr"]}}), json!(["id", "view"])),
        tool("stop_session", "Beendet Raum, Film, 3D-Spiel oder VR und stellt die normale Anzeige wieder her.", json!({}), json!([])),
        tool("stop_video", "Beendet das mit play_3d_video gestartete Video.", json!({}), json!([])),
    ])
}

fn stop(child: &mut Option<Child>) -> bool {
    match child.take() {
        Some(mut c) => {
            let running = matches!(c.try_wait(), Ok(None));
            let _ = c.kill();
            let _ = c.wait();
            running
        }
        None => false,
    }
}

fn call(name: &str, a: &Value, child: &mut Option<Child>) -> Result<String, String> {
    let num = |k: &str| {
        a[k].as_u64().and_then(|n| u8::try_from(n).ok()).ok_or(format!("„{k}“ fehlt oder ist ungültig"))
    };
    match name {
        "glasses_status" => match device::status() {
            Ok(s) => Ok(crate::to_json(&s).to_string()),
            Err(e) => Ok(json!({"connected": false, "reason": e}).to_string()),
        },
        "set_mode" => match a["mode"].as_str() {
            Some("3d") => space::set_mode(true),
            Some("2d") => space::set_mode(false),
            Some("toggle") => space::toggle(),
            _ => Err("mode: 3d, 2d oder toggle".into()),
        }
        .map(|s| crate::to_json(&s).to_string()),
        "set_brightness" => num("level").and_then(|v| device::Glasses::open()?.brightness(v)).map(crate::ack),
        "set_volume" => num("level").and_then(|v| device::Glasses::open()?.volume(v)).map(crate::ack),
        "set_refresh_rate" => num("hz").and_then(|v| device::Glasses::open()?.refresh(v)).map(crate::ack),
        "play_3d_video" => {
            let src = a["source"].as_str().ok_or("source fehlt")?;
            let new = player::play(src, a["layout"].as_str().unwrap_or("sbs"))?;
            stop(child);
            *child = Some(new);
            Ok("Wiedergabe gestartet".into())
        }
        "start_spatial_desktop" => {
            let mut c = Config::load();
            if let Some(b) = a["taskbar"].as_str() {
                c.bar = BARS.iter().find(|x| x.0 == b).ok_or("taskbar ist ungültig")?.0.into();
            }
            c.bar_all = a["taskbar_everywhere"].as_bool().unwrap_or(c.bar_all);
            let n = num("screens")?;
            c.save()?;
            space::start_room(n as usize)
        }
        "send_laptop_3d" => space::start_film(a["layout"].as_str().unwrap_or("sbs"), a["kind"] == "spiel"),
        "list_steam_games" => Ok(json!(steam::games().iter().map(|g| json!({"id": g.id, "name": g.name})).collect::<Vec<_>>()).to_string()),
        "start_steam_game" => {
            let id = a["id"].as_u64().and_then(|n| u32::try_from(n).ok()).ok_or("id fehlt")?;
            let g = steam::games().into_iter().find(|g| g.id == id).ok_or("Dieses Spiel ist nicht installiert")?;
            steam::play(&g, a["view"].as_str().unwrap_or(""))
        }
        "stop_session" => Ok(if space::stop() { "Beendet" } else { "Es lief nichts" }.into()),
        "control_spatial_desktop" => space::control(match a["action"].as_str().unwrap_or("") {
            "recenter" => "mitte",
            "bigger" => "groesser",
            "smaller" => "kleiner",
            "follow" => "folgen",
            "status" => "status",
            "stop" => "ende",
            _ => return Err("action fehlt oder ist ungültig".into()),
        }),
        "stop_video" => Ok(if stop(child) { "Video beendet" } else { "Es lief kein Video" }.into()),
        _ => Err(format!("Unbekanntes Werkzeug: {name}")),
    }
}

/// None bei Benachrichtigungen (ohne id), die bekommen keine Antwort.
fn handle(msg: &Value, child: &mut Option<Child>) -> Option<Value> {
    let id = msg.get("id")?.clone();
    let p = &msg["params"];
    let result = match msg["method"].as_str().unwrap_or("") {
        "initialize" => json!({
            "protocolVersion": p["protocolVersion"].as_str().unwrap_or("2025-06-18"),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "rayneo", "version": env!("CARGO_PKG_VERSION")}}),
        "ping" => json!({}),
        "tools/list" => json!({"tools": tools()}),
        "tools/call" => {
            let r = call(p["name"].as_str().unwrap_or(""), &p["arguments"], child);
            json!({"isError": r.is_err(), "content": [{"type": "text", "text": r.unwrap_or_else(|e| e)}]})
        }
        m => return Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": format!("Unbekannte Methode: {m}")}})),
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

pub fn serve() -> Result<(), String> {
    let mut child = None;
    let mut out = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str(&line) {
            Ok(msg) => handle(&msg, &mut child),
            Err(e) => Some(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": e.to_string()}})),
        };
        if let Some(r) = reply {
            writeln!(out, "{r}").and_then(|_| out.flush()).map_err(|e| e.to_string())?;
        }
    }
    stop(&mut child);
    Ok(())
}
