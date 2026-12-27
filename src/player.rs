//! 3D-Videos randlos auf der Brille abspielen (ffplay ueber XWayland).
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Position der Brille auf dem Desktop: der 3840x1080-Bildschirm aus xrandr.
fn find_screen(xrandr: &str) -> Option<(i32, i32)> {
    xrandr.lines().filter(|l| l.contains(" connected ")).find_map(|l| {
        let geo = l.split_whitespace().find_map(|w| w.strip_prefix("3840x1080+"))?;
        let (x, y) = geo.split_once('+')?;
        Some((x.parse().ok()?, y.parse().ok()?))
    })
}

pub fn glasses_position() -> Result<Option<(i32, i32)>, String> {
    let out = Command::new("xrandr").output().map_err(|e| format!("xrandr: {e}"))?;
    Ok(find_screen(&String::from_utf8_lossy(&out.stdout)))
}

/// Bringt jedes Format auf 3840x1080 nebeneinander, Kinobalken oben und unten.
/// Halbes oder volles Format wird am Seitenverhaeltnis erkannt.
fn filter(layout: &str) -> Result<String, String> {
    let pre = match layout {
        "sbs" => "",
        "ou" => "stereo3d=abl:sbsl,",
        _ => return Err("Format: sbs (nebeneinander) oder ou (übereinander)".into()),
    };
    Ok(format!(
        "{pre}scale=w=3840:h='2*trunc(min(1080,1920/if(gte(iw/ih,5.5),iw/ih/4,if(gte(iw/ih,2.5),iw/ih/2,iw/ih)))/2)',\
         pad=3840:1080:0:(oh-ih)/2,setsar=1"
    ))
}

pub fn play(source: &str, layout: &str) -> Result<Child, String> {
    let vf = filter(layout)?;
    let src = if source.starts_with("http://") || source.starts_with("https://") {
        source.to_string()
    } else {
        std::fs::canonicalize(source)
            .map_err(|e| format!("{source}: {e}"))?
            .to_string_lossy()
            .into_owned()
    };
    crate::space::set_mode(true)?;
    let until = Instant::now() + Duration::from_secs(8);
    let (x, y) = loop {
        if let Some(p) = glasses_position()? {
            break p;
        }
        if Instant::now() > until {
            return Err("3D ist an, aber der Bildschirm der Brille (3840x1080) fehlt. In den \
                        Anzeigeeinstellungen „Bildschirme verbinden“ statt „Spiegeln“ wählen."
                .into());
        }
        std::thread::sleep(Duration::from_millis(300));
    };
    Command::new("ffplay")
        .env("SDL_VIDEODRIVER", "x11")
        .args(["-v", "error", "-infbuf", "-noborder", "-autoexit", "-window_title", "RayNeo 3D"])
        .args(["-left", &x.to_string(), "-top", &y.to_string(), "-x", "3840", "-y", "1080"])
        .args(["-vf", &vf, "-i", &src])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .map_err(|e| format!("ffplay: {e}"))
}

/// Wartet das Ende des Films ab und stellt das normale Bild wieder her,
/// ausser es wurde inzwischen etwas anderes gestartet.
pub fn finish(mut child: Child) -> Result<(), String> {
    let st = child.wait().map_err(|e| e.to_string());
    if crate::space::status().is_none() {
        crate::space::set_mode(false)?;
    }
    if st?.success() { Ok(()) } else { Err("ffplay konnte das Video nicht abspielen".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_glasses_next_to_laptop() {
        let x = "eDP-1 connected primary 1920x1200+0+0 (normal) 340mm\nDP-1 connected 3840x1080+1920+0 (normal)\nDP-2 disconnected";
        assert_eq!(find_screen(x), Some((1920, 0)));
        assert_eq!(find_screen("eDP-1 connected primary 1920x1200+0+0"), None);
    }

    #[test]
    fn filter_yields_glasses_resolution() {
        // (Format, Quelle, erwartete Bildhoehe ohne Balken)
        for (layout, size, h) in [
            ("sbs", "3840x1080", 1080),
            ("sbs", "1920x1080", 1080),
            ("sbs", "3840x800", 800),
            ("ou", "1920x2160", 1080),
            ("ou", "1920x1080", 1080),
            ("ou", "1920x800", 800),
        ] {
            let vf = format!("{},cropdetect=limit=16:round=2:skip=0", filter(layout).unwrap());
            let out = Command::new("ffmpeg")
                .args(["-hide_banner", "-f", "lavfi", "-i", &format!("color=white:s={size}:d=0.2:r=25")])
                .args(["-vf", &vf, "-f", "null", "-"])
                .output()
                .unwrap();
            let log = String::from_utf8_lossy(&out.stderr);
            assert!(log.contains(&format!("crop=3840:{h}:")), "{layout} {size}: {log}");
        }
    }
}
