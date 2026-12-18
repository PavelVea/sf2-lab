//! SF2 LAB · Studio — оконная версия (egui): генератор, пианоролл, SF2, аудио → мелодия, экспорт.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[path = "studio/audio.rs"]
mod audio;
#[path = "studio/text.rs"]
mod text;

use audio::Engine;
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use sf2lab::pitch::{PitchStats, Quality};
use sf2lab::sf2::{self, Sf2Bank};
use sf2lab::studio::*;
use sf2lab::theory::*;
use sf2lab::util::*;
use sf2lab::{bank, export, i18n, wav};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use text::tr;

const TCOL: [Color32; 6] = [
    Color32::from_rgb(245, 158, 11),
    Color32::from_rgb(139, 92, 246),
    Color32::from_rgb(34, 211, 238),
    Color32::from_rgb(244, 114, 182),
    Color32::from_rgb(52, 211, 153),
    Color32::from_rgb(163, 230, 53),
];
const ACCENT: Color32 = Color32::from_rgb(56, 132, 255);
const LANG_CODES: [&str; 6] = ["ru", "en", "uk", "es", "de", "zh"];

enum Msg {
    Rendered { pcm: Vec<f32>, song_frames: usize, spb: f64 },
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

fn setup_style(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = Color32::from_rgb(20, 23, 30);
    v.window_fill = Color32::from_rgb(26, 30, 39);
    v.extreme_bg_color = Color32::from_rgb(13, 15, 20);
    v.faint_bg_color = Color32::from_rgb(25, 29, 37);
    v.selection.bg_fill = ACCENT;
    v.hyperlink_color = ACCENT;
    let r = egui::Rounding::same(6.0);
    v.widgets.noninteractive.rounding = r;
    v.widgets.inactive.rounding = r;
    v.widgets.hovered.rounding = r;
    v.widgets.active.rounding = r;
    v.widgets.open.rounding = r;
    v.widgets.inactive.weak_bg_fill = Color32::from_rgb(38, 44, 58);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(52, 60, 80);
    ctx.set_visuals(v);
    ctx.style_mut(|s| {
        s.spacing.item_spacing = Vec2::new(8.0, 6.0);
        s.spacing.button_padding = Vec2::new(10.0, 4.0);
        s.spacing.slider_width = 150.0;
    });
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
    }
}

