//! Installierte Steam-Spiele finden und starten, SteamVR einrichten.
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const STEAMVR: u32 = 250820;

#[derive(Clone, Debug, PartialEq)]
pub struct Game {
    pub id: u32,
    pub name: String,
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
}

fn root() -> Option<PathBuf> {
    [".steam/steam", ".local/share/Steam"].iter().map(|p| home().join(p)).find(|p| p.join("steamapps").is_dir())
}

/// Wert zu einem Schluessel in Valves Textformat: "key"  "value"
fn values<'a>(text: &'a str, key: &'a str) -> impl Iterator<Item = &'a str> {
    text.lines().filter_map(move |l| {
        let mut p = l.trim().split('"');
        (p.nth(1) == Some(key)).then(|| p.nth(1)).flatten()
    })
}

fn libraries() -> Vec<PathBuf> {
    let Some(root) = root() else { return vec![] };
    let list = std::fs::read_to_string(root.join("steamapps/libraryfolders.vdf")).unwrap_or_default();
    let mut v: Vec<PathBuf> = values(&list, "path").map(PathBuf::from).collect();
    v.push(root);
    let mut seen = vec![];
    v.retain(|p| std::fs::canonicalize(p).is_ok_and(|c| !seen.contains(&c) && { seen.push(c); true }));
    v
}

fn parse_manifest(text: &str) -> Option<Game> {
    let name = values(text, "name").next()?.to_string();
    let tool = ["Steam Linux Runtime", "Proton", "Steamworks Common"].iter().any(|t| name.starts_with(t));
    let id = values(text, "appid").next()?.parse().ok()?;
    (!tool && id != STEAMVR).then_some(Game { id, name })
}

pub fn games() -> Vec<Game> {
    let mut v: Vec<Game> = libraries()
        .iter()
        .filter_map(|l| std::fs::read_dir(l.join("steamapps")).ok())
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "acf"))
        .filter_map(|e| parse_manifest(&std::fs::read_to_string(e.path()).ok()?))
        .collect();
    v.sort_by_key(|g| g.name.to_lowercase());
    v
}

fn open(url: &str) -> Result<(), String> {
    let mut c = Command::new("steam")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Steam startet nicht: {e}"))?;
    std::thread::spawn(move || c.wait());
    Ok(())
}

pub fn run(id: u32) -> Result<(), String> {
    open(&format!("steam://rungameid/{id}"))
}

/// Stellt die Brille passend ein und startet das Spiel.
pub fn play(g: &Game, view: &str) -> Result<String, String> {
    use crate::{config::Config, space};
    match view {
        // GNOME spiegelt Laptop und Brille selbst, das kostet keine Rechenzeit.
        "2d" => space::set_mode(false).map(|_| ())?,
        "3d" => space::start_film(&Config::load().layout, true).map(|_| ())?,
        "vr" => space::start_vr().map(|_| ())?,
        _ => return Err("Ansicht: 2d, 3d oder vr".into()),
    }
    if view == "vr" {
        // Erst wenn SteamVR steht, findet das Spiel die Brille.
        let until = std::time::Instant::now() + std::time::Duration::from_secs(90);
        while !space::steamvr_ready() {
            if std::time::Instant::now() > until {
                return Err("SteamVR ist nicht hochgekommen".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        std::thread::sleep(std::time::Duration::from_secs(5));
    }
    run(g.id)?;
    Ok(format!("{} wird gestartet", g.name))
}

/// Oeffnet den Installationsdialog von Steam; bestaetigen muss ihn der Benutzer.
pub fn install_steamvr() -> Result<(), String> {
    open(&format!("steam://install/{STEAMVR}"))
}

pub fn steamvr() -> Option<PathBuf> {
    libraries().iter().map(|l| l.join("steamapps/common/SteamVR")).find(|p| p.join("bin/linux64/vrserver").exists() || p.join("bin/vrmonitor.sh").exists())
}

pub fn driver_dir() -> PathBuf {
    home().join(".local/share/rayneo/steamvr/rayneo")
}

fn with_driver(old: Option<&str>, driver: &str, root: &Path, runtime: &Path) -> Result<String, String> {
    let mut v: Value = match old {
        Some(t) => serde_json::from_str(t.trim_start_matches('\u{feff}')).map_err(|e| format!("openvrpaths.vrpath: {e}"))?,
        None => json!({"config": [root.join("config")], "log": [root.join("logs")], "runtime": [runtime], "jsonid": "vrpathreg", "version": 1}),
    };
    let list = v.as_object_mut().ok_or("openvrpaths.vrpath hat ein unbekanntes Format")?.entry("external_drivers").or_insert(json!([]));
    if !list.is_array() {
        *list = json!([]);
    }
    let list = list.as_array_mut().unwrap();
    if !list.iter().any(|d| d == driver) {
        list.push(json!(driver));
    }
    Ok(format!("{v:#}\n"))
}

/// Traegt unseren Treiber bei SteamVR ein.
pub fn register_driver() -> Result<(), String> {
    let runtime = steamvr().ok_or("SteamVR ist noch nicht installiert")?;
    let dir = driver_dir();
    if !dir.join("bin/linux64/driver_rayneo.so").exists() {
        return Err("Der VR-Treiber fehlt, bitte install.sh ausführen".into());
    }
    let file = home().join(".config/openvr/openvrpaths.vrpath");
    let old = std::fs::read_to_string(&file).ok();
    let new = with_driver(old.as_deref(), &dir.to_string_lossy(), &root().ok_or("Steam nicht gefunden")?, &runtime)?;
    if old.as_deref() != Some(&new) {
        std::fs::create_dir_all(file.parent().unwrap()).and_then(|_| std::fs::write(&file, new)).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_games_and_skips_tools() {
        let m = |id, name| format!("\"AppState\"\n{{\n\t\"appid\"\t\t\"{id}\"\n\t\"name\"\t\t\"{name}\"\n}}");
        assert_eq!(parse_manifest(&m(227300, "Euro Truck Simulator 2")), Some(Game { id: 227300, name: "Euro Truck Simulator 2".into() }));
        assert_eq!(parse_manifest(&m(1, "Proton Experimental")), None);
        assert_eq!(parse_manifest(&m(STEAMVR, "SteamVR")), None);
    }

    #[test]
    fn driver_entry_keeps_existing_settings() {
        let old = r#"{"config":["/c"],"external_drivers":["/anderer"],"version":1}"#;
        let new = with_driver(Some(old), "/unser", Path::new("/s"), Path::new("/r")).unwrap();
        let v: Value = serde_json::from_str(&new).unwrap();
        assert_eq!(v["external_drivers"], json!(["/anderer", "/unser"]));
        assert_eq!(v["config"], json!(["/c"]));
        assert_eq!(with_driver(Some(&new), "/unser", Path::new("/s"), Path::new("/r")).unwrap(), new);
        assert!(with_driver(Some("kaputt"), "/u", Path::new("/s"), Path::new("/r")).is_err());
    }
}
