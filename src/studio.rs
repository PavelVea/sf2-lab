//! Состояние студии: настройки музыки/конвертации, дорожки, источники звука,
//! построение песни, назначение нот на голоса и офлайн-рендер.

use crate::bank::*;
use crate::pitch::{self, PitchParams, PitchStats, Quality};
use crate::render::*;
use crate::sf2::{Region, Sf2Bank};
use crate::theory::*;
use crate::util::*;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// Встроенный тембр. Для ударных: "kit" (id ноты 0..4 выбирает ударный) или имя ударного.
    Builtin(String),
    /// Пресет SF2 (индекс в списке presets).
    Sf2(usize),
    /// Импортированный сэмпл (индекс в списке imps).
    Imp(usize),
}

#[derive(Clone)]
pub struct Track {
    pub role: &'static str,
    pub source: Source,
    pub gain: f64,
    pub mute: bool,
    pub solo: bool,
    pub over: Option<Vec<Note>>,
    pub over_src: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Cv {
    pub chord: bool,
    pub grid: f64,
    pub sens: f64,
    pub min_ms: f64,
    pub scale: bool,
    pub oct: i32,
    pub tr: i32,
    pub dens: f64,
    pub auto_tempo: bool,
    pub range: String,
    pub target: i32,
    pub len: f64,
}

impl Default for Cv {
    fn default() -> Self {
        Cv { chord: false, grid: 0.25, sens: 60.0, min_ms: 90.0, scale: true, oct: 0, tr: 0, dens: 100.0, auto_tempo: false, range: "wide".into(), target: 3, len: 40.0 }
    }
}

#[derive(Clone)]
pub struct ImpSample {
    pub name: String,
    pub pcm: Vec<f32>,
    pub rate: f64,
    pub ts: f64,
    pub te: f64,
    pub looped: bool,
    pub ls: f64,
    pub le: f64,
    pub root: i32,
    pub gain: f64,
    pub pitched: bool,
}

impl ImpSample {
    pub fn new(name: &str, pcm: Vec<f32>, rate: f64) -> ImpSample {
        let dur = pcm.len() as f64 / rate;
        ImpSample { name: name.into(), pcm, rate, ts: 0.0, te: dur.min(60.0), looped: false, ls: 0.0, le: dur.min(4.0), root: 60, gain: 0.9, pitched: true }
    }
    pub fn duration(&self) -> f64 {
        self.pcm.len() as f64 / self.rate
    }
}

/// Снимок состояния дорожки для отмены/повтора правок.
#[derive(Clone)]
pub struct TrackSnapshot {
    pub ti: usize,
    pub over: Option<Vec<Note>>,
    pub over_src: Option<String>,
    pub mute: bool,
}

#[derive(Clone)]
pub struct Studio {
    pub mus: Mus,
    pub cv: Cv,
    pub quality: Quality,
    pub bank: Arc<Bank>,
    pub sf2: Option<Arc<Sf2Bank>>,
    pub imps: Vec<Arc<ImpSample>>,
    pub song: Song,
    pub tracks: Vec<Track>,
}

impl Studio {
    pub fn new(mus: Mus) -> Studio {
        let song = compile_song(&mus);
        let mut s = Studio { mus, cv: Cv::default(), quality: Quality::Balanced, bank: Arc::new(Bank::new()), sf2: None, imps: vec![], song, tracks: vec![] };
        s.build_tracks();
        s
    }

    pub fn spb(&self) -> f64 {
        60.0 / self.mus.bpm
    }

    /// Компилирует песню и выбирает тембры по сиду стиля.
    pub fn build_tracks(&mut self) {
        self.song = compile_song(&self.mus);
        let st = style_by_id(&self.mus.style);
        let mut r = Rng::new(self.mus.seed ^ 0x5bf0_3635);
        let mut pick = |a: &[&str]| a[(r.next() * a.len() as f64).floor() as usize].to_string();
        let gains = [0.92, 0.6, 0.72, 0.8, 0.86, 0.9];
        let mut tracks = Vec::new();
        for (i, role) in ROLES.iter().enumerate() {
            let src = match i {
                0 => pick(st.bass),
                1 => pick(st.pad),
                2 => pick(st.arp),
                3 => pick(st.lead),
                4 => "kit".to_string(),
                _ => "epiano".to_string(),
            };
            tracks.push(Track { role, source: Source::Builtin(src), gain: gains[i], mute: i == 5, solo: false, over: None, over_src: None });
        }
        self.tracks = tracks;
    }

