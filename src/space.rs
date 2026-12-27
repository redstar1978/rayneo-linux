//! Alles, was als eigener Prozess im Hintergrund laeuft:
//! „raum“ = virtuelle Bildschirme, die beim Kopfdrehen stehen bleiben (3DoF),
//! „film“ / „spiel“ = das Laptop-Bild in 3D auf der Brille, „vr“ = Sitzung mit SteamVR.
use crate::capture::{self, Source};
use crate::config::{Config, LAYOUTS};
use crate::fusion::{angles, Fusion};
use crate::{device, headmouse, mutter, steam};
use glam::{Mat4, Quat, Vec3};
use glow::HasContext;
use glutin::config::ConfigTemplateBuilder;
use glutin::context::{ContextApi, ContextAttributesBuilder, PossiblyCurrentContext, Version};
use glutin::display::GetGlDisplay;
use glutin::prelude::*;
use glutin::surface::{Surface, SwapInterval, WindowSurface};
use glutin_winit::{DisplayBuilder, GlWindow};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::platform::x11::{EventLoopBuilderExtX11, WindowAttributesExtX11};
use winit::raw_window_handle::HasWindowHandle;
use winit::window::{Window, WindowId};

pub const MAX_SCREENS: usize = 5;
const FOV_DIAGONAL: f32 = 46.0; // Herstellerangabe der Air-Serie, Grad
const DISTANCE: f32 = 2.0; // Meter, zaehlt nur fuer den Augenabstand in 3D
const EYE: f32 = 0.032;
const PREDICT: f32 = 0.014; // Sekunden bis das Bild zu sehen ist

static QUIT: AtomicBool = AtomicBool::new(false);
/// Beim Beenden zurueck auf 2D (Film, Spiel, VR)
static BACK_TO_2D: AtomicBool = AtomicBool::new(false);

struct Shared {
    mode: &'static str,
    layout: String,
    fusion: Fusion,
    stamp: Instant,
    zoom: f32,
    follow: bool,
    worn: bool,
    head: bool,
    gain: f32,
    screens: usize,
    fps: f32,
}

pub fn runtime(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap_or("/tmp".into())).join(name)
}

// ---- Fernbedienung ueber einen lokalen Socket ----

/// Schickt einen Befehl an den laufenden Raum.
pub fn control(cmd: &str) -> Result<String, String> {
    let off = |_| "In der Brille läuft gerade nichts".to_string();
    let mut s = UnixStream::connect(runtime("rayneo-raum.sock")).map_err(off)?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
    writeln!(s, "{cmd}").map_err(off)?;
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).map_err(|e| e.to_string())?;
    match line.trim().split_once(' ') {
        Some(("ok", t)) => Ok(t.into()),
        Some((_, t)) => Err(t.into()),
        None => Err("Die Brillen-Sitzung antwortet nicht".into()),
    }
}

pub fn status() -> Option<Value> {
    serde_json::from_str(&control("status").ok()?).ok()
}

/// Schaltet 3D/2D um. Dabei meldet sich der Bildschirm der Brille neu an, eine laufende
/// Sitzung verloere ihr Fenster und wird deshalb vorher beendet.
pub fn set_mode(mode_3d: bool) -> Result<device::Status, String> {
    stop();
    device::set_mode(mode_3d)
}

pub fn toggle() -> Result<device::Status, String> {
    set_mode(!device::status()?.mode_3d)
}

/// Beendet eine laufende Sitzung und wartet, bis sie weg ist.
pub fn stop() -> bool {
    let running = control("ende").is_ok();
    let until = Instant::now() + Duration::from_secs(10);
    while running && control("status").is_ok() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
    running
}

pub fn start_room(screens: usize) -> Result<String, String> {
    if !(1..=MAX_SCREENS).contains(&screens) {
        return Err(format!("Bildschirme: 1 bis {MAX_SCREENS}"));
    }
    Config { screens, ..Config::load() }.save()?;
    launch(&["raum"])?;
    Ok(format!("Raum läuft mit {screens} Bildschirm(en). Strg+Super+M = Mitte, Strg+Super+F = mitführen, Strg+Super+Q = beenden"))
}

/// Zeigt das Laptop-Bild in 3D auf der Brille; `game` nimmt den Mauszeiger mit auf.
pub fn start_film(layout: &str, game: bool) -> Result<String, String> {
    let label = LAYOUTS.iter().find(|l| l.0 == layout).ok_or("Format: sbs, voll, ou oder flach")?.1;
    Config { layout: layout.into(), ..Config::load() }.save()?;
    launch(&[if game { "spiel" } else { "film" }, layout])?;
    Ok(format!("Das Laptop-Bild läuft in 3D auf der Brille ({label}). Jetzt das Bild auf dem Laptop auf Vollbild stellen. Strg+Super+F = anderes Format, Strg+Super+Q = beenden"))
}

pub fn start_vr() -> Result<String, String> {
    steam::register_driver()?;
    launch(&["vr"])?;
    Ok("SteamVR wird gestartet. Strg+Super+M = Mitte, Strg+Super+Q = beenden".into())
}

