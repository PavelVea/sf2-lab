//! Минимальный WAV: чтение (PCM 8/16/24/32, float 32/64; любое число каналов → моно)
//! и запись (PCM16).

use std::fs;

pub fn read_wav(path: &str) -> Result<(Vec<f32>, u32), String> {
    let d = fs::read(path).map_err(|e| format!("{}: {}", path, e))?;
    decode_wav(&d)
}

fn u16le(d: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([d[o], d[o + 1]])
}
fn u32le(d: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]])
}

pub fn decode_wav(d: &[u8]) -> Result<(Vec<f32>, u32), String> {
    if d.len() < 12 || &d[0..4] != b"RIFF" || &d[8..12] != b"WAVE" {
        return Err("WAV expected (RIFF/WAVE); поддерживается только .wav".into());
    }
    let (mut fmt, mut data): (Option<&[u8]>, Option<&[u8]>) = (None, None);
    let mut o = 12;
    while o + 8 <= d.len() {
        let id = &d[o..o + 4];
        let sz = u32le(d, o + 4) as usize;
        let b = o + 8;
        let e = (b + sz).min(d.len());
        if id == b"fmt " {
            fmt = Some(&d[b..e]);
        } else if id == b"data" {
            data = Some(&d[b..e]);
        }
        o = b + sz + (sz & 1);
    }
    let (fmt, data) = match (fmt, data) {
        (Some(f), Some(x)) if f.len() >= 16 => (f, x),
        _ => return Err("WAV: fmt/data not found".into()),
    };
    let mut tag = u16le(fmt, 0);
    let ch = u16le(fmt, 2).max(1) as usize;
    let sr = u32le(fmt, 4);
    let bits = u16le(fmt, 14) as usize;
    if tag == 0xFFFE && fmt.len() >= 26 {
        tag = u16le(fmt, 24);
    }
    let bps = bits / 8;
    if bps == 0 {
        return Err("WAV: bad bit depth".into());
    }
    let frame = bps * ch;
    let n = data.len() / frame;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let mut acc = 0.0f32;
        for c in 0..ch {
            let p = i * frame + c * bps;
            let v = match (tag, bits) {
                (1, 8) => (data[p] as f32 - 128.0) / 128.0,
                (1, 16) => i16::from_le_bytes([data[p], data[p + 1]]) as f32 / 32768.0,
                (1, 24) => (((data[p] as i32) | ((data[p + 1] as i32) << 8) | ((data[p + 2] as i8 as i32) << 16)) as f32) / 8388608.0,
                (1, 32) => i32::from_le_bytes([data[p], data[p + 1], data[p + 2], data[p + 3]]) as f32 / 2147483648.0,
                (3, 32) => f32::from_le_bytes([data[p], data[p + 1], data[p + 2], data[p + 3]]),
                (3, 64) => {
                    let mut b = [0u8; 8];
                    b.copy_from_slice(&data[p..p + 8]);
                    f64::from_le_bytes(b) as f32
                }
                _ => return Err(format!("WAV: формат tag={} bits={} не поддерживается", tag, bits)),
            };
            acc += v;
        }
        out.push(acc / ch as f32);
    }
    Ok((out, sr))
}

/// `interleaved` — чередующиеся каналы, значения в [-1, 1].
pub fn encode_wav(interleaved: &[f32], sr: u32, channels: u16) -> Vec<u8> {
    let n = interleaved.len();
    let mut b = Vec::with_capacity(44 + n * 2);
    b.extend(b"RIFF");
    b.extend((36 + n as u32 * 2).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    b.extend(channels.to_le_bytes());
    b.extend(sr.to_le_bytes());
    b.extend((sr * 2 * channels as u32).to_le_bytes());
    b.extend((2 * channels).to_le_bytes());
    b.extend(16u16.to_le_bytes());
    b.extend(b"data");
    b.extend((n as u32 * 2).to_le_bytes());
    for &v in interleaved {
        let s = (v.clamp(-1.0, 1.0) as f64 * 32767.0 + 0.5).floor() as i16;
        b.extend(s.to_le_bytes());
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_roundtrip() {
        let src: Vec<f32> = (0..1000).map(|i| ((i as f32) * 0.05).sin() * 0.5).collect();
        let bytes = encode_wav(&src, 22050, 1);
        let (back, sr) = decode_wav(&bytes).unwrap();
        assert_eq!(sr, 22050);
        assert_eq!(back.len(), src.len());
        assert!(src.iter().zip(&back).all(|(a, b)| (a - b).abs() < 1e-3));
    }

    #[test]
    fn stereo_is_mixed_to_mono() {
        let inter = [0.5f32, -0.5, 0.25, 0.25];
        let (m, _) = decode_wav(&encode_wav(&inter, 8000, 2)).unwrap();
        assert!(m[0].abs() < 1e-3 && (m[1] - 0.25).abs() < 1e-3);
    }
}
