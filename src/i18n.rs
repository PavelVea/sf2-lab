//! Мультиязычность: ru / en / uk / es / de / zh — названия стилей, ладов, тембров,
//! ударных, дорожек и сообщения CLI.

pub const LANGS: [(&str, &str); 6] =
    [("ru", "Русский"), ("en", "English"), ("uk", "Українська"), ("es", "Español"), ("de", "Deutsch"), ("zh", "中文")];

pub fn lang_idx(code: &str) -> usize {
    LANGS.iter().position(|l| l.0 == code).unwrap_or(0)
}

// порядок: free sad happy calm dark energy romance dance epic dream
const STYLES: [[&str; 10]; 6] = [
    ["Свободно", "Грустная", "Весёлая", "Спокойная", "Мрачная", "Энергия", "Романтика", "Танцы", "Эпичная", "Мечты"],
    ["Free", "Sad", "Happy", "Calm", "Dark", "Energy", "Romance", "Dance", "Epic", "Dreamy"],
    ["Вільно", "Сумна", "Весела", "Спокійна", "Похмура", "Енергія", "Романтика", "Танці", "Епічна", "Мрії"],
    ["Libre", "Triste", "Alegre", "Calma", "Oscura", "Energía", "Romance", "Baile", "Épica", "Ensueño"],
    ["Frei", "Traurig", "Fröhlich", "Ruhig", "Düster", "Energie", "Romantik", "Tanz", "Episch", "Verträumt"],
    ["自由", "忧伤", "欢快", "平静", "阴暗", "活力", "浪漫", "舞曲", "史诗", "梦幻"],
];

const MODES: [[&str; 7]; 6] = [
    ["мажор", "минор", "дорийский", "миксолидийский", "фригийский", "гарм. минор", "лидийский"],
    ["major", "minor", "dorian", "mixolydian", "phrygian", "harm. minor", "lydian"],
    ["мажор", "мінор", "дорійський", "міксолідійський", "фригійський", "гарм. мінор", "лідійський"],
    ["mayor", "menor", "dórico", "mixolidio", "frigio", "menor arm.", "lidio"],
    ["Dur", "Moll", "Dorisch", "Mixolydisch", "Phrygisch", "Harm. Moll", "Lydisch"],
    ["大调", "小调", "多利亚", "混合利底亚", "弗里几亚", "和声小调", "利底亚"],
];

// порядок: sub sawb strings choir organ pluck bell epiano brass
const TIMBRES: [[&str; 9]; 6] = [
    ["Суб-бас", "Пила-бас", "Струнные", "Хор", "Орган", "Щипок", "Колокол", "Электропиано", "Брасс"],
    ["Sub bass", "Saw bass", "Strings", "Choir", "Organ", "Pluck", "Bell", "E-piano", "Brass"],
    ["Саб-бас", "Пила-бас", "Струнні", "Хор", "Орган", "Щипок", "Дзвін", "Електропіано", "Брас"],
    ["Sub bajo", "Bajo sierra", "Cuerdas", "Coro", "Órgano", "Punteo", "Campana", "Piano eléc.", "Metales"],
    ["Sub-Bass", "Säge-Bass", "Streicher", "Chor", "Orgel", "Zupfen", "Glocke", "E-Piano", "Bläser"],
    ["超低贝斯", "锯齿贝斯", "弦乐", "人声合唱", "风琴", "拨弦", "铃声", "电钢琴", "铜管"],
];

// порядок: kick snare hat clap tom
const DRUMS: [[&str; 5]; 6] = [
    ["Кик", "Снейр", "Хэт", "Клэп", "Том"],
    ["Kick", "Snare", "Hat", "Clap", "Tom"],
    ["Кік", "Снейр", "Хет", "Клеп", "Том"],
    ["Bombo", "Caja", "Hi-hat", "Palmas", "Tom"],
    ["Kick", "Snare", "Hi-Hat", "Clap", "Tom"],
    ["底鼓", "军鼓", "踩镲", "拍手", "嗵鼓"],
];

// порядок: bass pad arp lead drums melody
const TRACKS: [[&str; 6]; 6] = [
    ["Бас", "Пэд", "Арп", "Мелодия", "Ударные", "Из аудио"],
    ["Bass", "Pad", "Arp", "Lead", "Drums", "From audio"],
    ["Бас", "Пед", "Арп", "Мелодія", "Ударні", "З аудіо"],
    ["Bajo", "Pad", "Arp", "Melodía", "Batería", "Desde audio"],
    ["Bass", "Pad", "Arp", "Melodie", "Drums", "Aus Audio"],
    ["贝斯", "铺底", "琶音", "主旋律", "鼓组", "来自音频"],
];

pub fn style_name(lang: &str, i: usize) -> &'static str {
    STYLES[lang_idx(lang)][i]
}
pub fn mode_name(lang: &str, i: usize) -> &'static str {
    MODES[lang_idx(lang)][i]
}
pub fn timbre_name(lang: &str, i: usize) -> &'static str {
    TIMBRES[lang_idx(lang)][i]
}
pub fn drum_name(lang: &str, i: usize) -> &'static str {
    DRUMS[lang_idx(lang)][i]
}
pub fn track_name(lang: &str, i: usize) -> &'static str {
    TRACKS[lang_idx(lang)][i]
}

/// Сообщения CLI. Ключи: render, done, notes, voiced, detected, analyze, saved, sf2, preset.
pub fn msg(lang: &str, key: &str) -> &'static str {
    let l = lang_idx(lang);
    let t: [&str; 6] = match key {
        "render" => ["Рендер", "Rendering", "Рендер", "Renderizando", "Rendern", "渲染"],
        "done" => ["Готово", "Done", "Готово", "Listo", "Fertig", "完成"],
        "notes" => ["нот", "notes", "нот", "notas", "Noten", "音符"],
        "voiced" => ["озвучено", "voiced", "озвучено", "con voz", "stimmhaft", "有声"],
        "detected" => ["темп", "tempo", "темп", "tempo", "Tempo", "速度"],
        "analyze" => ["Анализ", "Analyzing", "Аналіз", "Analizando", "Analyse", "分析"],
        "saved" => ["сохранено", "saved", "збережено", "guardado", "gespeichert", "已保存"],
        "sf2" => ["Саундфонт", "SoundFont", "Саундфонт", "SoundFont", "SoundFont", "音色库"],
        "preset" => ["пресетов", "presets", "пресетів", "presets", "Presets", "预设"],
        _ => ["", "", "", "", "", ""],
    };
    t[l]
}
