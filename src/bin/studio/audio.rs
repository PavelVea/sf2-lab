//! Воспроизведение: готовый стерео-буфер (рендерится движком на частоте устройства)
//! читается колбэком cpal. Позиция/пауза/цикл — через атомики.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

pub struct Shared {
    pub buf: Mutex<Arc<Vec<f32>>>, // чередующиеся L,R
    pub pos: AtomicUsize,          // кадры
    pub playing: AtomicBool,
    pub looped: AtomicBool,
    pub loop_frames: AtomicUsize,
    pub peak: AtomicU32, // f32 bits, пик с последнего чтения
}

pub struct Engine {
    pub shared: Arc<Shared>,
    pub sr: u32,
    pub ok: bool,
    pub error: String,
    _stream: Option<cpal::Stream>,
}

fn fill<T: cpal::SizedSample + cpal::FromSample<f32>>(data: &mut [T], ch: usize, sh: &Shared) {
    let buf = sh.buf.lock().map(|b| b.clone()).unwrap_or_default();
    let frames = buf.len() / 2;
    let mut pos = sh.pos.load(Relaxed);
    let mut playing = sh.playing.load(Relaxed);
    let looped = sh.looped.load(Relaxed);
    let end = if looped { sh.loop_frames.load(Relaxed).min(frames) } else { frames };
    let mut peak = 0f32;
    for frame in data.chunks_mut(ch) {
        let (mut l, mut r) = (0f32, 0f32);
        if playing {
            if pos >= end && looped && end > 0 {
                pos = 0;
            }
            if pos < end {
                l = buf[pos * 2];
                r = buf[pos * 2 + 1];
                pos += 1;
            } else {
                playing = false;
            }
        }
        peak = peak.max(l.abs()).max(r.abs());
        if ch == 1 {
            frame[0] = T::from_sample((l + r) * 0.5);
        } else {
            frame[0] = T::from_sample(l);
            frame[1] = T::from_sample(r);
            for x in frame.iter_mut().skip(2) {
                *x = T::from_sample(0.0);
            }
        }
    }
    sh.pos.store(pos, Relaxed);
    if !playing {
        sh.playing.store(false, Relaxed);
    }
    let old = f32::from_bits(sh.peak.load(Relaxed));
    if peak > old {
        sh.peak.store(peak.to_bits(), Relaxed);
    }
}

fn build<T: cpal::SizedSample + cpal::FromSample<f32> + Send + 'static>(
    dev: &cpal::Device,
    cfg: &cpal::StreamConfig,
    sh: Arc<Shared>,
) -> Result<cpal::Stream, String> {
    let ch = cfg.channels as usize;
    dev.build_output_stream(cfg, move |d: &mut [T], _| fill(d, ch, &sh), |e| eprintln!("audio: {}", e), None).map_err(|e| e.to_string())
}

/// Имена доступных устройств вывода.
pub fn device_names() -> Vec<String> {
    let host = cpal::default_host();
    host.output_devices().map(|d| d.filter_map(|x| x.name().ok()).collect()).unwrap_or_default()
}

impl Engine {
    /// `device` — имя устройства; пустая строка или неизвестное имя — устройство по умолчанию.
    pub fn new(device: &str) -> Engine {
        let shared = Arc::new(Shared {
            buf: Mutex::new(Arc::new(Vec::new())),
            pos: AtomicUsize::new(0),
            playing: AtomicBool::new(false),
            looped: AtomicBool::new(true),
            loop_frames: AtomicUsize::new(0),
            peak: AtomicU32::new(0),
        });
        let mut e = Engine { shared: shared.clone(), sr: 44100, ok: false, error: String::new(), _stream: None };
        let host = cpal::default_host();
        let named = if device.is_empty() { None } else { host.output_devices().ok().and_then(|mut it| it.find(|d| d.name().map(|n| n == device).unwrap_or(false))) };
        let Some(dev) = named.or_else(|| host.default_output_device()) else {
            e.error = "no output device".into();
            return e;
        };
        let cfg = match dev.default_output_config() {
            Ok(c) => c,
            Err(err) => {
                e.error = err.to_string();
                return e;
            }
        };
        e.sr = cfg.sample_rate().0;
        let sc: cpal::StreamConfig = cfg.clone().into();
        let st = match cfg.sample_format() {
            cpal::SampleFormat::F32 => build::<f32>(&dev, &sc, shared),
            cpal::SampleFormat::I16 => build::<i16>(&dev, &sc, shared),
            cpal::SampleFormat::U16 => build::<u16>(&dev, &sc, shared),
            f => Err(format!("unsupported sample format {:?}", f)),
        };
        match st {
            Ok(s) => match s.play() {
                Ok(_) => {
                    e.ok = true;
                    e._stream = Some(s);
                }
                Err(err) => e.error = err.to_string(),
            },
            Err(err) => e.error = err,
        }
        e
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shared(frames: usize) -> Shared {
        Shared {
            buf: Mutex::new(Arc::new((0..frames * 2).map(|i| (i / 2) as f32 / 100.0).collect())),
            pos: AtomicUsize::new(0),
            playing: AtomicBool::new(true),
            looped: AtomicBool::new(false),
            loop_frames: AtomicUsize::new(frames),
            peak: AtomicU32::new(0),
        }
    }

    #[test]
    fn plays_then_stops_at_end() {
        let sh = shared(10);
        let mut out = vec![0f32; 16 * 2];
        fill(&mut out, 2, &sh);
        assert_eq!(out[2 * 9], 0.09);
        assert_eq!(out[2 * 10], 0.0); // тишина после конца
        assert!(!sh.playing.load(Relaxed));
    }

    #[test]
    fn loops_and_mono_downmix() {
        let sh = shared(4);
        sh.looped.store(true, Relaxed);
        let mut out = vec![0f32; 10];
        fill(&mut out, 1, &sh);
        assert!(sh.playing.load(Relaxed));
        assert_eq!(out[4], out[0]); // после 4 кадров — снова с начала
    }

    #[test]
    fn paused_is_silent() {
        let sh = shared(10);
        sh.playing.store(false, Relaxed);
        let mut out = vec![1f32; 8];
        fill(&mut out, 2, &sh);
        assert!(out.iter().all(|v| *v == 0.0));
        assert_eq!(sh.pos.load(Relaxed), 0);
    }
}
