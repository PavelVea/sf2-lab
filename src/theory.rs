//! Теория + генератор песни (порт compileSong): лады, прогрессии, стили.

use crate::util::*;

#[derive(Clone, Copy, Debug)]
pub struct Note {
    pub beat: f64,
    pub dur: f64,
    pub midi: u8,
    pub vel: u8,
}

pub const MODES: [[i32; 7]; 7] = [
    [0, 2, 4, 5, 7, 9, 11],
    [0, 2, 3, 5, 7, 8, 10],
    [0, 2, 3, 5, 7, 9, 10],
    [0, 2, 4, 5, 7, 9, 10],
    [0, 1, 3, 5, 7, 8, 10],
    [0, 2, 3, 5, 7, 8, 11],
    [0, 2, 4, 6, 7, 9, 11],
];
pub const PROGS: [[i32; 4]; 10] = [
    [0, 5, 2, 6],
    [0, 4, 5, 3],
    [5, 3, 0, 4],
    [0, 3, 4, 0],
    [0, 3, 4, 3],
    [0, 6, 5, 6],
    [0, 5, 3, 4],
    [1, 4, 0, 5],
    [0, 3, 6, 2],
    [0, 4, 5, 2],
];
pub const PROGN: [&str; 10] = [
    "i–VI–III–VII",
    "I–V–vi–IV",
    "vi–IV–I–V",
    "i–iv–v–i",
    "I–IV–V–IV",
    "i–VII–VI–VII",
    "I–vi–IV–V",
    "ii–V–I–vi",
    "i–iv–VII–III",
    "I–V–vi–iii",
];

pub struct Style {
    pub id: &'static str,
    pub modes: &'static [usize],
    pub bpm: (f64, f64),
    pub drums: &'static str,
    pub dens: f64,
    pub bass: &'static [&'static str],
    pub pad: &'static [&'static str],
    pub arp: &'static [&'static str],
    pub lead: &'static [&'static str],
}

pub const STYLES: [Style; 10] = [
    Style { id: "free", modes: &[0, 1, 2, 3, 4, 5, 6], bpm: (84.0, 140.0), drums: "mix", dens: 1.0, bass: &["sub", "sawb"], pad: &["strings", "choir", "organ"], arp: &["pluck", "bell", "epiano"], lead: &["sawb", "brass", "organ"] },
    Style { id: "sad", modes: &[1, 5], bpm: (68.0, 86.0), drums: "soft", dens: 0.7, bass: &["sub"], pad: &["strings", "choir"], arp: &["pluck", "bell"], lead: &["strings", "epiano"] },
    Style { id: "happy", modes: &[0, 3], bpm: (116.0, 132.0), drums: "four", dens: 1.2, bass: &["sawb"], pad: &["organ", "strings"], arp: &["pluck", "bell"], lead: &["sawb", "organ"] },
    Style { id: "calm", modes: &[2, 6, 0], bpm: (74.0, 92.0), drums: "soft", dens: 0.8, bass: &["sub"], pad: &["choir", "strings"], arp: &["epiano", "pluck"], lead: &["epiano", "strings"] },
    Style { id: "dark", modes: &[4, 5], bpm: (70.0, 88.0), drums: "half", dens: 0.85, bass: &["sub", "sawb"], pad: &["choir"], arp: &["bell"], lead: &["sawb", "brass"] },
    Style { id: "energy", modes: &[1, 3, 0], bpm: (126.0, 144.0), drums: "break", dens: 1.35, bass: &["sawb"], pad: &["organ", "brass"], arp: &["pluck", "sawb"], lead: &["sawb", "brass"] },
    Style { id: "romance", modes: &[0, 1, 2], bpm: (82.0, 100.0), drums: "soft", dens: 0.95, bass: &["sub"], pad: &["strings", "choir"], arp: &["epiano", "pluck"], lead: &["strings", "epiano"] },
    Style { id: "dance", modes: &[1, 0, 3], bpm: (122.0, 134.0), drums: "four", dens: 1.25, bass: &["sawb"], pad: &["organ"], arp: &["pluck", "sawb"], lead: &["sawb", "organ"] },
    Style { id: "epic", modes: &[1, 5, 2], bpm: (94.0, 112.0), drums: "half", dens: 1.2, bass: &["sub", "sawb"], pad: &["strings", "brass", "choir"], arp: &["bell", "organ"], lead: &["brass", "strings"] },
    Style { id: "dream", modes: &[6, 0, 2], bpm: (70.0, 88.0), drums: "none", dens: 0.7, bass: &["sub"], pad: &["choir", "strings"], arp: &["bell", "epiano"], lead: &["strings", "epiano"] },
];

pub const ROLES: [&str; 6] = ["bass", "pad", "arp", "lead", "drums", "melody"];

