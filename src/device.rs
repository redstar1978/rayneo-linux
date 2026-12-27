//! USB-HID-Protokoll der RayNeo-Air-Brillen (siehe PROTOKOLL.md).
//!
//! Es gibt absichtlich nur die Befehle aus `Cmd` und keinen Rohbefehl nach
//! aussen: 0x66 wuerde die Brille in den Firmware-Bootloader schicken.
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::time::{Duration, Instant};

const USB_ID: &str = "00001BBB:0000AF50";

#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(u8)]
pub enum Cmd {
    Info = 0x00,
    ImuOn = 0x01,
    ImuOff = 0x02,
    Mode3d = 0x06,
    Mode2d = 0x07,
    Brightness = 0x09,
    Hz60 = 0x20,
    Hz120 = 0x21,
    Volume = 0x50,
}

/// Helligkeitsstufe -> Geraetewert. Identisch in der Original-XRSDK.dll (0x180024070).
const BRIGHTNESS: [u8; 8] = [1, 2, 0, 5, 6, 7, 3, 8];
pub const MAX_BRIGHTNESS: u8 = 7;
pub const MAX_VOLUME: u8 = 12;

#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    pub mode_3d: bool,
    pub hz: u8,
    pub board: u8,
    pub firmware: String,
}

fn parse_status(f: &[u8]) -> Option<Status> {
    if f.len() < 64 || f[0] != 0x99 || f[1] != 0xC8 || f[8] != 0 {
        return None;
    }
    let date = f[24..36].split(|b| *b == 0).next().unwrap_or(&[]);
    Some(Status {
        mode_3d: f[43] != 0,
        hz: f[40],
        board: f[21],
        firmware: String::from_utf8_lossy(date).trim().to_string(),
    })
}

/// Messwert des Lagesensors: rad/s, m/s² und Geraetezeit in 0,1 ms.
pub struct Imu {
    pub gyro: glam::Vec3,
    pub acc: glam::Vec3,
    pub tick: u32,
    /// Brille ist aufgesetzt
    pub worn: bool,
}

fn parse_imu(f: &[u8; 64]) -> Option<Imu> {
    if f[0] != 0x99 || f[1] != 0x65 {
        return None;
    }
    let v = |o: usize| {
        let x = |i: usize| f32::from_le_bytes(f[o + i..o + i + 4].try_into().unwrap());
        glam::Vec3::new(x(0), x(4), x(8))
    };
    let (acc, gyro) = (v(4), v(16) * 1f32.to_radians());
    let tick = u32::from_le_bytes(f[40..44].try_into().unwrap());
    // Naeherungssensor: aufgesetzt am Anschlag (65535), abgelegt rund 2000
    let worn = f32::from_le_bytes(f[44..48].try_into().unwrap()) > 30000.0;
    (acc.is_finite() && gyro.is_finite()).then_some(Imu { gyro, acc, tick, worn })
}

pub struct Glasses {
    file: File,
}

