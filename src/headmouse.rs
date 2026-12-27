//! Kopf statt Maus: uebersetzt Kopfdrehungen in Mausbewegungen, fuer alle Spiele mit Mausblick.
use std::process::Command;
use zbus::blocking::Connection;
use zbus::zvariant::OwnedObjectPath;

const RD: &str = "org.gnome.Mutter.RemoteDesktop";

/// Virtuelle Maus von GNOME; verschwindet mit der Verbindung.
pub struct Mouse {
    conn: Connection,
    session: OwnedObjectPath,
}

impl Mouse {
    pub fn new() -> Result<Self, String> {
        let e = |e: &dyn std::fmt::Display| format!("Kopfsteuerung: {e}");
        let conn = Connection::session().map_err(|x| e(&x))?;
        let reply = conn.call_method(Some(RD), "/org/gnome/Mutter/RemoteDesktop", Some(RD), "CreateSession", &()).map_err(|x| e(&x))?;
        let session: OwnedObjectPath = reply.body().deserialize().map_err(|x| e(&x))?;
        let mouse = Self { conn, session };
        mouse.call("Start", &()).map_err(|x| e(&x))?;
        Ok(mouse)
    }

    fn call(&self, name: &str, args: &(impl serde::Serialize + zbus::zvariant::DynamicType)) -> zbus::Result<()> {
        self.conn.call_method(Some(RD), &self.session, Some(format!("{RD}.Session").as_str()), name, args).map(|_| ())
    }

    pub fn motion(&self, (x, y): (f64, f64)) -> Result<(), String> {
        self.call("NotifyPointerMotionRelative", &(x, y)).map_err(|e| format!("Kopfsteuerung: {e}"))
    }
}

/// Liegt ein Vollbildfenster (X11, also auch jedes Proton-Spiel) vorn?
pub fn fullscreen_game() -> bool {
    let run = |a: &[&str]| Command::new("xprop").args(a).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let root = run(&["-root", "_NET_ACTIVE_WINDOW"]);
    match root.split_whitespace().last() {
        Some(id) if id.starts_with("0x") && id != "0x0" => run(&["-id", id, "_NET_WM_STATE"]).contains("_NET_WM_STATE_FULLSCREEN"),
        _ => false,
    }
}

/// Rechnet Kopflagen in Mausschritte um und merkt sich, wie weit der Kopf den Blick schon gedreht hat.
#[derive(Default)]
pub struct Steps {
    last: Option<(f32, f32)>,
    epoch: u32,
    sent: (f64, f64),
}

impl Steps {
    /// `head` = (Gieren links +, Nicken oben +) in rad, `epoch` zaehlt die Zentrierungen, `gain` = Mauspunkte je Grad.
    pub fn next(&mut self, head: (f32, f32), epoch: u32, gain: f32, active: bool) -> (f64, f64) {
        let last = self.last.replace(head);
        if self.epoch != epoch {
            // „Mitte“: den vom Kopf gedrehten Blick zuruecknehmen
            self.epoch = epoch;
            let back = std::mem::take(&mut self.sent);
            return if active { (-back.0, -back.1) } else { (0.0, 0.0) };
        }
        let Some(last) = last.filter(|_| active) else { return (0.0, 0.0) };
        let pi = std::f32::consts::PI;
        let yaw = (head.0 - last.0 + pi).rem_euclid(2.0 * pi) - pi;
        let step = |a: f32| (-a.to_degrees() * gain) as f64;
        let s = (step(yaw), step(head.1 - last.1));
        self.sent = (self.sent.0 + s.0, self.sent.1 + s.1);
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn head_turns_become_mouse_steps() {
        let r = |a: f32| a.to_radians();
        let near = |a: (f64, f64), b: (f64, f64)| assert!((a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01, "{a:?} statt {b:?}");
        let mut s = Steps::default();
        near(s.next((r(5.0), 0.0), 0, 10.0, true), (0.0, 0.0)); // Startlage zaehlt nicht
        near(s.next((r(15.0), r(2.0)), 0, 10.0, true), (-100.0, -20.0)); // links und hoch
        near(s.next((r(40.0), 0.0), 0, 10.0, false), (0.0, 0.0)); // Spiel nicht vorn
        near(s.next((r(41.0), 0.0), 0, 10.0, true), (-10.0, 0.0)); // kein Nachholen
        near(s.next((0.0, 0.0), 1, 10.0, true), (110.0, 20.0)); // Mitte nimmt alles zurueck
        near(s.next((r(179.0), 0.0), 1, 10.0, false), (0.0, 0.0));
        near(s.next((r(-179.0), 0.0), 1, 10.0, true), (-20.0, 0.0)); // hinten herum
    }
}
