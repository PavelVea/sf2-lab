//! Встроенный банк: синтез тембров и ударных (порт секции «built-in bank»).

use crate::util::*;
use std::f64::consts::PI;

pub const SR: u32 = 22050;
pub const LA: usize = 4410;
pub const LB: usize = 22050;
pub const LD: f64 = (LB - LA) as f64 / SR as f64;
pub const ROOTS: [i32; 3] = [36, 60, 84];

#[derive(Clone, Copy)]
pub struct Timbre {
    pub id: &'static str,
    pub looped: bool,
    pub harm: &'static [f64],
    pub saw: usize,
    pub ks: bool,
    pub len: f64,
    pub fm: f64,
    pub idx: f64,
    pub decay: f64,
    pub atk: f64,
    pub dec: f64,
    pub sus: f64,
    pub rel: f64,
}

const BASE: Timbre = Timbre {
    id: "",
    looped: false,
    harm: &[],
    saw: 0,
    ks: false,
    len: 0.0,
    fm: 0.0,
    idx: 0.0,
    decay: 0.0,
    atk: 0.0,
    dec: 0.0,
    sus: 0.0,
    rel: 0.0,
};

pub const TIMBRES: [Timbre; 9] = [
    Timbre { id: "sub", looped: true, harm: &[1.0, 0.2, 0.06], atk: 0.004, dec: 0.2, sus: 0.62, rel: 0.1, ..BASE },
    Timbre { id: "sawb", looped: true, saw: 6, atk: 0.004, dec: 0.2, sus: 0.58, rel: 0.12, ..BASE },
    Timbre { id: "strings", looped: true, harm: &[1.0, 0.5, 0.3, 0.18], atk: 0.05, dec: 0.3, sus: 0.72, rel: 0.5, ..BASE },
    Timbre { id: "choir", looped: true, harm: &[1.0, 0.3, 0.42, 0.16, 0.24], atk: 0.06, dec: 0.3, sus: 0.7, rel: 0.45, ..BASE },
    Timbre { id: "organ", looped: true, harm: &[1.0, 0.6, 0.35, 0.28, 0.18], atk: 0.004, dec: 0.06, sus: 0.85, rel: 0.09, ..BASE },
    Timbre { id: "pluck", looped: false, ks: true, len: 1.15, rel: 0.06, ..BASE },
    Timbre { id: "bell", looped: false, fm: 2.0, idx: 5.5, len: 1.4, decay: 3.0, rel: 0.1, ..BASE },
    Timbre { id: "epiano", looped: false, fm: 1.0, idx: 2.2, len: 1.3, decay: 2.4, rel: 0.12, ..BASE },
    Timbre { id: "brass", looped: true, saw: 8, atk: 0.03, dec: 0.18, sus: 0.7, rel: 0.16, ..BASE },
];

pub const DRUMS: [(&str, f64); 5] = [("kick", 0.36), ("snare", 0.26), ("hat", 0.13), ("clap", 0.24), ("tom", 0.32)];
/// Ноты GM, в которые отображаются id ударных 0..4 (kick, snare, hat, clap, tom).
pub const DRUM_KEYS: [i32; 5] = [36, 38, 42, 39, 45];

pub fn timbre_by_id(id: &str) -> Option<&'static Timbre> {
    TIMBRES.iter().find(|t| t.id == id)
}

pub fn drum_index(id: &str) -> Option<usize> {
    DRUMS.iter().position(|d| d.0 == id)
}

struct Lcg(u32);
impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(1664525).wrapping_add(1013904223);
        self.0 as f64 / 4294967296.0
    }
}

fn fade_tail(out: &mut [f32], f: usize) {
    let len = out.len();
    let f = f.min(len);
    for i in 0..f {
        out[len - f + i] *= 1.0 - i as f32 / f as f32;
    }
}

