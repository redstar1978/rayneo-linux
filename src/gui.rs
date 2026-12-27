//! Das Menue: Betriebsart waehlen, starten, beenden. USB-Zugriffe laufen in einem eigenen Thread.
use crate::config::{Config, BARS, LAYOUTS};
use crate::device::{self, Glasses, Status};
use crate::steam::{self, Game};
use crate::{player, space};
use eframe::egui::{self, Color32, RichText};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

enum Job {
    Mode(bool),
    Brightness(u8),
    Volume(u8),
    Hz(u8),
    Room(Config),
    Film(String),
    File(String),
    Game(Game, &'static str),
    InstallVr,
    Session(&'static str),
}

struct Update {
    status: Result<Status, String>,
    /// laufende Sitzung: raum, film, spiel oder vr
    session: Option<String>,
    layout: String,
    /// None = nur Abfrage, sonst Ergebnis des letzten Auftrags
    job: Option<Result<String, String>>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Screens,
    Film,
    Game,
}

struct App {
    jobs: Sender<Job>,
    updates: Receiver<Update>,
    status: Result<Status, String>,
    session: Option<String>,
    layout: String,
    tab: Tab,
    config: Config,
    games: Vec<Game>,
    game: usize,
    view: &'static str,
    steamvr: bool,
    message: Option<Result<String, String>>,
    busy: usize,
    /// nach dem Start aus dem Weg gehen, sonst liegt das Fenster auf dem Film
    minimize: bool,
    brightness: u8,
    volume: u8,
}

fn pick_file() -> Result<Option<String>, String> {
    let out = std::process::Command::new("zenity")
        .args(["--file-selection", "--title=3D-Film wählen", "--file-filter=Videos | *.mp4 *.mkv *.webm *.mov *.avi *.m4v *.ts", "--file-filter=Alle Dateien | *"])
        .output()
        .map_err(|e| format!("zenity: {e}"))?;
    let path = String::from_utf8_lossy(&out.stdout).trim_end_matches('\n').to_string();
    Ok((out.status.success() && !path.is_empty()).then_some(path))
}

fn play_file(layout: &str) -> Result<String, String> {
    let Some(path) = pick_file()? else { return Ok(String::new()) };
    let child = player::play(&path, if layout == "ou" { "ou" } else { "sbs" })?;
    std::thread::spawn(move || player::finish(child));
    Ok("Der Film läuft auf der Brille. Beenden mit Q".into())
}

fn work(job: Job) -> Result<String, String> {
    fn quiet<T>(r: Result<T, String>) -> Result<String, String> {
        r.map(|_| String::new())
    }
    match job {
        Job::Mode(m) => quiet(space::set_mode(m)),
        Job::Brightness(v) => quiet(Glasses::open().and_then(|mut g| g.brightness(v))),
        Job::Volume(v) => quiet(Glasses::open().and_then(|mut g| g.volume(v))),
        Job::Hz(v) => quiet(Glasses::open().and_then(|mut g| g.refresh(v))),
        Job::Room(c) => c.save().and_then(|_| space::start_room(c.screens)).map(|_| String::new()),
        Job::Film(l) => space::start_film(&l, false),
        Job::File(l) => play_file(&l),
        Job::Game(g, view) => steam::play(&g, view),
        Job::InstallVr => steam::install_steamvr().map(|_| "Steam fragt jetzt, ob SteamVR installiert werden soll".into()),
        Job::Session(c) => space::control(c),
    }
}

fn worker(jobs: Receiver<Job>, updates: Sender<Update>, ctx: egui::Context) {
    let mut done = None;
    loop {
        let session = space::status();
        let text = |key: &str| session.as_ref().and_then(|s| s[key].as_str()).map(String::from);
        let update = Update { status: device::status(), session: text("mode"), layout: text("layout").unwrap_or_default(), job: done.take() };
        if updates.send(update).is_err() {
            return;
        }
        ctx.request_repaint();
        done = match jobs.recv_timeout(Duration::from_secs(2)) {
            Ok(job) => Some(work(job)),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };
    }
}

const BLUE: Color32 = Color32::from_rgb(30, 90, 190);
const RED: Color32 = Color32::from_rgb(165, 50, 50);

fn big(ui: &mut egui::Ui, text: &str, fill: Color32) -> bool {
    let b = egui::Button::new(RichText::new(text).size(20.0).color(Color32::WHITE))
        .fill(fill)
        .corner_radius(10.0)
        .min_size(egui::vec2(ui.available_width(), 52.0));
    ui.vertical_centered_justified(|ui| ui.add(b).clicked()).inner
}

impl App {
    fn send(&mut self, job: Job) {
        self.busy += 1;
        self.message = None;
        let _ = self.jobs.send(job);
    }

    fn layout_choice(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("3D-Format");
            let now = LAYOUTS.iter().find(|l| l.0 == self.config.layout).map_or("", |l| l.1);
            egui::ComboBox::from_id_salt("format").width(270.0).selected_text(now).show_ui(ui, |ui| {
                for (id, name) in LAYOUTS {
                    ui.selectable_value(&mut self.config.layout, id.into(), name);
                }
            });
        });
    }