// ---------------------------------------------------------------- приложение

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> App {
        setup_fonts(&cc.egui_ctx);
        setup_style(&cc.egui_ctx);
        let (tx, rx) = mpsc::channel();
        let mut mus = Mus::default();
        mus.apply_style("calm");
        let st = Studio::new(mus);
        let engine = Engine::new();
        let spb = st.spb();
        let mut app = App {
            ctx: cc.egui_ctx.clone(),
            st,
            li: 0,
            engine,
            tx,
            rx,
            dirty_at: None,
            rendering: false,
            buf_spb: spb,
            song_frames: 0,
            overview: vec![],
            zoom: 34.0,
            follow: true,
            roll_off: 0.0,
            roll_vw: 800.0,
            sel_track: 3,
            status: String::new(),
            vu: 0.0,
            audio: None,
            conv_busy: false,
            conv_progress: Arc::new(AtomicU32::new(0)),
            path_modal: None,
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
            let _ = tx.send(Msg::Rendered { pcm, song_frames, spb });
            ctx.request_repaint();
        });
    }

    fn poll(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Rendered { pcm, song_frames, spb } => {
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
                if t.elapsed() > Duration::from_millis(160) {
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
            Purpose::SaveWav => "wav",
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
                Purpose::SaveWav | Purpose::SaveMidi | Purpose::SaveProject => self.default_name(p),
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
            Purpose::SaveWav => {
                self.status = format!("{} {}", i18n::msg(l, "render"), pstr);
                let st = self.st.clone();
                std::thread::spawn(move || {
                    let pcm = st.render(44100, 2.0, 2, &mut |_| {});
                    let bytes = wav::encode_wav(&pcm, 44100, 2);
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
        ui.horizontal(|ui| {
            let sh = self.engine.shared.clone();
            let playing = sh.playing.load(Relaxed);
            let label = if playing { format!("⏸  {}", self.t("pause")) } else { format!("▶  {}", self.t("play")) };
            if ui.add_sized([110.0, 32.0], egui::Button::new(RichText::new(label).size(16.0)).fill(if playing { Color32::from_rgb(60, 70, 96) } else { ACCENT })).clicked() {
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
            p.rect_filled(r.rect, 3.0, Color32::from_rgb(13, 15, 20));
            let w = (self.vu.min(1.0).sqrt()) * r.rect.width();
            let col = if self.vu > 0.9 { Color32::from_rgb(239, 68, 68) } else if self.vu > 0.6 { Color32::from_rgb(250, 204, 21) } else { Color32::from_rgb(52, 211, 153) };
            p.rect_filled(Rect::from_min_size(r.rect.min, Vec2::new(w, r.rect.height())), 3.0, col);
            if self.rendering {
                ui.add(egui::Spinner::new().size(16.0));
                ui.weak(self.t("rendering"));
            }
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
        let mut ch = Change::None;
        let l = self.lang();
        egui::Grid::new("tracks").num_columns(7).spacing([10.0, 6.0]).striped(true).show(ui, |ui| {
            for i in 0..self.st.tracks.len() {
                let role = self.st.tracks[i].role;
                let (r, p) = ui.allocate_painter(Vec2::new(10.0, 18.0), Sense::hover());
                p.rect_filled(r.rect, 3.0, TCOL[i]);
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
                if ui.add(egui::Button::new(RichText::new("M").strong()).fill(if m { Color32::from_rgb(190, 60, 60) } else { Color32::from_rgb(38, 44, 58) })).clicked() {
                    self.st.tracks[i].mute = !m;
                    ch = ch.max(Change::Dirty);
                }
                let s = self.st.tracks[i].solo;
                if ui.add(egui::Button::new(RichText::new("S").strong()).fill(if s { Color32::from_rgb(200, 150, 30) } else { Color32::from_rgb(38, 44, 58) })).clicked() {
                    self.st.tracks[i].solo = !s;
                    ch = ch.max(Change::Dirty);
                }
                let n = self.st.track_notes(i).len();
                ui.horizontal(|ui| {
                    ui.weak(format!("{} {}", n, self.t("notes")));
                    if self.st.tracks[i].over.is_some() && ui.small_button("✖").on_hover_text(tr(self.li, "a_clear")).clicked() {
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
        let drum_h = 5.0 * 10.0 + 8.0;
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
        let out = sa.show(ui, |ui| {
            let (resp, painter) = ui.allocate_painter(Vec2::new(width, total_h), Sense::click_and_drag());
            let r = resp.rect;
            let (x0, y_p) = (r.left(), r.top() + ruler);
            let rh = pitch_h / (hi - lo + 1) as f32;
            let ypos = |m: i32| y_p + (hi - m) as f32 * rh;
            painter.rect_filled(r, 0.0, Color32::from_rgb(15, 18, 24));
            for m in lo..=hi {
                let pc = m.rem_euclid(12);
                let rr = Rect::from_min_max(Pos2::new(x0, ypos(m)), Pos2::new(r.right(), ypos(m) + rh));
                if [1, 3, 6, 8, 10].contains(&pc) {
                    painter.rect_filled(rr, 0.0, Color32::from_rgb(20, 24, 32));
                }
                if pc == 0 {
                    painter.line_segment([Pos2::new(x0, ypos(m) + rh), Pos2::new(r.right(), ypos(m) + rh)], Stroke::new(1.0_f32, Color32::from_rgb(40, 46, 60)));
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
                painter.line_segment([Pos2::new(x, r.top() + if bar { 0.0 } else { ruler - 6.0 }), Pos2::new(x, r.bottom())], Stroke::new(1.0_f32, if bar { Color32::from_rgb(52, 60, 78) } else { Color32::from_rgb(30, 35, 46) }));
                if bar && (zoom >= 10.0 || (b / 4) % 4 == 0) {
                    painter.text(Pos2::new(x + 3.0, r.top() + 3.0), Align2::LEFT_TOP, format!("{}", b / 4 + 1), FontId::proportional(11.0), Color32::from_gray(140));
                }
            }
            painter.rect_filled(Rect::from_min_size(Pos2::new(x0, r.top()), Vec2::new(r.width(), ruler)), 0.0, Color32::from_rgba_unmultiplied(255, 255, 255, 6));
            // дорожка ударных
            let y_d = r.top() + ruler + pitch_h + 4.0;
            painter.line_segment([Pos2::new(x0, y_d - 2.0), Pos2::new(r.right(), y_d - 2.0)], Stroke::new(1.0_f32, Color32::from_rgb(52, 60, 78)));
            // ноты: сначала несвыбранные, потом выбранная
            let mut order: Vec<usize> = (0..6).filter(|&i| i != self.sel_track).collect();
            order.push(self.sel_track);
            let mut hover: Option<String> = None;
            let hp = resp.hover_pos();
            for ti in order {
                let active = self.st.active_track(ti);
                let base = TCOL[ti];
                for n in self.st.track_notes(ti) {
                    let x = x0 + n.beat as f32 * zoom;
                    let w = (n.dur as f32 * zoom - 1.0).max(2.0);
                    let (y, h) = if ti == 4 {
                        (y_d + (n.midi.min(4)) as f32 * 10.0, 8.0)
                    } else {
                        (ypos(n.midi as i32) + 1.0, (rh - 2.0).max(2.0))
                    };
                    let a = (0.45 + 0.55 * n.vel as f32 / 127.0) * if active { 1.0 } else { 0.25 };
                    let rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, h));
                    painter.rect_filled(rect, 2.0, base.gamma_multiply(a));
                    if ti == self.sel_track && active {
                        painter.rect_stroke(rect, 2.0, Stroke::new(1.0_f32, Color32::from_white_alpha(70)));
                    }
                    if let Some(p) = hp {
                        if rect.expand(1.0).contains(p) && hover.is_none() {
                            let nm = if ti == 4 { i18n::drum_name(l, n.midi.min(4) as usize).to_string() } else { midi_name(n.midi as f64) };
                            hover = Some(format!("{} · {} · v{}", i18n::track_name(l, ti), nm, n.vel));
                        }
                    }
                }
            }
            for (i, d) in (0..5).enumerate() {
                painter.text(Pos2::new(ui.clip_rect().left() + 4.0, y_d + i as f32 * 10.0), Align2::LEFT_TOP, i18n::drum_name(l, d), FontId::proportional(8.5), Color32::from_gray(110));
            }
            // подписи нот у левого края видимой области
            let gx = ui.clip_rect().left();
            for m in lo..=hi {
                if m.rem_euclid(12) == 0 {
                    painter.text(Pos2::new(gx + 4.0, ypos(m) + rh * 0.5), Align2::LEFT_CENTER, midi_name(m as f64), FontId::proportional(10.0), Color32::from_gray(120));
                }
            }
            // плейхед
            let px = x0 + play_beat * zoom;
            painter.line_segment([Pos2::new(px, r.top()), Pos2::new(px, r.bottom())], Stroke::new(1.6_f32, Color32::from_rgb(255, 90, 90)));
            painter.add(egui::Shape::convex_polygon(vec![Pos2::new(px - 5.0, r.top()), Pos2::new(px + 5.0, r.top()), Pos2::new(px, r.top() + 8.0)], Color32::from_rgb(255, 90, 90), Stroke::NONE));
            if (resp.clicked() || resp.dragged()) && resp.interact_pointer_pos().is_some() {
                let p = resp.interact_pointer_pos().unwrap();
                seek = Some(((p.x - x0) / zoom) as f64);
            }
            if let (Some(txt), Some(p)) = (hover, hp) {
                let galley = painter.layout_no_wrap(txt, FontId::proportional(12.0), Color32::WHITE);
                let rect = Rect::from_min_size(p + Vec2::new(12.0, 12.0), galley.size() + Vec2::new(10.0, 6.0));
                painter.rect_filled(rect, 4.0, Color32::from_rgba_unmultiplied(10, 12, 18, 235));
                painter.galley(rect.min + Vec2::new(5.0, 3.0), galley, Color32::WHITE);
            }
        });
        self.roll_off = out.state.offset.x;
        self.roll_vw = out.inner_rect.width();
        if let Some(b) = seek {
            self.seek_beat(b);
        }
    }

    fn overview_ui(&mut self, ui: &mut egui::Ui, h: f32) {
        let (resp, p) = ui.allocate_painter(Vec2::new(ui.available_width(), h), Sense::click_and_drag());
        let r = resp.rect;
        p.rect_filled(r, 6.0, Color32::from_rgb(13, 15, 20));
        let mid = r.center().y;
        let n = self.overview.len().max(1);
        let w = r.width();
        let cols = w as usize;
        for c in 0..cols {
            let i = (c * n / cols.max(1)).min(n - 1);
            if let Some(&(mn, mx)) = self.overview.get(i) {
                let x = r.left() + c as f32 + 0.5;
                let a = (mx.max(-mn)).min(1.0).powf(0.7);
                p.line_segment([Pos2::new(x, mid - mx.min(1.0).powf(0.7) * h * 0.46), Pos2::new(x, mid - mn.max(-1.0).signum().min(0.0) * 0.0 + (-mn).min(1.0).powf(0.7) * h * 0.46)], Stroke::new(1.0_f32, ACCENT.gamma_multiply(0.35 + 0.65 * a)));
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
            p.rect_filled(r.rect, 6.0, Color32::from_rgb(13, 15, 20));
            let dur = doc.pcm.len() as f64 / doc.sr;
            let used = (self.st.cv.len / dur).min(1.0) as f32;
            let n = doc.peaks.len();
            let w = r.rect.width();
            for c in 0..w as usize {
                let i = (c * n / (w as usize).max(1)).min(n - 1);
                let (mn, mx) = doc.peaks[i];
                let x = r.rect.left() + c as f32 + 0.5;
                let inside = (c as f32 / w) <= used;
                let col = if inside { Color32::from_rgb(163, 230, 53) } else { Color32::from_gray(70) };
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
        if ui.add_enabled(can, egui::Button::new(RichText::new(tr(li, "a_conv")).strong()).fill(if can { ACCENT } else { Color32::from_rgb(38, 44, 58) })).clicked() {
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
        if !ctx.wants_keyboard_input() && ctx.input(|i| i.key_pressed(egui::Key::Space)) {
            self.toggle_play();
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
        egui::SidePanel::left("params").default_width(300.0).min_width(260.0).show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ch = ch.max(self.params(ui));
            });
        });
        egui::SidePanel::right("audio").default_width(300.0).min_width(260.0).show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ch = ch.max(self.audio_panel(ui));
            });
        });
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading(self.t("tracks"));
            ch = ch.max(self.tracks_ui(ui));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(self.t("zoom"));
                ui.add(egui::Slider::new(&mut self.zoom, 6.0..=120.0).show_value(false));
                ui.separator();
                for i in 0..6 {
                    let (r, p) = ui.allocate_painter(Vec2::new(10.0, 10.0), Sense::hover());
                    p.rect_filled(r.rect, 2.0, TCOL[i]);
                    ui.weak(i18n::track_name(self.lang(), i));
                }
            });
            let h = (ui.available_height() - 66.0).max(180.0);
            self.roll_ui(ui, h);
            ui.add_space(4.0);
            self.overview_ui(ui, 56.0);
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