    /// Пересобрать песню после смены параметров. `reroll` — заново выбрать встроенные тембры
    /// (при смене стиля/сида); источники SF2/сэмплов, громкость, mute/solo и ноты из аудио сохраняются.
    pub fn rebuild(&mut self, reroll: bool) {
        let old = std::mem::take(&mut self.tracks);
        self.build_tracks();
        for (i, o) in old.into_iter().enumerate().take(6) {
            let t = &mut self.tracks[i];
            t.gain = o.gain;
            t.mute = o.mute;
            t.solo = o.solo;
            t.over = o.over;
            t.over_src = o.over_src;
            if !reroll || !matches!(o.source, Source::Builtin(_)) {
                t.source = o.source;
            }
        }
    }

    // ------------------------------------------------------------------ правка нот

    pub fn snapshot(&self, ti: usize) -> TrackSnapshot {
        let t = &self.tracks[ti];
        TrackSnapshot { ti, over: t.over.clone(), over_src: t.over_src.clone(), mute: t.mute }
    }

    pub fn restore(&mut self, s: &TrackSnapshot) {
        let t = &mut self.tracks[s.ti];
        t.over = s.over.clone();
        t.over_src = s.over_src.clone();
        t.mute = s.mute;
    }

    /// Сгенерированные ноты дорожки становятся её собственными, чтобы их можно было править.
    fn ensure_override(&mut self, ti: usize) {
        if self.tracks[ti].over.is_none() {
            self.tracks[ti].over = Some(self.song.tracks[ti].clone());
            self.tracks[ti].over_src = Some("✏".to_string());
        }
    }

    /// Добавить ноту. `false`, если такая нота (то же начало и высота) уже есть.
    pub fn add_note(&mut self, ti: usize, n: Note) -> bool {
        if self.track_notes(ti).iter().any(|x| x.midi == n.midi && (x.beat - n.beat).abs() < 1e-6) {
            return false;
        }
        self.ensure_override(ti);
        let t = &mut self.tracks[ti];
        if let Some(v) = t.over.as_mut() {
            v.push(n);
            v.sort_by(|a, b| a.beat.partial_cmp(&b.beat).unwrap().then(a.midi.cmp(&b.midi)));
        }
        if ti == 5 {
            t.mute = false;
        }
        true
    }

    /// Удалить ноту по индексу в `track_notes(ti)`.
    pub fn remove_note(&mut self, ti: usize, idx: usize) -> bool {
        if idx >= self.track_notes(ti).len() {
            return false;
        }
        self.ensure_override(ti);
        if let Some(v) = self.tracks[ti].over.as_mut() {
            v.remove(idx);
        }
        true
    }

    pub fn track_notes(&self, i: usize) -> &[Note] {
        match &self.tracks[i].over {
            Some(o) => o,
            None => &self.song.tracks[i],
        }
    }

    pub fn active_track(&self, i: usize) -> bool {
        let solo = self.tracks.iter().any(|t| t.solo);
        !self.tracks[i].mute && (!solo || self.tracks[i].solo)
    }

    pub fn track_index(role: &str) -> Option<usize> {
        ROLES.iter().position(|r| *r == role).or_else(|| role.parse::<usize>().ok().filter(|&i| i < 6))
    }

