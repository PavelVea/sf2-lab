//! Офлайн-микшер: голоса (воспроизведение сэмпла с линейной интерполяцией, зацикливанием,
//! огибающей громкости, панорамой), общая шина и динамический компрессор.

use crate::util::*;

pub enum Pcm<'a> {
    I16(&'a [i16]),
    F32(&'a [f32]),
}

impl<'a> Pcm<'a> {
    pub fn len(&self) -> usize {
        match self {
            Pcm::I16(p) => p.len(),
            Pcm::F32(p) => p.len(),
        }
    }
    #[inline]
    fn get(&self, i: usize) -> f32 {
        match self {
            Pcm::I16(p) => p.get(i).map_or(0.0, |&v| v as f32 / 32768.0),
            Pcm::F32(p) => p.get(i).copied().unwrap_or(0.0),
        }
    }
}

/// Описание одного голоса.
pub struct VoiceSpec<'a> {
    pub pcm: Pcm<'a>,
    pub buf_rate: f64,
    pub rate: f64,
    pub looped: bool,
    pub ls: f64,
    pub le: f64,
    pub off: f64,
    pub vel: f64,
    pub gain: f64,
    pub pan: f64,
    pub atk: f64,
    pub dec: f64,
    pub sus: Option<f64>,
    pub rel: f64,
    pub when: f64,
    pub dur: f64,
}

pub struct Mixer {
    pub sr: f64,
    pub l: Vec<f32>,
    pub r: Vec<f32>,
}

impl Mixer {
    pub fn new(sr: u32, frames: usize) -> Mixer {
        Mixer { sr: sr as f64, l: vec![0.0; frames], r: vec![0.0; frames] }
    }

    /// `bus` — множитель шины (громкость дорожки × общая громкость).
    pub fn spawn(&mut self, v: &VoiceSpec, bus: f64) {
        let sr = self.sr;
        let frames = self.l.len();
        let buf_dur = v.pcm.len() as f64 / v.buf_rate;
        if buf_dur <= 0.0 {
            return;
        }
        let rate = clamp(v.rate, 0.05, 8.0);
        let looped = v.looped && v.le - v.ls > 0.0005;
        let le = v.le.min(buf_dur);
        let off = clamp(v.off, 0.0, (buf_dur - 0.001).max(0.0));

        let peak = (1e-4f64).max((v.vel / 127.0).powi(2) * v.gain);
        let atk = if v.atk > 0.0 { v.atk } else { 0.004 };
        let rel = clamp(if v.rel > 0.0 { v.rel } else { 0.08 }, 0.005, 6.0);
        let sus = v.sus.unwrap_or(1.0);
        let tau = (0.02f64).max((if v.dec > 0.0 { v.dec } else { 0.2 }) / 3.0);
        let w = v.when;
        let ta = w + atk;
        let st = peak * sus;
        let nat = w + (buf_dur - off) / rate;
        let rt = w + v.dur;
        let vr = if rt <= ta {
            peak * (v.dur / atk)
        } else if sus >= 0.999 {
            peak
        } else {
            st + (peak - st) * (-(rt - ta) / tau).exp()
        };
        let mut stop = rt + rel + 0.04;
        if !v.looped {
            stop = stop.min(nat + 0.02);
        }
        // Equal-power panning must be continuous through the center.
        let x = (clamp(v.pan, -1.0, 1.0) + 1.0) / 2.0;
        let (gl, gr) = ((x * std::f64::consts::FRAC_PI_2).cos(), (x * std::f64::consts::FRAC_PI_2).sin());
        let (gl, gr) = (gl * bus, gr * bus);

        let i0 = ((w * sr).ceil().max(0.0)) as usize;
        let i1 = ((stop * sr).floor().max(0.0) as usize).min(frames);
        for i in i0..i1 {
            let t = i as f64 / sr;
            let dt = t - w;
            let g = if t >= rt {
                let lt = (t - rt) / rel;
                if lt >= 1.0 {
                    break;
                }
                vr * (1.0 - lt)
            } else if dt < atk {
                peak * dt / atk
            } else if sus < 0.999 {
                st + (peak - st) * (-(t - ta) / tau).exp()
            } else {
                peak
            };
            let mut pos = off + dt * rate;
            if looped && pos >= le {
                pos = v.ls + (pos - v.ls) % (le - v.ls);
            } else if !looped && pos >= buf_dur {
                break;
            }
            let x = pos * v.buf_rate;
            let ix = x.floor() as usize;
            let fr = (x - ix as f64) as f32;
            let a = v.pcm.get(ix);
            let nxt = if looped && (ix + 1) as f64 >= le * v.buf_rate { (v.ls * v.buf_rate) as usize } else { ix + 1 };
            let b = v.pcm.get(nxt);
            let s = (a + (b - a) * fr) as f64 * g;
            self.l[i] += (s * gl) as f32;
            self.r[i] += (s * gr) as f32;
        }
    }

