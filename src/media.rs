use crate::apps::Icon;
use crate::feed::{Feed, WM_FEED};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Graphics::Imaging::*;
use windows::Media::Control::*;
use windows::Win32::Foundation::*;
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

const art_px: u32 = 160;
// current loudness, 0 to 1, for the moving bars
static PEAK: AtomicU32 = AtomicU32::new(0);

pub fn peak() -> f32 {
    f32::from_bits(PEAK.load(Ordering::Relaxed))
}

#[derive(Clone)]
pub struct Media {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    // seconds, as of `at`. A length of 0 means unknown
    pub position: f32,
    pub length: f32,
    pub at: Instant,
    pub art: Option<Arc<Icon>>,
    // changes with the picture
    pub key: String,
}

impl Media {
    pub fn now(&self) -> f32 {
        let moved = if self.playing { self.at.elapsed().as_secs_f32() } else { 0.0 };
        let p = self.position + moved;
        if self.length > 0.0 {
            p.min(self.length)
        } else {
            p
        }
    }

    fn same(&self, o: &Media) -> bool {
        self.title == o.title
            && self.artist == o.artist
            && self.playing == o.playing
            && self.key == o.key
            && self.art.is_some() == o.art.is_some()
            && (self.length - o.length).abs() < 0.5
            && (self.now() - o.now()).abs() < 1.5
    }
}

pub fn clock(seconds: f32) -> String {
    let s = seconds.max(0.0) as u32;
    match s / 3600 {
        0 => format!("{}:{:02}", s / 60, s % 60),
        h => format!("{h}:{:02}:{:02}", s / 60 % 60, s % 60),
    }
}

pub enum Cmd {
    Toggle,
    Next,
    Previous,
    // fraction of the track, 0 to 1
    Seek(f32),
}

type Session = GlobalSystemMediaTransportControlsSession;

type Manager = GlobalSystemMediaTransportControlsSessionManager;

// asked for once: every new one stays alive and keeps getting updates, so asking
// each second slowly ate memory and CPU
static MANAGER: OnceLock<Manager> = OnceLock::new();

fn session() -> Result<Session> {
    let m = match MANAGER.get() {
        Some(m) => m.clone(),
        None => {
            let m = Manager::RequestAsync()?.join()?;
            let _ = MANAGER.set(m.clone());
            m
        }
    };
    m.GetCurrentSession()
}

// where playback is now: apps only report it now and then
fn position(
    t: &GlobalSystemMediaTransportControlsSessionTimelineProperties,
    playing: bool,
) -> Result<(f32, f32)> {
    let secs = |ticks: i64| ticks as f32 / 1e7;
    let start = t.StartTime()?.Duration;
    let length = secs(t.EndTime()?.Duration - start).max(0.0);
    let mut p = secs(t.Position()?.Duration - start);
    let updated = t.LastUpdatedTime()?.UniversalTime;
    if playing && updated > 0 {
        let f = unsafe { GetSystemTimeAsFileTime() };
        let now = ((f.dwHighDateTime as i64) << 32) | f.dwLowDateTime as i64;
        p += secs((now - updated).max(0));
    }
    Ok((if length > 0.0 { p.clamp(0.0, length) } else { p.max(0.0) }, length))
}

fn art(p: &GlobalSystemMediaTransportControlsSessionMediaProperties) -> Result<Icon> {
    let stream = p.Thumbnail()?.OpenReadAsync()?.join()?;
    let d = BitmapDecoder::CreateAsync(&stream)?.join()?;
    let (w, h) = (d.PixelWidth()?.max(1), d.PixelHeight()?.max(1));
    let k = art_px as f32 / w.min(h) as f32;
    let (w, h) = (
        ((w as f32 * k) as u32).clamp(1, art_px * 4),
        ((h as f32 * k) as u32).clamp(1, art_px * 4),
    );
    let t = BitmapTransform::new()?;
    t.SetScaledWidth(w)?;
    t.SetScaledHeight(h)?;
    t.SetInterpolationMode(BitmapInterpolationMode::Fant)?;
    let px = d
        .GetPixelDataTransformedAsync(
            BitmapPixelFormat::Bgra8,
            BitmapAlphaMode::Premultiplied,
            &t,
            ExifOrientationMode::IgnoreExifOrientation,
            ColorManagementMode::DoNotColorManage,
        )?
        .join()?
        .DetachPixelData()?;
    if px.len() != (w * h * 4) as usize {
        return Err(E_FAIL.into());
    }
    Ok(Icon { w, h, px: px.to_vec() })
}

