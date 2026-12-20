//! SF2 LAB · Studio — оконная версия (egui): генератор, пианоролл, SF2, аудио → мелодия, экспорт.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[path = "studio/audio.rs"]
mod audio;
#[path = "studio/settings.rs"]
mod settings;
#[path = "studio/text.rs"]
mod text;

use audio::Engine;
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use sf2lab::pitch::{PitchStats, Quality};
use sf2lab::sf2::{self, Sf2Bank};
use sf2lab::studio::*;
use sf2lab::theory::ROLES;
use sf2lab::theory::*;
use sf2lab::util::*;
use sf2lab::{bank, export, i18n, wav};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use settings::{Pal, Settings};
use text::tr;

const LANG_CODES: [&str; 6] = ["ru", "en", "uk", "es", "de", "zh"];

enum Msg {
    Rendered { pcm: Vec<f32>, song_frames: usize, spb: f64, sr: u32 },
    Converted { name: String, notes: Vec<Note>, stats: PitchStats },
    Sf2(Result<Sf2Bank, String>),
    Status(String),
}

#[derive(PartialEq, Eq, PartialOrd, Ord, Clone, Copy)]
enum Change {
    None,
    Dirty,
    Rebuild,
    Reroll,
}

#[derive(Clone, Copy, PartialEq)]
enum Purpose {
    OpenSf2,
    OpenWav,
    OpenProject,
    SaveWav,
    SaveMidi,
    SaveProject,
    SaveStems,
}

struct AudioDoc {
    name: String,
    pcm: Arc<Vec<f32>>,
    sr: f64,
    peaks: Vec<(f32, f32)>,
}

struct App {
    ctx: egui::Context,
    st: Studio,
    li: usize,
    engine: Engine,
    tx: mpsc::Sender<Msg>,
    rx: mpsc::Receiver<Msg>,
    dirty_at: Option<Instant>,
    rendering: bool,
    buf_spb: f64,
    song_frames: usize,
    overview: Vec<(f32, f32)>,
    zoom: f32,
    follow: bool,
    roll_off: f32,
    roll_vw: f32,
    sel_track: usize,
    status: String,
    vu: f32,
    audio: Option<AudioDoc>,
    conv_busy: bool,
    conv_progress: Arc<AtomicU32>,
    path_modal: Option<(Purpose, String)>,
    edit: bool,
    snap: f64,
    new_len: f64,
    undo: Vec<TrackSnapshot>,
    redo: Vec<TrackSnapshot>,
    set: Settings,
    saved: Settings,
    save_at: Option<Instant>,
    settings_open: bool,
    settings_tab: u8,
    devices: Vec<String>,
}

// ---------------------------------------------------------------- вспомогательное

fn peaks_of(pcm: &[f32], ch: usize, frames: usize, n: usize) -> Vec<(f32, f32)> {
    let frames = frames.min(pcm.len() / ch);
    if frames == 0 {
        return vec![(0.0, 0.0); n];
    }
    (0..n)
        .map(|i| {
            let a = i * frames / n;
            let b = ((i + 1) * frames / n).max(a + 1).min(frames);
            let (mut mn, mut mx) = (0f32, 0f32);
            for f in a..b {
                let v = if ch == 2 { (pcm[f * 2] + pcm[f * 2 + 1]) * 0.5 } else { pcm[f] };
                mn = mn.min(v);
                mx = mx.max(v);
            }
            (mn, mx)
        })
        .collect()
}

fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let cands = [
        "C:\\Windows\\Fonts\\msyh.ttc",
        "C:\\Windows\\Fonts\\msyh.ttf",
        "C:\\Windows\\Fonts\\simhei.ttf",
        "C:\\Windows\\Fonts\\simsun.ttc",
        "/System/Library/Fonts/PingFang.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
    ];
    for p in cands {
        if let Ok(b) = std::fs::read(p) {
            fonts.font_data.insert("cjk".into(), egui::FontData::from_owned(b));
            for fam in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                fonts.families.entry(fam).or_default().push("cjk".into());
            }
            break;
        }
    }
    ctx.set_fonts(fonts);
}

fn fresh_seed() -> u32 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| (d.subsec_nanos() ^ (d.as_secs() as u32).wrapping_mul(2654435761)) % 1_000_000).unwrap_or(1)
}

fn native_dialog(p: Purpose, default_name: &str) -> Option<PathBuf> {
    let d = rfd::FileDialog::new().set_file_name(default_name);
    match p {
        Purpose::OpenSf2 => d.add_filter("SoundFont", &["sf2"]).pick_file(),
        Purpose::OpenWav => d.add_filter("WAV", &["wav"]).pick_file(),
        Purpose::OpenProject => d.add_filter("JSON", &["json"]).pick_file(),
        Purpose::SaveWav => d.add_filter("WAV", &["wav"]).save_file(),
        Purpose::SaveMidi => d.add_filter("MIDI", &["mid"]).save_file(),
        Purpose::SaveProject => d.add_filter("JSON", &["json"]).save_file(),
        Purpose::SaveStems => d.add_filter("WAV", &["wav"]).save_file(),
    }
}