pub fn synth_tone(tb: &Timbre, f0: f64) -> Vec<f32> {
    let sr = SR as f64;
    let len = if tb.looped { LB } else { (tb.len * sr).round() as usize };
    let mut out = vec![0f32; len];
    let mut rng = Lcg((round_js(f0 * 100.0) as i64 + (tb.id.len() * 977) as i64) as u32);

    if tb.ks {
        let n = ((sr / f0).round() as usize).max(2);
        let mut b: Vec<f32> = (0..n).map(|_| (rng.next() * 2.0 - 1.0) as f32).collect();
        let mut p = 0usize;
        for o in out.iter_mut() {
            let c = b[p] as f64;
            let nx = b[(p + 1) % n] as f64;
            b[p] = ((c + nx) * 0.5 * 0.996) as f32;
            *o = (c * 0.9) as f32;
            p = (p + 1) % n;
        }
        fade_tail(&mut out, (0.02 * sr).round() as usize);
        return out;
    }
    if tb.fm > 0.0 {
        for (i, o) in out.iter_mut().enumerate() {
            let tt = i as f64 / sr;
            let idx = tb.idx * (-tt * tb.decay * 1.6).exp();
            let env = (-tt * tb.decay).exp() * if tt < 0.003 { tt / 0.003 } else { 1.0 };
            let th = 2.0 * PI * f0 * tt;
            *o = ((th + idx * (th * tb.fm).sin()).sin() * env * 0.85) as f32;
        }
        fade_tail(&mut out, (0.02 * sr).round() as usize);
        return out;
    }
    let f0 = (f0 * LD).round().max(1.0) / LD;
    let hs: Vec<(f64, f64)> = if tb.saw > 0 {
        (1..=tb.saw).map(|k| (k as f64, 1.0 / k as f64)).collect()
    } else {
        tb.harm.iter().enumerate().map(|(k, a)| ((k + 1) as f64, *a)).collect()
    };
    let norm: f64 = hs.iter().map(|h| h.1).sum();
    for (i, o) in out.iter_mut().enumerate() {
        let tt = i as f64 / sr;
        let a = if tt < tb.atk { tt / tb.atk } else { 1.0 };
        let d = if tt < tb.dec { 1.0 - (1.0 - tb.sus) * (tt / tb.dec) } else { tb.sus };
        let th = 2.0 * PI * f0 * tt;
        let v: f64 = hs.iter().map(|h| h.1 * (th * h.0).sin()).sum();
        *o = ((v / norm) * a * d * 0.85) as f32;
    }
    out
}

pub fn synth_drum(id: &str) -> Vec<f32> {
    let sr = SR as f64;
    let d = DRUMS.iter().find(|d| d.0 == id).unwrap_or(&DRUMS[0]);
    let len = (d.1 * sr).round() as usize;
    let mut out = vec![0f32; len];
    let mut rng = Lcg((id.len() * 7919 + 13) as u32);
    let mut prev = 0.0f64;
    for (j, o) in out.iter_mut().enumerate() {
        let tt = j as f64 / sr;
        let n = rng.next() * 2.0 - 1.0;
        let v = match id {
            "kick" => {
                (2.0 * PI * (46.0 * tt + 3.2 * (1.0 - (-tt * 32.0).exp()))).sin() * (-tt * 9.0).exp()
                    + n * 0.25 * if tt < 0.003 { 1.0 } else { 0.0 }
            }
            "snare" => n * 0.6 * (-tt * 19.0).exp() + (2.0 * PI * 185.0 * tt).sin() * 0.42 * (-tt * 26.0).exp(),
            "hat" => {
                let v = (n - prev) * 0.42 * (-tt * 46.0).exp();
                prev = n;
                v
            }
            "clap" => n * 0.55 * (-tt * 22.0).exp(),
            _ => {
                (2.0 * PI * (150.0 * tt + 2.0 * (1.0 - (-tt * 20.0).exp()))).sin() * (-tt * 11.0).exp()
                    + n * 0.12 * (-tt * 40.0).exp()
            }
        };
        *o = (v * 0.9) as f32;
    }
    fade_tail(&mut out, (0.006 * sr).round() as usize);
    out
}

pub fn f2i(f: &[f32]) -> Vec<i16> {
    f.iter().map(|&v| round_js(clamp(v as f64, -1.0, 1.0) * 32767.0) as i16).collect()
}

pub struct Sample {
    pub pcm: Vec<i16>,
    pub rate: u32,
    pub looped: bool,
    pub ls: usize,
    pub le: usize,
}

pub struct Bank {
    pub samples: Vec<Sample>,
    /// (определение, индексы сэмплов для ROOTS)
    pub timbres: Vec<(Timbre, [usize; 3])>,
    pub drums: [usize; 5],
}

impl Bank {
    pub fn new() -> Bank {
        let mut samples = Vec::new();
        let mut timbres = Vec::new();
        for tb in TIMBRES.iter() {
            let mut ids = [0usize; 3];
            for (k, r) in ROOTS.iter().enumerate() {
                let f0 = 440.0 * 2f64.powf((*r as f64 - 69.0) / 12.0);
                samples.push(Sample {
                    pcm: f2i(&synth_tone(tb, f0)),
                    rate: SR,
                    looped: tb.looped,
                    ls: if tb.looped { LA } else { 0 },
                    le: if tb.looped { LB } else { 0 },
                });
                ids[k] = samples.len() - 1;
            }
            timbres.push((*tb, ids));
        }
        let mut drums = [0usize; 5];
        for (i, d) in DRUMS.iter().enumerate() {
            let f = synth_drum(d.0);
            samples.push(Sample { pcm: f2i(&f), rate: SR, looped: false, ls: 0, le: f.len() });
            drums[i] = samples.len() - 1;
        }
        Bank { samples, timbres, drums }
    }

    pub fn timbre(&self, id: &str) -> Option<&(Timbre, [usize; 3])> {
        self.timbres.iter().find(|t| t.0.id == id)
    }
}