    /// Реверберация (`reverb` 0..100) + компрессор + пик-нормализация:
    /// если пик > 0.99, масштабируем до 0.99.
    pub fn finish(mut self, reverb: f64) -> (Vec<f32>, Vec<f32>) {
        add_reverb(&mut self.l, &mut self.r, self.sr, reverb);
        compress(&mut self.l, &mut self.r, self.sr);
        let mut peak = 0f32;
        for v in self.l.iter().chain(self.r.iter()) {
            peak = peak.max(v.abs());
        }
        if peak > 0.99 {
            let g = 0.99 / peak;
            self.l.iter_mut().for_each(|v| *v *= g);
            self.r.iter_mut().for_each(|v| *v *= g);
        }
        (self.l, self.r)
    }
}

// ----------------------------------------------------------------------------
// Компрессор: threshold −14 dB, knee 20 dB, ratio 6, attack 2 мс, release 150 мс.
// Статическая кривая с мягким коленом и авто-makeup; детектор пиковый, упреждение 6 мс.

struct Curve {
    lin_th: f64,
    knee_th: f64,
    k: f64,
    slope: f64,
    knee_th_db: f64,
    y_knee_db: f64,
}

fn knee_curve(x: f64, k: f64, lin_th: f64) -> f64 {
    lin_th + (1.0 - (-k * (x - lin_th)).exp()) / k
}

impl Curve {
    fn new(threshold: f64, knee: f64, ratio: f64) -> Curve {
        let lin_th = db2lin(threshold);
        let knee_th = db2lin(threshold + knee);
        let slope_at = |x: f64, k: f64| -> f64 {
            if x < lin_th {
                return 1.0;
            }
            let x2 = x * 1.001;
            let (xd, x2d) = (lin2db(x), lin2db(x2));
            let y = lin2db(knee_curve(x, k, lin_th));
            let y2 = lin2db(knee_curve(x2, k, lin_th));
            (y2 - y) / (x2d - xd)
        };
        let desired = 1.0 / ratio;
        let (mut min_k, mut max_k, mut k) = (0.1f64, 10000.0f64, 5.0f64);
        for _ in 0..15 {
            if slope_at(knee_th, k) < desired {
                max_k = k;
            } else {
                min_k = k;
            }
            k = (min_k * max_k).sqrt();
        }
        Curve {
            lin_th,
            knee_th,
            k,
            slope: desired,
            knee_th_db: lin2db(knee_th),
            y_knee_db: lin2db(knee_curve(knee_th, k, lin_th)),
        }
    }
    fn apply(&self, x: f64) -> f64 {
        if x < self.lin_th {
            x
        } else if x < self.knee_th {
            knee_curve(x, self.k, self.lin_th)
        } else {
            db2lin(self.y_knee_db + self.slope * (lin2db(x) - self.knee_th_db))
        }
    }
}

fn compress(l: &mut [f32], r: &mut [f32], sr: f64) {
    let c = Curve::new(-14.0, 20.0, 6.0);
    let makeup = (1.0 / c.apply(1.0)).powf(0.6);
    let att = 1.0 - (-1.0 / (0.002 * sr)).exp();
    let rel = 1.0 - (-1.0 / (0.15 * sr)).exp();
    let n = l.len();
    let delay = (0.006 * sr).round() as usize;
    let mut env = 0.0f64;
    let (src_l, src_r) = (l.to_vec(), r.to_vec());
    // Compensate the lookahead latency while retaining the final samples.
    // The detector sees future input; the output keeps its original length.
    for i in 0..n + delay {
        let det = if i < n { src_l[i].abs().max(src_r[i].abs()) as f64 } else { 0.0 };
        env += (det - env) * if det > env { att } else { rel };
        let g = if env > 1e-9 { c.apply(env) / env } else { 1.0 } * makeup;
        if i >= delay {
            let j = i - delay;
            l[j] = (src_l[j] as f64 * g) as f32;
            r[j] = (src_r[j] as f64 * g) as f32;
        }
    }
}

