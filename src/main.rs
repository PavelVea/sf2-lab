//! SF2 LAB · Studio — консольная версия.
//!
//! Команды:
//!   sf2lab render [опции]      сгенерировать песню (+ SF2, + аудио→мелодия) и сохранить WAV/MIDI/JSON
//!   sf2lab sf2-info FILE.sf2   список пресетов SoundFont
//!   sf2lab demo-sf2 [FILE]     записать встроенный демо-SF2
//!   sf2lab list [--lang xx]    стили, лады, прогрессии, тембры, ударные
//!   sf2lab help

use sf2lab::{bank, export, i18n, pitch, sf2, studio, theory, util, wav};

use pitch::Quality;
use std::fs;
use std::io::Write;
use studio::*;
use theory::*;
use util::*;

struct Args {
    opts: Vec<(String, String)>,
    pos: Vec<String>,
}

impl Args {
    fn parse(v: &[String]) -> Args {
        let (mut opts, mut pos) = (Vec::new(), Vec::new());
        let mut i = 0;
        while i < v.len() {
            let a = &v[i];
            if let Some(name) = a.strip_prefix("--") {
                if let Some((k, val)) = name.split_once('=') {
                    opts.push((k.to_string(), val.to_string()));
                } else if i + 1 < v.len() && !v[i + 1].starts_with("--") {
                    opts.push((name.to_string(), v[i + 1].clone()));
                    i += 1;
                } else {
                    opts.push((name.to_string(), "true".into()));
                }
            } else {
                pos.push(a.clone());
            }
            i += 1;
        }
        Args { opts, pos }
    }
    fn get(&self, k: &str) -> Option<&str> {
        self.opts.iter().rev().find(|o| o.0 == k).map(|o| o.1.as_str())
    }
    fn all(&self, k: &str) -> Vec<&str> {
        self.opts.iter().filter(|o| o.0 == k).map(|o| o.1.as_str()).collect()
    }
    fn flag(&self, k: &str) -> bool {
        matches!(self.get(k), Some(v) if v != "false" && v != "0")
    }
    fn num(&self, k: &str) -> Result<Option<f64>, String> {
        match self.get(k) {
            None => Ok(None),
            Some(v) => v.parse::<f64>().map(Some).map_err(|_| format!("--{}: ожидалось число, получено '{}'", k, v)),
        }
    }
}

fn parse_key(s: &str) -> Result<usize, String> {
    if let Ok(n) = s.parse::<usize>() {
        if n < 12 {
            return Ok(n);
        }
    }
    let t = s.trim();
    let alias = [("Db", 1), ("Eb", 3), ("Gb", 6), ("Ab", 8), ("Bb", 10)];
    if let Some(a) = alias.iter().find(|a| a.0.eq_ignore_ascii_case(t)) {
        return Ok(a.1);
    }
    NOTE.iter().position(|n| n.eq_ignore_ascii_case(t)).ok_or_else(|| format!("неизвестная тональность '{}' (0..11 или C, C#, D, ...)", s))
}

fn parse_mode(s: &str) -> Result<usize, String> {
    if let Ok(n) = s.parse::<usize>() {
        if n < MODES.len() {
            return Ok(n);
        }
    }
    let names = ["major", "minor", "dorian", "mixolydian", "phrygian", "harmonic", "lydian"];
    names.iter().position(|n| n.starts_with(&s.to_lowercase()) && !s.is_empty()).ok_or_else(|| format!("неизвестный лад '{}' (0..6 или major/minor/dorian/...)", s))
}

fn status(msg: &str) {
    eprintln!("{}", msg);
}