    fn screens_tab(&mut self, ui: &mut egui::Ui) {
        ui.label("Virtuelle Bildschirme, die beim Kopfdrehen an ihrem Platz bleiben.");
        ui.horizontal(|ui| {
            ui.label("Anzahl");
            for n in 1..=space::MAX_SCREENS {
                ui.selectable_value(&mut self.config.screens, n, RichText::new(format!("  {n}  ")).size(17.0));
            }
        });
        ui.horizontal(|ui| {
            ui.label("Startleiste");
            let now = BARS.iter().find(|b| b.0 == self.config.bar).map_or("", |b| b.1);
            egui::ComboBox::from_id_salt("leiste").width(190.0).selected_text(now).show_ui(ui, |ui| {
                for (id, name) in BARS {
                    ui.selectable_value(&mut self.config.bar, id.into(), name);
                }
            });
        });
        ui.checkbox(&mut self.config.bar_all, "Zusätzlich auf allen anderen Bildschirmen");
        let running = self.session.as_deref() == Some("raum");
        if big(ui, if running { "Übernehmen" } else { "Bildschirme starten" }, BLUE) {
            self.send(Job::Room(self.config.clone()));
        }
    }

    fn film_tab(&mut self, ui: &mut egui::Ui) {
        ui.label("Film auf dem Laptop starten (Browser, YouTube, VLC …), hier klicken und den Film auf Vollbild stellen.");
        self.layout_choice(ui);
        if big(ui, "Laptop-Bild in 3D zeigen", BLUE) {
            self.minimize = true;
            self.send(Job::Film(self.config.layout.clone()));
        }
        if ui.button("Filmdatei in voller Auflösung abspielen …").clicked() {
            self.send(Job::File(self.config.layout.clone()));
        }
    }

    fn game_tab(&mut self, ui: &mut egui::Ui) {
        if self.games.is_empty() {
            ui.label("Keine installierten Steam-Spiele gefunden.");
            return;
        }
        self.game = self.game.min(self.games.len() - 1);
        ui.horizontal(|ui| {
            ui.label("Spiel");
            egui::ComboBox::from_id_salt("spiel").width(300.0).selected_text(&self.games[self.game].name).show_ui(ui, |ui| {
                for (i, g) in self.games.iter().enumerate() {
                    ui.selectable_value(&mut self.game, i, &g.name);
                }
            });
        });
        ui.radio_value(&mut self.view, "2d", "Normal: gleiches Bild auf Brille und Laptop");
        ui.radio_value(&mut self.view, "3d", "3D: Spiel kann Nebeneinander-3D ausgeben");
        ui.radio_value(&mut self.view, "vr", "VR: Spiel unterstützt SteamVR (Versuch)");
        if self.view == "3d" {
            self.layout_choice(ui);
        }
        if self.view == "vr" && !self.steamvr {
            ui.label("Für VR fehlt noch SteamVR (kostenlos, mehrere GB).");
            if big(ui, "SteamVR installieren", BLUE) {
                self.send(Job::InstallVr);
            }
        } else if big(ui, "Spiel starten", BLUE) {
            self.minimize = true;
            self.send(Job::Game(self.games[self.game].clone(), self.view));
        }
    }

