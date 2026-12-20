//! Настройки окна: хранятся в JSON-файле, палитры тем, цвета дорожек.

use eframe::egui::{self, Color32};
use serde_json::{json, Value};
use std::path::PathBuf;

pub const DEF_TRACK_COLORS: [[u8; 3]; 6] = [[245, 158, 11], [139, 92, 246], [34, 211, 238], [244, 114, 182], [52, 211, 153], [163, 230, 53]];
pub const DEF_ACCENT: [u8; 3] = [56, 132, 255];

#[derive(Clone, PartialEq)]
pub struct Settings {
    pub lang: usize,
    pub theme: u8, // 0 тёмная, 1 светлая, 2 чёрная (OLED)
    pub accent: [u8; 3],
    pub ui_scale: f32,
    pub font_scale: f32,
    pub track_colors: [[u8; 3]; 6],
    pub show_left: bool,
    pub show_right: bool,
    pub show_tracks: bool,
    pub show_overview: bool,
    pub show_drums: bool,
    pub show_gutter: bool,
    pub vel_shade: bool,
    pub note_round: f32,
    pub zoom: f32,
    pub follow: bool,
    pub debounce_ms: u32,
    pub export_sr: u32,
    pub export_ch: u8,
    pub export_tail: f32,
    pub device: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            lang: 0,
            theme: 0,
            accent: DEF_ACCENT,
            ui_scale: 1.0,
            font_scale: 1.0,
            track_colors: DEF_TRACK_COLORS,
            show_left: true,
            show_right: true,
            show_tracks: true,
            show_overview: true,
            show_drums: true,
            show_gutter: true,
            vel_shade: true,
            note_round: 2.0,
            zoom: 34.0,
            follow: true,
            debounce_ms: 160,
            export_sr: 44100,
            export_ch: 2,
            export_tail: 2.0,
            device: String::new(),
        }
    }
}