fn cmd_render(a: &Args) -> Result<(), String> {
    let lang = a.get("lang").unwrap_or("ru").to_string();

    // ---- музыка
    let mut mus = Mus::default();
    if let Some(v) = a.num("seed")? {
        mus.seed = v as i64 as u32;
    }
    if let Some(s) = a.get("style") {
        if !STYLES.iter().any(|x| x.id == s) {
            return Err(format!("неизвестный стиль '{}'; см. `sf2lab list`", s));
        }
        mus.apply_style(s);
    }
    if let Some(k) = a.get("key") {
        mus.key = parse_key(k)?;
    }
    if let Some(m) = a.get("mode") {
        mus.mode = parse_mode(m)?;
    }
    if let Some(v) = a.num("prog")? {
        if v < 0.0 || v as usize >= PROGS.len() {
            return Err("--prog: 0..9".into());
        }
        mus.prog = v as usize;
    }
    if let Some(v) = a.num("bpm")? {
        mus.bpm = clamp(v, 40.0, 240.0);
    }
    if let Some(v) = a.num("swing")? {
        mus.swing = clamp(v, 0.0, 100.0);
    }
    if let Some(v) = a.num("dens")? {
        mus.dens = clamp(v, 0.0, 200.0);
    }
    if let Some(v) = a.num("hum")? {
        mus.hum = clamp(v, 0.0, 100.0);
    }
    if let Some(v) = a.num("bars")? {
        mus.bars = clamp(v, 1.0, 256.0) as usize;
    }
    if let Some(v) = a.num("vol")? {
        mus.vol = clamp(v, 0.0, 100.0);
    }
    if let Some(v) = a.num("reverb")? {
        mus.reverb = clamp(v, 0.0, 100.0);
    }
    let mut st = Studio::new(mus);
    if let Some(path) = a.get("dump-notes") {
        // отладка: сгенерированные ноты всех дорожек как JSON [[beat,dur,midi,vel],…] ×6
        let js: Vec<String> = st
            .song
            .tracks
            .iter()
            .map(|t| format!("[{}]", t.iter().map(|n| format!("[{},{},{},{}]", n.beat, n.dur, n.midi, n.vel)).collect::<Vec<_>>().join(",")))
            .collect();
        fs::write(path, format!("[{}]", js.join(","))).map_err(|e| format!("{}: {}", path, e))?;
    }

    // ---- SoundFont
    if let Some(path) = a.get("sf2") {
        let data = fs::read(path).map_err(|e| format!("{}: {}", path, e))?;
        let mut bank = sf2::Sf2Bank::parse(&data)?;
        if bank.presets.is_empty() {
            return Err("SF2: no presets".into());
        }
        if bank.name.is_empty() {
            bank.name = path.rsplit(['/', '\\']).next().unwrap_or(path).to_string();
        }
        status(&format!("{}: {} · {} {}", i18n::msg(&lang, "sf2"), bank.name, bank.presets.len(), i18n::msg(&lang, "preset")));
        st.sf2 = Some(std::sync::Arc::new(bank));
        if a.flag("sf2-all") {
            st.sf2_apply_all();
        }
    } else if a.flag("sf2-all") {
        return Err("--sf2-all требует --sf2 FILE".into());
    }

    // ---- импортированные сэмплы как инструменты
    let sample_root = a.num("sample-root")?.unwrap_or(60.0) as i32;
    for path in a.all("sample") {
        let (pcm, sr) = wav::read_wav(path)?;
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
        let mut im = ImpSample::new(name, pcm, sr as f64);
        im.root = sample_root;
        im.pitched = !a.flag("sample-unpitched");
        st.imps.push(std::sync::Arc::new(im));
    }

    // ---- источники дорожек, громкость, mute/solo
    for spec in a.all("track") {
        let (role, src) = spec.split_once('=').ok_or_else(|| format!("--track ROLE=SRC, получено '{}'", spec))?;
        let ti = Studio::track_index(role).ok_or_else(|| format!("неизвестная дорожка '{}'", role))?;
        st.tracks[ti].source = if let Some(n) = src.strip_prefix("sf2:") {
            let n: usize = n.parse().map_err(|_| format!("sf2:N — N число, получено '{}'", n))?;
            match &st.sf2 {
                Some(b) if n < b.presets.len() => Source::Sf2(n),
                Some(_) => return Err(format!("в SF2 нет пресета #{}", n)),
                None => return Err("sf2:N требует --sf2 FILE".into()),
            }
        } else if let Some(n) = src.strip_prefix("imp:") {
            let n: usize = n.parse().map_err(|_| format!("imp:N — N число, получено '{}'", n))?;
            if n >= st.imps.len() {
                return Err(format!("нет сэмпла #{} (--sample FILE)", n));
            }
            Source::Imp(n)
        } else {
            let ok = if st.tracks[ti].role == "drums" {
                src == "kit" || bank::drum_index(src).is_some()
            } else {
                bank::timbre_by_id(src).is_some()
            };
            if !ok {
                return Err(format!("тембр '{}' недоступен для дорожки '{}'", src, role));
            }
            Source::Builtin(src.to_string())
        };
        st.tracks[ti].mute = false;
    }
    for spec in a.all("gain") {
        let (role, v) = spec.split_once('=').ok_or("--gain ROLE=0..1")?;
        let ti = Studio::track_index(role).ok_or_else(|| format!("неизвестная дорожка '{}'", role))?;
        st.tracks[ti].gain = clamp(v.parse::<f64>().map_err(|_| "--gain ROLE=число")?, 0.0, 1.0);
    }
    for (opt, f) in [("mute", 0), ("unmute", 1), ("solo", 2)] {
        for list in a.all(opt) {
            for role in list.split(',') {
                let ti = Studio::track_index(role).ok_or_else(|| format!("неизвестная дорожка '{}'", role))?;
                match f {
                    0 => st.tracks[ti].mute = true,
                    1 => st.tracks[ti].mute = false,
                    _ => st.tracks[ti].solo = true,
                }
            }
        }
    }

    // ---- аудио → мелодия
    st.quality = match a.get("quality").unwrap_or("balanced") {
        "fast" => Quality::Fast,
        "accurate" => Quality::Accurate,
        "balanced" => Quality::Balanced,
        q => return Err(format!("--quality fast|balanced|accurate, получено '{}'", q)),
    };
    {
        let c = &mut st.cv;
        match a.get("cv-mode").unwrap_or("mono") {
            "mono" => c.chord = false,
            "chord" => c.chord = true,
            m => return Err(format!("--cv-mode mono|chord, получено '{}'", m)),
        }
        if let Some(v) = a.num("cv-grid")? { c.grid = v; }
        if let Some(v) = a.num("cv-sens")? { c.sens = clamp(v, 0.0, 100.0); }
        if let Some(v) = a.num("cv-min")? { c.min_ms = v; }
        if let Some(v) = a.num("cv-scale")? { c.scale = v != 0.0; }
        if let Some(v) = a.num("cv-oct")? { c.oct = v as i32; }
        if let Some(v) = a.num("cv-tr")? { c.tr = v as i32; }
        if let Some(v) = a.num("cv-dens")? { c.dens = clamp(v, 0.0, 200.0); }
        if let Some(v) = a.num("cv-len")? { c.len = clamp(v, 1.0, 600.0); }
        if let Some(v) = a.num("cv-target")? { c.target = v as i32; }
        match a.get("cv-tempo").unwrap_or("song") {
            "song" => c.auto_tempo = false,
            "auto" => c.auto_tempo = true,
            t => return Err(format!("--cv-tempo song|auto, получено '{}'", t)),
        }
        match a.get("cv-range").unwrap_or("wide") {
            r @ ("wide" | "bass" | "mid") => c.range = r.to_string(),
            r => return Err(format!("--cv-range wide|bass|mid, получено '{}'", r)),
        }
    }
    for path in a.all("audio") {
        let (pcm, sr) = wav::read_wav(path)?;
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path).to_string();
        status(&format!("{}: {}", i18n::msg(&lang, "analyze"), name));
        let mut last = -1i32;
        let (n, stats) = st.convert_audio(&name, &pcm, sr as f64, &mut |p| {
            let pc = (p * 100.0) as i32;
            if pc / 10 != last / 10 {
                last = pc;
                eprint!("\r  {:>3}%", pc);
                let _ = std::io::stderr().flush();
            }
        });
        eprintln!();
        status(&format!(
            "{}: {} {}{} · {} {}%",
            name,
            n,
            i18n::msg(&lang, "notes"),
            if stats.detected > 0.0 { format!(" · {} ≈ {} BPM", i18n::msg(&lang, "detected"), stats.detected) } else { String::new() },
            i18n::msg(&lang, "voiced"),
            if stats.frames > 0 { (100.0 * stats.voiced as f64 / stats.frames as f64).round() as i64 } else { 0 }
        ));
    }

    // ---- экспорт
    let dir = a.get("out-dir").unwrap_or(".");
    fs::create_dir_all(dir).map_err(|e| format!("{}: {}", dir, e))?;
    let path = |name: &str| format!("{}/{}", dir.trim_end_matches('/'), name);
    let (want_wav, want_midi, want_json) = (a.get("wav"), a.get("midi"), a.get("json"));
    let default_wav = want_wav.is_none() && want_midi.is_none() && want_json.is_none();

    let musd = format!("{}", st.mus.style);
    let kn = NOTE[st.mus.key];
    let total_notes: usize = (0..st.tracks.len()).map(|i| st.track_notes(i).len()).sum();
    status(&format!(
        "{} · {} {} · {} BPM · {} {}",
        i18n::style_name(&lang, STYLES.iter().position(|s| s.id == musd).unwrap_or(0)),
        kn,
        i18n::mode_name(&lang, st.mus.mode),
        st.mus.bpm,
        total_notes,
        i18n::msg(&lang, "notes")
    ));

    if want_wav.is_some() || default_wav {
        let sr = a.num("sr")?.unwrap_or(44100.0) as u32;
        let tail = a.num("tail")?.unwrap_or(2.0);
        let ch = a.num("channels")?.unwrap_or(2.0) as usize;
        if ch != 1 && ch != 2 {
            return Err("--channels 1|2".into());
        }
        let name = match want_wav {
            Some(w) if w != "true" => w.to_string(),
            _ => path(&format!("sf2lab-{}-seed{}.wav", st.mus.style, st.mus.seed)),
        };
        status(&format!("{} {}", i18n::msg(&lang, "render"), fmt_time(st.song.l * st.spb() + tail)));
        let pcm = st.render(sr, tail, ch, &mut |_| {});
        let bytes = wav::encode_wav(&pcm, sr, ch as u16);
        fs::write(&name, &bytes).map_err(|e| format!("{}: {}", name, e))?;
        status(&format!("{} · {:.2} MB · {}", name, bytes.len() as f64 / 1048576.0, i18n::msg(&lang, "saved")));
    }
    if let Some(m) = want_midi {
        let name = if m != "true" { m.to_string() } else { path(&format!("sf2lab-seed{}.mid", st.mus.seed)) };
        let bytes = export::midi_bytes(&st);
        fs::write(&name, &bytes).map_err(|e| format!("{}: {}", name, e))?;
        status(&format!("{} · {} B · {}", name, bytes.len(), i18n::msg(&lang, "saved")));
    }
    if let Some(j) = want_json {
        let name = if j != "true" { j.to_string() } else { path("sf2lab-project.json") };
        fs::write(&name, export::project_json(&st, &lang)).map_err(|e| format!("{}: {}", name, e))?;
        status(&format!("{} · {}", name, i18n::msg(&lang, "saved")));
    }
    Ok(())
}

