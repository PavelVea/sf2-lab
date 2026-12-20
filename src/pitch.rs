//! Ядро «аудио → мелодия»: YIN-подобный детектор высоты тона (моно), Гёрцель (аккорды),
//! оценка темпа по огибающей, квантование по сетке и подгонка к ладу.

use crate::theory::Note;
use crate::util::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Quality {
    Fast,
    Balanced,
    Accurate,
}

#[derive(Clone, Debug)]
pub struct PitchParams {
    pub chord: bool,
    pub grid: f64,
    pub sens: f64,
    pub min_ms: f64,
    pub scale: bool,
    pub scale_set: Vec<i32>,
    pub oct: i32,
    pub tr: i32,
    pub dens: f64,
    pub bpm: f64,
    pub bars: usize,
    pub auto_tempo: bool,
    pub lo: i32,
    pub hi: i32,
    pub lo_freq: f64,
    pub hi_freq: f64,
}

#[derive(Clone, Debug, Default)]
pub struct PitchStats {
    pub frames: usize,
    pub voiced: usize,
    pub detected: f64,
    pub seconds: f64,
}

struct Frame {
    t: f64,
    midi: f64,
    cl: f64,
    rms: f64,
}

struct Seg {
    t0: f64,
    t1: f64,
    pitch: f64,
    sum: f64,
    n: usize,
    rms: f64,
    last: f64,
}

struct Raw {
    b: f64,
    d: f64,
    m: i32,
    v: i32,
}