    /// Was gerade laeuft, und die Knoepfe dazu.
    fn running(&mut self, ui: &mut egui::Ui) {
        let on = self.status.as_ref().is_ok_and(|s| s.mode_3d);
        let session = self.session.clone().unwrap_or_default();
        let text = match session.as_str() {
            "raum" => "Bildschirme im Raum laufen".to_string(),
            "vr" => "VR läuft".into(),
            "" if on => "3D ist an".into(),
            "" => "Normales Bild (2D)".into(),
            _ => format!("Laptop-Bild in 3D · {}", LAYOUTS.iter().find(|l| l.0 == self.layout).map_or("", |l| l.1)),
        };
        ui.label(RichText::new(text).size(16.0).strong());
        let buttons: &[(&str, &'static str)] = match session.as_str() {
            "raum" => &[("Mitte", "mitte"), ("Größer", "groesser"), ("Kleiner", "kleiner"), ("Mitführen", "folgen")],
            "vr" => &[("Mitte", "mitte")],
            "" => &[],
            "spiel" => &[("Mitte", "mitte"), ("Kopf an/aus", "kopf"), ("Kopf +", "groesser"), ("Kopf −", "kleiner"), ("Format", "folgen")],
            _ => &[("Format wechseln", "folgen")],
        };
        ui.horizontal(|ui| {
            for (text, cmd) in buttons {
                if ui.button(*text).clicked() {
                    self.send(Job::Session(cmd));
                }
            }
            if !session.is_empty() {
                if ui.add(egui::Button::new(RichText::new("Beenden").color(Color32::WHITE)).fill(RED)).clicked() {
                    self.send(Job::Session("ende"));
                }
            } else if ui.button(if on { "Auf 2D umschalten" } else { "Nur 3D einschalten" }).clicked() {
                self.send(Job::Mode(!on));
            }
        });
        match session.as_str() {
            "" => {}
            "raum" => drop(ui.weak("Strg+Super+M: Mitte · F: mitführen · Q: beenden")),
            "spiel" => drop(ui.weak("Strg+Super+M: Mitte · K: Kopf an/aus · F: Format · Q: beenden")),
            "vr" => drop(ui.weak("Strg+Super+M: Mitte · Q: beenden")),
            _ => drop(ui.weak("Strg+Super+F: Format · Q: beenden")),
        }
    }

    fn device(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().slider_width = 220.0;
        egui::Grid::new("regler").spacing([12.0, 8.0]).show(ui, |ui| {
            ui.label("Helligkeit");
            let r = ui.add(egui::Slider::new(&mut self.brightness, 0..=device::MAX_BRIGHTNESS));
            if r.drag_stopped() || (r.changed() && !r.dragged()) {
                self.send(Job::Brightness(self.brightness));
            }
            ui.end_row();
            ui.label("Lautstärke");
            let r = ui.add(egui::Slider::new(&mut self.volume, 0..=device::MAX_VOLUME));
            if r.drag_stopped() || (r.changed() && !r.dragged()) {
                self.send(Job::Volume(self.volume));
            }
            ui.end_row();
            ui.label("Bildrate");
            ui.horizontal(|ui| {
                for hz in [60, 120] {
                    if ui.button(format!("{hz} Hz")).clicked() {
                        self.send(Job::Hz(hz));
                    }
                }
            });
            ui.end_row();
        });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        while let Ok(u) = self.updates.try_recv() {
            self.status = u.status;
            self.session = u.session;
            self.layout = u.layout;
            if let Some(r) = u.job {
                self.busy = self.busy.saturating_sub(1);
                self.steamvr = steam::steamvr().is_some();
                if std::mem::take(&mut self.minimize) && r.is_ok() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                }
                self.message = Some(r).filter(|r| r.as_ref().map_or(true, |t| !t.is_empty()));
            }
        }
        let ready = self.status.is_ok() && self.busy == 0;
        egui::TopBottomPanel::bottom("geraet").show(ctx, |ui| {
            ui.add_space(8.0);
            ui.add_enabled_ui(ready, |ui| self.device(ui));
            ui.separator();
            let orange = Color32::from_rgb(230, 120, 60);
            match (&self.message, &self.status) {
                _ if self.busy > 0 => drop(ui.label("Moment …")),
                (Some(Err(e)), _) | (None, Err(e)) => drop(ui.colored_label(orange, e)),
                (Some(Ok(t)), _) => drop(ui.label(t)),
                (None, Ok(s)) => drop(ui.weak(format!("Verbunden · {} Hz · Firmware {}", s.hz, s.firmware))),
            }
            ui.add_space(6.0);
        });
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            ui.spacing_mut().button_padding = egui::vec2(10.0, 6.0);
            ui.add_enabled_ui(ready, |ui| {
                self.running(ui);
                ui.separator();
                ui.columns(3, |c| {
                    for (ui, (tab, name)) in c.iter_mut().zip([(Tab::Screens, "Monitore"), (Tab::Film, "3D-Film"), (Tab::Game, "Spiel")]) {
                        let on = self.tab == tab;
                        let b = egui::Button::new(RichText::new(name).size(18.0)).selected(on).min_size(egui::vec2(ui.available_width(), 40.0));
                        if ui.vertical_centered_justified(|ui| ui.add(b).clicked()).inner {
                            self.tab = tab;
                        }
                    }
                });
                match self.tab {
                    Tab::Screens => self.screens_tab(ui),
                    Tab::Film => self.film_tab(ui),
                    Tab::Game => self.game_tab(ui),
                }
            });
        });
    }
}