pub fn style_by_id(id: &str) -> &'static Style {
    STYLES.iter().find(|s| s.id == id).unwrap_or(&STYLES[0])
}

pub fn def_timbre(role: &str) -> &'static str {
    match role {
        "bass" => "sub",
        "pad" => "strings",
        "arp" => "pluck",
        "drums" => "kit",
        _ => "epiano",
    }
}

#[derive(Clone, Debug)]
pub struct Mus {
    pub style: String,
    pub seed: u32,
    pub key: usize,
    pub mode: usize,
    pub prog: usize,
    pub bpm: f64,
    pub swing: f64,
    pub dens: f64,
    pub hum: f64,
    pub bars: usize,
    pub vol: f64,
    pub looped: bool,
}

impl Default for Mus {
    fn default() -> Self {
        Mus { style: "free".into(), seed: 7, key: 0, mode: 1, prog: 0, bpm: 112.0, swing: 0.0, dens: 100.0, hum: 35.0, bars: 32, vol: 80.0, looped: true }
    }
}

impl Mus {
    /// Нажатие кнопки стиля: лад/темп/прогрессия выбираются от сида.
    pub fn apply_style(&mut self, id: &str) {
        let st = style_by_id(id);
        self.style = st.id.to_string();
        let mut r = Rng::new(self.seed);
        self.mode = st.modes[(r.next() * st.modes.len() as f64).floor() as usize];
        self.bpm = round_js(st.bpm.0 + r.next() * (st.bpm.1 - st.bpm.0));
        self.prog = (r.next() * PROGS.len() as f64).floor() as usize;
    }
}

#[derive(Clone)]
pub struct Song {
    pub l: f64,
    pub tracks: [Vec<Note>; 6],
}

pub fn pitch_of(mode: usize, key: usize, deg: i32, oct: i32) -> i32 {
    let s = &MODES[mode];
    let i = deg.rem_euclid(7) as usize;
    12 * (oct + 1) + key as i32 + s[i] + 12 * deg.div_euclid(7)
}

struct Gen {
    r: Rng,
    tr: [Vec<Note>; 6],
    l: f64,
    swing: f64,
    hum: f64,
}

impl Gen {
    fn add(&mut self, ti: usize, b: f64, d: f64, m: f64, v: f64) {
        if b < 0.0 || b >= self.l {
            return;
        }
        let q = round_js(b * 4.0);
        let sw = if (b * 4.0 - q).abs() < 0.001 && (q as i64) % 2 == 1 { self.swing / 100.0 * 0.25 } else { 0.0 };
        let bb = (b + sw + (self.r.next() - 0.5) * 0.014 * self.hum).max(0.0);
        let dur = d.min(self.l - bb);
        let vel = clamp(round_js(v + (self.r.next() - 0.5) * 22.0 * self.hum), 1.0, 127.0);
        self.tr[ti].push(Note { beat: round4(bb), dur: round4(dur), midi: clamp(round_js(m), 0.0, 127.0) as u8, vel: vel as u8 });
    }
}