fn cmd_sf2_info(a: &Args) -> Result<(), String> {
    let path = a.pos.first().ok_or("sf2-info FILE.sf2")?;
    let data = fs::read(path).map_err(|e| format!("{}: {}", path, e))?;
    let b = sf2::Sf2Bank::parse(&data)?;
    println!("{} · {} presets · {} instruments · {} samples · {} PCM frames", b.name, b.presets.len(), b.instruments.len(), b.samples.len(), b.pcm.len());
    println!("{:>4}  {:>4}:{:<3}  {:<24} regions", "idx", "bank", "pr", "name");
    for (i, p) in b.presets.iter().enumerate() {
        println!("{:>4}  {:>4}:{:<3}  {:<24} {}", i, p.bank, p.preset, p.name, b.regions(i).len());
    }
    Ok(())
}

fn cmd_demo(a: &Args) -> Result<(), String> {
    let path = a.pos.first().map(|s| s.as_str()).unwrap_or("sf2lab-demo.sf2");
    let data = sf2::build_demo_sf2();
    fs::write(path, &data).map_err(|e| format!("{}: {}", path, e))?;
    // проверка: тот же парсер должен прочитать то, что мы записали
    let b = sf2::Sf2Bank::parse(&data)?;
    println!("{} · {:.1} KB · {} presets", path, data.len() as f64 / 1024.0, b.presets.len());
    Ok(())
}

