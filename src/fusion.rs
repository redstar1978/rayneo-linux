//! Kopflage aus Drehrate und Beschleunigung: Kalman-Filter, der den Nullpunkt des Kreisels mitschaetzt.
//! Achsen und Einheiten nach github.com/FireBlaze236/rayneo-linux (MIT, siehe README).
//! Achsen: X rechts, Y oben, Z hinten; nach links drehen = +Y, nach oben schauen = +X.
//!
//! Der Kreisel der Air 4 Pro hat getragen einen Nullpunktfehler von rund 1 Grad/s, und die Brille stellt
//! ihn nach einigen Sekunden Stillstand selbst sprunghaft um. Deshalb wird er hier dauernd geschaetzt:
//! aus der Schwerkraft, aus ruhigen Momenten und schwach daraus, dass man meist auf Bildschirmmitten schaut.
use glam::{DMat3, DQuat, DVec3, Quat, Vec3};

const G: f64 = 9.80665;
const WINDOW: u32 = 250; // 0,5 s
const GRAVITY_EVERY: u32 = 10; // 20 ms

const fn rad(deg: f64) -> f64 {
    deg * std::f64::consts::PI / 180.0
}

#[derive(Clone)]
pub struct Fusion {
    /// Lage des Sensors in der Welt
    q: Option<DQuat>,
    bias: DVec3,
    /// Unsicherheit von Lagefehler (0..3, im Sensorsystem) und Nullpunkt (3..6)
    p: [[f64; 6]; 6],
    /// Blickrichtung „Mitte“ in der Welt, nur Gieren
    yaw0: f64,
    /// Einbaulage des Sensors und Sitz der Brille beim letzten Zentrieren
    mount: DQuat,
    pub calibrated: bool,
    /// zaehlt die Zentrierungen
    pub epoch: u32,
    /// Drehrate ohne Nullpunktfehler, rad/s, im Kopfsystem (wie `relative`)
    pub omega: Vec3,
    /// Richtungen der Bildschirmmitten (Gieren, rad); leer = keine Stuetzung
    pub centres: Vec<f32>,
    ticks: u32,
    n: u32,
    sum: DVec3,
    sq: DVec3,
    a_sum: f64,
    a_sq: f64,
}

impl Fusion {
    pub fn new() -> Self {
        let mut p = [[0.0; 6]; 6];
        for i in 0..3 {
            p[i][i] = rad(3.0).powi(2);
            p[i + 3][i + 3] = rad(1.5).powi(2);
        }
        Self {
            q: None,
            bias: DVec3::ZERO,
            p,
            yaw0: 0.0,
            mount: DQuat::IDENTITY,
            calibrated: false,
            epoch: 0,
            omega: Vec3::ZERO,
            centres: vec![],
            ticks: 0,
            n: 0,
            sum: DVec3::ZERO,
            sq: DVec3::ZERO,
            a_sum: 0.0,
            a_sq: 0.0,
        }
    }

    pub fn update(&mut self, gyro: Vec3, acc: Vec3, dt: f32) {
        let (gyro, acc, dt) = (gyro.as_dvec3(), acc.as_dvec3(), dt as f64);
        let len = acc.length();
        let Some(q) = self.q else {
            if len > 0.5 * G {
                self.q = Some(DQuat::from_rotation_arc(acc / len, DVec3::Y));
                self.recenter();
            }
            return;
        };
        if dt <= 0.0 || dt > 0.05 {
            return;
        }
        let w = gyro - self.bias;
        self.omega = (self.mount * w).as_vec3();
        self.q = Some((q * DQuat::from_scaled_axis(w * dt)).normalize());
        self.propagate(w, dt);
        self.ticks += 1;
        if self.ticks % GRAVITY_EVERY == 0 && len > 0.5 * G {
            // Beschleunigt der Kopf, zeigt der Sensor nicht nach oben: dann weniger glauben.
            let sigma = 0.06 + 2.0 * (len - G).abs() / G + 0.05 * w.length();
            for axis in [DVec3::X, DVec3::Y, DVec3::Z] {
                let up = self.q.unwrap().conjugate() * DVec3::Y;
                self.correct([axis.cross(up), DVec3::ZERO], (acc / len - up).dot(axis), sigma);
            }
        }
        self.quiet_moments(gyro, len);
    }

