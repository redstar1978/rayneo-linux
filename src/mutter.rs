//! Virtuelle Bildschirme und Bildschirmanordnung ueber die D-Bus-Schnittstellen von GNOME (Mutter).
use std::collections::HashMap;
use std::time::{Duration, Instant};
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

type Props = HashMap<String, OwnedValue>;
type Spec = (String, String, String, String);
type Mode = (String, i32, i32, f64, f64, Vec<f64>, Props);
type Monitor = (Spec, Vec<Mode>, Props);
type Logical = (i32, i32, f64, u32, bool, Vec<Spec>, Props);
type State = (u32, Vec<Monitor>, Vec<Logical>, Props);
type NewLogical = (i32, i32, f64, u32, bool, Vec<(String, String, HashMap<String, Value<'static>>)>);

const SC: &str = "org.gnome.Mutter.ScreenCast";
const DC: &str = "org.gnome.Mutter.DisplayConfig";

fn err(e: impl std::fmt::Display) -> String {
    format!("GNOME-Bildschirmsteuerung: {e}")
}

pub struct Desktop {
    conn: Connection,
    session: OwnedObjectPath,
    /// Anschlussnamen der virtuellen Bildschirme, von links nach rechts
    pub screens: Vec<String>,
}

impl Desktop {
    pub fn new() -> Result<Self, String> {
        let conn = Connection::session().map_err(err)?;
        let session = conn
            .call_method(Some(SC), "/org/gnome/Mutter/ScreenCast", Some(SC), "CreateSession", &(HashMap::<String, Value>::new(),))
            .map_err(err)?
            .body()
            .deserialize::<OwnedObjectPath>()
            .map_err(err)?;
        Ok(Self { conn, session, screens: vec![] })
    }

    fn state(&self) -> Result<State, String> {
        self.conn
            .call_method(Some(DC), "/org/gnome/Mutter/DisplayConfig", Some(DC), "GetCurrentState", &())
            .map_err(err)?
            .body()
            .deserialize()
            .map_err(err)
    }

    fn virtuals(&self) -> Result<Vec<String>, String> {
        Ok(self.state()?.1.into_iter().filter(|m| m.0 .1 == "MetaVendor").map(|m| m.0 .0).collect())
    }

    /// Legt n Bildschirme an. `connect` startet die Bildaufnahme zu einer PipeWire-Nummer; erst
    /// dadurch entsteht der Bildschirm. Einzeln nacheinander, damit die Zuordnung stimmt.
    pub fn create(&mut self, n: usize, mut connect: impl FnMut(u32) -> Result<(), String>) -> Result<(), String> {
        let iface = format!("{SC}.Session");
        let mut signals = vec![];
        for _ in 0..n {
            let props = HashMap::from([("cursor-mode", Value::from(1u32))]); // Mauszeiger im Bild
            let path: OwnedObjectPath = self
                .conn
                .call_method(Some(SC), &self.session, Some(iface.as_str()), "RecordVirtual", &(props,))
                .map_err(err)?
                .body()
                .deserialize()
                .map_err(err)?;
            let proxy = Proxy::new(&self.conn, SC, path, format!("{SC}.Stream")).map_err(err)?;
            signals.push(proxy.receive_signal("PipeWireStreamAdded").map_err(err)?);
        }
        // Nach einem gerade beendeten Raum raeumt GNOME noch auf; dessen Bildschirme hiessen genauso.
        let until = Instant::now() + Duration::from_secs(5);
        let mut known = self.virtuals()?;
        while !known.is_empty() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(100));
            known = self.virtuals()?;
            if known.is_empty() {
                std::thread::sleep(Duration::from_millis(700));
            }
        }
        self.conn.call_method(Some(SC), &self.session, Some(iface.as_str()), "Start", &()).map_err(err)?;
        for mut s in signals {
            let node: u32 = s.next().ok_or("GNOME liefert kein Bild")?.body().deserialize().map_err(err)?;
            connect(node)?;
            let until = Instant::now() + Duration::from_secs(5);
            loop {
                let now = self.virtuals()?;
                if let Some(new) = now.iter().find(|c| !known.contains(c)) {
                    self.screens.push(new.clone());
                    known = now;
                    break;
                }
                if Instant::now() > until {
                    return Err("GNOME hat den virtuellen Bildschirm nicht angelegt".into());
                }
                std::thread::sleep(Duration::from_millis(30));
            }
        }
        Ok(())
    }

    /// Nimmt den Laptop-Bildschirm auf und liefert dessen Groesse.
    pub fn record(&self, cursor: bool, connect: impl FnOnce(u32, usize, usize) -> Result<(), String>) -> Result<(), String> {
        let (_, monitors, logicals, _) = self.state()?;
        let real = |c: &str| monitors.iter().find(|m| m.0 .0 == c && m.0 .2 != "SmartGlasses" && m.0 .1 != "MetaVendor");
        let monitor = logicals
            .iter()
            .filter(|l| l.4)
            .chain(logicals.iter())
            .flat_map(|l| &l.5)
            .find_map(|s| real(&s.0))
            .ok_or("Kein Laptop-Bildschirm gefunden")?;
        let mode = monitor
            .1
            .iter()
            .find(|k| matches!(k.6.get("is-current").map(bool::try_from), Some(Ok(true))))
            .ok_or("Der Laptop-Bildschirm ist aus")?;
        let iface = format!("{SC}.Session");
        let props = HashMap::from([("cursor-mode", Value::from(cursor as u32))]);
        let path: OwnedObjectPath = self
            .conn
            .call_method(Some(SC), &self.session, Some(iface.as_str()), "RecordMonitor", &(&monitor.0 .0, props))
            .map_err(err)?
            .body()
            .deserialize()
            .map_err(err)?;
        let proxy = Proxy::new(&self.conn, SC, path, format!("{SC}.Stream")).map_err(err)?;
        let mut signal = proxy.receive_signal("PipeWireStreamAdded").map_err(err)?;
        self.conn.call_method(Some(SC), &self.session, Some(iface.as_str()), "Start", &()).map_err(err)?;
        let node: u32 = signal.next().ok_or("GNOME liefert kein Bild")?.body().deserialize().map_err(err)?;
        connect(node, mode.1 as usize, mode.2 as usize)
    }

    /// Echte Bildschirme | virtuelle | Brille rechts unten abseits.
    /// Nur voruebergehend: Verschwinden die virtuellen, stellt GNOME die alte Anordnung selbst her.
    /// Liefert den Anschluss der Brille.
    pub fn arrange(&self, main: Option<usize>) -> Result<String, String> {
        let state = self.state()?;
        let (glasses, layout) = plan(&state, &self.screens, main)?;
        self.conn
            .call_method(
                Some(DC),
                "/org/gnome/Mutter/DisplayConfig",
                Some(DC),
                "ApplyMonitorsConfig",
                &(state.0, 1u32, layout, HashMap::<String, Value>::new()),
            )
            .map_err(err)?;
        Ok(glasses)
    }
}