fn rgb(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

impl Settings {
    pub fn accent(&self) -> Color32 {
        rgb(self.accent)
    }
    pub fn tcol(&self, i: usize) -> Color32 {
        rgb(self.track_colors[i.min(5)])
    }

    pub fn config_path() -> Option<PathBuf> {
        let dir = if cfg!(windows) {
            PathBuf::from(std::env::var_os("APPDATA")?)
        } else if cfg!(target_os = "macos") {
            PathBuf::from(std::env::var_os("HOME")?).join("Library").join("Application Support")
        } else if let Some(x) = std::env::var_os("XDG_CONFIG_HOME") {
            PathBuf::from(x)
        } else {
            PathBuf::from(std::env::var_os("HOME")?).join(".config")
        };
        Some(dir.join("sf2lab").join("settings.json"))
    }

    pub fn load() -> Settings {
        let mut s = Settings::default();
        let Some(path) = Settings::config_path() else { return s };
        let Ok(text) = std::fs::read_to_string(path) else { return s };
        let Ok(v) = serde_json::from_str::<Value>(&text) else { return s };
        let f = |k: &str, d: f64| v.get(k).and_then(|x| x.as_f64()).unwrap_or(d);
        let b = |k: &str, d: bool| v.get(k).and_then(|x| x.as_bool()).unwrap_or(d);
        let col = |x: Option<&Value>| -> Option<[u8; 3]> {
            let a = x?.as_array()?;
            Some([a.first()?.as_u64()?.min(255) as u8, a.get(1)?.as_u64()?.min(255) as u8, a.get(2)?.as_u64()?.min(255) as u8])
        };
        s.lang = (f("lang", 0.0) as usize).min(5);
        s.theme = (f("theme", 0.0) as u8).min(2);
        s.accent = col(v.get("accent")).unwrap_or(DEF_ACCENT);
        s.ui_scale = (f("ui_scale", 1.0) as f32).clamp(0.75, 1.75);
        s.font_scale = (f("font_scale", 1.0) as f32).clamp(0.8, 1.6);
        if let Some(a) = v.get("track_colors").and_then(|x| x.as_array()) {
            for (i, c) in a.iter().enumerate().take(6) {
                if let Some(c) = col(Some(c)) {
                    s.track_colors[i] = c;
                }
            }
        }
        s.show_left = b("show_left", true);
        s.show_right = b("show_right", true);
        s.show_tracks = b("show_tracks", true);
        s.show_overview = b("show_overview", true);
        s.show_drums = b("show_drums", true);
        s.show_gutter = b("show_gutter", true);
        s.vel_shade = b("vel_shade", true);
        s.note_round = (f("note_round", 2.0) as f32).clamp(0.0, 8.0);
        s.zoom = (f("zoom", 34.0) as f32).clamp(6.0, 120.0);
        s.follow = b("follow", true);
        s.debounce_ms = (f("debounce_ms", 160.0) as u32).clamp(0, 2000);
        s.export_sr = match f("export_sr", 44100.0) as u32 {
            x @ (22050 | 44100 | 48000 | 96000) => x,
            _ => 44100,
        };
        s.export_ch = if f("export_ch", 2.0) as u8 == 1 { 1 } else { 2 };
        s.export_tail = (f("export_tail", 2.0) as f32).clamp(0.0, 10.0);
        s.device = v.get("device").and_then(|x| x.as_str()).unwrap_or("").to_string();
        s
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Settings::config_path().ok_or("нет папки настроек")?;
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let v = json!({
            "lang": self.lang, "theme": self.theme, "accent": self.accent,
            "ui_scale": self.ui_scale, "font_scale": self.font_scale, "track_colors": self.track_colors,
            "show_left": self.show_left, "show_right": self.show_right, "show_tracks": self.show_tracks,
            "show_overview": self.show_overview, "show_drums": self.show_drums, "show_gutter": self.show_gutter,
            "vel_shade": self.vel_shade, "note_round": self.note_round, "zoom": self.zoom, "follow": self.follow,
            "debounce_ms": self.debounce_ms, "export_sr": self.export_sr, "export_ch": self.export_ch,
            "export_tail": self.export_tail, "device": self.device
        });
        std::fs::write(path, serde_json::to_string_pretty(&v).unwrap_or_default()).map_err(|e| e.to_string())
    }
}

/// Палитра элементов, которые рисуются вручную (пианоролл, волны, кнопки).
#[derive(Clone, Copy)]
pub struct Pal {
    pub panel: Color32,
    pub window: Color32,
    pub well: Color32,
    pub faint: Color32,
    pub btn: Color32,
    pub btn_hover: Color32,
    pub btn_play: Color32,
    pub bg: Color32,
    pub row_alt: Color32,
    pub oct: Color32,
    pub bar: Color32,
    pub beat: Color32,
    pub dim: Color32,
    pub ruler: Color32,
    pub tip_bg: Color32,
    pub tip_fg: Color32,
    pub wave_off: Color32,
    pub sel_stroke: Color32,
}

pub fn pal(theme: u8) -> Pal {
    let c = Color32::from_rgb;
    match theme {
        1 => Pal {
            panel: c(238, 240, 245),
            window: c(248, 249, 252),
            well: c(226, 230, 238),
            faint: c(232, 235, 242),
            btn: c(222, 226, 236),
            btn_hover: c(208, 214, 228),
            btn_play: c(200, 208, 228),
            bg: c(247, 248, 251),
            row_alt: c(237, 239, 245),
            oct: c(205, 210, 222),
            bar: c(186, 192, 208),
            beat: c(226, 229, 237),
            dim: Color32::from_gray(100),
            ruler: Color32::from_rgba_unmultiplied(0, 0, 0, 10),
            tip_bg: Color32::from_rgba_unmultiplied(255, 255, 255, 240),
            tip_fg: c(20, 22, 30),
            wave_off: Color32::from_gray(170),
            sel_stroke: Color32::from_rgba_unmultiplied(0, 0, 0, 110),
        },
        2 => Pal {
            panel: c(6, 7, 10),
            window: c(14, 16, 22),
            well: c(0, 0, 0),
            faint: c(11, 12, 16),
            btn: c(26, 29, 38),
            btn_hover: c(40, 44, 58),
            btn_play: c(46, 52, 72),
            bg: c(3, 3, 5),
            row_alt: c(9, 10, 14),
            oct: c(34, 38, 50),
            bar: c(44, 50, 66),
            beat: c(20, 23, 31),
            dim: Color32::from_gray(130),
            ruler: Color32::from_rgba_unmultiplied(255, 255, 255, 6),
            tip_bg: Color32::from_rgba_unmultiplied(10, 12, 18, 240),
            tip_fg: Color32::WHITE,
            wave_off: Color32::from_gray(60),
            sel_stroke: Color32::from_white_alpha(80),
        },
        _ => Pal {
            panel: c(20, 23, 30),
            window: c(26, 30, 39),
            well: c(13, 15, 20),
            faint: c(25, 29, 37),
            btn: c(38, 44, 58),
            btn_hover: c(52, 60, 80),
            btn_play: c(60, 70, 96),
            bg: c(15, 18, 24),
            row_alt: c(20, 24, 32),
            oct: c(40, 46, 60),
            bar: c(52, 60, 78),
            beat: c(30, 35, 46),
            dim: Color32::from_gray(125),
            ruler: Color32::from_rgba_unmultiplied(255, 255, 255, 6),
            tip_bg: Color32::from_rgba_unmultiplied(10, 12, 18, 235),
            tip_fg: Color32::WHITE,
            wave_off: Color32::from_gray(70),
            sel_stroke: Color32::from_white_alpha(70),
        },
    }
}

/// Применить тему, акцент, масштаб и размер шрифта.
pub fn apply(ctx: &egui::Context, s: &Settings) {
    let p = pal(s.theme);
    let mut v = if s.theme == 1 { egui::Visuals::light() } else { egui::Visuals::dark() };
    v.panel_fill = p.panel;
    v.window_fill = p.window;
    v.extreme_bg_color = p.well;
    v.faint_bg_color = p.faint;
    v.selection.bg_fill = s.accent();
    v.selection.stroke = egui::Stroke::new(1.0_f32, Color32::WHITE);
    v.hyperlink_color = s.accent();
    let r = egui::Rounding::same(6.0);
    v.widgets.noninteractive.rounding = r;
    v.widgets.inactive.rounding = r;
    v.widgets.hovered.rounding = r;
    v.widgets.active.rounding = r;
    v.widgets.open.rounding = r;
    v.widgets.inactive.weak_bg_fill = p.btn;
    v.widgets.hovered.weak_bg_fill = p.btn_hover;
    ctx.set_visuals(v);
    ctx.set_zoom_factor(s.ui_scale);
    let scale = s.font_scale;
    ctx.style_mut(|st| {
        st.spacing.item_spacing = egui::Vec2::new(8.0, 6.0);
        st.spacing.button_padding = egui::Vec2::new(10.0, 4.0);
        st.spacing.slider_width = 150.0;
        for (k, f) in egui::Style::default().text_styles {
            st.text_styles.insert(k, egui::FontId::new(f.size * scale, f.family));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_roundtrip_through_json_value() {
        let s = Settings::default();
        assert_eq!(s.tcol(0), Color32::from_rgb(245, 158, 11));
        assert_eq!(s.accent(), Color32::from_rgb(56, 132, 255));
        assert!(s.export_sr == 44100 && s.export_ch == 2);
    }
}