    /// Применить один пресет SF2 ко всем дорожкам (кроме «из аудио»).
    pub fn sf2_apply_all(&mut self) {
        let Some(b) = &self.sf2 else { return };
        let (mut mel, mut dr) = (0usize, 0usize);
        for (i, p) in b.presets.iter().enumerate() {
            if p.bank == 128 {
                if dr == 0 {
                    dr = i + 1;
                }
            } else if mel == 0 {
                mel = i + 1;
            }
        }
        for (i, t) in self.tracks.iter_mut().enumerate() {
            if i == 5 {
                continue;
            }
            let pi: i64 = if t.role == "drums" { if dr > 0 { dr as i64 - 1 } else { mel as i64 - 1 } } else if mel > 0 { mel as i64 - 1 } else { 0 };
            if pi >= 0 {
                t.source = Source::Sf2(pi as usize);
                t.mute = false;
            }
        }
    }

    pub fn pitch_params(&self) -> PitchParams {
        let (lo, hi) = match self.cv.range.as_str() {
            "bass" => (24, 48),
            "mid" => (48, 72),
            _ => (36, 84),
        };
        PitchParams {
            chord: self.cv.chord,
            grid: self.cv.grid,
            sens: self.cv.sens,
            min_ms: self.cv.min_ms,
            scale: self.cv.scale,
            scale_set: if self.cv.scale { MODES[self.mus.mode].iter().map(|s| (s + self.mus.key as i32) % 12).collect() } else { vec![] },
            oct: self.cv.oct,
            tr: self.cv.tr,
            dens: self.cv.dens,
            bpm: self.mus.bpm,
            bars: self.mus.bars,
            auto_tempo: self.cv.auto_tempo,
            lo,
            hi,
            lo_freq: 440.0 * 2f64.powf((lo as f64 - 6.0 - 69.0) / 12.0),
            hi_freq: 440.0 * 2f64.powf((hi as f64 + 3.0 - 69.0) / 12.0),
        }
    }

    /// Аудио (моно, f32) → ноты → override целевой дорожки.
    pub fn convert_audio(&mut self, name: &str, pcm: &[f32], sr: f64, progress: &mut dyn FnMut(f64)) -> (usize, PitchStats) {
        let (notes, stats) = self.analyze_audio(pcm, sr, progress);
        let n = notes.len();
        self.apply_converted(name, notes, &stats);
        (n, stats)
    }

    /// Только анализ (не меняет студию) — можно вызывать в отдельном потоке на копии.
    pub fn analyze_audio(&self, pcm: &[f32], sr: f64, progress: &mut dyn FnMut(f64)) -> (Vec<Note>, PitchStats) {
        let rate = if self.quality == Quality::Accurate { 22050.0 } else { 11025.0 };
        let mono = pitch::mono_resample(pcm, sr, self.cv.len, rate);
        let mut p = self.pitch_params();
        pitch::analyze(&mono, rate, &mut p, self.quality, progress)
    }

    pub fn apply_converted(&mut self, name: &str, notes: Vec<Note>, stats: &PitchStats) {
        let target = self.cv.target;
        if target >= 0 && (target as usize) < self.tracks.len() {
            let t = &mut self.tracks[target as usize];
            t.over = Some(notes);
            t.over_src = Some(name.to_string());
            t.mute = false;
            if stats.detected > 0.0 && self.cv.auto_tempo {
                self.mus.bpm = clamp(round_half_up(stats.detected), 60.0, 170.0);
            }
        }
    }

    // ------------------------------------------------------------------ ноты → голоса

