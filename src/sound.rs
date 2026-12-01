// A short, quiet tick, generated in code and played off the UI thread.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::OnceLock;
use std::time::Duration;
use windows::core::PSTR;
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

fn pcm(volume: f32) -> Vec<i16> {
    // 18 ms
    (0..rate * 18 / 1000)
        .map(|i| {
            let t = i as f32 / rate as f32;
            let tone = |hz: f32| (t * hz * std::f32::consts::TAU).sin();
            let attack = (t / 0.0004).min(1.0);
            let s = (tone(2600.0) * 0.65 + tone(4300.0) * 0.35) * attack * (-t * 320.0).exp();
            (s * volume * 32767.0) as i16
        })
        .collect()
}

struct Track {
    out: HWAVEOUT,
    hdr: Box<WAVEHDR>,
    // hdr points into this
    _pcm: Vec<i16>,
}

impl Track {
    fn new(mut pcm: Vec<i16>) -> Option<Track> {
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 1,
            nSamplesPerSec: rate,
            nAvgBytesPerSec: rate * 2,
            nBlockAlign: 2,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        let mut hdr = Box::new(WAVEHDR {
            lpData: PSTR(pcm.as_mut_ptr() as *mut u8),
            dwBufferLength: pcm.len() as u32 * 2,
            ..Default::default()
        });
        let mut out = HWAVEOUT::default();
        unsafe {
            if waveOutOpen(Some(&mut out), WAVE_MAPPER, &format, None, None, CALLBACK_NULL) != 0 {
                return None;
            }
            waveOutPrepareHeader(out, &mut *hdr, size_of::<WAVEHDR>() as u32);
        }
        Some(Track { out, hdr, _pcm: pcm })
    }

    // false if the device is gone
    fn play(&mut self) -> bool {
        // volatile because the driver changes it behind our back
        let flags = unsafe { std::ptr::read_volatile(&*self.hdr).dwFlags };
        if flags & WHDR_INQUEUE != 0 {
            return true; // still on the last one
        }
        unsafe { waveOutWrite(self.out, &mut *self.hdr, size_of::<WAVEHDR>() as u32) == 0 }
    }

    fn repeat(&mut self) -> bool {
        self.hdr.dwFlags |= WHDR_BEGINLOOP | WHDR_ENDLOOP;
        self.hdr.dwLoops = u32::MAX;
        self.play()
    }
}

impl Drop for Track {
    fn drop(&mut self) {
        unsafe {
            waveOutReset(self.out);
            waveOutUnprepareHeader(self.out, &mut *self.hdr, size_of::<WAVEHDR>() as u32);
            waveOutClose(self.out);
        }
    }
}

// Bluetooth headphones sleep between sounds and swallow anything this short,
// so silence keeps them awake while ticks are coming.
fn wake() -> Option<Track> {
    let mut silence = Track::new(vec![0; rate as usize])?;
    if !silence.repeat() {
        return None;
    }
    std::thread::sleep(Duration::from_millis(150));
    Some(silence)
}

fn run(rx: Receiver<()>) {
    let mut open: Option<(Track, Track, f32)> = None;
    loop {
        // an open output stops the pc from sleeping, so let go after a while
        match rx.recv_timeout(Duration::from_secs(30)) {
            Ok(()) => {}
            Err(RecvTimeoutError::Timeout) => {
                open = None;
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
        }
        while rx.try_recv().is_ok() {} // never queue up stale ticks
        let now = level();
        if now == 0.0 {
            continue;
        }
        if open.as_ref().is_some_and(|o| o.2 != now) {
            open = None;
        }
        if open.is_none() {
            open = wake().and_then(|s| Some((s, Track::new(pcm(now * loudest))?, now)));
        }
        if let Some((_, tick, _)) = &mut open {
            if !tick.play() {
                open = None;
            }
        }
    }
}

pub fn tick() {
    static TX: OnceLock<Sender<()>> = OnceLock::new();
    let tx = TX.get_or_init(|| {
        let (tx, rx) = channel();
        std::thread::spawn(move || run(rx));
        tx
    });
    let _ = tx.send(());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peak(volume: f32) -> u16 {
        pcm(volume).iter().map(|s| s.unsigned_abs()).max().unwrap()
    }

    #[test]
    fn tick_is_quiet() {
        assert!((200..2000).contains(&peak(usual * loudest)));
        assert!((usual * loudest - 0.048).abs() < 1e-6);
        assert_eq!(peak(0.0), 0);
    }
}