    fn propagate(&mut self, w: DVec3, dt: f64) {
        let r = DMat3::from_quat(DQuat::from_scaled_axis(w * dt)).transpose();
        let mut f = [[0.0; 6]; 6];
        for i in 0..3 {
            for j in 0..3 {
                f[i][j] = r.col(j)[i];
            }
            f[i][i + 3] = -dt;
            f[i + 3][i + 3] = 1.0;
        }
        let p = &self.p;
        let fp: [[f64; 6]; 6] = std::array::from_fn(|i| std::array::from_fn(|j| (0..6).map(|k| f[i][k] * p[k][j]).sum()));
        self.p = std::array::from_fn(|i| std::array::from_fn(|j| (0..6).map(|k| fp[i][k] * f[j][k]).sum()));
        for i in 0..3 {
            self.p[i][i] += rad(0.03).powi(2) * dt;
            self.p[i + 3][i + 3] += rad(0.015).powi(2) * dt;
        }
    }

    /// Kalman-Schritt mit einer Messung: `h` = Ableitung nach Lagefehler und Nullpunkt.
    fn correct(&mut self, h: [DVec3; 2], residual: f64, sigma: f64) {
        let h: [f64; 6] = std::array::from_fn(|i| h[i / 3][i % 3]);
        let ph: [f64; 6] = std::array::from_fn(|i| (0..6).map(|k| self.p[i][k] * h[k]).sum());
        let s = (0..6).map(|i| h[i] * ph[i]).sum::<f64>() + sigma * sigma;
        let k = ph.map(|v| v / s);
        for i in 0..6 {
            for j in 0..6 {
                self.p[i][j] -= k[i] * ph[j];
            }
        }
        let q = self.q.unwrap_or(DQuat::IDENTITY);
        self.q = Some((q * DQuat::from_scaled_axis(DVec3::new(k[0], k[1], k[2]) * residual)).normalize());
        self.bias += DVec3::new(k[3], k[4], k[5]) * residual;
    }

    fn quiet_moments(&mut self, g: DVec3, len: f64) {
        self.sum += g;
        self.sq += g * g;
        self.a_sum += len;
        self.a_sq += len * len;
        self.n += 1;
        if self.n < WINDOW {
            return;
        }
        let n = self.n as f64;
        let mean = self.sum / n;
        let sd = (self.sq / n - mean * mean).max(DVec3::ZERO).max_element().sqrt();
        let a_mean = self.a_sum / n;
        let a_sd = (self.a_sq / n - a_mean * a_mean).max(0.0).sqrt();
        self.n = 0;
        self.sum = DVec3::ZERO;
        self.sq = DVec3::ZERO;
        self.a_sum = 0.0;
        self.a_sq = 0.0;
        let axes = [DVec3::X, DVec3::Y, DVec3::Z];
        if sd < rad(0.3) && a_sd < 0.02 && mean.length() < rad(3.0) {
            // Abgelegt: So ruhig haelt kein Kopf. Der Messwert ist der Nullpunkt, auch nach einem Sprung.
            if (mean - self.bias).length() > rad(0.2) {
                for i in 3..6 {
                    self.p[i][i] += rad(1.0).powi(2);
                }
            }
            for a in axes {
                self.correct([DVec3::ZERO, a], (mean - self.bias).dot(a), rad(0.03));
            }
            self.calibrated = true;
        } else if sd < rad(2.0) && (mean - self.bias).length() < rad(4.0) {
            // Getragen und fast ruhig: Im Mittel dreht sich der Kopf nicht.
            for a in axes {
                self.correct([DVec3::ZERO, a], (mean - self.bias).dot(a), rad(4.0));
            }
            self.look_at_centre();
            self.calibrated |= (3..6).all(|i| self.p[i][i] < rad(0.4).powi(2));
        }
    }