// ---------------------------------------------------------------- приложение

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> App {
        setup_fonts(&cc.egui_ctx);
        let set = Settings::load();
        settings::apply(&cc.egui_ctx, &set);
        let (tx, rx) = mpsc::channel();
        let mut mus = Mus::default();
        mus.apply_style("calm");
        let st = Studio::new(mus);
        let engine = Engine::new(&set.device);
        let spb = st.spb();
        let mut app = App {
            ctx: cc.egui_ctx.clone(),
            st,
            li: set.lang,
            engine,
            tx,
            rx,
            dirty_at: None,
            rendering: false,
            buf_spb: spb,
            song_frames: 0,
            overview: vec![],
            zoom: set.zoom,
            follow: set.follow,
            roll_off: 0.0,
            roll_vw: 800.0,
            sel_track: 3,
            status: String::new(),
            vu: 0.0,
            audio: None,
            conv_busy: false,
            conv_progress: Arc::new(AtomicU32::new(0)),
            path_modal: None,
            edit: false,
            snap: 0.25,
            new_len: 0.25,
            undo: Vec::new(),
            redo: Vec::new(),
            saved: set.clone(),
            set,
            save_at: None,
            settings_open: false,
            settings_tab: 0,
            devices: Vec::new(),
        };
        if !app.engine.ok {
            app.status = format!("{} ({})", tr(app.li, "no_audio"), app.engine.error);
        } else {
            app.status = tr(app.li, "drop").to_string();
        }
        app.spawn_render();
        // файлы из командной строки / «перетащить на exe»
        for a in std::env::args().skip(1) {
            let p = PathBuf::from(&a);
            match p.extension().and_then(|e| e.to_str()).map(|e| e.to_lowercase()).as_deref() {
                Some("sf2") => app.handle_path(Purpose::OpenSf2, p),
                Some("wav") => app.handle_path(Purpose::OpenWav, p),
                Some("json") => app.handle_path(Purpose::OpenProject, p),
                _ => {}
            }
        }
        app
    }

    fn pal(&self) -> Pal {
        settings::pal(self.set.theme)
    }

    /// Синхронизировать поля с настройками и сохранить на диск с задержкой.
    fn sync_settings(&mut self) {
        self.set.lang = self.li;
        self.set.zoom = self.zoom;
        self.set.follow = self.follow;
        if self.set != self.saved && self.save_at.is_none() {
            self.save_at = Some(Instant::now());
        }
        if let Some(t) = self.save_at {
            if t.elapsed() > Duration::from_millis(600) {
                let _ = self.set.save();
                self.saved = self.set.clone();
                self.save_at = None;
            } else {
                self.ctx.request_repaint_after(Duration::from_millis(200));
            }
        }
    }

    fn switch_device(&mut self) {
        self.engine.shared.playing.store(false, Relaxed);
        self.engine = Engine::new(&self.set.device);
        self.engine.shared.looped.store(self.st.mus.looped, Relaxed);
        self.song_frames = 0;
        self.buf_spb = self.st.spb();
        self.spawn_render_or_queue();
        if !self.engine.ok {
            self.status = format!("{} ({})", self.t("no_audio"), self.engine.error);
        }
    }

    fn push_undo(&mut self, ti: usize) {
        let s = self.st.snapshot(ti);
        self.undo.push(s);
        if self.undo.len() > 200 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    fn do_undo(&mut self) {
        if let Some(s) = self.undo.pop() {
            let cur = self.st.snapshot(s.ti);
            self.redo.push(cur);
            self.st.restore(&s);
            self.mark_dirty();
        }
    }

    fn do_redo(&mut self) {
        if let Some(s) = self.redo.pop() {
            let cur = self.st.snapshot(s.ti);
            self.undo.push(cur);
            self.st.restore(&s);
            self.mark_dirty();
        }
    }

    fn edit_add(&mut self, ti: usize, beat: f64, midi: u8) {
        self.push_undo(ti);
        let n = Note { beat: round4(beat), dur: self.new_len, midi, vel: if ti == 4 { 100 } else { 96 } };
        if self.st.add_note(ti, n) {
            self.mark_dirty();
        } else {
            self.undo.pop();
        }
    }

    fn edit_remove(&mut self, ti: usize, idx: usize) {
        self.push_undo(ti);
        if self.st.remove_note(ti, idx) {
            self.mark_dirty();
        } else {
            self.undo.pop();
        }
    }

    fn spawn_render_or_queue(&mut self) {
        if self.rendering {
            self.mark_dirty();
        } else {
            self.spawn_render();
        }
    }

    fn t(&self, k: &str) -> &'static str {
        tr(self.li, k)
    }
    fn lang(&self) -> &'static str {
        LANG_CODES[self.li]
    }

    fn mark_dirty(&mut self) {
        if self.dirty_at.is_none() {
            self.dirty_at = Some(Instant::now());
        }
    }

    fn apply_change(&mut self, ch: Change) {
        match ch {
            Change::None => return,
            Change::Dirty => {}
            Change::Rebuild => self.st.rebuild(false),
            Change::Reroll => self.st.rebuild(true),
        }
        self.mark_dirty();
    }

    fn spawn_render(&mut self) {
        self.rendering = true;
        self.dirty_at = None;
        let st = self.st.clone();
        let sr = self.engine.sr;
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let spb = st.spb();
            let song_frames = (st.song.l * spb * sr as f64).round() as usize;
            let pcm = st.render(sr, 1.0, 2, &mut |_| {});
            let _ = tx.send(Msg::Rendered { pcm, song_frames, spb, sr });
            ctx.request_repaint();
        });
    }

    fn poll(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Rendered { pcm, song_frames, spb, sr: rsr } => {
                    if rsr != self.engine.sr {
                        // устройство сменилось, пока шёл рендер — результат устарел
                        self.rendering = false;
                        self.mark_dirty();
                        continue;
                    }
                    let sh = &self.engine.shared;
                    let sr = self.engine.sr as f64;
                    let beat = sh.pos.load(Relaxed) as f64 / sr / self.buf_spb;
                    let frames = pcm.len() / 2;
                    self.song_frames = song_frames.min(frames);
                    self.overview = peaks_of(&pcm, 2, self.song_frames, 1600);
                    let newpos = ((beat * spb * sr) as usize).min(self.song_frames.saturating_sub(1));
                    if let Ok(mut b) = sh.buf.lock() {
                        *b = Arc::new(pcm);
                    }
                    sh.loop_frames.store(self.song_frames, Relaxed);
                    sh.pos.store(newpos, Relaxed);
                    self.buf_spb = spb;
                    self.rendering = false;
                }
                Msg::Converted { name, notes, stats } => {
                    self.conv_busy = false;
                    let n = notes.len();
                    self.st.apply_converted(&name, notes, &stats);
                    let l = self.lang();
                    self.status = format!(
                        "{}: {} {}{} · {} {}%",
                        name,
                        n,
                        i18n::msg(l, "notes"),
                        if stats.detected > 0.0 { format!(" · {} ≈ {} BPM", i18n::msg(l, "detected"), stats.detected) } else { String::new() },
                        i18n::msg(l, "voiced"),
                        if stats.frames > 0 { (100.0 * stats.voiced as f64 / stats.frames as f64).round() as i64 } else { 0 }
                    );
                    self.mark_dirty();
                }
                Msg::Sf2(r) => match r {
                    Ok(b) => {
                        self.set_sf2(b);
                    }
                    Err(e) => self.status = format!("SF2: {}", e),
                },
                Msg::Status(s) => self.status = s,
            }
        }
        if let Some(t) = self.dirty_at {
            if !self.rendering {
                if t.elapsed() > Duration::from_millis(self.set.debounce_ms as u64) {
                    self.spawn_render();
                } else {
                    self.ctx.request_repaint_after(Duration::from_millis(60));
                }
            }
        }
    }

    fn set_sf2(&mut self, b: Sf2Bank) {
        let l = self.lang();
        self.status = format!("{}: {} · {} {}", i18n::msg(l, "sf2"), b.name, b.presets.len(), i18n::msg(l, "preset"));
        self.st.sf2 = Some(Arc::new(b));
        self.st.sf2_apply_all();
        self.mark_dirty();
    }

    fn seek_beat(&mut self, beat: f64) {
        let sr = self.engine.sr as f64;
        let f = (beat.max(0.0) * self.buf_spb * sr) as usize;
        self.engine.shared.pos.store(f.min(self.song_frames.saturating_sub(1)), Relaxed);
    }

    fn toggle_play(&mut self) {
        if !self.engine.ok {
            self.status = format!("{} ({})", self.t("no_audio"), self.engine.error);
            return;
        }
        let sh = &self.engine.shared;
        if sh.playing.load(Relaxed) {
            sh.playing.store(false, Relaxed);
        } else {
            if sh.pos.load(Relaxed) + 1 >= self.song_frames {
                sh.pos.store(0, Relaxed);
            }
            sh.playing.store(true, Relaxed);
        }
    }

    fn stop(&mut self) {
        self.engine.shared.playing.store(false, Relaxed);
        self.engine.shared.pos.store(0, Relaxed);
        self.roll_off = 0.0;
    }

    // ----------------------------------------------------------- файлы

    fn default_name(&self, p: Purpose) -> String {
        let ext = match p {
            Purpose::SaveWav | Purpose::SaveStems => "wav",
            Purpose::SaveMidi => "mid",
            _ => "json",
        };
        format!("sf2lab-{}-seed{}.{}", self.st.mus.style, self.st.mus.seed, ext)
    }

    fn ask(&mut self, p: Purpose) {
        #[cfg(any(windows, target_os = "macos"))]
        {
            let name = self.default_name(p);
            if let Some(path) = native_dialog(p, &name) {
                self.handle_path(p, path);
            }
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            let def = match p {
                Purpose::SaveWav | Purpose::SaveMidi | Purpose::SaveProject | Purpose::SaveStems => self.default_name(p),
                _ => String::new(),
            };
            self.path_modal = Some((p, def));
        }
    }

    fn handle_path(&mut self, p: Purpose, path: PathBuf) {
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        let pstr = path.to_string_lossy().to_string();
        let l = self.lang();
        match p {
            Purpose::OpenSf2 => {
                self.status = format!("{} …", pstr);
                std::thread::spawn(move || {
                    let r = std::fs::read(&path).map_err(|e| e.to_string()).and_then(|d| Sf2Bank::parse(&d)).map(|mut b| {
                        if b.name.is_empty() {
                            b.name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                        }
                        b
                    });
                    let _ = tx.send(Msg::Sf2(r));
                    ctx.request_repaint();
                });
            }
            Purpose::OpenWav => match wav::read_wav(&pstr) {
                Ok((pcm, sr)) => {
                    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    let peaks = peaks_of(&pcm, 1, pcm.len(), 900);
                    self.status = format!("{} · {:.1} s · {} Hz", name, pcm.len() as f64 / sr as f64, sr);
                    self.audio = Some(AudioDoc { name, pcm: Arc::new(pcm), sr: sr as f64, peaks });
                }
                Err(e) => self.status = e,
            },
            Purpose::OpenProject => match std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|t| export::apply_project_json(&mut self.st, &t)) {
                Ok(()) => {
                    self.status = format!("{} · OK", pstr);
                    self.mark_dirty();
                }
                Err(e) => self.status = e,
            },
            Purpose::SaveProject => {
                self.status = match std::fs::write(&path, export::project_json(&self.st, l)) {
                    Ok(_) => format!("{} · {}", pstr, i18n::msg(l, "saved")),
                    Err(e) => e.to_string(),
                };
            }
            Purpose::SaveMidi => {
                self.status = match std::fs::write(&path, export::midi_bytes(&self.st)) {
                    Ok(_) => format!("{} · {}", pstr, i18n::msg(l, "saved")),
                    Err(e) => e.to_string(),
                };
            }
            Purpose::SaveStems => {
                self.status = format!("{} {}", i18n::msg(l, "render"), pstr);
                let st = self.st.clone();
                let (esr, etail, ech) = (self.set.export_sr, self.set.export_tail as f64, self.set.export_ch as usize);
                std::thread::spawn(move || {
                    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "sf2lab".into());
                    let dir = path.parent().map(|d| d.to_path_buf()).unwrap_or_default();
                    let mut done = 0usize;
                    let mut last = String::new();
                    for ti in 0..ROLES.len() {
                        if st.track_notes(ti).is_empty() {
                            continue;
                        }
                        let mut one = st.clone();
                        for (i, t) in one.tracks.iter_mut().enumerate() {
                            t.solo = i == ti;
                            if i == ti {
                                t.mute = false;
                            }
                        }
                        let pcm = one.render(esr, etail, ech, &mut |_| {});
                        let file = dir.join(format!("{}-{}.wav", stem, ROLES[ti]));
                        if std::fs::write(&file, wav::encode_wav(&pcm, esr, ech as u16)).is_ok() {
                            done += 1;
                            last = file.to_string_lossy().to_string();
                        }
                    }
                    let _ = tx.send(Msg::Status(format!("{} × WAV · {} · {}", done, last, i18n::msg(l, "saved"))));
                    ctx.request_repaint();
                });
            }
            Purpose::SaveWav => {
                self.status = format!("{} {}", i18n::msg(l, "render"), pstr);
                let st = self.st.clone();
                let (esr, etail, ech) = (self.set.export_sr, self.set.export_tail as f64, self.set.export_ch as usize);
                std::thread::spawn(move || {
                    let pcm = st.render(esr, etail, ech, &mut |_| {});
                    let bytes = wav::encode_wav(&pcm, esr, ech as u16);
                    let msg = match std::fs::write(&path, &bytes) {
                        Ok(_) => format!("{} · {:.2} MB · {}", pstr, bytes.len() as f64 / 1048576.0, i18n::msg(l, "saved")),
                        Err(e) => e.to_string(),
                    };
                    let _ = tx.send(Msg::Status(msg));
                    ctx.request_repaint();
                });
            }
        }
    }

    fn start_convert(&mut self) {
        let Some(doc) = &self.audio else { return };
        self.conv_busy = true;
        self.conv_progress.store(0, Relaxed);
        let st = self.st.clone();
        let pcm = doc.pcm.clone();
        let (sr, name) = (doc.sr, doc.name.clone());
        let prog = self.conv_progress.clone();
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let (notes, stats) = st.analyze_audio(&pcm, sr, &mut |p| {
                prog.store((p * 1000.0) as u32, Relaxed);
                ctx.request_repaint();
            });
            let _ = tx.send(Msg::Converted { name, notes, stats });
            ctx.request_repaint();
        });
    }

    // ----------------------------------------------------------- UI: части

    fn transport(&mut self, ui: &mut egui::Ui) {
        let pal = self.pal();
        ui.horizontal(|ui| {
            let sh = self.engine.shared.clone();
            let playing = sh.playing.load(Relaxed);
            let label = if playing { format!("⏸  {}", self.t("pause")) } else { format!("▶  {}", self.t("play")) };
            if ui.add_sized([110.0, 32.0], egui::Button::new(RichText::new(label).size(16.0)).fill(if playing { pal.btn_play } else { self.set.accent() })).clicked() {
                self.toggle_play();
            }
            if ui.add_sized([36.0, 32.0], egui::Button::new(RichText::new("⏹").size(16.0))).on_hover_text(self.t("stop")).clicked() {
                self.stop();
            }
            ui.checkbox(&mut self.st.mus.looped, tr(self.li, "loop"));
            ui.checkbox(&mut self.follow, tr(self.li, "follow"));
            ui.separator();
            let sr = self.engine.sr as f64;
            let secs = sh.pos.load(Relaxed) as f64 / sr;
            let total = self.song_frames as f64 / sr;
            let beat = secs / self.buf_spb;
            ui.label(RichText::new(format!("{} / {}", fmt_time(secs), fmt_time(total))).monospace().size(16.0));
            ui.label(RichText::new(format!("{}:{}", (beat / 4.0).floor() as i32 + 1, (beat % 4.0).floor() as i32 + 1)).monospace().weak());
            ui.separator();
            // VU
            let pk = f32::from_bits(sh.peak.swap(0, Relaxed));
            self.vu = pk.max(self.vu * 0.86);
            let (r, p) = ui.allocate_painter(Vec2::new(110.0, 12.0), Sense::hover());
            p.rect_filled(r.rect, 3.0, pal.well);
            let w = (self.vu.min(1.0).sqrt()) * r.rect.width();
            let col = if self.vu > 0.9 { Color32::from_rgb(239, 68, 68) } else if self.vu > 0.6 { Color32::from_rgb(250, 204, 21) } else { Color32::from_rgb(52, 211, 153) };
            p.rect_filled(Rect::from_min_size(r.rect.min, Vec2::new(w, r.rect.height())), 3.0, col);
            if self.rendering {
                ui.add(egui::Spinner::new().size(16.0));
                ui.weak(self.t("rendering"));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_sized([34.0, 30.0], egui::Button::new(RichText::new("⚙").size(17.0))).on_hover_text(tr(self.li, "set_title")).clicked() {
                    self.settings_open = !self.settings_open;
                }
                if ui.selectable_label(self.set.show_right, RichText::new("⏵").size(17.0)).on_hover_text(tr(self.li, "toggle_right")).clicked() {
                    self.set.show_right = !self.set.show_right;
                }
                if ui.selectable_label(self.set.show_left, RichText::new("⏴").size(17.0)).on_hover_text(tr(self.li, "toggle_left")).clicked() {
                    self.set.show_left = !self.set.show_left;
                }
            });
        });
    }

    fn params(&mut self, ui: &mut egui::Ui) -> Change {
        let mut ch = Change::None;
        let l = self.lang();
        let li = self.li;
        ui.add_space(4.0);
        ui.heading(self.t("music"));
        ui.label(RichText::new(self.t("style")).weak());
        ui.horizontal_wrapped(|ui| {
            for (i, s) in STYLES.iter().enumerate() {
                if ui.selectable_label(self.st.mus.style == s.id, i18n::style_name(l, i)).clicked() {
                    self.st.mus.apply_style(s.id);
                    ch = ch.max(Change::Reroll);
                }
            }
        });
        if ui.button(format!("✨ {}", tr(li, "surprise"))).clicked() {
            let mut rng = Rng::new(fresh_seed());
            let id = STYLES[(rng.next() * STYLES.len() as f64) as usize % STYLES.len()].id;
            self.st.mus.seed = fresh_seed();
            self.st.mus.apply_style(id);
            self.st.mus.key = (rng.next() * 12.0) as usize % 12;
            ch = ch.max(Change::Reroll);
        }
        ui.add_space(4.0);
        egui::Grid::new("pgrid").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label(tr(li, "seed"));
            ui.horizontal(|ui| {
                if ui.add(egui::DragValue::new(&mut self.st.mus.seed).speed(1.0)).changed() {
                    ch = ch.max(Change::Reroll);
                }
                if ui.button("🎲").on_hover_text(tr(li, "new_seed")).clicked() {
                    self.st.mus.seed = fresh_seed();
                    ch = ch.max(Change::Reroll);
                }
            });
            ui.end_row();
            ui.label(tr(li, "key"));
            egui::ComboBox::from_id_salt("key").selected_text(NOTE[self.st.mus.key]).show_ui(ui, |ui| {
                for (i, n) in NOTE.iter().enumerate() {
                    if ui.selectable_value(&mut self.st.mus.key, i, *n).clicked() {
                        ch = ch.max(Change::Rebuild);
                    }
                }
            });
            ui.end_row();
            ui.label(tr(li, "mode"));
            egui::ComboBox::from_id_salt("mode").selected_text(i18n::mode_name(l, self.st.mus.mode)).show_ui(ui, |ui| {
                for i in 0..MODES.len() {
                    if ui.selectable_value(&mut self.st.mus.mode, i, i18n::mode_name(l, i)).clicked() {
                        ch = ch.max(Change::Rebuild);
                    }
                }
            });
            ui.end_row();
            ui.label(tr(li, "prog"));
            egui::ComboBox::from_id_salt("prog").selected_text(PROGN[self.st.mus.prog]).show_ui(ui, |ui| {
                for (i, n) in PROGN.iter().enumerate() {
                    if ui.selectable_value(&mut self.st.mus.prog, i, *n).clicked() {
                        ch = ch.max(Change::Rebuild);
                    }
                }
            });
            ui.end_row();
        });
        ui.add_space(4.0);
        let mut sl = |ui: &mut egui::Ui, v: &mut f64, r: std::ops::RangeInclusive<f64>, k: &str, c: Change| {
            if ui.add(egui::Slider::new(v, r).fixed_decimals(0).text(tr(li, k))).changed() {
                ch = ch.max(c);
            }
        };
        sl(ui, &mut self.st.mus.bpm, 40.0..=240.0, "bpm", Change::Dirty);
        sl(ui, &mut self.st.mus.swing, 0.0..=100.0, "swing", Change::Rebuild);
        sl(ui, &mut self.st.mus.dens, 0.0..=200.0, "dens", Change::Rebuild);
        sl(ui, &mut self.st.mus.hum, 0.0..=100.0, "hum", Change::Rebuild);
        sl(ui, &mut self.st.mus.vol, 0.0..=100.0, "vol", Change::Dirty);
        sl(ui, &mut self.st.mus.reverb, 0.0..=100.0, "reverb", Change::Dirty);
        if ui.add(egui::Slider::new(&mut self.st.mus.bars, 4..=128).text(tr(li, "bars"))).changed() {
            ch = ch.max(Change::Rebuild);
        }
        ui.add_space(8.0);
        ui.separator();
        ui.heading(self.t("sf2"));
        let name = self.st.sf2.as_ref().map(|b| format!("{} · {}", b.name, b.presets.len()));
        ui.label(name.unwrap_or_else(|| self.t("sf2_none").to_string()));
        ui.horizontal_wrapped(|ui| {
            if ui.button(tr(li, "sf2_load")).clicked() {
                self.ask(Purpose::OpenSf2);
            }
            if ui.button(tr(li, "sf2_demo")).clicked() {
                if let Ok(b) = Sf2Bank::parse(&sf2::build_demo_sf2()) {
                    self.set_sf2(b);
                }
            }
            if self.st.sf2.is_some() && ui.button(tr(li, "sf2_all")).clicked() {
                self.st.sf2_apply_all();
                ch = ch.max(Change::Dirty);
            }
        });
        ui.add_space(8.0);
        ui.separator();
        ui.heading(self.t("export"));
        ui.horizontal_wrapped(|ui| {
            if ui.button(tr(li, "wav")).clicked() {
                self.ask(Purpose::SaveWav);
            }
            if ui.button(tr(li, "midi")).clicked() {
                self.ask(Purpose::SaveMidi);
            }
            if ui.button(tr(li, "stems")).clicked() {
                self.ask(Purpose::SaveStems);
            }
        });
        ui.horizontal_wrapped(|ui| {
            if ui.button(tr(li, "proj_save")).clicked() {
                self.ask(Purpose::SaveProject);
            }
            if ui.button(tr(li, "proj_load")).clicked() {
                self.ask(Purpose::OpenProject);
            }
        });
        ui.add_space(8.0);
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(self.t("lang"));
            egui::ComboBox::from_id_salt("lang").selected_text(i18n::LANGS[self.li].1).show_ui(ui, |ui| {
                for (i, lg) in i18n::LANGS.iter().enumerate() {
                    ui.selectable_value(&mut self.li, i, lg.1);
                }
            });
        });
        ch
    }

    fn settings_ui(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        let li = self.li;
        let mut open = true;
        let mut look = false;
        let mut dev_changed = false;
        egui::Window::new(tr(li, "set_title")).open(&mut open).default_width(470.0).default_pos([420.0, 80.0]).resizable(true).show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (i, k) in ["set_view", "set_roll", "set_audio", "set_keys", "set_about"].iter().enumerate() {
                    ui.selectable_value(&mut self.settings_tab, i as u8, tr(li, k));
                }
            });
            ui.separator();
            match self.settings_tab {
                0 => {
                    egui::Grid::new("set_view").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
                        ui.label(tr(li, "theme"));
                        ui.horizontal(|ui| {
                            for (i, k) in ["theme0", "theme1", "theme2"].iter().enumerate() {
                                if ui.selectable_value(&mut self.set.theme, i as u8, tr(li, k)).clicked() {
                                    look = true;
                                }
                            }
                        });
                        ui.end_row();
                        ui.label(tr(li, "accent"));
                        ui.horizontal(|ui| {
                            if ui.color_edit_button_srgb(&mut self.set.accent).changed() {
                                look = true;
                            }
                            if ui.small_button(tr(li, "reset")).clicked() {
                                self.set.accent = settings::DEF_ACCENT;
                                look = true;
                            }
                        });
                        ui.end_row();
                        ui.label(tr(li, "ui_scale"));
                        let r = ui.add(egui::Slider::new(&mut self.set.ui_scale, 0.75..=1.75).fixed_decimals(2));
                        if r.drag_stopped() || (r.changed() && !r.dragged()) {
                            look = true;
                        }
                        ui.end_row();
                        ui.label(tr(li, "font_scale"));
                        let r = ui.add(egui::Slider::new(&mut self.set.font_scale, 0.8..=1.6).fixed_decimals(2));
                        if r.drag_stopped() || (r.changed() && !r.dragged()) {
                            look = true;
                        }
                        ui.end_row();
                        ui.label(tr(li, "lang"));
                        egui::ComboBox::from_id_salt("set_lang").selected_text(i18n::LANGS[self.li].1).show_ui(ui, |ui| {
                            for (i, lg) in i18n::LANGS.iter().enumerate() {
                                ui.selectable_value(&mut self.li, i, lg.1);
                            }
                        });
                        ui.end_row();
                    });
                    ui.add_space(6.0);
                    ui.label(RichText::new(tr(li, "panels")).strong());
                    ui.checkbox(&mut self.set.show_left, tr(li, "p_left"));
                    ui.checkbox(&mut self.set.show_right, tr(li, "p_right"));
                    ui.checkbox(&mut self.set.show_tracks, tr(li, "p_tracks"));
                    ui.checkbox(&mut self.set.show_overview, tr(li, "p_over"));
                    ui.add_space(6.0);
                    if ui.button(tr(li, "reset")).clicked() {
                        let d = Settings::default();
                        self.set.theme = d.theme;
                        self.set.accent = d.accent;
                        self.set.ui_scale = d.ui_scale;
                        self.set.font_scale = d.font_scale;
                        self.set.show_left = true;
                        self.set.show_right = true;
                        self.set.show_tracks = true;
                        self.set.show_overview = true;
                        look = true;
                    }
                }
                1 => {
                    ui.checkbox(&mut self.follow, tr(li, "follow"));
                    ui.checkbox(&mut self.set.vel_shade, tr(li, "vel_shade"));
                    ui.checkbox(&mut self.set.show_drums, tr(li, "p_drums"));
                    ui.checkbox(&mut self.set.show_gutter, tr(li, "p_gutter"));
                    ui.add(egui::Slider::new(&mut self.set.note_round, 0.0..=8.0).fixed_decimals(1).text(tr(li, "note_round")));
                    ui.add_space(8.0);
                    ui.label(RichText::new(tr(li, "colors")).strong());
                    egui::Grid::new("set_colors").num_columns(2).spacing([14.0, 6.0]).show(ui, |ui| {
                        for i in 0..6 {
                            ui.label(i18n::track_name(LANG_CODES[li], i));
                            ui.color_edit_button_srgb(&mut self.set.track_colors[i]);
                            ui.end_row();
                        }
                    });
                    if ui.button(tr(li, "reset")).clicked() {
                        self.set.track_colors = settings::DEF_TRACK_COLORS;
                    }
                }
                2 => {
                    if self.devices.is_empty() {
                        self.devices = audio::device_names();
                    }
                    egui::Grid::new("set_audio").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
                        ui.label(tr(li, "device"));
                        let cur = if self.set.device.is_empty() { tr(li, "dev_default").to_string() } else { self.set.device.clone() };
                        egui::ComboBox::from_id_salt("set_dev").width(260.0).selected_text(cur).show_ui(ui, |ui| {
                            if ui.selectable_label(self.set.device.is_empty(), tr(li, "dev_default")).clicked() {
                                self.set.device.clear();
                                dev_changed = true;
                            }
                            for d in self.devices.clone() {
                                if ui.selectable_label(self.set.device == d, &d).clicked() {
                                    self.set.device = d;
                                    dev_changed = true;
                                }
                            }
                        });
                        ui.end_row();
                        ui.label(tr(li, "exp_sr"));
                        egui::ComboBox::from_id_salt("set_sr").selected_text(self.set.export_sr.to_string()).show_ui(ui, |ui| {
                            for sr in [22050u32, 44100, 48000, 96000] {
                                ui.selectable_value(&mut self.set.export_sr, sr, sr.to_string());
                            }
                        });
                        ui.end_row();
                        ui.label(tr(li, "exp_ch"));
                        ui.horizontal(|ui| {
                            ui.selectable_value(&mut self.set.export_ch, 1, tr(li, "ch1"));
                            ui.selectable_value(&mut self.set.export_ch, 2, tr(li, "ch2"));
                        });
                        ui.end_row();
                        ui.label(tr(li, "exp_tail"));
                        ui.add(egui::DragValue::new(&mut self.set.export_tail).range(0.0..=10.0).speed(0.1).fixed_decimals(1));
                        ui.end_row();
                        ui.label(tr(li, "delay"));
                        ui.add(egui::DragValue::new(&mut self.set.debounce_ms).range(0..=2000).speed(10));
                        ui.end_row();
                    });
                }
                3 => {
                    for k in ["hk_play", "hk_home", "hk_loop", "hk_follow", "hk_edit", "hk_undo", "hk_save", "hk_export", "hk_settings", "hk_esc"] {
                        ui.label(tr(li, k));
                    }
                }
                _ => {
                    ui.heading(concat!("SF2 LAB · Studio ", env!("CARGO_PKG_VERSION")));
                    ui.add_space(4.0);
                    ui.label(tr(li, "auto_save"));
                    if let Some(p) = Settings::config_path() {
                        ui.label(RichText::new(tr(li, "cfg_file")).strong());
                        ui.label(RichText::new(p.to_string_lossy()).monospace().weak());
                    }
                    ui.add_space(8.0);
                    if ui.button(tr(li, "reset_all")).clicked() {
                        let keep_lang = self.li;
                        self.set = Settings::default();
                        self.set.lang = keep_lang;
                        self.zoom = self.set.zoom;
                        self.follow = self.set.follow;
                        look = true;
                        dev_changed = true;
                    }
                }
            }
        });
        if look {
            settings::apply(ctx, &self.set);
        }
        if dev_changed {
            self.switch_device();
        }
        self.settings_open = open;
    }

    fn source_options(&self, role: &str) -> Vec<(String, Source)> {
        let l = self.lang();
        let mut v = Vec::new();
        if role == "drums" {
            v.push((self.t("kit").to_string(), Source::Builtin("kit".into())));
            for (i, d) in bank::DRUMS.iter().enumerate() {
                v.push((i18n::drum_name(l, i).to_string(), Source::Builtin(d.0.to_string())));
            }
        } else {
            for (i, t) in bank::TIMBRES.iter().enumerate() {
                v.push((i18n::timbre_name(l, i).to_string(), Source::Builtin(t.id.to_string())));
            }
        }
        if let Some(b) = &self.st.sf2 {
            for (i, p) in b.presets.iter().enumerate() {
                v.push((format!("SF2 {:03}:{:03}  {}", p.bank, p.preset, p.name), Source::Sf2(i)));
            }
        }
        for (i, s) in self.st.imps.iter().enumerate() {
            v.push((format!("♪ {}", s.name), Source::Imp(i)));
        }
        v
    }

    fn tracks_ui(&mut self, ui: &mut egui::Ui) -> Change {
        let pal = self.pal();
        let mut ch = Change::None;
        let l = self.lang();
        egui::Grid::new("tracks").num_columns(7).spacing([10.0, 6.0]).striped(true).show(ui, |ui| {
            for i in 0..self.st.tracks.len() {
                let role = self.st.tracks[i].role;
                let (r, p) = ui.allocate_painter(Vec2::new(10.0, 18.0), Sense::hover());
                p.rect_filled(r.rect, 3.0, self.set.tcol(i));
                if ui.selectable_label(self.sel_track == i, RichText::new(i18n::track_name(l, i)).strong()).clicked() {
                    self.sel_track = i;
                }
                let opts = self.source_options(role);
                let cur = self.st.tracks[i].source.clone();
                let cur_label = opts.iter().find(|o| o.1 == cur).map(|o| o.0.clone()).unwrap_or_else(|| "—".into());
                egui::ComboBox::from_id_salt(("src", i)).width(210.0).selected_text(cur_label).show_ui(ui, |ui| {
                    for (lbl, s) in &opts {
                        if ui.selectable_label(cur == *s, lbl).clicked() {
                            self.st.tracks[i].source = s.clone();
                            if i == 5 {
                                self.st.tracks[i].mute = false;
                            }
                            ch = ch.max(Change::Dirty);
                        }
                    }
                });
                if ui.add(egui::Slider::new(&mut self.st.tracks[i].gain, 0.0..=1.0).show_value(false)).changed() {
                    ch = ch.max(Change::Dirty);
                }
                let m = self.st.tracks[i].mute;
                if ui.add(egui::Button::new(RichText::new("M").strong()).fill(if m { Color32::from_rgb(190, 60, 60) } else { pal.btn })).clicked() {
                    self.st.tracks[i].mute = !m;
                    ch = ch.max(Change::Dirty);
                }
                let s = self.st.tracks[i].solo;
                if ui.add(egui::Button::new(RichText::new("S").strong()).fill(if s { Color32::from_rgb(200, 150, 30) } else { pal.btn })).clicked() {
                    self.st.tracks[i].solo = !s;
                    ch = ch.max(Change::Dirty);
                }
                let n = self.st.track_notes(i).len();
                ui.horizontal(|ui| {
                    ui.weak(format!("{} {}", n, self.t("notes")));
                    if self.st.tracks[i].over.is_some() && ui.small_button("✖").on_hover_text(tr(self.li, "a_clear")).clicked() {
                        let snap = self.st.snapshot(i);
                        self.undo.push(snap);
                        self.redo.clear();
                        self.st.tracks[i].over = None;
                        self.st.tracks[i].over_src = None;
                        if i == 5 {
                            self.st.tracks[i].mute = true;
                        }
                        ch = ch.max(Change::Dirty);
                    }
                });
                ui.end_row();
            }
        });
        ch
    }

    fn roll_ui(&mut self, ui: &mut egui::Ui, height: f32) {
        let pal = self.pal();
        let l = self.lang();
        let zoom = self.zoom;
        let beats = self.st.song.l as f32;
        let width = beats * zoom + 24.0;
        let (mut lo, mut hi) = (127i32, 0i32);
        for ti in [0usize, 1, 2, 3, 5] {
            for n in self.st.track_notes(ti) {
                lo = lo.min(n.midi as i32);
                hi = hi.max(n.midi as i32);
            }
        }
        if lo > hi {
            lo = 48;
            hi = 72;
        }
        lo = (lo - 2).max(0);
        hi = (hi + 2).min(127);
        while hi - lo < 23 {
            if hi < 127 {
                hi += 1;
            }
            if hi - lo < 23 && lo > 0 {
                lo -= 1;
            }
        }
        let ruler = 22.0;
        let drum_h = if self.set.show_drums { 5.0 * 10.0 + 8.0 } else { 0.0 };
        let nr = self.set.note_round;
        let vel_shade = self.set.vel_shade;
        let show_drums = self.set.show_drums;
        let show_gutter = self.set.show_gutter;
        let pitch_h = (height - ruler - drum_h - 14.0).max(100.0);
        let total_h = ruler + pitch_h + drum_h;
        let sr = self.engine.sr as f64;
        let playing = self.engine.shared.playing.load(Relaxed);
        let play_beat = (self.engine.shared.pos.load(Relaxed) as f64 / sr / self.buf_spb) as f32;
        let mut sa = egui::ScrollArea::horizontal().id_salt("roll").auto_shrink([false, false]).max_height(total_h + 14.0);
        if self.follow && playing {
            let ph = play_beat * zoom;
            if ph > self.roll_off + self.roll_vw * 0.92 || ph < self.roll_off {
                sa = sa.horizontal_scroll_offset((ph - self.roll_vw * 0.08).max(0.0));
            }
        }
        let mut seek: Option<f64> = None;
        let (edit_on, snap, new_len, sel) = (self.edit, self.snap, self.new_len, self.sel_track);
        let mut add_req: Option<(f64, u8)> = None;
        let mut del_req: Option<usize> = None;
        let out = sa.show(ui, |ui| {
            let (resp, painter) = ui.allocate_painter(Vec2::new(width, total_h), Sense::click_and_drag());
            let r = resp.rect;
            let (x0, y_p) = (r.left(), r.top() + ruler);
            let rh = pitch_h / (hi - lo + 1) as f32;
            let ypos = |m: i32| y_p + (hi - m) as f32 * rh;
            painter.rect_filled(r, 0.0, pal.bg);
            for m in lo..=hi {
                let pc = m.rem_euclid(12);
                let rr = Rect::from_min_max(Pos2::new(x0, ypos(m)), Pos2::new(r.right(), ypos(m) + rh));
                if [1, 3, 6, 8, 10].contains(&pc) {
                    painter.rect_filled(rr, 0.0, pal.row_alt);
                }
                if pc == 0 {
                    painter.line_segment([Pos2::new(x0, ypos(m) + rh), Pos2::new(r.right(), ypos(m) + rh)], Stroke::new(1.0_f32, pal.oct));
                }
            }
            // сетка и такты
            let nb = beats as i32;
            for b in 0..=nb {
                let x = x0 + b as f32 * zoom;
                let bar = b % 4 == 0;
                if !bar && zoom < 18.0 {
                    continue;
                }
                painter.line_segment([Pos2::new(x, r.top() + if bar { 0.0 } else { ruler - 6.0 }), Pos2::new(x, r.bottom())], Stroke::new(1.0_f32, if bar { pal.bar } else { pal.beat }));
                if bar && (zoom >= 10.0 || (b / 4) % 4 == 0) {
                    painter.text(Pos2::new(x + 3.0, r.top() + 3.0), Align2::LEFT_TOP, format!("{}", b / 4 + 1), FontId::proportional(11.0), pal.dim);
                }
            }
            painter.rect_filled(Rect::from_min_size(Pos2::new(x0, r.top()), Vec2::new(r.width(), ruler)), 0.0, pal.ruler);
            // дорожка ударных
            let y_d = r.top() + ruler + pitch_h + 4.0;
            if show_drums {
                painter.line_segment([Pos2::new(x0, y_d - 2.0), Pos2::new(r.right(), y_d - 2.0)], Stroke::new(1.0_f32, pal.bar));
            }
            // ноты: сначала несвыбранные, потом выбранная
            let mut order: Vec<usize> = (0..6).filter(|&i| i != self.sel_track).collect();
            order.push(self.sel_track);
            let mut hover: Option<String> = None;
            let mut hover_idx: Option<usize> = None;
            let hp = resp.hover_pos();
            for ti in order {
                if ti == 4 && !show_drums {
                    continue;
                }
                let active = self.st.active_track(ti);
                let base = self.set.tcol(ti);
                for (ni, n) in self.st.track_notes(ti).iter().enumerate() {
                    let x = x0 + n.beat as f32 * zoom;
                    let w = (n.dur as f32 * zoom - 1.0).max(2.0);
                    let (y, h) = if ti == 4 {
                        (y_d + (n.midi.min(4)) as f32 * 10.0, 8.0)
                    } else {
                        (ypos(n.midi as i32) + 1.0, (rh - 2.0).max(2.0))
                    };
                    let a = (if vel_shade { 0.45 + 0.55 * n.vel as f32 / 127.0 } else { 0.9 }) * if active { 1.0 } else { 0.25 };
                    let rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, h));
                    painter.rect_filled(rect, nr, base.gamma_multiply(a));
                    if ti == self.sel_track && active {
                        painter.rect_stroke(rect, nr, Stroke::new(1.0_f32, pal.sel_stroke));
                    }
                    if let Some(p) = hp {
                        if ti == sel && rect.expand(1.0).contains(p) && hover_idx.is_none() {
                            hover_idx = Some(ni);
                        }
                        if rect.expand(1.0).contains(p) && hover.is_none() {
                            let nm = if ti == 4 { i18n::drum_name(l, n.midi.min(4) as usize).to_string() } else { midi_name(n.midi as f64) };
                            hover = Some(format!("{} · {} · v{}", i18n::track_name(l, ti), nm, n.vel));
                        }
                    }
                }
            }
            for (i, d) in (0..5).enumerate().filter(|_| show_drums) {
                painter.text(Pos2::new(ui.clip_rect().left() + 4.0, y_d + i as f32 * 10.0), Align2::LEFT_TOP, i18n::drum_name(l, d), FontId::proportional(8.5), pal.dim);
            }
            // подписи нот у левого края видимой области
            let gx = ui.clip_rect().left();
            for m in (lo..=hi).filter(|_| show_gutter) {
                if m.rem_euclid(12) == 0 {
                    painter.text(Pos2::new(gx + 4.0, ypos(m) + rh * 0.5), Align2::LEFT_CENTER, midi_name(m as f64), FontId::proportional(10.0), pal.dim);
                }
            }
            // плейхед
            let px = x0 + play_beat * zoom;
            painter.line_segment([Pos2::new(px, r.top()), Pos2::new(px, r.bottom())], Stroke::new(1.6_f32, Color32::from_rgb(255, 90, 90)));
            painter.add(egui::Shape::convex_polygon(vec![Pos2::new(px - 5.0, r.top()), Pos2::new(px + 5.0, r.top()), Pos2::new(px, r.top() + 8.0)], Color32::from_rgb(255, 90, 90), Stroke::NONE));
            if (resp.clicked() || resp.dragged()) && resp.interact_pointer_pos().is_some() {
                let p = resp.interact_pointer_pos().unwrap();
                // в режиме правки клик по сетке ставит ноту, перемотка — по линейке сверху
                if !edit_on || p.y < y_p {
                    seek = Some(((p.x - x0) / zoom) as f64);
                }
            }
            if edit_on {
                if let Some(p) = hp {
                    if p.y >= y_p {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
                        let beat = (((p.x - x0) / zoom) as f64 / snap).floor().max(0.0) * snap;
                        let in_pitch = p.y < y_p + pitch_h;
                        let in_drum = show_drums && p.y >= y_d && p.y < y_d + 50.0;
                        let midi: Option<u8> = if sel == 4 {
                            if in_drum { Some((((p.y - y_d) / 10.0).floor().clamp(0.0, 4.0)) as u8) } else { None }
                        } else if in_pitch {
                            Some((hi - ((p.y - y_p) / rh).floor() as i32).clamp(0, 127) as u8)
                        } else {
                            None
                        };
                        if let (Some(m), None) = (midi, hover_idx) {
                            let (gy, gh) = if sel == 4 { (y_d + m as f32 * 10.0, 8.0) } else { (ypos(m as i32) + 1.0, (rh - 2.0).max(2.0)) };
                            let gr = Rect::from_min_size(Pos2::new(x0 + beat as f32 * zoom, gy), Vec2::new((new_len as f32 * zoom - 1.0).max(3.0), gh));
                            painter.rect_filled(gr, nr, self.set.tcol(sel).gamma_multiply(0.4));
                            painter.rect_stroke(gr, nr, Stroke::new(1.0_f32, self.set.tcol(sel)));
                            if resp.clicked() {
                                add_req = Some((beat, m));
                            }
                        }
                        if resp.secondary_clicked() {
                            del_req = hover_idx;
                        }
                    }
                }
            }
            if let (Some(txt), Some(p)) = (hover, hp) {
                let galley = painter.layout_no_wrap(txt, FontId::proportional(12.0), pal.tip_fg);
                let rect = Rect::from_min_size(p + Vec2::new(12.0, 12.0), galley.size() + Vec2::new(10.0, 6.0));
                painter.rect_filled(rect, 4.0, pal.tip_bg);
                painter.galley(rect.min + Vec2::new(5.0, 3.0), galley, pal.tip_fg);
            }
        });
        self.roll_off = out.state.offset.x;
        self.roll_vw = out.inner_rect.width();
        if let Some(b) = seek {
            self.seek_beat(b);
        }
        if let Some((b, m)) = add_req {
            self.edit_add(sel, b, m);
        }
        if let Some(i) = del_req {
            self.edit_remove(sel, i);
        }
    }

    fn overview_ui(&mut self, ui: &mut egui::Ui, h: f32) {
        let pal = self.pal();
        let (resp, p) = ui.allocate_painter(Vec2::new(ui.available_width(), h), Sense::click_and_drag());
        let r = resp.rect;
        p.rect_filled(r, 6.0, pal.well);
        let mid = r.center().y;
        let n = self.overview.len().max(1);
        let w = r.width();
        let cols = w as usize;
        for c in 0..cols {
            let i = (c * n / cols.max(1)).min(n - 1);
            if let Some(&(mn, mx)) = self.overview.get(i) {
                let x = r.left() + c as f32 + 0.5;
                let a = (mx.max(-mn)).min(1.0).powf(0.7);
                p.line_segment([Pos2::new(x, mid - mx.min(1.0).powf(0.7) * h * 0.46), Pos2::new(x, mid - mn.max(-1.0).signum().min(0.0) * 0.0 + (-mn).min(1.0).powf(0.7) * h * 0.46)], Stroke::new(1.0_f32, self.set.accent().gamma_multiply(0.35 + 0.65 * a)));
            }
        }
        let frac = if self.song_frames > 0 { self.engine.shared.pos.load(Relaxed) as f32 / self.song_frames as f32 } else { 0.0 };
        let px = r.left() + frac.clamp(0.0, 1.0) * w;
        p.line_segment([Pos2::new(px, r.top()), Pos2::new(px, r.bottom())], Stroke::new(1.6_f32, Color32::from_rgb(255, 90, 90)));
        if (resp.clicked() || resp.dragged()) && resp.interact_pointer_pos().is_some() {
            let x = resp.interact_pointer_pos().unwrap().x;
            let f = ((x - r.left()) / w).clamp(0.0, 1.0) as f64;
            self.seek_beat(f * self.song_frames as f64 / self.engine.sr as f64 / self.buf_spb);
        }
    }

    fn audio_panel(&mut self, ui: &mut egui::Ui) -> Change {
        let pal = self.pal();
        let mut ch = Change::None;
        let li = self.li;
        ui.add_space(4.0);
        ui.heading(tr(li, "audio"));
        if ui.button(tr(li, "a_load")).clicked() {
            self.ask(Purpose::OpenWav);
        }
        if let Some(doc) = &self.audio {
            ui.label(RichText::new(&doc.name).strong());
            let (r, p) = ui.allocate_painter(Vec2::new(ui.available_width(), 64.0), Sense::hover());
            p.rect_filled(r.rect, 6.0, pal.well);
            let dur = doc.pcm.len() as f64 / doc.sr;
            let used = (self.st.cv.len / dur).min(1.0) as f32;
            let n = doc.peaks.len();
            let w = r.rect.width();
            for c in 0..w as usize {
                let i = (c * n / (w as usize).max(1)).min(n - 1);
                let (mn, mx) = doc.peaks[i];
                let x = r.rect.left() + c as f32 + 0.5;
                let inside = (c as f32 / w) <= used;
                let col = if inside { Color32::from_rgb(163, 230, 53) } else { pal.wave_off };
                p.line_segment([Pos2::new(x, r.rect.center().y - mx.min(1.0) * 29.0), Pos2::new(x, r.rect.center().y - mn.max(-1.0) * 29.0)], Stroke::new(1.0_f32, col));
            }
            ui.weak(format!("{:.1} s · {:.0} Hz", dur, doc.sr));
        }
        ui.add_space(4.0);
        let cv = &mut self.st.cv;
        ui.horizontal(|ui| {
            ui.selectable_value(&mut cv.chord, false, tr(li, "a_mono"));
            ui.selectable_value(&mut cv.chord, true, tr(li, "a_chord"));
        });
        egui::Grid::new("cvgrid").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label(tr(li, "a_grid"));
            let glabel = |g: f64| match g {
                x if x == 0.0 => tr(li, "a_free").to_string(),
                x if x == 0.125 => "1/32".into(),
                x if x == 0.25 => "1/16".into(),
                x if x == 0.5 => "1/8".into(),
                x if x == 1.0 => "1/4".into(),
                x => format!("{}", x),
            };
            egui::ComboBox::from_id_salt("grid").selected_text(glabel(cv.grid)).show_ui(ui, |ui| {
                for g in [0.0, 0.125, 0.25, 0.5, 1.0] {
                    ui.selectable_value(&mut cv.grid, g, glabel(g));
                }
            });
            ui.end_row();
            ui.label(tr(li, "a_range"));
            let rl = |r: &str| match r {
                "bass" => tr(li, "r_bass"),
                "mid" => tr(li, "r_mid"),
                _ => tr(li, "r_wide"),
            };
            egui::ComboBox::from_id_salt("range").selected_text(rl(&cv.range)).show_ui(ui, |ui| {
                for r in ["wide", "bass", "mid"] {
                    ui.selectable_value(&mut cv.range, r.to_string(), rl(r));
                }
            });
            ui.end_row();
            ui.label(tr(li, "a_tempo"));
            egui::ComboBox::from_id_salt("tempo").selected_text(if cv.auto_tempo { tr(li, "a_tempo_auto") } else { tr(li, "a_tempo_song") }).show_ui(ui, |ui| {
                ui.selectable_value(&mut cv.auto_tempo, false, tr(li, "a_tempo_song"));
                ui.selectable_value(&mut cv.auto_tempo, true, tr(li, "a_tempo_auto"));
            });
            ui.end_row();
            ui.label(tr(li, "a_quality"));
            let ql = |q: Quality| match q {
                Quality::Fast => tr(li, "q_fast"),
                Quality::Balanced => tr(li, "q_bal"),
                Quality::Accurate => tr(li, "q_acc"),
            };
            egui::ComboBox::from_id_salt("quality").selected_text(ql(self.st.quality)).show_ui(ui, |ui| {
                for q in [Quality::Fast, Quality::Balanced, Quality::Accurate] {
                    ui.selectable_value(&mut self.st.quality, q, ql(q));
                }
            });
            ui.end_row();
            ui.label(tr(li, "a_target"));
            egui::ComboBox::from_id_salt("target").selected_text(i18n::track_name(LANG_CODES[li], cv.target.clamp(0, 5) as usize)).show_ui(ui, |ui| {
                for i in 0..6 {
                    ui.selectable_value(&mut cv.target, i as i32, i18n::track_name(LANG_CODES[li], i));
                }
            });
            ui.end_row();
        });
        ui.add(egui::Slider::new(&mut cv.sens, 0.0..=100.0).fixed_decimals(0).text(tr(li, "a_sens")));
        ui.add(egui::Slider::new(&mut cv.min_ms, 20.0..=400.0).fixed_decimals(0).text(tr(li, "a_min")));
        ui.add(egui::Slider::new(&mut cv.dens, 10.0..=200.0).fixed_decimals(0).text(tr(li, "a_dens")));
        ui.add(egui::Slider::new(&mut cv.len, 5.0..=120.0).fixed_decimals(0).text(tr(li, "a_len")));
        ui.horizontal(|ui| {
            ui.label(tr(li, "a_oct"));
            ui.add(egui::DragValue::new(&mut cv.oct).range(-3..=3));
            ui.label(tr(li, "a_tr"));
            ui.add(egui::DragValue::new(&mut cv.tr).range(-12..=12));
        });
        ui.checkbox(&mut cv.scale, tr(li, "a_scale"));
        ui.add_space(4.0);
        let can = self.audio.is_some() && !self.conv_busy;
        if ui.add_enabled(can, egui::Button::new(RichText::new(tr(li, "a_conv")).strong()).fill(if can { self.set.accent() } else { pal.btn })).clicked() {
            self.start_convert();
        }
        if self.conv_busy {
            ui.add(egui::ProgressBar::new(self.conv_progress.load(Relaxed) as f32 / 1000.0).show_percentage());
        }
        if ui.add_enabled(self.audio.is_some(), egui::Button::new(tr(li, "a_sampler"))).clicked() {
            if let Some(doc) = &self.audio {
                self.st.imps.push(Arc::new(ImpSample::new(&doc.name, doc.pcm.to_vec(), doc.sr)));
                let n = self.st.imps.len() - 1;
                let t = &mut self.st.tracks[self.sel_track];
                t.source = Source::Imp(n);
                t.mute = false;
                ch = ch.max(Change::Dirty);
            }
        }
        if !self.st.imps.is_empty() {
            ui.add_space(6.0);
            ui.separator();
            ui.label(RichText::new(tr(li, "samples")).strong());
            for (i, im) in self.st.imps.iter_mut().enumerate() {
                let m = Arc::make_mut(im);
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("♪{} {}", i, m.name));
                    ui.label(tr(li, "root"));
                    let mut c = ui.add(egui::DragValue::new(&mut m.root).range(0..=127)).changed();
                    c |= ui.checkbox(&mut m.pitched, tr(li, "pitched")).changed();
                    c |= ui.checkbox(&mut m.looped, tr(li, "loop")).changed();
                    if c {
                        ch = ch.max(Change::Dirty);
                    }
                });
            }
        }
        ch
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
        // перетаскивание файлов
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        for f in dropped {
            if let Some(p) = f.path {
                match p.extension().and_then(|e| e.to_str()).map(|e| e.to_lowercase()).as_deref() {
                    Some("sf2") => self.handle_path(Purpose::OpenSf2, p),
                    Some("wav") => self.handle_path(Purpose::OpenWav, p),
                    Some("json") => self.handle_path(Purpose::OpenProject, p),
                    _ => {}
                }
            }
        }
        if !ctx.wants_keyboard_input() {
            if ctx.input(|i| i.key_pressed(egui::Key::Space)) {
                self.toggle_play();
            }
            if ctx.input(|i| i.key_pressed(egui::Key::Home)) {
                self.seek_beat(0.0);
                self.roll_off = 0.0;
            }
            if ctx.input(|i| i.key_pressed(egui::Key::L)) {
                self.st.mus.looped = !self.st.mus.looped;
            }
            if ctx.input(|i| i.key_pressed(egui::Key::F)) {
                self.follow = !self.follow;
            }
            if ctx.input(|i| i.key_pressed(egui::Key::E) && !i.modifiers.command) {
                self.edit = !self.edit;
            }
            if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Z) && !i.modifiers.shift) {
                self.do_undo();
            }
            if ctx.input(|i| i.modifiers.command && (i.key_pressed(egui::Key::Y) || (i.modifiers.shift && i.key_pressed(egui::Key::Z)))) {
                self.do_redo();
            }
            if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::S)) {
                self.ask(Purpose::SaveProject);
            }
            if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::E)) {
                self.ask(Purpose::SaveWav);
            }
        }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Comma)) {
            self.settings_open = !self.settings_open;
        }
        if self.settings_open && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.settings_open = false;
        }
        self.engine.shared.looped.store(self.st.mus.looped, Relaxed);
        let mut ch = Change::None;

        egui::TopBottomPanel::top("transport").show(ctx, |ui| {
            ui.add_space(4.0);
            self.transport(ui);
            ui.add_space(4.0);
        });
        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.weak(&self.status);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.weak(format!("{} · {} Hz", if self.engine.ok { "♪" } else { "✖" }, self.engine.sr));
                });
            });
        });
        if self.set.show_left {
            egui::SidePanel::left("params").default_width(300.0).min_width(240.0).show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ch = ch.max(self.params(ui));
                });
            });
        }
        if self.set.show_right {
            egui::SidePanel::right("audio").default_width(300.0).min_width(240.0).show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ch = ch.max(self.audio_panel(ui));
                });
            });
        }
        egui::CentralPanel::default().show(ctx, |ui| {
            if self.set.show_tracks {
                ui.heading(self.t("tracks"));
                ch = ch.max(self.tracks_ui(ui));
                ui.add_space(6.0);
            }
            ui.horizontal_wrapped(|ui| {
                ui.label(self.t("zoom"));
                ui.add(egui::Slider::new(&mut self.zoom, 6.0..=120.0).show_value(false));
                ui.separator();
                for i in 0..6 {
                    let (r, p) = ui.allocate_painter(Vec2::new(10.0, 10.0), Sense::hover());
                    p.rect_filled(r.rect, 2.0, self.set.tcol(i));
                    ui.weak(i18n::track_name(self.lang(), i));
                }
                ui.separator();
                let li = self.li;
                if ui.selectable_label(self.edit, format!("✏ {}", tr(li, "edit_mode"))).on_hover_text(tr(li, "edit_hint")).clicked() {
                    self.edit = !self.edit;
                }
                if self.edit {
                    let sl = |g: f64| match g {
                        x if x == 0.125 => "1/32",
                        x if x == 0.25 => "1/16",
                        x if x == 0.5 => "1/8",
                        x if x == 1.0 => "1/4",
                        _ => "1/2",
                    };
                    egui::ComboBox::from_id_salt("snap").width(80.0).selected_text(format!("{} {}", tr(li, "snap"), sl(self.snap))).show_ui(ui, |ui| {
                        for g in [0.125, 0.25, 0.5, 1.0] {
                            ui.selectable_value(&mut self.snap, g, sl(g));
                        }
                    });
                    egui::ComboBox::from_id_salt("nlen").width(80.0).selected_text(format!("{} {}", tr(li, "note_len"), sl(self.new_len))).show_ui(ui, |ui| {
                        for g in [0.125, 0.25, 0.5, 1.0, 2.0] {
                            ui.selectable_value(&mut self.new_len, g, sl(g));
                        }
                    });
                }
                if ui.add_enabled(!self.undo.is_empty(), egui::Button::new(tr(li, "undo_s"))).on_hover_text(tr(li, "undo")).clicked() {
                    self.do_undo();
                }
                if ui.add_enabled(!self.redo.is_empty(), egui::Button::new(tr(li, "redo_s"))).on_hover_text(tr(li, "redo")).clicked() {
                    self.do_redo();
                }
            });
            let reserve = if self.set.show_overview { 66.0 } else { 10.0 };
            let h = (ui.available_height() - reserve).max(180.0);
            self.roll_ui(ui, h);
            if self.set.show_overview {
                ui.add_space(4.0);
                self.overview_ui(ui, 56.0);
            }
        });

        if let Some((p, mut txt)) = self.path_modal.take() {
            let default_name = self.default_name(p);
            let mut keep = true;
            let mut done = false;
            egui::Window::new(self.t("path")).collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, Vec2::ZERO).show(ctx, |ui| {
                ui.add(egui::TextEdit::singleline(&mut txt).desired_width(420.0));
                ui.horizontal(|ui| {
                    if ui.button(tr(self.li, "browse")).clicked() {
                        let name = if txt.is_empty() { default_name.clone() } else { txt.clone() };
                        if let Some(path) = native_dialog(p, &name) {
                            txt = path.to_string_lossy().to_string();
                        }
                    }
                    if ui.button(tr(self.li, "ok")).clicked() {
                        done = true;
                        keep = false;
                    }
                    if ui.button(tr(self.li, "cancel")).clicked() {
                        keep = false;
                    }
                });
            });
            if done && !txt.trim().is_empty() {
                self.handle_path(p, PathBuf::from(txt.trim().trim_matches('"')));
            } else if keep {
                self.path_modal = Some((p, txt));
            }
        }

        self.settings_ui(ctx);
        self.sync_settings();
        self.apply_change(ch);
        if self.engine.shared.playing.load(Relaxed) || self.rendering {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
    }
}

fn main() -> eframe::Result<()> {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1360.0, 800.0]).with_min_inner_size([1040.0, 620.0]).with_title(concat!("SF2 LAB · Studio ", env!("CARGO_PKG_VERSION"))).with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native("SF2 LAB · Studio", opts, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}