// ----------------------------------------------------------------------------
// Реверберация (схема Фривёрба: 8 гребенчатых фильтров + 4 всепропускающих на канал).

struct Comb {
    buf: Vec<f32>,
    i: usize,
    filt: f32,
    damp: f32,
    fb: f32,
}

impl Comb {
    fn new(n: usize, fb: f32, damp: f32) -> Comb {
        Comb { buf: vec![0.0; n.max(1)], i: 0, filt: 0.0, damp, fb }
    }
    #[inline]
    fn p(&mut self, x: f32) -> f32 {
        let o = self.buf[self.i];
        self.filt = o * (1.0 - self.damp) + self.filt * self.damp;
        self.buf[self.i] = x + self.filt * self.fb;
        self.i += 1;
        if self.i >= self.buf.len() {
            self.i = 0;
        }
        o
    }
}

struct Allpass {
    buf: Vec<f32>,
    i: usize,
}

impl Allpass {
    fn new(n: usize) -> Allpass {
        Allpass { buf: vec![0.0; n.max(1)], i: 0 }
    }
    #[inline]
    fn p(&mut self, x: f32) -> f32 {
        let b = self.buf[self.i];
        let o = -x + b;
        self.buf[self.i] = x + b * 0.5;
        self.i += 1;
        if self.i >= self.buf.len() {
            self.i = 0;
        }
        o
    }
}

/// Добавляет «мокрый» сигнал к сухому; `amount` 0..100, при 0 буферы не меняются.
pub fn add_reverb(l: &mut [f32], r: &mut [f32], sr: f64, amount: f64) {
    if amount <= 0.0 || l.is_empty() {
        return;
    }
    let k = sr / 44100.0;
    let sz = |n: usize| ((n as f64) * k).round() as usize;
    let (fb, damp) = (0.7 + 0.28 * 0.72, 0.25);
    const COMB: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
    const AP: [usize; 4] = [556, 441, 341, 225];
    const SPREAD: usize = 23;
    let mut cl: Vec<Comb> = COMB.iter().map(|&n| Comb::new(sz(n), fb as f32, damp)).collect();
    let mut cr: Vec<Comb> = COMB.iter().map(|&n| Comb::new(sz(n + SPREAD), fb as f32, damp)).collect();
    let mut al: Vec<Allpass> = AP.iter().map(|&n| Allpass::new(sz(n))).collect();
    let mut ar: Vec<Allpass> = AP.iter().map(|&n| Allpass::new(sz(n + SPREAD))).collect();
    let wet = (amount.clamp(0.0, 100.0) / 100.0) as f32 * REVERB_WET;
    for i in 0..l.len() {
        let inp = (l[i] + r[i]) * 0.015;
        let mut ol = 0.0f32;
        let mut or = 0.0f32;
        for c in cl.iter_mut() {
            ol += c.p(inp);
        }
        for c in cr.iter_mut() {
            or += c.p(inp);
        }
        for a in al.iter_mut() {
            ol = a.p(ol);
        }
        for a in ar.iter_mut() {
            or = a.p(or);
        }
        l[i] += ol * wet;
        r[i] += or * wet;
    }
}

/// Множитель «мокрого» сигнала при 100 %.
const REVERB_WET: f32 = 1.25;

#[cfg(test)]
mod regression_tests {
    use super::*;

    #[test]
    fn compressor_preserves_last_sample() {
        let mut l = vec![0.0; 1000];
        let mut r = vec![0.0; 1000];
        l[999] = 0.5;
        r[999] = 0.25;
        compress(&mut l, &mut r, 44100.0);
        assert!(l[999] > 0.0 && r[999] > 0.0);
        assert_eq!(l.len(), 1000);
    }
}