    fn play_note<'a>(&'a self, ti: usize, n: &Note, regions: &'a HashMap<usize, Vec<Region>>, out: &mut Vec<VoiceSpec<'a>>) {
        let spb = self.spb();
        let tr = &self.tracks[ti];
        let (when, dur) = (n.beat * spb, n.dur * spb);
        let (midi, vel) = (n.midi as i32, n.vel as f64);

        match (&tr.source, &self.sf2) {
            (Source::Sf2(pi), Some(bank)) => {
                let key = if tr.role == "drums" && midi < 5 { DRUM_KEYS[midi as usize] } else { midi };
                let mut cnt = 0;
                for r in regions.get(pi).map(|v| v.as_slice()).unwrap_or(&[]) {
                    if cnt >= 3 {
                        break;
                    }
                    if key < r.kl || key > r.kh || (vel as i32) < r.vl || (vel as i32) > r.vh {
                        continue;
                    }
                    let pcm = bank.sample_pcm(r.sid);
                    if pcm.is_empty() {
                        continue;
                    }
                    let semis = (key - r.root) as f64 * (r.scale / 100.0) + r.coarse as f64;
                    out.push(VoiceSpec {
                        pcm: Pcm::I16(pcm),
                        buf_rate: r.rate as f64,
                        rate: 2f64.powf((semis * 100.0 + r.fine as f64) / 1200.0),
                        looped: r.looped,
                        ls: r.ls,
                        le: r.le,
                        off: r.off,
                        vel,
                        gain: r.gain * tr.gain,
                        pan: r.pan,
                        atk: r.atk,
                        dec: r.dec,
                        sus: Some(r.sus),
                        rel: r.rel,
                        when,
                        dur,
                    });
                    cnt += 1;
                }
                return;
            }
            (Source::Imp(id), _) => {
                if let Some(im) = self.imps.get(*id) {
                    let d = im.duration();
                    let ts = clamp(im.ts, 0.0, d - 0.005);
                    let te = clamp(im.te, ts + 0.005, d);
                    let (ls, le) = if im.looped { (clamp(im.ls, ts, te - 0.005), clamp(im.le, im.ls + 0.005, te)) } else { (0.0, 0.0) };
                    out.push(VoiceSpec {
                        pcm: Pcm::F32(&im.pcm),
                        buf_rate: im.rate,
                        rate: if im.pitched { 2f64.powf((midi - im.root) as f64 / 12.0) } else { 1.0 },
                        looped: im.looped,
                        ls,
                        le,
                        off: ts,
                        vel,
                        gain: im.gain * tr.gain,
                        pan: 0.0,
                        atk: 0.003,
                        dec: 0.0,
                        sus: Some(1.0),
                        rel: 0.06,
                        when,
                        dur,
                    });
                }
                return;
            }
            _ => {}
        }

        let timbre = match &tr.source {
            Source::Builtin(t) => t.as_str(),
            _ => def_timbre(tr.role),
        };
        if tr.role == "drums" {
            // Ударные: «kit» — id ноты (0..4) выбирает kick/snare/hat/clap/tom.
            let di = if timbre == "kit" { (midi.clamp(0, 4)) as usize } else { drum_index(timbre).unwrap_or(0) };
            let s = &self.bank.samples[self.bank.drums[di]];
            out.push(VoiceSpec {
                pcm: Pcm::I16(&s.pcm),
                buf_rate: s.rate as f64,
                rate: 1.0,
                looped: false,
                ls: 0.0,
                le: 0.0,
                off: 0.0,
                vel,
                gain: tr.gain,
                pan: 0.0,
                atk: 0.001,
                dec: 0.0,
                sus: Some(1.0),
                rel: 0.03,
                when,
                dur,
            });
            return;
        }
        let tb = self.bank.timbre(timbre).or_else(|| self.bank.timbre(def_timbre(tr.role))).unwrap();
        let mut best = 0;
        let mut bd = i32::MAX;
        for (k, r) in ROOTS.iter().enumerate() {
            let dd = (midi - r).abs();
            if dd < bd {
                bd = dd;
                best = k;
            }
        }
        let s = &self.bank.samples[tb.1[best]];
        let def = &tb.0;
        let or = |v: f64, d: f64| if v > 0.0 { v } else { d };
        out.push(VoiceSpec {
            pcm: Pcm::I16(&s.pcm),
            buf_rate: s.rate as f64,
            rate: 2f64.powf((midi - ROOTS[best]) as f64 / 12.0),
            looped: s.looped,
            ls: s.ls as f64 / s.rate as f64,
            le: s.le as f64 / s.rate as f64,
            off: 0.0,
            vel,
            gain: tr.gain,
            pan: 0.0,
            atk: or(def.atk, 0.004),
            dec: or(def.dec, 0.2),
            sus: Some(if def.looped { or(def.sus, 0.7) } else { 1.0 }),
            rel: or(def.rel, 0.08),
            when,
            dur,
        });
    }

    // ------------------------------------------------------------------ render