fn plan(state: &State, screens: &[String], main: Option<usize>) -> Result<(String, Vec<NewLogical>), String> {
    let (_, monitors, logicals, props) = state;
    let glasses = monitors
        .iter()
        .find(|m| m.0 .2 == "SmartGlasses")
        .ok_or("Die Brille ist nicht als Bildschirm angemeldet")?
        .0
         .0
        .clone();
    let mut real: Vec<&Monitor> =
        monitors.iter().filter(|m| m.0 .0 != glasses && !screens.contains(&m.0 .0) && m.0 .1 != "MetaVendor").collect();
    let logical = |c: &str| logicals.iter().find(|l| l.5.iter().any(|s| s.0 == c));
    real.retain(|m| logical(&m.0 .0).is_some());
    real.sort_by_key(|m| logical(&m.0 .0).map(|l| (l.0, l.1)));
    let physical = matches!(props.get("layout-mode").map(|v| u32::try_from(v)), Some(Ok(2)));

    let order = real.iter().map(|m| m.0 .0.clone()).chain(screens.iter().cloned()).chain([glasses.clone()]);
    // Auf dem Hauptbildschirm liegen Startleiste, Startmenue und neue Fenster.
    let main = main.and_then(|i| screens.get(i));
    let mut x = 0;
    let mut bottom = 0;
    let mut out: Vec<NewLogical> = vec![];
    for c in order {
        let m = monitors.iter().find(|m| m.0 .0 == c).ok_or_else(|| format!("Bildschirm {c} fehlt"))?;
        let flag = |mode: &&Mode, k: &str| matches!(mode.6.get(k).map(bool::try_from), Some(Ok(true)));
        let mode = m
            .1
            .iter()
            .find(|k| flag(k, "is-preferred"))
            .or_else(|| m.1.iter().find(|k| flag(k, "is-current")))
            .or(m.1.first())
            .ok_or_else(|| format!("{c} hat keinen Bildmodus"))?;
        let own = c == glasses || screens.contains(&c);
        let (scale, transform) = logical(&c).filter(|_| !own).map_or((1.0, 0), |l| (l.2, l.3));
        let width = if transform % 2 == 1 { mode.2 } else { mode.1 };
        let primary = main.map_or(out.is_empty(), |p| *p == c);
        let height = if transform % 2 == 1 { mode.1 } else { mode.2 };
        // GNOME verlangt Beruehrung: Die Brille haengt nur mit einem Pixel an der unteren Ecke,
        // damit weder Maus noch Fenster unsichtbar hinter dem Raumbild landen.
        let y = if c == glasses { bottom - 1 } else { 0 };
        bottom = if physical { height } else { (height as f64 / scale).round() as i32 };
        out.push((x, y, scale, transform, primary, vec![(c, mode.0.clone(), HashMap::new())]));
        x += if physical { width } else { (width as f64 / scale).round() as i32 };
    }
    Ok((glasses, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mon(c: &str, vendor: &str, product: &str, w: i32) -> Monitor {
        let pref = HashMap::from([("is-preferred".to_string(), OwnedValue::from(true))]);
        let mode = |id: &str, p: Props| (id.to_string(), w, 1080, 60.0, 1.0, vec![1.0], p);
        ((c.into(), vendor.into(), product.into(), "0".into()), vec![mode("andere", HashMap::new()), mode("beste", pref)], HashMap::new())
    }

    #[test]
    fn mirrored_glasses_move_to_the_far_right() {
        let state: State = (
            7,
            vec![mon("DP-1", "TCL", "SmartGlasses", 1920), mon("eDP-1", "BOE", "x", 1920), mon("Meta-1", "MetaVendor", "v", 1920), mon("Meta-0", "MetaVendor", "v", 1920)],
            vec![(0, 0, 1.0, 0, true, vec![("eDP-1".into(), "".into(), "".into(), "".into()), ("DP-1".into(), "".into(), "".into(), "".into())], HashMap::new())],
            HashMap::new(),
        );
        let (g, l) = plan(&state, &["Meta-0".into(), "Meta-1".into()], Some(0)).unwrap();
        assert_eq!(g, "DP-1");
        assert_eq!(l.iter().map(|l| l.1).collect::<Vec<_>>(), [0, 0, 0, 1079]);
        let got: Vec<_> = l.iter().map(|l| (l.0, l.4, l.5[0].0.as_str(), l.5[0].1.as_str())).collect();
        assert_eq!(got, [(0, false, "eDP-1", "beste"), (1920, true, "Meta-0", "beste"), (3840, false, "Meta-1", "beste"), (5760, false, "DP-1", "beste")]);
    }
}