// reuses the previous picture while the track is the same
fn read(last: Option<&Media>, tries: &mut u32) -> Option<Media> {
    let s = session().ok()?;
    let p = s.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
    let title = p.Title().unwrap_or_default().to_string();
    if title.is_empty() {
        return None;
    }
    let artist = p.Artist().unwrap_or_default().to_string();
    let status = s.GetPlaybackInfo().and_then(|i| i.PlaybackStatus());
    let playing = status == Ok(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing);
    let (position, length) =
        s.GetTimelineProperties().and_then(|t| position(&t, playing)).unwrap_or((0.0, 0.0));
    let same = last.filter(|m| m.title == title && m.artist == artist);
    if same.is_none() {
        *tries = 0;
    }
    let mut picture = same.and_then(|m| m.art.clone());
    // players often send the cover a bit after the title
    if picture.is_none() && *tries < 5 {
        *tries += 1;
        picture = art(&p).ok().map(Arc::new);
    }
    let key = format!("art-{title}-{artist}");
    Some(Media { title, artist, playing, position, length, at: Instant::now(), art: picture, key })
}

fn act(c: Cmd, length: f32) -> Result<()> {
    let s = session()?;
    match c {
        Cmd::Toggle => s.TryTogglePlayPauseAsync()?.join()?,
        Cmd::Next => s.TrySkipNextAsync()?.join()?,
        Cmd::Previous => s.TrySkipPreviousAsync()?.join()?,
        Cmd::Seek(f) => {
            let start = s.GetTimelineProperties()?.StartTime()?.Duration;
            s.TryChangePlaybackPositionAsync(start + (f * length * 1e7) as i64)?.join()?
        }
    };
    Ok(())
}

fn meter() -> Result<IAudioMeterInformation> {
    unsafe {
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        all.GetDefaultAudioEndpoint(eRender, eConsole)?.Activate(CLSCTX_ALL, None)
    }
}

pub fn watch(tx: Sender<Feed>, target: isize) -> Sender<Cmd> {
    let (send, rx) = channel::<Cmd>();
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let mut last: Option<Media> = None;
        let mut tries = 0;
        let mut level: Option<IAudioMeterInformation> = None;
        let mut checked: Option<Instant> = None;
        loop {
            let playing = last.as_ref().is_some_and(|m| m.playing);
            // only listen to the loudness while something plays
            let wait = Duration::from_millis(if playing { 90 } else { 1000 });
            let mut due = checked.is_none_or(|t| t.elapsed() > Duration::from_millis(950));
            match if checked.is_none() {
                Err(RecvTimeoutError::Timeout)
            } else {
                rx.recv_timeout(wait)
            } {
                Ok(c) => {
                    let _ = act(c, last.as_ref().map_or(0.0, |m| m.length));
                    std::thread::sleep(Duration::from_millis(120)); // let the app react
                    due = true;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            if playing {
                let v =
                    level.as_ref().and_then(|m| unsafe { m.GetPeakValue().ok() }).unwrap_or(0.0);
                PEAK.store(v.to_bits(), Ordering::Relaxed);
            }
            if !due {
                continue;
            }
            checked = Some(Instant::now());
            let now = read(last.as_ref(), &mut tries);
            // the default device can change, so ask again each time
            level = if now.as_ref().is_some_and(|m| m.playing) { meter().ok() } else { None };
            let changed = match (&last, &now) {
                (None, None) => false,
                (Some(a), Some(b)) => !a.same(b),
                _ => true,
            };
            if changed {
                if tx.send(Feed::Media(now.clone())).is_err() {
                    return;
                }
                unsafe {
                    let _ =
                        PostMessageW(Some(HWND(target as *mut _)), WM_FEED, WPARAM(0), LPARAM(0));
                }
                last = now;
            }
        }
    });
    send
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(position: f32, playing: bool) -> Media {
        Media {
            title: "a".into(),
            artist: "b".into(),
            playing,
            position,
            length: 100.0,
            at: Instant::now(),
            art: None,
            key: "k".into(),
        }
    }

    #[test]
    fn times_read_well() {
        assert_eq!(clock(65.9), "1:05");
        assert_eq!(clock(3725.0), "1:02:05");
        assert_eq!(clock(-3.0), "0:00");
    }

    #[test]
    fn position_never_passes_the_end() {
        assert_eq!(song(140.0, true).now(), 100.0);
    }

    #[test]
    fn only_real_changes_count() {
        assert!(song(10.0, true).same(&song(10.4, true)));
        assert!(!song(10.0, true).same(&song(30.0, true)));
        assert!(!song(10.0, true).same(&song(10.0, false)));
    }
}