    /// Возвращает чередующиеся каналы (1 или 2), пик-нормализованные.
    pub fn render(&self, sr: u32, tail: f64, channels: usize, progress: &mut dyn FnMut(f64)) -> Vec<f32> {
        let song_sec = self.song.l * self.spb();
        let total = song_sec + tail;
        let frames = (total * sr as f64).ceil() as usize;
        let vol = self.mus.vol / 100.0;

        let mut regions: HashMap<usize, Vec<Region>> = HashMap::new();
        if let Some(b) = &self.sf2 {
            for t in &self.tracks {
                if let Source::Sf2(pi) = t.source {
                    regions.entry(pi).or_insert_with(|| b.regions(pi));
                }
            }
        }

        let mut mix = Mixer::new(sr, frames);
        let mut specs: Vec<VoiceSpec> = Vec::new();
        for ti in 0..self.tracks.len() {
            if !self.active_track(ti) {
                continue;
            }
            // Громкость дорожки применяется и в голосе (gain), и на шине.
            let bus = self.tracks[ti].gain * vol;
            for n in self.track_notes(ti) {
                if n.beat * self.spb() >= song_sec {
                    continue;
                }
                specs.clear();
                self.play_note(ti, n, &regions, &mut specs);
                for s in &specs {
                    mix.spawn(s, bus);
                }
            }
            progress((ti + 1) as f64 / self.tracks.len() as f64);
        }
        let (l, r) = mix.finish(self.mus.reverb);
        if channels == 1 {
            l.iter().zip(r.iter()).map(|(a, b)| (a + b) * 0.5).collect()
        } else {
            l.iter().zip(r.iter()).flat_map(|(a, b)| [*a, *b]).collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(beat: f64, midi: u8) -> Note {
        Note { beat, dur: 0.5, midi, vel: 90 }
    }

    #[test]
    fn edit_add_remove_and_snapshot() {
        let mut st = Studio::new(Mus { bars: 4, ..Mus::default() });
        let before = st.track_notes(3).len();
        let snap = st.snapshot(3);
        assert!(st.add_note(3, note(1.25, 70)));
        assert!(!st.add_note(3, note(1.25, 70)), "дубликат не добавляется");
        assert_eq!(st.track_notes(3).len(), before + 1);
        assert!(st.tracks[3].over.is_some());
        let idx = st.track_notes(3).iter().position(|n| n.midi == 70 && n.beat == 1.25).unwrap();
        assert!(st.remove_note(3, idx));
        assert_eq!(st.track_notes(3).len(), before);
        st.restore(&snap);
        assert!(st.tracks[3].over.is_none(), "отмена возвращает сгенерированные ноты");
        assert!(!st.remove_note(3, 100_000));
    }

    #[test]
    fn edits_survive_rebuild() {
        let mut st = Studio::new(Mus { bars: 4, ..Mus::default() });
        assert!(st.add_note(2, note(0.125, 101)));
        st.mus.key = 5;
        st.rebuild(false);
        assert!(st.tracks[2].over.is_some());
    }

    #[test]
    fn reverb_off_is_identity_and_on_adds_tail() {
        let mut a = Studio::new(Mus { bars: 2, seed: 3, ..Mus::default() });
        let dry = a.render(22050, 3.0, 2, &mut |_| {});
        a.mus.reverb = 0.0;
        assert_eq!(dry, a.render(22050, 3.0, 2, &mut |_| {}));
        a.mus.reverb = 60.0;
        let wet = a.render(22050, 3.0, 2, &mut |_| {});
        let song = (a.song.l * a.spb() * 22050.0) as usize * 2;
        let rms = |v: &[f32]| (v.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / v.len().max(1) as f64).sqrt();
        // после конца песни у сухого звука остаётся только затухание нот, у мокрого — заметный хвост
        let tail_dry = rms(&dry[song + 22050..]);
        let tail_wet = rms(&wet[song + 22050..]);
        assert!(tail_wet > tail_dry * 1.5, "хвост ревербератора слышен: {} vs {}", tail_wet, tail_dry);
    }
}
