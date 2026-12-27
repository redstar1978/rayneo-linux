//! Einstellungen in ~/.config/rayneo/config.json
use serde_json::{json, Value};
use std::path::PathBuf;

/// Wo Startleiste und Startmenue liegen, waehrend der Raum laeuft.
pub const BARS: [(&str, &str); 4] =
    [("mitte", "Mittlerer Bildschirm"), ("links", "Linker Bildschirm"), ("rechts", "Rechter Bildschirm"), ("laptop", "Laptop")];

/// Bildaufteilung von 3D-Material.
pub const LAYOUTS: [(&str, &str); 4] = [
    ("sbs", "Nebeneinander (üblich)"),
    ("voll", "Nebeneinander, voll (breiter Streifen)"),
    ("ou", "Übereinander"),
    ("flach", "Kein 3D (beide Augen gleich)"),
];

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub screens: usize,
    pub bar: String,
    /// Leiste zusaetzlich auf allen anderen Bildschirmen
    pub bar_all: bool,
    pub layout: String,
    /// Kopf bewegt im Spiel die Maus
    pub head: bool,
    /// Mauspunkte je Grad Kopfdrehung
    pub gain: f32,
}

impl Default for Config {
    fn default() -> Self {
        Self { screens: 3, bar: "mitte".into(), bar_all: true, layout: "sbs".into(), head: true, gain: 10.0 }
    }
}

fn path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"));
    base.join("rayneo/config.json")
}

fn known(list: &[(&str, &str)], v: &Value) -> Option<String> {
    v.as_str().filter(|s| list.iter().any(|l| l.0 == *s)).map(String::from)
}

fn parse(text: &str) -> Config {
    let v: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let d = Config::default();
    Config {
        screens: v["screens"].as_u64().filter(|n| (1..=crate::space::MAX_SCREENS as u64).contains(n)).map_or(d.screens, |n| n as usize),
        bar: known(&BARS, &v["bar"]).unwrap_or(d.bar),
        bar_all: v["bar_all"].as_bool().unwrap_or(d.bar_all),
        layout: known(&LAYOUTS, &v["layout"]).unwrap_or(d.layout),
        head: v["head"].as_bool().unwrap_or(d.head),
        gain: v["gain"].as_f64().map(|g| g as f32).filter(|g| (1.0..=100.0).contains(g)).unwrap_or(d.gain),
    }
}

impl Config {
    pub fn load() -> Self {
        parse(&std::fs::read_to_string(path()).unwrap_or_default())
    }

    fn text(&self) -> String {
        format!("{:#}\n", json!({"screens": self.screens, "bar": self.bar, "bar_all": self.bar_all, "layout": self.layout, "head": self.head, "gain": self.gain}))
    }

    pub fn save(&self) -> Result<(), String> {
        let p = path();
        std::fs::create_dir_all(p.parent().unwrap()).and_then(|_| std::fs::write(&p, self.text())).map_err(|e| format!("{}: {e}", p.display()))
    }

    /// Nummer des Raum-Bildschirms, der Hauptbildschirm wird; None = Laptop.
    pub fn main_screen(&self) -> Option<usize> {
        match self.bar.as_str() {
            "laptop" => None,
            "links" => Some(0),
            "rechts" => Some(self.screens - 1),
            _ => Some((self.screens - 1) / 2),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survives_round_trip_and_garbage() {
        let c = Config { screens: 5, bar: "rechts".into(), bar_all: false, layout: "ou".into(), head: false, gain: 25.0 };
        assert_eq!(parse(&c.text()), c);
        assert_eq!(c.main_screen(), Some(4));
        assert_eq!(parse("kaputt"), Config::default());
        assert_eq!(parse(r#"{"screens": 99, "bar": "dach"}"#), Config::default());
    }
}
