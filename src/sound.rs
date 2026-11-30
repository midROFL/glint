// A short, quiet tick, generated in code and played off the UI thread.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::OnceLock;
use windows::core::PCWSTR;
use windows::Win32::Media::Audio::*;

// volume at 100% on the slider
const loudest: f32 = 0.12;
const usual: f32 = 0.4;
const rate: u32 = 44_100;
// slider position as bits; NaN until first loaded
static LEVEL: AtomicU32 = AtomicU32::new(f32::NAN.to_bits());

fn file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Glint").join("tick.txt"))
}

pub fn level() -> f32 {
    let v = f32::from_bits(LEVEL.load(Ordering::Relaxed));
    if !v.is_nan() {
        return v;
    }
    let v = file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|s| s.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(usual)
        .clamp(0.0, 1.0);
    LEVEL.store(v.to_bits(), Ordering::Relaxed);
    v
}

pub fn set_level(v: f32) {
    LEVEL.store(v.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
}

pub fn save_level() {
    if let Some(f) = file() {
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(f, level().to_string());
    }
}

fn wav(volume: f32) -> Vec<u8> {
    let n = rate * 18 / 1000; // 18 ms
    let data = n * 2;
    let mut w = Vec::with_capacity(44 + data as usize);
    w.extend(b"RIFF");
    w.extend((36 + data).to_le_bytes());
    w.extend(b"WAVEfmt ");
    w.extend(16u32.to_le_bytes());
    w.extend(1u16.to_le_bytes()); // PCM
    w.extend(1u16.to_le_bytes()); // mono
    w.extend(rate.to_le_bytes());
    w.extend((rate * 2).to_le_bytes());
    w.extend(2u16.to_le_bytes());
    w.extend(16u16.to_le_bytes());
    w.extend(b"data");
    w.extend(data.to_le_bytes());
    for i in 0..n {
        let t = i as f32 / rate as f32;
        let tone = |hz: f32| (t * hz * std::f32::consts::TAU).sin();
        let attack = (t / 0.0004).min(1.0);
        let s = (tone(2600.0) * 0.65 + tone(4300.0) * 0.35) * attack * (-t * 320.0).exp();
        w.extend(((s * volume * 32767.0) as i16).to_le_bytes());
    }
    w
}

pub fn tick() {
    static TX: OnceLock<Sender<()>> = OnceLock::new();
    let tx = TX.get_or_init(|| {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let mut made = f32::NAN;
            let mut sound = Vec::new();
            while rx.recv().is_ok() {
                while rx.try_recv().is_ok() {} // never queue up stale ticks
                let now = level();
                unsafe {
                    if now != made {
                        // stop playback before replacing the memory it reads
                        let _ = PlaySoundW(PCWSTR::null(), None, SND_FLAGS(0));
                        sound = wav(now * loudest);
                        made = now;
                    }
                    if now > 0.0 {
                        let data = PCWSTR(sound.as_ptr() as *const u16);
                        let _ = PlaySoundW(data, None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
                    }
                }
            }
        });
        tx
    });
    let _ = tx.send(());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peak(volume: f32) -> u16 {
        wav(volume)[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs())
            .max()
            .unwrap()
    }

    #[test]
    fn wav_is_well_formed_and_quiet() {
        let w = wav(usual * loudest);
        assert_eq!(&w[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(w[40..44].try_into().unwrap()) as usize, w.len() - 44);
        assert!((200..2000).contains(&peak(usual * loudest)));
        assert!((usual * loudest - 0.048).abs() < 1e-6);
        assert_eq!(peak(0.0), 0);
    }
}
