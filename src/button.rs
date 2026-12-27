//! Schwebende Knoepfe „Mitte“ und „Menü“ unten rechts auf jedem virtuellen Bildschirm.
//! Laeuft ueber XWayland, weil Wayland-Fenster weder Position noch „immer im Vordergrund“ waehlen duerfen.
use crate::space;
use eframe::egui::{self, Color32, RichText, ViewportBuilder, ViewportCommand, ViewportId};
use std::time::{Duration, Instant};

const SIZE: [f32; 2] = [210.0, 48.0];
const MARGIN: f32 = 24.0;
const BAR: f32 = 48.0; // Startleiste freihalten

/// Linke obere Ecke des Knopfs fuer jeden virtuellen Bildschirm (Anschluss „Meta-…“).
fn spots(xrandr: &str) -> Vec<[f32; 2]> {
    xrandr
        .lines()
        .filter(|l| l.starts_with("Meta-") && l.contains(" connected "))
        .filter_map(|l| {
            let geo = l.split_whitespace().find(|w| w.contains('x') && w.contains('+'))?;
            let v: Vec<f32> = geo.split(['x', '+']).map(str::parse).collect::<Result<_, _>>().ok()?;
            let [w, h, x, y] = v[..] else { return None };
            Some([x + w - SIZE[0] - MARGIN, y + h - SIZE[1] - MARGIN - BAR])
        })
        .collect()
}

fn builder(pos: [f32; 2]) -> ViewportBuilder {
    ViewportBuilder::default()
        .with_title("RayNeo Mitte")
        .with_position(pos)
        .with_inner_size(SIZE)
        .with_resizable(false)
        .with_decorations(false)
        .with_taskbar(false)
        .with_active(false)
        .with_always_on_top()
        .with_window_type(egui::X11WindowType::Dock)
}

fn button(ctx: &egui::Context) {
    egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.horizontal(|ui| {
            for text in ["Mitte", "Menü"] {
                let b = egui::Button::new(RichText::new(text).size(22.0).color(Color32::WHITE))
                    .fill(Color32::from_rgb(30, 90, 190))
                    .corner_radius(0.0)
                    .min_size(egui::vec2((SIZE[0] - 2.0) / 2.0, SIZE[1]))
                    .sense(egui::Sense::click_and_drag());
                let r = ui.add(b);
                let outer = ctx.input(|i| i.viewport().outer_rect).unwrap_or(egui::Rect::NOTHING);
                if r.clicked() {
                    if text == "Mitte" {
                        let _ = space::control("mitte");
                    } else {
                        menu(outer.min);
                    }
                } else if r.dragged() {
                    ctx.send_viewport_cmd(ViewportCommand::OuterPosition(outer.min + r.drag_delta()));
                }
            }
        });
    });
}

/// Oeffnet das Steuerungsfenster links ueber dem Knopf, also auf demselben Bildschirm.
fn menu(at: egui::Pos2) {
    if let Ok(exe) = std::env::current_exe() {
        let (x, y) = (at.x - 520.0, at.y - 660.0);
        if let Ok(mut c) = std::process::Command::new(exe).args(["gui", &x.to_string(), &y.to_string()]).spawn() {
            std::thread::spawn(move || c.wait());
        }
    }
}

struct App {
    others: Vec<[f32; 2]>,
    checked: Instant,
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if self.checked.elapsed() > Duration::from_secs(1) {
            self.checked = Instant::now();
            if space::status().is_none() {
                std::process::exit(0); // Raum beendet
            }
        }
        ctx.request_repaint_after(Duration::from_secs(1));
        button(ctx);
        for (i, pos) in self.others.iter().enumerate() {
            ctx.show_viewport_deferred(ViewportId::from_hash_of(i), builder(*pos), |ctx, _| button(ctx));
        }
    }
}

pub fn run() -> Result<(), String> {
    let out = std::process::Command::new("xrandr").output().map_err(|e| format!("xrandr: {e}"))?;
    let mut others = spots(&String::from_utf8_lossy(&out.stdout));
    if others.is_empty() {
        return Err("Keine Bildschirme im Raum gefunden".into());
    }
    let first = others.remove(0);
    let options = eframe::NativeOptions {
        viewport: builder(first),
        event_loop_builder: Some(Box::new(|b| {
            use winit::platform::x11::EventLoopBuilderExtX11;
            b.with_x11();
        })),
        ..Default::default()
    };
    eframe::run_native("RayNeo Mitte", options, Box::new(|_| Ok(Box::new(App { others, checked: Instant::now() }))))
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn one_spot_per_virtual_screen() {
        let x = "eDP-1 connected primary 1920x1200+0+0 (normal)\nMeta-0 connected 1920x1080+1920+0 (normal)\nMeta-1 connected 1920x1080+3840+0 (normal)\nDP-1 connected 1920x1080+5760+0";
        assert_eq!(super::spots(x), [[3606.0, 960.0], [5526.0, 960.0]]);
    }
}