    /// Wer ruhig schaut, schaut meist auf die Mitte eines Bildschirms. Das zieht so schwach,
    /// dass man es nicht sieht, haelt die Mitte aber ueber Stunden fest.
    fn look_at_centre(&mut self) {
        let yaw = angles(self.relative()).0;
        let Some(c) = self.centres.iter().copied().min_by(|a, b| (a - yaw).abs().total_cmp(&(b - yaw).abs())) else { return };
        let off = (c - yaw) as f64;
        if off.abs() < rad(15.0) {
            let up = self.q.unwrap().conjugate() * DVec3::Y;
            self.correct([up, DVec3::ZERO], off, rad(60.0));
        }
    }

    /// Blickrichtung zur neuen Mitte machen. Neigung und schiefer Sitz der Brille gelten danach als gerade,
    /// gedreht wird aber weiter um die Senkrechte, sonst kippt das Bild beim Umschauen.
    pub fn recenter(&mut self) {
        let q = self.q.unwrap_or(DQuat::IDENTITY);
        self.yaw0 = angles(q.as_quat()).0 as f64;
        self.mount = DQuat::from_rotation_y(-self.yaw0) * q;
        self.epoch += 1;
    }

    pub fn relative(&self) -> Quat {
        (DQuat::from_rotation_y(-self.yaw0) * self.q.unwrap_or(DQuat::IDENTITY) * self.mount.conjugate()).as_quat().normalize()
    }
}