fn cmd_list(a: &Args) {
    let lang = a.get("lang").unwrap_or("ru");
    println!("styles:");
    for (i, s) in STYLES.iter().enumerate() {
        println!("  {:<8} {:<14} {} · {}–{} BPM", s.id, i18n::style_name(lang, i), i18n::mode_name(lang, s.modes[0]), s.bpm.0, s.bpm.1);
    }
    println!("modes:");
    for i in 0..MODES.len() {
        println!("  {}  {}", i, i18n::mode_name(lang, i));
    }
    println!("progressions:");
    for (i, p) in PROGN.iter().enumerate() {
        println!("  {}  {}", i, p);
    }
    println!("timbres (bass/pad/arp/lead/melody):");
    for (i, t) in bank::TIMBRES.iter().enumerate() {
        println!("  {:<8} {}", t.id, i18n::timbre_name(lang, i));
    }
    println!("drums (drums track; 'kit' = all):");
    for (i, d) in bank::DRUMS.iter().enumerate() {
        println!("  {:<8} {}", d.0, i18n::drum_name(lang, i));
    }
    println!("tracks:");
    for (i, r) in ROLES.iter().enumerate() {
        println!("  {:<8} {}", r, i18n::track_name(lang, i));
    }
    println!("languages: {}", i18n::LANGS.iter().map(|l| format!("{} ({})", l.0, l.1)).collect::<Vec<_>>().join(", "));
}