fn goertzel(x: &[f32], off: usize, n: usize, f: f64, sr: f64) -> f64 {
    let w = 2.0 * std::f64::consts::PI * f / sr;
    let c = 2.0 * w.cos();
    let (mut s1, mut s2) = (0.0f64, 0.0f64);
    for i in 0..n {
        let s0 = x[off + i] as f64 + c * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    (s1 * s1 + s2 * s2 - c * s1 * s2).max(0.0).sqrt() / n as f64
}

/// Оценка темпа автокорреляцией огибающей (60..180 BPM, лёгкий бонус зоне 85..140).
fn tempo(env: &[f64], fs: f64) -> f64 {
    let (mut best, mut bb) = (0.0, 0.0);
    for bpm in 60..=180 {
        let lag = round_half_up((60.0 / bpm as f64) / fs) as usize;
        if lag < 2 || lag + 2 >= env.len() {
            continue;
        }
        let (mut s, mut n) = (0.0, 0usize);
        let mut i = 0;
        while i + lag < env.len() {
            s += env[i] * env[i + lag];
            n += 1;
            i += 2;
        }
        if n < 8 {
            continue;
        }
        s /= n as f64;
        let bo = if (85..=140).contains(&bpm) { 1.08 } else { 1.0 };
        if s * bo > best {
            best = s * bo;
            bb = bpm as f64;
        }
    }
    bb
}

fn map_note(m: f64, p: &PitchParams) -> i32 {
    let mut v = m as i64 + p.tr as i64 + p.oct as i64 * 12;
    if p.scale && !p.scale_set.is_empty() {
        let pc = v.rem_euclid(12) as i32;
        let (mut best, mut bd) = (pc, 99);
        for &s in &p.scale_set {
            let d = (pc - s).abs().min(12 - (pc - s).abs());
            if d < bd {
                bd = d;
                best = s;
            }
        }
        v = v - pc as i64 + best as i64;
    }
    if v < p.lo as i64 || v > p.hi as i64 {
        return -1;
    }
    v.clamp(0, 127) as i32
}

/// Усреднение каналов и простая децимация усреднением.
pub fn mono_resample(mono: &[f32], src_rate: f64, max_sec: f64, rate: f64) -> Vec<f32> {
    let n = mono.len().min((max_sec * src_rate).floor() as usize);
    if n == 0 {
        return vec![0.0];
    }
    let out_n = ((n as f64 * rate / src_rate).floor() as usize).max(1);
    let ratio = n as f64 / out_n as f64;
    (0..out_n)
        .map(|j| {
            let a = (j as f64 * ratio).floor() as usize;
            let mut b = ((j + 1) as f64 * ratio).floor() as usize;
            if b <= a {
                b = a + 1;
            }
            let b = b.min(n);
            let s: f32 = mono[a..b].iter().sum();
            s / (b - a) as f32
        })
        .collect()
}

pub fn analyze(x: &[f32], sr: f64, p: &mut PitchParams, q: Quality, progress: &mut dyn FnMut(f64)) -> (Vec<Note>, PitchStats) {
    let (w, hop) = match q {
        Quality::Accurate => (1536usize, 256usize),
        Quality::Fast => (768, 512),
        Quality::Balanced => (1024, 384),
    };
    let max_tau = (w - 128).min((sr / p.lo_freq).floor() as usize);
    let min_tau = 2usize.max((sr / p.hi_freq).floor() as usize);
    let n_win = 128usize.max(512usize.min(w - max_tau));
    let total = if x.len() >= w { (x.len() - w) / hop + 1 } else { 1 };
    let fs = hop as f64 / sr;

    let mut frames: Vec<Frame> = Vec::new();
    let mut env: Vec<f64> = Vec::new();
    let (mut peak, mut voiced) = (0.0f64, 0usize);
    let mut d = vec![0f32; max_tau + 2];

    for idx in 0..total {
        let off = idx * hop;
        if off + w > x.len() {
            break;
        }
        let mut rms = 0.0f64;
        let mut i = 0;
        while i < w {
            let v = x[off + i] as f64;
            rms += v * v;
            i += 4;
        }
        rms = (rms / (w / 4) as f64).sqrt();
        if rms > peak {
            peak = rms;
        }
        env.push(rms);

        d.iter_mut().for_each(|v| *v = 0.0);
        let (mut best_tau, mut best_val, mut run, mut prev) = (0usize, 1e9f64, 0.0f64, 1.0f64);
        for tau in 1..=max_tau {
            let mut sum = 0.0f64;
            let mut j = 0;
            while j < n_win {
                let df = (x[off + j] - x[off + j + tau]) as f64;
                sum += df * df;
                j += 2;
            }
            d[tau] = (sum * 2.0) as f32;
            run += d[tau] as f64;
            let cm = if run > 0.0 { d[tau] as f64 * tau as f64 / run } else { 1.0 };
            if tau >= min_tau {
                if cm < best_val {
                    best_val = cm;
                    best_tau = tau;
                }
                if cm < 0.12 && prev < 0.14 {
                    best_tau = tau - 1;
                    best_val = prev;
                    break;
                }
            }
            prev = cm;
        }
        let cl = 1.0 - best_val;
        let mut midi = -1.0;
        if best_tau > 0 && cl > 0.35 {
            let t0 = best_tau;
            let mut ip = t0 as f64;
            if t0 > 1 && t0 < max_tau {
                let (a, b, c) = (d[t0 - 1] as f64, d[t0] as f64, d[t0 + 1] as f64);
                let den = a + c - 2.0 * b;
                if den > 0.0 {
                    ip = t0 as f64 + 0.5 * (a - c) / den;
                }
            }
            let f = sr / ip;
            if f > 50.0 && f < 1600.0 {
                midi = 69.0 + 12.0 * (f / 440.0).log2();
            }
        }
        if midi > 0.0 && cl > 0.5 {
            voiced += 1;
        }
        frames.push(Frame { t: off as f64 / sr, midi, cl, rms });
        if idx % 64 == 0 {
            progress(idx as f64 / total as f64);
        }
    }
    progress(1.0);

    let mut det = 0.0;
    if p.auto_tempo {
        let bt = tempo(&env, fs);
        det = bt;
        if (60.0..=180.0).contains(&bt) {
            p.bpm = bt;
        }
    }

    // ---- finish()
    let spb = 60.0 / p.bpm;
    let l = (p.bars * 4) as f64;
    let mut notes: Vec<Raw> = Vec::new();
    if p.chord {
        let step = if p.grid > 0.0 { p.grid } else { 0.5 };
        let win = 2048usize.min(x.len());
        let mut b = 0.0;
        while b < l {
            let off = (b * spb * sr).floor() as usize;
            if off + win > x.len() {
                break;
            }
            let mut pw: Vec<(i32, f64)> =
                (36..=84).map(|m| (m, goertzel(x, off, win, 440.0 * 2f64.powf((m as f64 - 69.0) / 12.0), sr))).collect();
            pw.sort_by(|a, c| c.1.partial_cmp(&a.1).unwrap());
            let mx = pw[0].1;
            if mx >= 1e-4 {
                let mut pick: Vec<i32> = Vec::new();
                for e in pw.iter() {
                    if pick.len() >= 3 {
                        break;
                    }
                    if e.1 < mx * (0.34 + (100.0 - p.sens) / 260.0) {
                        continue;
                    }
                    if !pick.iter().any(|&q| (q - e.0).abs() % 12 == 0) {
                        pick.push(e.0);
                    }
                }
                for pk in pick {
                    let mm = map_note(pk as f64, p);
                    if mm >= 0 {
                        let v = round_half_up(64.0 + 40.0 * (pw[0].1 / if mx != 0.0 { mx } else { 1.0 }));
                        notes.push(Raw { b, d: step * 0.95, m: mm, v: v.clamp(40.0, 112.0) as i32 });
                    }
                }
            }
            b += step;
        }
    } else {
        let mut segs: Vec<Seg> = Vec::new();
        let mut cur: Option<Seg> = None;
        let mut gap = 0;
        let gate = 0.55 + (100.0 - p.sens) / 100.0 * 0.34;
        let rg = peak * (0.035 + (100.0 - p.sens) / 100.0 * 0.10);
        let min_f = 1usize.max(round_half_up((p.min_ms / 1000.0) / fs) as usize);
        for fr in &frames {
            let vo = fr.cl >= gate && fr.rms > rg && fr.midi > 0.0;
            if !vo {
                gap += 1;
                if gap >= 2 {
                    if let Some(c) = cur.take() {
                        segs.push(c);
                    }
                }
                continue;
            }
            gap = 0;
            let onset = cur.as_ref().map_or(false, |c| fr.rms > c.last * 1.75 && (fr.rms - c.last) > peak * 0.10);
            if let Some(c) = &cur {
                if (fr.midi - c.pitch).abs() >= 0.9 || onset {
                    let c = cur.take().unwrap();
                    if c.n >= min_f {
                        segs.push(c);
                    }
                }
            }
            match &mut cur {
                None => cur = Some(Seg { t0: fr.t, t1: fr.t + fs, pitch: fr.midi, sum: fr.midi, n: 1, rms: fr.rms, last: fr.rms }),
                Some(c) => {
                    c.sum += fr.midi;
                    c.n += 1;
                    c.pitch = c.sum / c.n as f64;
                    c.last = fr.rms;
                    c.rms = c.rms.max(fr.rms);
                    c.t1 = fr.t + fs;
                }
            }
        }
        if let Some(c) = cur {
            if c.n >= min_f {
                segs.push(c);
            }
        }
        for sg in &segs {
            let mut beat = sg.t0 / spb;
            let mut dur = (if p.grid > 0.0 { p.grid } else { 0.12 }).max((sg.t1 - sg.t0) / spb);
            if p.grid > 0.0 {
                beat = round_half_up(beat / p.grid) * p.grid;
                dur = p.grid.max(round_half_up(dur / p.grid) * p.grid);
            }
            if beat >= l {
                continue;
            }
            let mm = map_note(round_half_up(sg.pitch), p);
            if mm < 0 {
                continue;
            }
            let pk = if peak != 0.0 { peak } else { 1.0 };
            notes.push(Raw {
                b: round4(beat),
                d: round4(dur.min(l - beat)),
                m: mm,
                v: round_half_up(46.0 + 70.0 * (sg.rms / pk).min(1.0)).clamp(38.0, 120.0) as i32,
            });
        }
    }
    notes.sort_by(|a, c| a.b.partial_cmp(&c.b).unwrap().then(a.m.cmp(&c.m)));

    let max_n = 8usize.max(round_half_up(l * 8.0 * (p.dens / 100.0)) as usize);
    if notes.len() > max_n {
        let mut sc: Vec<(usize, f64)> = notes.iter().enumerate().map(|(k, n)| (k, n.d * 1.6 + n.v as f64 / 127.0)).collect();
        sc.sort_by(|a, c| c.1.partial_cmp(&a.1).unwrap());
        let keep: std::collections::HashSet<usize> = sc.iter().take(max_n).map(|s| s.0).collect();
        notes = notes.into_iter().enumerate().filter(|(k, _)| keep.contains(k)).map(|(_, n)| n).collect();
    }

    let mut out: Vec<Raw> = Vec::new();
    for n2 in notes {
        if let Some(pv) = out.last_mut() {
            if pv.m == n2.m && pv.b + pv.d >= n2.b - 1e-4 {
                pv.d = pv.d.max(n2.b + n2.d - pv.b);
                pv.v = pv.v.max(n2.v);
                continue;
            }
        }
        out.push(n2);
    }
    let stats = PitchStats { frames: frames.len(), voiced, detected: det, seconds: x.len() as f64 / sr };
    (
        out.into_iter().map(|n| Note { beat: n.b, dur: n.d, midi: n.m.clamp(0, 127) as u8, vel: n.v.clamp(1, 127) as u8 }).collect(),
        stats,
    )
}