/// Gieren (links +), Nicken (oben +), Rollen (linkes Ohr nach unten +) in rad.
pub fn angles(q: Quat) -> (f32, f32, f32) {
    let f = q * Vec3::NEG_Z;
    let yaw = (-f.x).atan2(-f.z);
    let pitch = f.y.clamp(-1.0, 1.0).asin();
    let r = (Quat::from_rotation_y(yaw) * Quat::from_rotation_x(pitch)).conjugate() * q;
    let roll = 2.0 * r.z.atan2(r.w);
    (yaw, pitch, (roll + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI)
}

#[cfg(test)]
mod tests {
    use super::*;
    const DT: f32 = 0.002;

    fn close(a: f32, b_deg: f32, tol: f32) {
        assert!((a.to_degrees() - b_deg).abs() < tol, "{} statt {b_deg}", a.to_degrees());
    }

    fn deg(x: f32, y: f32, z: f32) -> Vec3 {
        Vec3::new(x, y, z) * 1f32.to_radians()
    }

    /// Kopf, dessen Sensor schraeg sitzt und dessen Kreisel einen Nullpunktfehler hat.
    struct Head {
        f: Fusion,
        q: DQuat,
        mount: DQuat,
        bias: Vec3,
    }

    impl Head {
        fn new(pitch: f64, bias: Vec3) -> Self {
            Self { f: Fusion::new(), q: DQuat::IDENTITY, mount: DQuat::from_rotation_x(rad(pitch)), bias }
        }
        /// Zur Lage `to` (Gieren, Nicken in Grad) in `secs` Sekunden.
        fn go(&mut self, yaw: f64, pitch: f64, secs: f64) {
            let to = DQuat::from_rotation_y(rad(yaw)) * DQuat::from_rotation_x(rad(pitch));
            let from = self.q;
            let n = (secs / DT as f64) as i32;
            for i in 1..=n {
                let old = self.q * self.mount;
                self.q = from.slerp(to, i as f64 / n as f64);
                let new = self.q * self.mount;
                let w = (old.conjugate() * new).to_scaled_axis() / DT as f64;
                self.f.update(w.as_vec3() + self.bias, (new.conjugate() * DVec3::Y * G).as_vec3(), DT);
            }
        }
    }

    #[test]
    fn picture_stays_level_when_turning_with_tilted_sensor() {
        let mut h = Head::new(28.0, Vec3::ZERO);
        h.go(0.0, 0.0, 1.0);
        h.f.recenter();
        h.go(40.0, 0.0, 1.0);
        let (y, p, r) = angles(h.f.relative());
        close(y, 40.0, 0.5);
        close(p, 0.0, 0.5);
        close(r, 0.0, 0.5);
        h.go(0.0, 20.0, 1.0);
        let (y, p, r) = angles(h.f.relative());
        close(y, 0.0, 0.5);
        close(p, 20.0, 0.5);
        close(r, 0.0, 0.5);
    }

    #[test]
    fn centre_survives_an_hour_at_the_desk() {
        // Messwerte der echten Brille: Fehler (-0,1 / -0,8 / -0,7) Grad/s, spaeter springt er auf null.
        let mut h = Head::new(10.0, deg(-0.1, -0.8, -0.7));
        h.go(0.0, 0.0, 1.0);
        h.f.recenter();
        h.f.centres = vec![rad(41.0) as f32, 0.0, rad(-41.0) as f32];
        let mut worst: f32 = 0.0;
        for minute in 0..60 {
            if minute == 30 {
                h.bias = Vec3::ZERO;
            }
            for (yaw, pitch) in [(0.0, 0.0), (3.0, -2.0), (38.0, 0.0), (-2.0, -25.0), (0.0, 3.0), (-43.0, -3.0)] {
                h.go(yaw, pitch, 1.0);
                h.go(yaw, pitch, 9.0);
                let (y, _, r) = angles(h.f.relative());
                if minute > 2 && minute != 30 && minute != 31 {
                    worst = worst.max((y.to_degrees() - yaw as f32).abs()).max(r.to_degrees().abs());
                }
            }
        }
        assert!(worst < 3.0, "bis zu {worst} Grad daneben");
    }

    #[test]
    fn lying_still_fixes_any_jump_of_the_zero_point() {
        let mut h = Head::new(28.0, deg(-0.1, -0.8, -0.7));
        h.go(0.0, 0.0, 5.0);
        assert!(h.f.calibrated);
        h.bias = Vec3::ZERO;
        h.go(0.0, 0.0, 3.0);
        h.f.recenter();
        h.go(0.0, 0.0, 60.0);
        close(angles(h.f.relative()).0, 0.0, 0.2);
    }

    #[test]
    fn starts_level_when_glasses_are_tilted() {
        let mut f = Fusion::new();
        let acc = Vec3::new(-0.25, 8.78, 4.37); // Messwert der echten Brille
        for _ in 0..1000 {
            f.update(Vec3::ZERO, acc, DT);
        }
        let up = f.q.unwrap() * acc.normalize().as_dvec3();
        assert!((up - DVec3::Y).length() < 0.01);
    }

    /// Aufzeichnung der Brille durchrechnen: IMU=datei cargo test replay -- --ignored --nocapture
    #[test]
    #[ignore]
    fn replay() {
        let text = std::fs::read_to_string(std::env::var("IMU").unwrap()).unwrap();
        let mut f = Fusion::new();
        let mut last = None;
        for (i, l) in text.lines().enumerate() {
            let v: Vec<f64> = l.split(' ').map(|x| x.parse().unwrap()).collect();
            let dt = last.map_or(0.0, |t| (v[9] - t) * 1e-4);
            last = Some(v[9]);
            f.update(deg(v[3] as f32, v[4] as f32, v[5] as f32), Vec3::new(v[0] as f32, v[1] as f32, v[2] as f32), dt as f32);
            if i % 1000 == 0 {
                let (y, p, r) = angles(f.relative());
                let b = f.bias * 180.0 / std::f64::consts::PI;
                println!("{:3}s y {:6.1} p {:6.1} r {:6.1}  Nullpunkt {:5.2} {:5.2} {:5.2} {}", i / 500, y.to_degrees(), p.to_degrees(), r.to_degrees(), b.x, b.y, b.z, f.calibrated);
            }
        }
    }
}