pub fn compile_song(m: &Mus) -> Song {
    let st = style_by_id(&m.style);
    let l = (m.bars * 4) as f64;
    let prog = PROGS[m.prog];
    let dm = m.dens / 100.0 * st.dens;
    let hum = m.hum / 100.0;
    let (mode, key) = (m.mode, m.key);
    let mut g = Gen { r: Rng::new(m.seed), tr: Default::default(), l, swing: m.swing, hum };

    let mut motif: Vec<(i32, f64)> = Vec::new();
    for _ in 0..4 {
        let d = (g.r.next() * 5.0).floor() as i32;
        let r = [0.5, 0.5, 1.0, 0.25][(g.r.next() * 4.0).floor() as usize];
        motif.push((d, r));
    }

    for bar in 0..m.bars {
        let b0 = (bar * 4) as f64;
        let heavy = bar % 8 >= 4;
        let deg = prog[(bar / 2) % prog.len()];
        let mut cd = vec![deg, deg + 2, deg + 4];
        if g.r.next() < 0.4 {
            cd.push(deg + 6);
        }
        let mut rb = pitch_of(mode, key, deg, 1);
        while rb < 26 {
            rb += 12;
        }
        while rb > 46 {
            rb -= 12;
        }
        let pad: Vec<i32> = cd
            .iter()
            .map(|&d| {
                let mut p = pitch_of(mode, key, d, 3);
                while p < 48 {
                    p += 12;
                }
                while p > 71 {
                    p -= 12;
                }
                p
            })
            .collect();
        let mut arp: Vec<i32> = cd.iter().map(|&d| pitch_of(mode, key, d, 4)).collect();
        // В JS-оригинале здесь пропущены аргументы (pitchOf(cd[0]+7,4)) и вызов падает с TypeError.
        // Подразумевалась нота на октаву выше основного тона аккорда.
        arp.push(pitch_of(mode, key, cd[0] + 7, 4));

        if bar % 2 == 0 {
            for &p in &pad {
                let v = 54.0 + (g.r.next() * 10.0).floor();
                g.add(1, b0, 7.6, p as f64, v);
            }
        }
        for e in 0..8 {
            if g.r.next() > 0.92 * dm {
                continue;
            }
            let oct = if st.id == "dance" && e % 2 == 1 { 12 } else { 0 };
            g.add(0, b0 + e as f64 * 0.5, 0.42, (rb + oct) as f64, if e % 4 == 0 { 96.0 } else { 74.0 });
        }
        for s in 0..16 {
            if g.r.next() > 0.86 * dm {
                continue;
            }
            g.add(2, b0 + s as f64 * 0.25, 0.22, arp[s % arp.len()] as f64, if s % 4 == 0 { 86.0 } else { 64.0 });
        }
        if heavy || st.id == "happy" {
            let mut pos = 0.0;
            while pos < 3.8 {
                if g.r.next() < 0.3 {
                    pos += 0.5;
                    continue;
                }
                let md = motif[(g.r.next() * motif.len() as f64).floor() as usize];
                let v = 84.0 + (g.r.next() * 18.0).floor();
                g.add(3, b0 + pos, md.1 * 0.9, pitch_of(mode, key, deg + md.0, 4) as f64, v);
                pos += md.1;
            }
        }
        macro_rules! hit {
            ($id:expr, $b:expr, $d:expr, $v:expr) => {
                g.add(4, b0 + $b, $d, $id as f64, $v)
            };
        }
        match st.drums {
            "four" => {
                for e in 0..4 {
                    hit!(0, e as f64, 0.5, 110.0);
                }
                hit!(3, 1.0, 0.4, 98.0);
                hit!(3, 3.0, 0.4, 98.0);
                for e in 0..8 {
                    if e % 2 == 1 || g.r.next() < 0.4 * dm {
                        hit!(2, e as f64 * 0.5 + 0.25, 0.1, if e % 2 == 1 { 70.0 } else { 48.0 });
                    }
                }
            }
            "break" => {
                hit!(0, 0.0, 0.5, 110.0);
                hit!(0, 1.75, 0.4, 92.0);
                hit!(0, 2.5, 0.5, 100.0);
                hit!(1, 1.0, 0.4, 100.0);
                hit!(1, 3.0, 0.4, 104.0);
                for s in 0..16 {
                    if g.r.next() < 0.6 * dm {
                        hit!(2, s as f64 * 0.25, 0.08, if s % 4 == 0 { 70.0 } else { 44.0 });
                    }
                }
            }
            "half" => {
                hit!(0, 0.0, 0.6, 110.0);
                hit!(1, 2.0, 0.45, 104.0);
                for e in 0..4 {
                    if g.r.next() < 0.65 * dm {
                        hit!(2, e as f64, 0.12, 60.0);
                    }
                }
            }
            "soft" => {
                hit!(0, 0.0, 0.5, 96.0);
                hit!(3, 2.0, 0.35, 72.0);
                for e in 0..4 {
                    if g.r.next() < 0.45 * dm {
                        hit!(2, e as f64 + 0.5, 0.09, 44.0);
                    }
                }
            }
            _ => {}
        }
        if st.drums != "none" && bar % 8 == 7 {
            for s in 0..4 {
                hit!(if s % 2 == 1 { 4 } else { 1 }, 3.0 + s as f64 * 0.25, 0.18, 78.0 + s as f64 * 11.0);
            }
        }
    }
    for t in g.tr.iter_mut() {
        t.sort_by(|a, b| a.beat.partial_cmp(&b.beat).unwrap());
    }
    Song { l, tracks: g.tr }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_and_in_range() {
        let m = Mus { style: "energy".into(), seed: 9, bars: 8, ..Mus::default() };
        let (a, b) = (compile_song(&m), compile_song(&m));
        for t in 0..6 {
            assert_eq!(a.tracks[t].len(), b.tracks[t].len());
        }
        assert!(a.tracks.iter().flatten().all(|n| n.beat >= 0.0 && n.beat < 32.0 && n.vel >= 1 && n.vel <= 127));
        assert!(a.tracks[5].is_empty()); // «из аудио» пуста до конвертации
        assert!(a.tracks[4].iter().all(|n| n.midi <= 4)); // id ударных
    }

    #[test]
    fn pitch_of_wraps_degrees() {
        assert_eq!(pitch_of(0, 0, 0, 4), 60);
        assert_eq!(pitch_of(0, 0, 7, 4), 72); // октава выше
        assert_eq!(pitch_of(1, 2, 2, 3), 12 * 4 + 2 + 3);
    }
}