const HELP: &str = concat!("\
SF2 LAB · Studio ", env!("CARGO_PKG_VERSION"), " (Rust)

  sf2lab render [опции]     сгенерировать музыку и сохранить WAV (по умолчанию), MIDI, JSON
  sf2lab sf2-info FILE      список пресетов SoundFont
  sf2lab demo-sf2 [FILE]    записать встроенный демо-SF2
  sf2lab list [--lang xx]   стили, лады, тембры, ударные

Музыка:   --style free|sad|happy|calm|dark|energy|romance|dance|epic|dream
          --seed N --key C|C#|…|0..11 --mode 0..6|major|minor|… --prog 0..9
          --bpm N --swing 0..100 --dens N --hum 0..100 --bars N --vol 0..100 --reverb 0..100
          (--style выбирает лад/темп/прогрессию от сида, затем их можно переопределить)
Дорожки:  --track ROLE=SRC   ROLE: bass pad arp lead drums melody
              SRC: тембр (sub sawb strings choir organ pluck bell epiano brass),
                   ударный (kit kick snare hat clap tom), sf2:N, imp:N
          --gain ROLE=0..1  --mute a,b  --unmute a,b  --solo a,b
SoundFont: --sf2 FILE [--sf2-all]
Сэмплы:   --sample FILE.wav (повторяется; imp:0, imp:1, …) [--sample-root 60] [--sample-unpitched]
Аудио→мелодия: --audio FILE.wav (повторяется)
          --cv-mode mono|chord --cv-grid 0.25 --cv-sens 60 --cv-min 90 --cv-scale 1
          --cv-oct 0 --cv-tr 0 --cv-dens 100 --cv-tempo song|auto --cv-range wide|bass|mid
          --cv-target 0..5|-1 --cv-len 40 --quality fast|balanced|accurate
Экспорт:  --wav [FILE] --midi [FILE] --json [FILE] --out-dir DIR
          --sr 44100 --tail 2 --channels 1|2     --lang ru|en|uk|es|de|zh
");

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let cmd = argv.first().map(|s| s.as_str()).unwrap_or("help");
    let a = Args::parse(if argv.is_empty() { &[] } else { &argv[1..] });
    let res = match cmd {
        "render" => cmd_render(&a),
        "sf2-info" => cmd_sf2_info(&a),
        "demo-sf2" => cmd_demo(&a),
        "list" => {
            cmd_list(&a);
            Ok(())
        }
        "help" | "--help" | "-h" => {
            print!("{}", HELP);
            Ok(())
        }
        other => Err(format!("неизвестная команда '{}'; sf2lab help", other)),
    };
    if let Err(e) = res {
        eprintln!("ошибка: {}", e);
        std::process::exit(1);
    }
}