/// Es gibt nur ein Steuerungsfenster: Ein neues schliesst das alte und erscheint dort, wo man gerade ist.
fn replace_previous() {
    use std::os::unix::net::{UnixListener, UnixStream};
    let path = space::runtime("rayneo-fenster.sock");
    let _ = UnixStream::connect(&path);
    let _ = std::fs::remove_file(&path);
    if let Ok(l) = UnixListener::bind(&path) {
        std::thread::spawn(move || {
            let _ = l.accept();
            std::process::exit(0);
        });
    }
}

pub fn run(at: Option<[f32; 2]>, tab: Tab) -> Result<(), String> {
    replace_previous();
    let mut viewport = egui::ViewportBuilder::default();
    if let Some(p) = at {
        viewport = viewport.with_position(p);
    }
    let options = eframe::NativeOptions {
        viewport: viewport
            .with_app_id("rayneo")
            .with_inner_size([480.0, 580.0])
            .with_resizable(false),
        // XWayland, damit GNOME den Fensterrahmen zeichnet
        event_loop_builder: Some(Box::new(|b| {
            use winit::platform::x11::EventLoopBuilderExtX11;
            b.with_x11();
        })),
        ..Default::default()
    };
    eframe::run_native(
        "RayNeo Brille",
        options,
        Box::new(|cc| {
            let (jobs, job_rx) = channel();
            let (update_tx, updates) = channel();
            let ctx = cc.egui_ctx.clone();
            std::thread::spawn(move || worker(job_rx, update_tx, ctx));
            Ok(Box::new(App {
                jobs,
                updates,
                status: Err("Suche Brille …".into()),
                session: None,
                layout: String::new(),
                tab,
                config: Config::load(),
                games: steam::games(),
                game: 0,
                view: "2d",
                steamvr: steam::steamvr().is_some(),
                message: None,
                busy: 0,
                minimize: false,
                brightness: 4,
                volume: 6,
            }))
        }),
    )
    .map_err(|e| e.to_string())
}
