[README.md](https://github.com/user-attachments/files/36527496/README.md)
# sf2-lab# SF2 LAB · Studio

[![build](https://github.com/PavelVea/sf2-lab/actions/workflows/build.yml/badge.svg)](https://github.com/PavelVea/sf2-lab/actions/workflows/build.yml)
![version](https://img.shields.io/badge/version-0.4.0-blue)
![platforms](https://img.shields.io/badge/platforms-Windows%20%7C%20Linux%20%7C%20macOS%20%C2%B7%20x64%20%2B%20ARM64-lightgrey)
![rust](https://img.shields.io/badge/Rust-2021-orange)

Генератор музыки с поддержкой SoundFont (SF2), пианороллом и преобразованием аудио в мелодию.
Порт веб-приложения «SF2 LAB · Studio» на Rust: оконная программа на egui.

*English: a music generator with SoundFont (SF2) support, a piano roll and audio-to-melody conversion. A Rust port of the web app "SF2 LAB · Studio" as a native egui desktop app.*

![Скриншот](docs/screenshot.png)

## Возможности

- **Генератор музыки**: 10 стилей, сид, тональность, 7 ладов, 10 прогрессий, темп, свинг, плотность, «живость». Шесть дорожек: бас, пэд, арпеджио, мелодия, ударные, «из аудио». Один и тот же сид всегда даёт одну и ту же песню.
- **Пианоролл**: цветные дорожки, плейхед, зум, автопрокрутка, перемотка кликом, обзор волны, mute/solo, громкость дорожек.
- **SoundFont (SF2)**: загрузка своих банков, встроенный демо-SF2, свой пресет на каждую дорожку.
- **Аудио → мелодия** (из WAV): одноголосие (YIN) и аккорды (Гёрцель), квантование по сетке, подгонка к ладу, определение темпа. Файл можно использовать и как инструмент-сэмпл.
- **Экспорт**: WAV (стерео), MIDI, проект (JSON) с возможностью открыть обратно.
- **6 языков интерфейса**: русский, English, українська, español, Deutsch, 中文.

## Что нового в 0.4.0

- Версии для **Linux** (x86-64 и **ARM64**), а также сборки для Windows ARM64 и macOS (Apple Silicon и Intel).
- Поддержка Wayland и X11 в Linux, системные диалоги выбора файлов через xdg-desktop-portal (если их нет, в окне можно ввести путь вручную).
- Версия программы в заголовке окна.

## Установка

Готовые сборки лежат на странице [Releases](https://github.com/PavelVea/sf2-lab/releases):

| Платформа | Файл |
|-----------|------|
| Windows x64 | `sf2lab-studio-0.4.0-windows-x64.zip` |
| Windows ARM64 | `sf2lab-studio-0.4.0-windows-arm64.zip` |
| Linux x64 | `sf2lab-studio-0.4.0-linux-x64.tar.gz` |
| Linux ARM64 (Raspberry Pi 4/5 с 64-битной ОС, ARM-серверы) | `sf2lab-studio-0.4.0-linux-arm64.tar.gz` |
| macOS Apple Silicon | `sf2lab-studio-0.4.0-macos-arm64.tar.gz` |
| macOS Intel | `sf2lab-studio-0.4.0-macos-x64.tar.gz` |

### Windows

Распакуйте архив и запустите `sf2lab-studio.exe`.
Если SmartScreen предупреждает о неизвестном издателе: «Подробнее» → «Выполнить в любом случае».

### Linux

```
tar xzf sf2lab-studio-0.4.0-linux-x64.tar.gz
cd sf2lab-studio-0.4.0-linux-x64
./sf2lab-studio
```

Нужны библиотека ALSA (`libasound2`), графика с OpenGL (Mesa) и рабочий стол на X11 или Wayland.
Debian/Ubuntu/Raspberry Pi OS: `sudo apt install libasound2 libgl1 libxkbcommon0`.
Для системных диалогов «открыть/сохранить» нужен `xdg-desktop-portal` (есть в GNOME, KDE и Raspberry Pi OS); без него в окне появится поле для ввода пути.

### macOS

```
tar xzf sf2lab-studio-0.4.0-macos-arm64.tar.gz
xattr -dr com.apple.quarantine sf2lab-studio-0.4.0-macos-arm64
./sf2lab-studio-0.4.0-macos-arm64/sf2lab-studio
```

Программа не подписана, поэтому macOS блокирует её при первом запуске. Команда `xattr` снимает блокировку.

### Сборка из исходников

Нужен свежий Rust ([rustup.rs](https://rustup.rs)):

```
rustup update
cargo build --release
```

Результат: `target/release/sf2lab-studio` (на Windows — `sf2lab-studio.exe`).
На Linux перед сборкой: `sudo apt install libasound2-dev pkg-config`.

## Быстрый старт

1. Запустите `sf2lab-studio`, выберите стиль слева и нажмите **Играть** (или Пробел).
2. Перетащите в окно `.sf2` или `.wav` либо откройте их кнопками.
3. Справа в панели «Аудио → мелодия» настройте параметры и нажмите **Преобразовать в ноты**.
4. Слева в блоке «Экспорт» сохраните WAV, MIDI или проект.

Файлы можно передать и при запуске: `sf2lab-studio song.sf2 voice.wav`.

## Структура проекта

| Путь | Назначение |
|------|------------|
| `src/bank.rs` | встроенный банк: синтез тембров и ударных |
| `src/sf2.rs` | парсер SoundFont, регионы пресетов, демо-SF2 |
| `src/pitch.rs` | анализ высоты тона, аккорды, темп |
| `src/theory.rs` | лады, прогрессии, стили, генератор песни |
| `src/render.rs` | микшер, огибающие, компрессор |
| `src/studio.rs` | состояние студии, дорожки, назначение нот на голоса |
| `src/export.rs`, `src/wav.rs` | MIDI, проект JSON, WAV |
| `src/bin/studio.rs` | окно (egui), `studio/audio.rs` — воспроизведение (cpal) |

## Проверка

- Генератор нот и модуль «аудио → мелодия» сверены с оригинальным JS-кодом: расхождений нет.
- `cargo test --release` запускает юнит-тесты движка.

## Ограничения (бета)

- Воспроизведение идёт по заранее отрендеренному буферу: после смены параметров звук обновляется с задержкой 0,2–1 с.
- Импорт аудио только из WAV.
- Компрессор мастер-шины приближён к Web Audio, громкость может немного отличаться от оригинала.
- Сборки для Windows и Linux ARM64 проверены ограниченно: окно на реальном ARM-устройстве, а также версии для Windows ARM и macOS мной не запускались, они собираются автоматически в GitHub Actions. Нашли ошибку — откройте [Issue](https://github.com/PavelVea/sf2-lab/issues) и опишите, что делали и что увидели.

## Лицензия

Лицензия пока не выбрана.
