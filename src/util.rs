//! Общие утилиты: ГПСЧ mulberry32, округление с .5 вверх, имена нот.

pub fn clamp(v: f64, a: f64, b: f64) -> f64 {
    if v < a {
        a
    } else if v > b {
        b
    } else {
        v
    }
}

pub fn clampi(v: i64, a: i64, b: i64) -> i64 {
    if v < a {
        a
    } else if v > b {
        b
    } else {
        v
    }
}

/// Округление, при котором .5 идёт вверх (к +inf).
pub fn round_half_up(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// +x.toFixed(4)
pub fn round4(x: f64) -> f64 {
    (x * 1e4).round() / 1e4
}

/// mulberry32 — детерминированный ГПСЧ: один сид даёт одну и ту же последовательность на любой платформе.
pub struct Rng {
    a: u32,
}

impl Rng {
    pub fn new(seed: u32) -> Self {
        Rng { a: seed }
    }
    pub fn next(&mut self) -> f64 {
        self.a = self.a.wrapping_add(0x6D2B_79F5);
        let a = self.a;
        let mut t = (a ^ (a >> 15)).wrapping_mul(1 | a);
        t = t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t)) ^ t;
        ((t ^ (t >> 14)) as f64) / 4294967296.0
    }
}

pub const NOTE: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

#[allow(dead_code)]
pub fn midi_name(m: f64) -> String {
    let r = round_half_up(m) as i64;
    format!("{}{}", NOTE[r.rem_euclid(12) as usize], r.div_euclid(12) - 1)
}

pub fn fmt_time(s: f64) -> String {
    let s = s.max(0.0);
    let m = (s / 60.0).floor();
    let r = s - m * 60.0;
    format!("{:02}:{}{:.1}", m as u32, if r < 10.0 { "0" } else { "" }, r)
}

pub fn db2lin(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

pub fn lin2db(x: f64) -> f64 {
    20.0 * x.max(1e-12).log10()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mulberry32_is_stable() {
        // эталонные значения для сида 7
        let mut r = Rng::new(7);
        let exp = [0.011704753153026104f64, 0.06195825757458806f64, 0.97690763277933f64];
        for e in exp {
            assert!((r.next() - e).abs() < 1e-15);
        }
    }

    #[test]
    fn rounding() {
        assert_eq!(round_half_up(2.5), 3.0);
        assert_eq!(round_half_up(-2.5), -2.0);
        assert_eq!(round4(0.123456), 0.1235);
    }
}