/// Startet eine Sitzung als eigenen Prozess und wartet, bis sie laeuft.
fn launch(args: &[&str]) -> Result<(), String> {
    stop();
    let log = runtime("rayneo-raum.log");
    let file = std::fs::File::create(&log).map_err(|e| e.to_string())?;
    let mut child = Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
        .arg("sitzung")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(file)
        .process_group(0)
        .spawn()
        .map_err(|e| e.to_string())?;
    let until = Instant::now() + Duration::from_secs(30);
    while Instant::now() < until {
        if let Ok(Some(_)) = child.try_wait() {
            let text = std::fs::read_to_string(&log).unwrap_or_default();
            return Err(text.lines().last().unwrap_or("Beim Start abgebrochen").into());
        }
        if status().is_some() {
            std::thread::spawn(move || child.wait());
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = child.kill();
    let _ = child.wait();
    Err("Der Start hat zu lange gedauert".into())
}

fn answer(cmd: &str, s: &mut Shared) -> Result<String, String> {
    match cmd {
        "status" => {
            let (y, p, r) = angles(s.fusion.relative());
            let deg = |a: f32| (a.to_degrees() as f64 * 10.0).round() / 10.0;
            return Ok(json!({"running": true, "mode": s.mode, "layout": s.layout, "screens": s.screens, "zoom_percent": (s.zoom * 100.0).round(), "follow": s.follow, "worn": s.worn, "head_mouse": s.head, "mouse_per_degree": s.gain,
                "calibrated": s.fusion.calibrated, "fps": s.fps.round(), "yaw_left": deg(y), "pitch_up": deg(p), "roll": deg(r)}).to_string());
        }
        "folgen" if s.mode != "raum" => {
            if s.mode == "vr" {
                return Err("In VR gibt es nichts mitzuführen".into());
            }
            let i = LAYOUTS.iter().position(|l| l.0 == s.layout).unwrap_or(0);
            let next = LAYOUTS[(i + 1) % LAYOUTS.len()];
            s.layout = next.0.into();
            return Ok(format!("Format: {}", next.1));
        }
        "mitte" => {
            s.follow = false;
            s.fusion.recenter();
        }
        "kopf" if s.mode == "spiel" => {
            s.head = !s.head;
            Config { head: s.head, ..Config::load() }.save()?;
            return Ok(if s.head { "Kopfsteuerung an" } else { "Kopfsteuerung aus" }.into());
        }
        "kopf" => return Err("Die Kopfsteuerung gibt es nur im 3D-Spiel".into()),
        "groesser" | "kleiner" if s.mode == "spiel" => {
            s.gain = (s.gain * if cmd == "groesser" { 1.15 } else { 1.0 / 1.15 }).clamp(1.0, 100.0);
            Config { gain: s.gain, ..Config::load() }.save()?;
            return Ok(format!("Empfindlichkeit {:.0}", s.gain));
        }
        "groesser" => s.zoom = (s.zoom * 1.1).min(1.6),
        "kleiner" => s.zoom = (s.zoom / 1.1).max(0.35),
        "folgen" => {
            s.follow = !s.follow;
            if !s.follow {
                s.fusion.recenter();
            }
        }
        "ende" => QUIT.store(true, SeqCst),
        _ => return Err("Unbekannter Befehl: mitte, groesser, kleiner, folgen, status, ende".into()),
    }
    Ok(match cmd {
        "mitte" => "Mitte neu gesetzt".into(),
        "folgen" if s.follow => "Bildschirme folgen dem Kopf".into(),
        "folgen" => "Bildschirme stehen im Raum".into(),
        "ende" => "Wird beendet".into(),
        _ => format!("Größe {:.0} %", s.zoom * 100.0),
    })
}

fn listen(shared: Arc<Mutex<Shared>>) -> Result<(), String> {
    let path = runtime("rayneo-raum.sock");
    let _ = std::fs::remove_file(&path); // Rest eines Absturzes; ein laufender Raum wurde vorher geprueft
    let l = UnixListener::bind(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    std::thread::spawn(move || {
        for mut c in l.incoming().flatten() {
            let _ = c.set_read_timeout(Some(Duration::from_secs(1)));
            let mut line = String::new();
            if BufReader::new(&c).read_line(&mut line).is_ok() {
                let r = answer(line.trim(), &mut shared.lock().unwrap());
                let _ = match r {
                    Ok(t) => writeln!(c, "ok {t}"),
                    Err(t) => writeln!(c, "fehler {t}"),
                };
            }
        }
    });
    Ok(())
}

// ---- Tastenkuerzel, nur solange der Raum laeuft ----

const KEYS: [(&str, &str, &str); 4] = [
    ("mitte", "<Control><Super>m", "Mitte setzen"),
    ("folgen", "<Control><Super>f", "mitführen / Format"),
    ("kopf", "<Control><Super>k", "Kopfsteuerung im Spiel"),
    ("ende", "<Control><Super>q", "beenden"),
];
const MEDIA: &str = "org.gnome.settings-daemon.plugins.media-keys";

fn edit_list(old: &str, add: bool) -> String {
    let mut v: Vec<&str> = old.split('\'').skip(1).step_by(2).filter(|p| !p.contains("/rayneo-")).collect();
    let own: Vec<String> = KEYS.iter().map(|k| key_path(k.0)).collect();
    if add {
        v.extend(own.iter().map(String::as_str));
    }
    if v.is_empty() {
        return "@as []".into();
    }
    format!("['{}']", v.join("', '"))
}

fn key_path(name: &str) -> String {
    format!("/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/rayneo-{name}/")
}

fn shortcuts(add: bool) {
    let gs = |a: &[&str]| Command::new("gsettings").args(a).output().ok().filter(|o| o.status.success());
    let Some(old) = gs(&["get", MEDIA, "custom-keybindings"]) else { return };
    let exe = std::env::current_exe().unwrap_or("rayneo".into());
    for (name, key, label) in KEYS {
        let schema = format!("{MEDIA}.custom-keybinding:{}", key_path(name));
        if add {
            gs(&["set", &schema, "name", &format!("RayNeo-Raum: {label}")]);
            gs(&["set", &schema, "command", &format!("{} raum {name}", exe.display())]);
            gs(&["set", &schema, "binding", key]);
        } else {
            gs(&["reset-recursively", &schema]);
        }
    }
    gs(&["set", MEDIA, "custom-keybindings", &edit_list(&String::from_utf8_lossy(&old.stdout), add)]);
}

/// Startleiste auf allen Bildschirmen, damit der Laptop seine behaelt, waehrend der mittlere
/// Raum-Bildschirm Hauptbildschirm ist. War das vorher aus, merkt sich eine Datei das auch
/// ueber einen Absturz hinweg.
fn taskbar(on: bool, all: bool) {
    const SCHEMA: &str = "org.gnome.shell.extensions.zorin-taskbar";
    let set = |v: &str| Command::new("gsettings").args(["set", SCHEMA, "multi-monitors", v]).stderr(Stdio::null()).status();
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let mark = home.join(".local/state/rayneo-startleiste");
    if on {
        let old = Command::new("gsettings").args(["get", SCHEMA, "multi-monitors"]).output();
        if all && old.is_ok_and(|o| o.stdout.starts_with(b"false")) {
            let _ = std::fs::create_dir_all(home.join(".local/state"));
            if std::fs::write(&mark, "multi-monitors war false\n").is_ok() {
                let _ = set("true");
            }
        }
    } else if mark.exists() && set("false").is_ok_and(|s| s.success()) {
        let _ = std::fs::remove_file(&mark);
    }
}

// ---- Ablauf ----

extern "C" fn on_signal(_: libc::c_int) {
    QUIT.store(true, SeqCst);
}

/// Raeumt auf und beendet den Prozess. Die virtuellen Bildschirme verschwinden mit der
/// D-Bus-Verbindung, GNOME stellt dann die vorherige Anordnung her.
fn shutdown(error: Option<String>) -> ! {
    static ONCE: AtomicBool = AtomicBool::new(false);
    if ONCE.swap(true, SeqCst) {
        loop {
            std::thread::park();
        }
    }
    if let Ok(mut g) = device::Glasses::open() {
        let _ = g.imu(false);
    }
    if BACK_TO_2D.load(SeqCst) {
        let _ = device::set_mode(false);
    }
    shortcuts(false);
    taskbar(false, false);
    if let Some(e) = &error {
        eprintln!("{e}");
    }
    // Zuletzt: Ein neuer Raum wartet darauf, dass dieser Socket verschwindet.
    let _ = std::fs::remove_file(runtime("rayneo-raum.sock"));
    std::process::exit(error.is_some() as i32)
}

fn track(shared: Arc<Mutex<Shared>>, mut g: device::Glasses) {
    let mut last = None;
    let mut silent = 0;
    // Samples seit dem Aufsetzen; None = nichts zu tun
    let mut put_on = None;
    let mut worn = None;
    loop {
        match g.next_imu() {
            Ok(Some(i)) => {
                silent = 0;
                let dt = last.map_or(0.0, |t: u32| i.tick.wrapping_sub(t) as f32 * 1e-4);
                last = Some(i.tick);
                let mut s = shared.lock().unwrap();
                s.fusion.centres = if s.mode == "raum" && i.worn && !s.follow {
                    (0..s.screens).map(|k| screen_yaw(k, s.screens, s.zoom)).collect()
                } else {
                    vec![]
                };
                s.fusion.update(i.gyro, i.acc, dt);
                if worn.replace(i.worn) == Some(false) && i.worn {
                    put_on = Some(0);
                }
                // Zwei Sekunden nach dem Aufsetzen sitzt die Brille: dort ist die Mitte.
                put_on = put_on.filter(|_| i.worn).map(|n| n + 1);
                if put_on == Some(1000) {
                    put_on = None;
                    s.fusion.recenter();
                }
                s.stamp = Instant::now();
                s.worn = i.worn;
            }
            Ok(None) => {
                // Beim Umschalten der Bildmodi setzt der Sensor kurz aus, auch das Senden kann scheitern.
                silent += 1;
                if let Err(e) = g.imu(true) {
                    eprintln!("Lagesensor wecken: {e}");
                }
                if silent > 20 {
                    shutdown(Some("Der Lagesensor liefert nichts mehr".into()));
                }
            }
            Err(_) => shutdown(Some("Die Brille wurde getrennt".into())),
        }
    }
}

/// Gibt Kopfbewegungen als Maus an das Spiel weiter, solange eines im Vollbild vorn liegt.
fn steer(shared: Arc<Mutex<Shared>>) {
    let mouse = match headmouse::Mouse::new() {
        Ok(m) => m,
        Err(e) => return eprintln!("{e}"),
    };
    let front = Arc::new(AtomicBool::new(false));
    let f = front.clone();
    std::thread::spawn(move || loop {
        f.store(headmouse::fullscreen_game(), SeqCst);
        std::thread::sleep(Duration::from_millis(500));
    });
    let mut steps = headmouse::Steps::default();
    loop {
        std::thread::sleep(Duration::from_millis(8));
        let (head, epoch, gain, on) = {
            let s = shared.lock().unwrap();
            let (yaw, pitch, _) = angles(s.fusion.relative());
            ((yaw, pitch), s.fusion.epoch, s.gain, s.head && s.worn)
        };
        let step = steps.next(head, epoch, gain, on && front.load(SeqCst));
        if step != (0.0, 0.0) {
            if let Err(e) = mouse.motion(step) {
                return eprintln!("{e}");
            }
        }
    }
}

/// Beendet die Sitzung, wenn die Brille abgezogen wird (im Raum merkt das schon der Lagesensor).
fn watch_glasses() {
    let mut missing = 0;
    while missing < 3 {
        std::thread::sleep(Duration::from_secs(2));
        missing = if device::Glasses::open().is_ok() { 0 } else { missing + 1 };
    }
    shutdown(Some("Die Brille wurde getrennt".into()));
}

/// Die eigentliche Sitzung; endet mit dem Prozess.
pub fn run(mode: &str, layout: Option<&str>) -> Result<(), String> {
    if status().is_some() {
        return Err("Es läuft schon eine Sitzung".into());
    }
    let mode = ["raum", "film", "spiel", "vr"].into_iter().find(|m| *m == mode).ok_or("Unbekannte Sitzung")?;
    let config = Config::load();
    let handler = on_signal as extern "C" fn(libc::c_int);
    // SAFETY: der Handler setzt nur ein atomares Flag.
    unsafe {
        libc::signal(libc::SIGTERM, handler as libc::sighandler_t);
        libc::signal(libc::SIGINT, handler as libc::sighandler_t);
        libc::signal(libc::SIGHUP, handler as libc::sighandler_t);
    }
    let shared = Arc::new(Mutex::new(Shared {
        mode,
        layout: layout.unwrap_or(&config.layout).into(),
        fusion: Fusion::new(),
        stamp: Instant::now(),
        zoom: 0.9,
        follow: false,
        worn: false,
        head: mode == "spiel" && config.head,
        gain: config.gain,
        screens: if mode == "raum" { config.screens } else { 0 },
        fps: 0.0,
    }));
    if mode == "raum" {
        let mut g = device::Glasses::open()?;
        g.imu(true)?;
        let s = shared.clone();
        std::thread::spawn(move || track(s, g));
    } else {
        device::set_mode(true)?;
        BACK_TO_2D.store(true, SeqCst);
        if mode == "spiel" {
            let mut g = device::Glasses::open()?;
            g.imu(true)?;
            let s = shared.clone();
            std::thread::spawn(move || track(s, g));
            let s = shared.clone();
            std::thread::spawn(move || steer(s));
        } else {
            std::thread::spawn(watch_glasses);
        }
    }
    let ready = Arc::new(AtomicBool::new(false));
    let r = ready.clone();
    std::thread::spawn(move || {
        let start = Instant::now();
        loop {
            std::thread::sleep(Duration::from_millis(50));
            if QUIT.load(SeqCst) {
                end_steamvr();
                shutdown(None);
            }
            if !r.load(SeqCst) && start.elapsed() > Duration::from_secs(25) {
                shutdown(Some("Der Start hat zu lange gedauert".into()));
            }
        }
    });
    let e = if mode == "vr" { vr(shared, ready) } else { start(shared, ready, mode, &config) }.err();
    shutdown(e)
}

fn start(shared: Arc<Mutex<Shared>>, ready: Arc<AtomicBool>, mode: &'static str, config: &Config) -> Result<(), String> {
    let mut desktop = mutter::Desktop::new()?;
    let mut sources = vec![];
    let connector;
    if mode == "raum" {
        desktop.create(config.screens, |node| {
            sources.push(capture::start(node, 1920, 1080)?);
            Ok(())
        })?;
        connector = desktop.arrange(config.main_screen())?;
        std::thread::sleep(Duration::from_millis(500)); // Umschalten der Bildmodi abwarten
    } else {
        connector = arrange_3d(&desktop)?;
        desktop.record(mode == "spiel", |node, w, h| {
            sources.push(capture::start(node, w, h)?);
            Ok(())
        })?;
    }
    let event_loop = EventLoop::builder().with_x11().build().map_err(|e| e.to_string())?;
    let mut app = App {
        room: mode == "raum",
        bar_all: config.bar_all,
        shared,
        ready,
        sources,
        connector,
        view: None,
        error: None,
        pose: Quat::IDENTITY,
        shown: String::new(),
        last: Instant::now(),
        count: 0,
        since: Instant::now(),
    };
    event_loop.run_app(&mut app).map_err(|e| e.to_string())?;
    drop(desktop);
    app.error.map_or(Ok(()), Err)
}

/// Wartet, bis GNOME den 3D-Bildschirm der Brille kennt, und stellt ihn abseits auf.
fn arrange_3d(desktop: &mutter::Desktop) -> Result<String, String> {
    let until = Instant::now() + Duration::from_secs(8);
    while crate::player::glasses_position()?.is_none() {
        if Instant::now() > until {
            return Err("Der 3D-Bildschirm der Brille (3840x1080) erscheint nicht".into());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    std::thread::sleep(Duration::from_millis(700));
    let connector = desktop.arrange(None)?;
    std::thread::sleep(Duration::from_millis(500));
    Ok(connector)
}

// ---- SteamVR ----

fn processes(name: &str) -> Vec<i32> {
    let Ok(dir) = std::fs::read_dir("/proc") else { return vec![] };
    dir.flatten()
        .filter(|e| std::fs::read_to_string(e.path().join("comm")).is_ok_and(|c| c.trim() == name))
        .filter_map(|e| e.file_name().to_str()?.parse().ok())
        .collect()
}

pub fn steamvr_ready() -> bool {
    !processes("vrcompositor").is_empty()
}

/// Kopflage fuer den SteamVR-Treiber, gleicher Aufbau wie `Packet` in steamvr/driver.cpp.
fn vr_packet(q: Quat, omega: Vec3, x: i32, y: i32) -> [u8; 40] {
    let mut b = [0; 40];
    b[..4].copy_from_slice(b"RNV1");
    for (i, f) in [q.w, q.x, q.y, q.z, omega.x, omega.y, omega.z].into_iter().enumerate() {
        b[4 + 4 * i..8 + 4 * i].copy_from_slice(&f.to_le_bytes());
    }
    b[32..36].copy_from_slice(&x.to_le_bytes());
    b[36..].copy_from_slice(&y.to_le_bytes());
    b
}

fn feed_driver(shared: Arc<Mutex<Shared>>, x: i32, y: i32) {
    let Ok(socket) = std::net::UdpSocket::bind("127.0.0.1:0") else {
        shutdown(Some("Keine Verbindung zum VR-Treiber möglich".into()))
    };
    loop {
        let (q, w) = {
            let s = shared.lock().unwrap();
            (s.fusion.relative(), s.fusion.omega)
        };
        // Solange SteamVR noch nicht laeuft, hoert niemand zu; das ist kein Fehler.
        let _ = socket.send_to(&vr_packet(q, q * w, x, y), "127.0.0.1:47833");
        std::thread::sleep(Duration::from_millis(4));
    }
}

static VR: AtomicBool = AtomicBool::new(false);

fn end_steamvr() {
    if VR.load(SeqCst) {
        for pid in processes("vrmonitor") {
            // SAFETY: SIGTERM an das Hauptfenster von SteamVR, das wir selbst gestartet haben.
            unsafe { libc::kill(pid, libc::SIGTERM) };
        }
    }
}

fn vr(shared: Arc<Mutex<Shared>>, ready: Arc<AtomicBool>) -> Result<(), String> {
    if !processes("vrserver").is_empty() {
        return Err("SteamVR läuft schon. Bitte erst beenden, dann hier starten.".into());
    }
    let desktop = mutter::Desktop::new()?;
    arrange_3d(&desktop)?;
    let (x, y) = crate::player::glasses_position()?.ok_or("Der 3D-Bildschirm der Brille ist weg")?;
    let mut g = device::Glasses::open()?;
    g.imu(true)?;
    let s = shared.clone();
    std::thread::spawn(move || track(s, g));
    let s = shared.clone();
    std::thread::spawn(move || feed_driver(s, x, y));
    steam::run(steam::STEAMVR)?;
    VR.store(true, SeqCst);
    ready.store(true, SeqCst);
    listen(shared)?;
    shortcuts(true);
    let begin = Instant::now();
    while processes("vrserver").is_empty() {
        if begin.elapsed() > Duration::from_secs(180) {
            return Err("SteamVR ist nicht gestartet".into());
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    while !processes("vrserver").is_empty() {
        std::thread::sleep(Duration::from_secs(1));
    }
    Ok(())
}

struct View {
    // Reihenfolge = Abbau: erst GL, dann Fenster
    gl: glow::Context,
    program: glow::Program,
    mvp: glow::UniformLocation,
    rect: glow::UniformLocation,
    textures: Vec<glow::Texture>,
    surface: Surface<WindowSurface>,
    context: PossiblyCurrentContext,
    _pixel: Option<(Surface<WindowSurface>, Window)>,
    window: Window,
}

struct App {
    /// Raum mit Kopflage, sonst Laptop-Bild in 3D
    room: bool,
    bar_all: bool,
    shared: Arc<Mutex<Shared>>,
    ready: Arc<AtomicBool>,
    sources: Vec<Source>,
    connector: String,
    view: Option<View>,
    error: Option<String>,
    pose: Quat,
    /// zuletzt gezeigtes Format
    shown: String,
    last: Instant,
    count: u32,
    since: Instant,
}

const VERTEX: &str = "#version 330 core
uniform mat4 mvp; uniform vec4 rect; out vec2 uv;
void main() {
  vec2 p = vec2(gl_VertexID & 1, gl_VertexID >> 1);
  uv = rect.xy + vec2(p.x, 1.0 - p.y) * rect.zw;
  gl_Position = mvp * vec4(p * 2.0 - 1.0, 0.0, 1.0);
}";
const FRAGMENT: &str = "#version 330 core
uniform sampler2D tex; in vec2 uv; out vec4 color;
void main() { color = vec4(texture(tex, uv).rgb, 1.0); }";

/// Halbe Breite und Hoehe des Sichtfelds in Entfernung 1.
fn half_fov() -> (f32, f32) {
    let d = (FOV_DIAGONAL / 2.0).to_radians().tan() / 16f32.hypot(9.0);
    (16.0 * d, 9.0 * d)
}

/// Ausschnitt des Laptop-Bilds fuer ein Auge (x, y, Breite, Hoehe von 0 bis 1).
/// Der Film sitzt mittig; Balken durch das andere Seitenverhaeltnis des Laptops fallen weg.
fn eye_rect(layout: &str, eye: i32, w: usize, h: usize) -> [f32; 4] {
    let film = if layout == "voll" { 32.0 / 9.0 } else { 16.0 / 9.0 };
    let screen = w as f32 / h as f32;
    let (cw, ch) = if screen > film { (film / screen, 1.0) } else { (1.0, screen / film) };
    let (x, y, e) = ((1.0 - cw) / 2.0, (1.0 - ch) / 2.0, eye as f32);
    match layout {
        "sbs" | "voll" => [x + e * cw / 2.0, y, cw / 2.0, ch],
        "ou" => [x, y + e * ch / 2.0, cw, ch / 2.0],
        _ => [x, y, cw, ch],
    }
}

/// Richtung der Mitte von Bildschirm i (rad, links positiv)
fn screen_yaw(i: usize, n: usize, zoom: f32) -> f32 {
    let step = 2.0 * (half_fov().0 * zoom).atan() * 1.04;
    (((n - 1) / 2) as f32 - i as f32) * step
}

/// Lage des Bildschirms i von n: auf einem Bogen, dem Betrachter zugewandt, einer davon genau vorn.
fn placement(i: usize, n: usize, zoom: f32) -> Mat4 {
    let (hw, hh) = half_fov();
    Mat4::from_rotation_y(screen_yaw(i, n, zoom))
        * Mat4::from_translation(Vec3::new(0.0, 0.0, -DISTANCE))
        * Mat4::from_scale(Vec3::new(hw * zoom * DISTANCE, hh * zoom * DISTANCE, 1.0))
}

impl App {
    fn open(&self, el: &ActiveEventLoop) -> Result<View, String> {
        let until = Instant::now();
        let monitor = loop {
            if let Some(m) = el.available_monitors().find(|m| m.name().as_deref() == Some(&self.connector)) {
                break m;
            }
            if until.elapsed() > Duration::from_secs(1) {
                return Err(format!("Bildschirm der Brille ({}) nicht gefunden", self.connector));
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let attrs = Window::default_attributes()
            .with_title("RayNeo Raum")
            .with_name("rayneo-raum", "rayneo-raum")
            .with_position(monitor.position())
            .with_inner_size(monitor.size())
            .with_decorations(false)
            // Am Fenstermanager vorbei: nie in der Startleiste, nie im Fokus, nie verschiebbar.
            .with_override_redirect(true);
        let e = |e: glutin::error::Error| format!("OpenGL: {e}");
        let (window, config) = DisplayBuilder::new()
            .with_window_attributes(Some(attrs))
            .build(el, ConfigTemplateBuilder::new(), |mut c| {
                let first = c.next().expect("keine OpenGL-Konfiguration");
                c.fold(first, |a, b| if b.num_samples() > a.num_samples() && b.num_samples() <= 4 { b } else { a })
            })
            .map_err(|e| format!("Fenster: {e}"))?;
        let window = window.ok_or("Kein Fenster")?;
        window.set_cursor_visible(false);
        let raw = window.window_handle().map_err(|e| e.to_string())?.as_raw();
        let display = config.display();
        let ctx = ContextAttributesBuilder::new()
            .with_context_api(ContextApi::OpenGl(Some(Version::new(3, 3))))
            .build(Some(raw));
        let sattrs = window.build_surface_attributes(Default::default()).map_err(|e| e.to_string())?;
        // SAFETY: Fenster und Anzeige leben laenger als Kontext und Oberflaeche (Feldreihenfolge in View).
        let (context, surface) = unsafe {
            let surface = display.create_window_surface(&config, &sattrs).map_err(e)?;
            (display.create_context(&config, &ctx).map_err(e)?.make_current(&surface).map_err(e)?, surface)
        };
        // Im Film gibt die Aufnahme den Takt vor, doppeltes Warten wuerde Bilder kosten.
        let wait = if self.room { SwapInterval::Wait(1.try_into().unwrap()) } else { SwapInterval::DontWait };
        let _ = surface.set_swap_interval(&context, wait);
        let pixel = if self.room { None } else { Some(self.pixel(el, &config, &context, &surface)?) };
        // SAFETY: Kontext ist aktuell; alle GL-Objekte gehoeren diesem Kontext.
        unsafe {
            let gl = glow::Context::from_loader_function_cstr(|s| display.get_proc_address(s));
            let program = gl.create_program()?;
            for (kind, src) in [(glow::VERTEX_SHADER, VERTEX), (glow::FRAGMENT_SHADER, FRAGMENT)] {
                let sh = gl.create_shader(kind)?;
                gl.shader_source(sh, src);
                gl.compile_shader(sh);
                if !gl.get_shader_compile_status(sh) {
                    return Err(gl.get_shader_info_log(sh));
                }
                gl.attach_shader(program, sh);
            }
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                return Err(gl.get_program_info_log(program));
            }
            let mvp = gl.get_uniform_location(program, "mvp").ok_or("mvp fehlt")?;
            let rect = gl.get_uniform_location(program, "rect").ok_or("rect fehlt")?;
            let vao = gl.create_vertex_array()?;
            gl.bind_vertex_array(Some(vao));
            gl.clear_color(0.0, 0.0, 0.0, 1.0); // Schwarz ist in der Brille durchsichtig
            let mut textures = vec![];
            for s in &self.sources {
                let t = gl.create_texture()?;
                gl.bind_texture(glow::TEXTURE_2D, Some(t));
                let (levels, filter) = if self.room { (4, glow::LINEAR_MIPMAP_LINEAR) } else { (1, glow::LINEAR) };
                gl.tex_storage_2d(glow::TEXTURE_2D, levels, glow::RGBA8, s.w as i32, s.h as i32);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, filter as i32);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
                gl.tex_parameter_f32(glow::TEXTURE_2D, glow::TEXTURE_MAX_ANISOTROPY, 4.0);
                textures.push(t);
            }
            Ok(View { gl, program, mvp, rect, textures, surface, context, _pixel: pixel, window })
        }
    }

    /// Ein schwarzes Pixel in der Ecke des Laptops, ueber allen Fenstern. Ohne es reicht GNOME
    /// Vollbildfenster direkt an den Bildschirm durch, und die Aufnahme bleibt stehen.
    fn pixel(
        &self,
        el: &ActiveEventLoop,
        config: &glutin::config::Config,
        context: &PossiblyCurrentContext,
        main: &Surface<WindowSurface>,
    ) -> Result<(Surface<WindowSurface>, Window), String> {
        let laptop = el.available_monitors().find(|m| m.name().as_deref() != Some(&self.connector)).ok_or("Kein Laptop-Bildschirm gefunden")?;
        let attrs = Window::default_attributes()
            .with_title("RayNeo Pixel")
            .with_name("rayneo-raum", "rayneo-raum")
            .with_position(laptop.position())
            .with_inner_size(winit::dpi::PhysicalSize::new(1, 1))
            .with_decorations(false)
            .with_override_redirect(true);
        let window = glutin_winit::finalize_window(el, attrs, config).map_err(|e| format!("Fenster: {e}"))?;
        let sattrs = window.build_surface_attributes(Default::default()).map_err(|e| e.to_string())?;
        // SAFETY: Das Fenster wird nach der Oberflaeche abgebaut (Reihenfolge im Tupel).
        let surface = unsafe { config.display().create_window_surface(config, &sattrs) }.map_err(|e| e.to_string())?;
        context.make_current(&surface).and_then(|_| surface.swap_buffers(context)).and_then(|_| context.make_current(main)).map_err(|e| e.to_string())?;
        Ok((surface, window))
    }

    fn draw(&mut self) -> Result<(), String> {
        let Some(v) = &self.view else { return Ok(()) };
        if !self.room {
            // Nur neu zeichnen, wenn sich auf dem Laptop etwas getan hat: spart Strom.
            let layout = self.shared.lock().unwrap().layout.clone();
            if layout == self.shown && self.sources[0].frame.lock().unwrap().is_none() {
                std::thread::sleep(Duration::from_millis(3));
                return Ok(());
            }
            self.shown = layout;
        }
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f32().min(0.1);
        self.last = now;
        let zoom = {
            let mut s = self.shared.lock().unwrap();
            self.count += 1;
            if self.since.elapsed() > Duration::from_secs(1) {
                s.fps = self.count as f32 / self.since.elapsed().as_secs_f32();
                self.count = 0;
                self.since = now;
            }
            if s.follow {
                self.pose = Quat::IDENTITY;
            } else {
                let w = s.fusion.omega;
                let ahead = s.stamp.elapsed().as_secs_f32().min(0.05) + PREDICT;
                let target = s.fusion.relative() * Quat::from_scaled_axis(w * ahead);
                // In Ruhe stark glaetten (scharfer Text), bei Bewegung sofort folgen.
                let cutoff = 1.5 + w.length().to_degrees();
                let a = 1.0 - (-std::f32::consts::TAU * cutoff * dt).exp();
                self.pose = if self.pose.angle_between(target) > 0.35 { target } else { self.pose.slerp(target, a).normalize() };
            }
            s.zoom
        };
        let size = v.window.inner_size();
        let (w, h) = (size.width.max(1) as i32, size.height.max(1) as i32);
        let eyes = if w >= 3 * h { 2 } else { 1 }; // 3840x1080 = 3D-Modus
        let (hw, hh) = half_fov();
        let (near, far) = (0.1, 50.0);
        let proj = Mat4::perspective_rh_gl(2.0 * hh.atan(), hw / hh, near, far);
        // SAFETY: Kontext ist aktuell; die Bildpuffer haben genau w*h*4 Byte.
        unsafe {
            let gl = &v.gl;
            for (t, s) in v.textures.iter().zip(&self.sources) {
                let Some(px) = s.frame.lock().unwrap().take() else { continue };
                gl.bind_texture(glow::TEXTURE_2D, Some(*t));
                gl.tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, s.w as i32, s.h as i32, glow::BGRA, glow::UNSIGNED_BYTE, glow::PixelUnpackData::Slice(Some(&px)));
                if self.room {
                    gl.generate_mipmap(glow::TEXTURE_2D);
                }
            }
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.use_program(Some(v.program));
            for eye in 0..eyes {
                gl.viewport(eye * w / eyes, 0, w / eyes, h);
                if !self.room {
                    let s = &self.sources[0];
                    gl.uniform_matrix_4_f32_slice(Some(&v.mvp), false, &Mat4::IDENTITY.to_cols_array());
                    gl.uniform_4_f32_slice(Some(&v.rect), &eye_rect(&self.shown, eye, s.w, s.h));
                    gl.bind_texture(glow::TEXTURE_2D, Some(v.textures[0]));
                    gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
                    continue;
                }
                gl.uniform_4_f32_slice(Some(&v.rect), &[0.0, 0.0, 1.0, 1.0]);
                let x = if eyes == 2 { (eye as f32 * 2.0 - 1.0) * EYE } else { 0.0 };
                let view = Mat4::from_translation(Vec3::new(-x, 0.0, 0.0)) * Mat4::from_quat(self.pose.conjugate());
                for (i, t) in v.textures.iter().enumerate() {
                    let m = proj * view * placement(i, v.textures.len(), zoom);
                    gl.uniform_matrix_4_f32_slice(Some(&v.mvp), false, &m.to_cols_array());
                    gl.bind_texture(glow::TEXTURE_2D, Some(*t));
                    gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
                }
            }
        }
        v.surface.swap_buffers(&v.context).map_err(|e| format!("OpenGL: {e}"))?;
        if !self.ready.swap(true, SeqCst) {
            self.shared.lock().unwrap().fusion.recenter();
            listen(self.shared.clone())?;
            shortcuts(true);
            if !self.room {
                return Ok(());
            }
            taskbar(true, self.bar_all);
            // Der schwebende Knopf beendet sich selbst, sobald der Raum weg ist.
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            if let Err(e) = Command::new(exe).arg0("rayneo-mitte").args(["raum", "knopf"]).stdin(Stdio::null()).stdout(Stdio::null()).spawn() {
                eprintln!("Knopf „Mitte“: {e}");
            }
        }
        Ok(())
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.view.is_none() {
            match self.open(el) {
                Ok(v) => {
                    v.window.request_redraw();
                    self.view = Some(v);
                }
                Err(e) => {
                    self.error = Some(e);
                    el.exit();
                }
            }
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if self.view.as_ref().is_some_and(|v| v.window.id() != id) {
            return;
        }
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed && event.logical_key == winit::keyboard::Key::Named(winit::keyboard::NamedKey::Escape) =>
            {
                el.exit()
            }
            WindowEvent::Resized(s) => {
                if let (Some(v), Ok(w), Ok(h)) = (&self.view, s.width.try_into(), s.height.try_into()) {
                    v.surface.resize(&v.context, w, h);
                }
            }
            WindowEvent::RedrawRequested => {
                if let Err(e) = self.draw() {
                    self.error = Some(e);
                    el.exit();
                } else if let Some(v) = &self.view {
                    v.window.request_redraw();
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screens_stay_put_while_head_turns() {
        let (hw, hh) = half_fov();
        let proj = Mat4::perspective_rh_gl(2.0 * hh.atan(), hw / hh, 0.1, 50.0);
        let x = |yaw_left: f32, i| {
            let view = Mat4::from_quat(Quat::from_rotation_y(yaw_left).conjugate());
            (proj * view * placement(i, 3, 0.9)).project_point3(Vec3::ZERO).x
        };
        assert!(x(0.0, 1).abs() < 1e-5); // der mittlere steht vorn
        assert!(x(0.1, 1) > 0.1); // Kopf nach links: Bild wandert nach rechts
        let step = 2.0 * (hw * 0.9).atan() * 1.04;
        assert!(x(step, 0).abs() < 1e-4 && x(-step, 2).abs() < 1e-4); // 0 = links, 2 = rechts
    }

    #[test]
    fn film_halves_without_laptop_bars() {
        let near = |a: [f32; 4], b: [f32; 4]| assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4), "{a:?} statt {b:?}");
        // 16:10-Laptop: oben und unten je 60 von 1200 Zeilen Balken
        near(eye_rect("sbs", 0, 1920, 1200), [0.0, 0.05, 0.5, 0.9]);
        near(eye_rect("sbs", 1, 1920, 1200), [0.5, 0.05, 0.5, 0.9]);
        near(eye_rect("ou", 1, 1920, 1200), [0.0, 0.5, 1.0, 0.45]);
        near(eye_rect("voll", 1, 1920, 1200), [0.5, 0.275, 0.5, 0.45]);
        near(eye_rect("flach", 1, 1920, 1080), [0.0, 0.0, 1.0, 1.0]);
    }

    #[test]
    fn full_zoom_is_pixel_exact() {
        let (hw, hh) = half_fov();
        let proj = Mat4::perspective_rh_gl(2.0 * hh.atan(), hw / hh, 0.1, 50.0);
        let c = (proj * placement(0, 1, 1.0)).project_point3(Vec3::new(1.0, 1.0, 0.0));
        assert!((c.x - 1.0).abs() < 1e-4 && (c.y - 1.0).abs() < 1e-4);
    }

    #[test]
    fn shortcut_list_keeps_foreign_entries() {
        let old = "['/a/missioncenter/']";
        let with = edit_list(old, true);
        assert!(with.contains("missioncenter") && with.contains("rayneo-mitte"));
        assert_eq!(edit_list(&with, true), with);
        assert_eq!(edit_list(&with, false), old);
        assert_eq!(edit_list("@as []", false), "@as []");
    }
}
