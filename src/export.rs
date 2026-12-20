//! Экспорт: стандартный MIDI-файл (формат 1, 480 PPQ) и JSON проекта.

use crate::bank::DRUM_KEYS;
use crate::studio::*;
use crate::theory::{Note, STYLES};
use crate::util::*;

fn vlq(mut n: u32) -> Vec<u8> {
    let mut b = vec![(n & 127) as u8];
    n >>= 7;
    while n > 0 {
        b.insert(0, ((n & 127) | 128) as u8);
        n >>= 7;
    }
    b
}

pub fn midi_bytes(st: &Studio) -> Vec<u8> {
    let ppq = 480.0;
    let tempo = round_half_up(60_000_000.0 / st.mus.bpm) as u32;
    let mut tracks: Vec<Vec<u8>> = Vec::new();
    tracks.push(vec![0, 0xFF, 0x51, 3, (tempo >> 16) as u8, (tempo >> 8) as u8, tempo as u8, 0, 0xFF, 0x58, 4, 4, 2, 24, 8]);
    for ti in 0..st.tracks.len() {
        let drums = st.tracks[ti].role == "drums";
        // (тик, 1=on/0=off, нота, velocity)
        let mut ev: Vec<(i64, u8, u8, u8)> = Vec::new();
        for n in st.track_notes(ti) {
            // id ударных 0..4 → ноты GM, чтобы файл звучал в любом секвенсоре
            let key = if drums && (n.midi as usize) < DRUM_KEYS.len() { DRUM_KEYS[n.midi as usize] as u8 } else { n.midi };
            ev.push((round_half_up(n.beat * ppq) as i64, 1, key, n.vel));
            ev.push((round_half_up((n.beat + n.dur) * ppq) as i64, 0, key, 0));
        }
        ev.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
        let ch = if ti == 4 { 9 } else { ti as u8 };
        let mut bytes = Vec::new();
        let mut last = 0i64;
        for e in &ev {
            bytes.extend(vlq((e.0 - last) as u32));
            last = e.0;
            bytes.extend([if e.1 == 1 { 0x90 } else { 0x80 } | ch, e.2 & 127, e.3 & 127]);
        }
        bytes.extend([0, 0xFF, 0x2F, 0]);
        let mut t = b"MTrk".to_vec();
        t.extend((bytes.len() as u32).to_be_bytes());
        t.extend(bytes);
        tracks.push(t);
    }
    let mut all = b"MThd".to_vec();
    all.extend([0, 0, 0, 6, 0, 1]);
    all.extend((tracks.len() as u16).to_be_bytes());
    all.extend((ppq as u16).to_be_bytes());
    for t in tracks {
        all.extend(t);
    }
    all
}