impl Glasses {
    pub fn open() -> Result<Self, String> {
        let dir = std::fs::read_dir("/sys/class/hidraw").map_err(|e| e.to_string())?;
        let name = dir
            .flatten()
            .find(|e| {
                std::fs::read_to_string(e.path().join("device/uevent"))
                    .is_ok_and(|s| s.contains(USB_ID))
            })
            .ok_or("Brille nicht gefunden – ist sie angesteckt?")?
            .file_name();
        let path = std::path::Path::new("/dev").join(name);
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&path)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Self { file })
    }

    /// Naechstes Paket, oder None nach Ablauf der Zeit.
    fn read(&mut self, until: Instant) -> Result<Option<[u8; 64]>, String> {
        let mut buf = [0u8; 64];
        loop {
            match self.file.read(&mut buf) {
                Ok(0) => return Err("Verbindung zur Brille verloren".into()),
                Ok(_) => return Ok(Some(buf)),
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                Err(e) => return Err(format!("Lesefehler: {e}")),
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            let mut p = libc::pollfd { fd: self.file.as_raw_fd(), events: libc::POLLIN, revents: 0 };
            // SAFETY: genau ein gueltiges pollfd, der Deskriptor gehoert self.file.
            unsafe { libc::poll(&mut p, 1, left.as_millis() as i32 + 1) };
        }
    }

    fn send(&mut self, cmd: Cmd, value: u8) -> Result<(), String> {
        let mut report = [0u8; 65]; // Byte 0 = Report-ID
        report[1] = 0x66;
        report[2] = cmd as u8;
        report[3] = value;
        self.file.write_all(&report).map_err(|e| format!("Sendefehler: {e}"))
    }

    pub fn status(&mut self) -> Result<Status, String> {
        self.send(Cmd::Info, 0)?;
        let until = Instant::now() + Duration::from_millis(1500);
        while let Some(f) = self.read(until)? {
            if let Some(s) = parse_status(&f) {
                return Ok(s);
            }
        }
        Err("Die Brille antwortet nicht".into())
    }

    /// Sendet einen Befehl; true, wenn die Brille ihn innerhalb von 0,5 s quittiert.
    fn command(&mut self, cmd: Cmd, value: u8) -> Result<bool, String> {
        self.send(cmd, value)?;
        let until = Instant::now() + Duration::from_millis(500);
        while let Some(f) = self.read(until)? {
            if f[0] == 0x99 && f[1] == 0xC8 && f[8] == cmd as u8 {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn imu(&mut self, on: bool) -> Result<(), String> {
        self.send(if on { Cmd::ImuOn } else { Cmd::ImuOff }, 0)
    }

    /// Naechster Messwert, None nach einer halben Sekunde Stille.
    pub fn next_imu(&mut self) -> Result<Option<Imu>, String> {
        let until = Instant::now() + Duration::from_millis(500);
        while let Some(f) = self.read(until)? {
            if let Some(i) = parse_imu(&f) {
                return Ok(Some(i));
            }
        }
        Ok(None)
    }

    pub fn brightness(&mut self, level: u8) -> Result<bool, String> {
        let raw = *BRIGHTNESS.get(level as usize).ok_or("Helligkeit: 0 bis 7")?;
        self.command(Cmd::Brightness, raw)
    }

    pub fn volume(&mut self, level: u8) -> Result<bool, String> {
        if level > MAX_VOLUME {
            return Err("Lautstärke: 0 bis 12".into());
        }
        self.command(Cmd::Volume, level)
    }

    pub fn refresh(&mut self, hz: u8) -> Result<bool, String> {
        match hz {
            60 => self.command(Cmd::Hz60, 0),
            120 => self.command(Cmd::Hz120, 0),
            _ => Err("Bildrate: 60 oder 120".into()),
        }
    }
}

pub fn status() -> Result<Status, String> {
    Glasses::open()?.status()
}

/// Schaltet um und prueft am zurueckgelesenen Zustand, dass es geklappt hat.
/// Die Brille darf sich dabei kurz vom USB ab- und wieder anmelden.
pub fn set_mode(mode_3d: bool) -> Result<Status, String> {
    let cmd = if mode_3d { Cmd::Mode3d } else { Cmd::Mode2d };
    let mut g = Glasses::open()?;
    if let Ok(s) = g.status() {
        if s.mode_3d == mode_3d {
            return Ok(s);
        }
    }
    g.send(cmd, 0)?;
    drop(g);
    // Meist reicht eine Sekunde, manchmal meldet sich die Brille erst nach ueber fuenf wieder.
    let until = Instant::now() + Duration::from_secs(12);
    let mut last = String::new();
    while Instant::now() < until {
        std::thread::sleep(Duration::from_millis(250));
        match status() {
            Ok(s) if s.mode_3d == mode_3d => return Ok(s),
            Ok(_) => last = "die Brille meldet weiter den alten Modus".into(),
            Err(e) => last = e,
        }
    }
    Err(format!("Umschalten fehlgeschlagen: {last}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixDatagram;

    fn frame(value: u8) -> [u8; 64] {
        let mut f = [0u8; 64];
        f[..4].copy_from_slice(&[0x99, 0xC8, 0x40, 0]);
        f[8] = value;
        f[21] = 0x40;
        f[24..35].copy_from_slice(b"Jan 10 2026");
        f[40] = 120;
        f
    }

    fn pair() -> (Glasses, UnixDatagram) {
        let (a, b) = UnixDatagram::pair().unwrap();
        a.set_nonblocking(true).unwrap();
        (Glasses { file: File::from(OwnedFd::from(a)) }, b)
    }

    #[test]
    fn status_skips_sensor_and_notification_frames() {
        let (mut g, dev) = pair();
        let mut imu = frame(0);
        imu[1] = 0x65;
        dev.send(&imu).unwrap();
        dev.send(&frame(0x51)).unwrap();
        let mut f = frame(0);
        f[43] = 1;
        dev.send(&f).unwrap();
        let s = g.status().unwrap();
        assert!(s.mode_3d);
        assert_eq!((s.hz, s.firmware.as_str()), (120, "Jan 10 2026"));
    }

    #[test]
    fn parses_recorded_sensor_frame() {
        let hex = "99654000d65b84bec0660c4164e28b403c5df6bdf03c953d206ea33c0020c041000048c5000048c5a2d7070000100445000000000000484574d7070074d70700";
        let f: Vec<u8> = (0..64).map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap()).collect();
        let i = parse_imu(&f.try_into().unwrap()).unwrap();
        assert!((i.acc.length() - 9.81).abs() < 0.1, "{}", i.acc);
        assert!(i.gyro.length() < 0.01);
        assert_eq!(i.tick, 513954);
    }

    #[test]
    fn brightness_uses_device_table_and_reports_ack() {
        let (mut g, dev) = pair();
        dev.send(&frame(0x09)).unwrap();
        assert!(g.brightness(7).unwrap());
        let mut r = [0u8; 100];
        assert_eq!(dev.recv(&mut r).unwrap(), 65);
        assert_eq!(&r[..5], &[0, 0x66, 0x09, 8, 0]);
    }

    #[test]
    fn missing_ack_is_reported() {
        let (mut g, _dev) = pair();
        assert!(!g.volume(3).unwrap());
    }

    #[test]
    fn out_of_range_sends_nothing() {
        let (mut g, dev) = pair();
        assert!(g.brightness(8).is_err() && g.volume(13).is_err() && g.refresh(90).is_err());
        dev.set_nonblocking(true).unwrap();
        assert!(dev.recv(&mut [0u8; 65]).is_err());
    }
}
