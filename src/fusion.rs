//! Kopflage aus Drehrate und Beschleunigung (Mahony-Filter mit Nullpunktkorrektur im Stillstand).
//! Verfahren, Achsen und Werte nach github.com/FireBlaze236/rayneo-linux (MIT, siehe README).
//! Achsen: X rechts, Y oben, Z hinten; nach links drehen = +Y, nach oben schauen = +X.
use glam::{DVec3, Quat, Vec3};

const G: f32 = 9.80665;
const WINDOW: u32 = 250; // 0,5 s

#[derive(Clone)]
pub struct Fusion {
    q: Option<Quat>,
    reference: Quat,
    bias: Vec3,
    pub calibrated: bool,
    /// Drehrate ohne Nullpunktfehler, rad/s, im Kopfsystem
    pub omega: Vec3,
    elapsed: f32,
    n: u32,
    sum: DVec3,
    sq: DVec3,
    a_sum: f64,
    a_sq: f64,
}

impl Fusion {
    pub fn new() -> Self {
        Self {
            q: None,
            reference: Quat::IDENTITY,
            bias: Vec3::ZERO,
            calibrated: false,
            omega: Vec3::ZERO,
            elapsed: 0.0,
            n: 0,
            sum: DVec3::ZERO,
            sq: DVec3::ZERO,
            a_sum: 0.0,
            a_sq: 0.0,
        }
    }

    pub fn update(&mut self, gyro: Vec3, acc: Vec3, dt: f32) {
        self.track_bias(gyro, acc);
        let len = acc.length();
        let Some(q) = self.q else {
            if len > 0.5 * G {
                self.q = Some(Quat::from_rotation_arc(acc / len, Vec3::Y));
                self.recenter();
            }
            return;
        };
        if dt <= 0.0 || dt > 0.05 {
            return;
        }
        let mut w = gyro - self.bias;
        self.omega = w;
        self.elapsed += dt;
        let kp = if self.elapsed < 2.0 { 5.0 } else { 0.6 };
        // Schwerkraft nur glauben, solange der Kopf nicht beschleunigt.
        let trust = (1.0 - (len - G).abs() / (0.15 * G)).clamp(0.0, 1.0);
        if trust > 0.0 {
            w += kp * trust * (acc / len).cross(q.conjugate() * Vec3::Y);
        }
        self.q = Some((q * Quat::from_scaled_axis(w * dt)).normalize());
    }

    fn track_bias(&mut self, g: Vec3, a: Vec3) {
        let (gd, len) = (g.as_dvec3(), a.length() as f64);
        self.sum += gd;
        self.sq += gd * gd;
        self.a_sum += len;
        self.a_sq += len * len;
        self.n += 1;
        if self.n < WINDOW {
            return;
        }
        let n = self.n as f64;
        let mean = self.sum / n;
        let sd = (self.sq / n - mean * mean).max(DVec3::ZERO).powf(0.5);
        let a_mean = self.a_sum / n;
        let a_sd = (self.a_sq / n - a_mean * a_mean).max(0.0).sqrt();
        self.n = 0;
        self.sum = DVec3::ZERO;
        self.sq = DVec3::ZERO;
        self.a_sum = 0.0;
        self.a_sq = 0.0;
        let still = sd.max_element() < 0.5f64.to_radians() && a_sd < 0.15 && (a_mean - G as f64).abs() < 0.98;
        if !still {
            return;
        }
        let m = mean.as_vec3();
        if !self.calibrated {
            if m.length() < 3f32.to_radians() {
                self.bias = m;
                self.calibrated = true;
            }
        } else if (m - self.bias).length() < 0.5f32.to_radians() {
            self.bias += 0.1 * (m - self.bias);
        }
    }

    /// Blickrichtung zur neuen Mitte machen; die Neigung des Kopfes bleibt aussen vor.
    pub fn recenter(&mut self) {
        let (yaw, pitch, _) = angles(self.q.unwrap_or(Quat::IDENTITY));
        self.reference = Quat::from_rotation_y(yaw) * Quat::from_rotation_x(pitch);
    }

    pub fn relative(&self) -> Quat {
        self.reference.conjugate() * self.q.unwrap_or(Quat::IDENTITY)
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
    const UP: Vec3 = Vec3::new(0.0, G, 0.0);

    fn close(a: f32, b_deg: f32, tol: f32) {
        assert!((a.to_degrees() - b_deg).abs() < tol, "{} statt {b_deg}", a.to_degrees());
    }

    #[test]
    fn turning_left_and_looking_up() {
        let mut f = Fusion::new();
        f.update(Vec3::ZERO, UP, 0.002);
        for _ in 0..500 {
            f.update(Vec3::new(0.0, 30f32.to_radians(), 0.0), UP, 0.002);
        }
        close(angles(f.relative()).0, 30.0, 0.1);
        f.recenter();
        close(angles(f.relative()).0, 0.0, 0.01);
        for i in 0..500 {
            let p = (20.0 * (i + 1) as f32 / 500.0).to_radians();
            f.update(Vec3::new(20f32.to_radians(), 0.0, 0.0), Vec3::new(0.0, G * p.cos(), -G * p.sin()), 0.002);
        }
        close(angles(f.relative()).1, 20.0, 0.2);
    }

    #[test]
    fn learned_bias_stops_drift() {
        let mut f = Fusion::new();
        let bias = Vec3::new(0.0, 0.8f32.to_radians(), 0.0);
        for _ in 0..500 {
            f.update(bias, UP, 0.002);
        }
        assert!(f.calibrated);
        f.recenter();
        for _ in 0..30_000 {
            f.update(bias, UP, 0.002); // eine Minute
        }
        close(angles(f.relative()).0, 0.0, 0.1);
    }

    #[test]
    fn starts_level_when_glasses_are_tilted() {
        let mut f = Fusion::new();
        let acc = Vec3::new(-0.25, 8.78, 4.37); // Messwert der echten Brille
        for _ in 0..1000 {
            f.update(Vec3::ZERO, acc, 0.002);
        }
        let up = f.q.unwrap() * acc.normalize();
        assert!((up - Vec3::Y).length() < 0.01);
    }
}