fn js(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

pub fn project_json(st: &Studio, lang: &str) -> String {
    let m = &st.mus;
    let c = &st.cv;
    let mut s = String::new();
    s.push_str("{\n \"version\": 2,\n");
    s.push_str(&format!(" \"set\": {{\"lang\": {}}},\n", js(lang)));
    s.push_str(&format!(
        " \"mus\": {{\"style\": {}, \"seed\": {}, \"key\": {}, \"mode\": {}, \"prog\": {}, \"bpm\": {}, \"swing\": {}, \"dens\": {}, \"hum\": {}, \"bars\": {}, \"vol\": {}, \"loop\": {}, \"reverb\": {}}},\n",
        js(&m.style), m.seed, m.key, m.mode, m.prog, m.bpm, m.swing, m.dens, m.hum, m.bars, m.vol, m.looped, m.reverb
    ));
    s.push_str(&format!(
        " \"cv\": {{\"mode\": {}, \"grid\": {}, \"sens\": {}, \"min\": {}, \"scale\": {}, \"oct\": {}, \"tr\": {}, \"dens\": {}, \"tempo\": {}, \"range\": {}, \"target\": {}, \"len\": {}}},\n",
        js(if c.chord { "chord" } else { "mono" }),
        c.grid, c.sens, c.min_ms, if c.scale { 1 } else { 0 }, c.oct, c.tr, c.dens,
        js(if c.auto_tempo { "auto" } else { "song" }),
        js(&c.range), c.target, c.len
    ));
    match &st.sf2 {
        Some(b) => s.push_str(&format!(" \"sf2\": {},\n", js(&b.name))),
        None => s.push_str(" \"sf2\": null,\n"),
    }
    s.push_str(" \"tracks\": [\n");
    for (i, t) in st.tracks.iter().enumerate() {
        let src = match &t.source {
            Source::Builtin(x) => format!("{{\"type\": \"builtin\", \"timbre\": {}}}", js(x)),
            Source::Sf2(p) => format!("{{\"type\": \"sf2\", \"preset\": {}}}", p),
            Source::Imp(p) => format!("{{\"type\": \"imp\", \"id\": {}}}", p),
        };
        let ov = match &t.over {
            Some(ns) => format!(
                "[{}]",
                ns.iter().map(|n| format!("[{}, {}, {}, {}]", n.beat, n.dur, n.midi, n.vel)).collect::<Vec<_>>().join(", ")
            ),
            None => "null".into(),
        };
        let osrc = t.over_src.as_deref().map(js).unwrap_or_else(|| "null".into());
        s.push_str(&format!(
            "  {{\"role\": {}, \"source\": {}, \"gain\": {}, \"mute\": {}, \"solo\": {}, \"override\": {}, \"overrideSrc\": {}}}{}\n",
            js(t.role), src, t.gain, t.mute, t.solo, ov, osrc, if i + 1 < st.tracks.len() { "," } else { "" }
        ));
    }
    s.push_str(" ]\n}\n");
    s
}

/// Загрузка проекта из JSON, записанного `project_json`.
/// Ссылки на SF2/сэмплы восстанавливаются, только если они уже загружены (по индексу).
pub fn apply_project_json(st: &mut Studio, text: &str) -> Result<(), String> {
    let v: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("JSON: {}", e))?;
    let m = v.get("mus").ok_or("нет секции \"mus\"")?;
    let f = |o: &serde_json::Value, k: &str, d: f64| o.get(k).and_then(|x| x.as_f64()).unwrap_or(d);
    if let Some(s) = m.get("style").and_then(|x| x.as_str()) {
        if STYLES.iter().any(|x| x.id == s) {
            st.mus.style = s.to_string();
        }
    }
    st.mus.seed = f(m, "seed", 7.0) as i64 as u32;
    st.mus.key = (f(m, "key", 0.0) as usize).min(11);
    st.mus.mode = (f(m, "mode", 1.0) as usize).min(6);
    st.mus.prog = (f(m, "prog", 0.0) as usize).min(9);
    st.mus.bpm = clamp(f(m, "bpm", 112.0), 40.0, 240.0);
    st.mus.swing = clamp(f(m, "swing", 0.0), 0.0, 100.0);
    st.mus.dens = clamp(f(m, "dens", 100.0), 0.0, 200.0);
    st.mus.hum = clamp(f(m, "hum", 35.0), 0.0, 100.0);
    st.mus.bars = clamp(f(m, "bars", 32.0), 1.0, 256.0) as usize;
    st.mus.vol = clamp(f(m, "vol", 80.0), 0.0, 100.0);
    st.mus.reverb = clamp(f(m, "reverb", 0.0), 0.0, 100.0);
    st.mus.looped = m.get("loop").and_then(|x| x.as_bool()).unwrap_or(true);
    if let Some(c) = v.get("cv") {
        st.cv.chord = c.get("mode").and_then(|x| x.as_str()) == Some("chord");
        st.cv.grid = f(c, "grid", 0.25);
        st.cv.sens = clamp(f(c, "sens", 60.0), 0.0, 100.0);
        st.cv.min_ms = f(c, "min", 90.0);
        st.cv.scale = f(c, "scale", 1.0) != 0.0;
        st.cv.oct = f(c, "oct", 0.0) as i32;
        st.cv.tr = f(c, "tr", 0.0) as i32;
        st.cv.dens = clamp(f(c, "dens", 100.0), 0.0, 200.0);
        st.cv.auto_tempo = c.get("tempo").and_then(|x| x.as_str()) == Some("auto");
        if let Some(r) = c.get("range").and_then(|x| x.as_str()) {
            if matches!(r, "wide" | "bass" | "mid") {
                st.cv.range = r.to_string();
            }
        }
        st.cv.target = f(c, "target", 3.0) as i32;
        st.cv.len = clamp(f(c, "len", 40.0), 1.0, 600.0);
    }
    st.build_tracks();
    if let Some(ts) = v.get("tracks").and_then(|x| x.as_array()) {
        for (i, t) in ts.iter().enumerate().take(st.tracks.len()) {
            let tr = &mut st.tracks[i];
            tr.gain = clamp(f(t, "gain", tr.gain), 0.0, 1.0);
            tr.mute = t.get("mute").and_then(|x| x.as_bool()).unwrap_or(tr.mute);
            tr.solo = t.get("solo").and_then(|x| x.as_bool()).unwrap_or(false);
            if let Some(src) = t.get("source") {
                match src.get("type").and_then(|x| x.as_str()) {
                    Some("builtin") => {
                        if let Some(id) = src.get("timbre").and_then(|x| x.as_str()) {
                            let ok = if tr.role == "drums" { id == "kit" || crate::bank::drum_index(id).is_some() } else { crate::bank::timbre_by_id(id).is_some() };
                            if ok {
                                tr.source = Source::Builtin(id.to_string());
                            }
                        }
                    }
                    Some("sf2") => {
                        let n = f(src, "preset", -1.0);
                        if n >= 0.0 && st.sf2.as_ref().map_or(false, |b| (n as usize) < b.presets.len()) {
                            tr.source = Source::Sf2(n as usize);
                        }
                    }
                    Some("imp") => {
                        let n = f(src, "id", -1.0);
                        if n >= 0.0 && (n as usize) < st.imps.len() {
                            tr.source = Source::Imp(n as usize);
                        }
                    }
                    _ => {}
                }
            }
            tr.over = t.get("override").and_then(|x| x.as_array()).map(|a| {
                a.iter()
                    .filter_map(|n| {
                        let n = n.as_array()?;
                        Some(Note {
                            beat: n.first()?.as_f64()?,
                            dur: n.get(1)?.as_f64()?,
                            midi: n.get(2)?.as_f64()?.clamp(0.0, 127.0) as u8,
                            vel: n.get(3)?.as_f64()?.clamp(1.0, 127.0) as u8,
                        })
                    })
                    .collect()
            });
            tr.over_src = t.get("overrideSrc").and_then(|x| x.as_str()).map(|s| s.to_string());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theory::Mus;

    #[test]
    fn project_roundtrip() {
        let mut a = Studio::new(Mus { style: "energy".into(), seed: 77, key: 5, mode: 3, prog: 4, bpm: 131.0, bars: 12, ..Mus::default() });
        a.tracks[0].gain = 0.5;
        a.tracks[2].solo = true;
        a.tracks[5].over = Some(vec![Note { beat: 1.0, dur: 0.5, midi: 64, vel: 90 }]);
        a.tracks[5].mute = false;
        let json = project_json(&a, "ru");
        let mut b = Studio::new(Mus::default());
        apply_project_json(&mut b, &json).unwrap();
        assert_eq!((b.mus.seed, b.mus.key, b.mus.mode, b.mus.prog, b.mus.bars), (77, 5, 3, 4, 12));
        assert_eq!(b.mus.bpm, 131.0);
        assert_eq!(b.tracks[0].gain, 0.5);
        assert!(b.tracks[2].solo && !b.tracks[5].mute);
        assert_eq!(b.tracks[5].over.as_ref().unwrap()[0].midi, 64);
        for t in 0..5 {
            assert_eq!(a.track_notes(t).len(), b.track_notes(t).len());
        }
        assert!(apply_project_json(&mut b, "{ not json").is_err());
    }

    #[test]
    fn midi_has_header_and_tracks() {
        let st = Studio::new(Mus { bars: 4, ..Mus::default() });
        let m = midi_bytes(&st);
        assert_eq!(&m[0..4], b"MThd");
        assert_eq!(u16::from_be_bytes([m[10], m[11]]), 7);
    }
}
