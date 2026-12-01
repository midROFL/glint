// how loud each app is

use crate::feed::{self, Feed, Win, WM_FEED};
use std::collections::HashMap;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Sound {
    // like the ones in Win
    pub aumid: String,
    pub exe: String,
    pub volume: f32,
    pub muted: bool,
    pub playing: bool,
}

impl Sound {
    pub fn is_from(&self, w: &Win) -> bool {
        (!self.exe.is_empty() && self.exe == w.exe)
            || (!self.aumid.is_empty() && self.aumid == w.aumid)
    }

    pub fn same_app(&self, o: &Sound) -> bool {
        self.exe == o.exe && self.aumid == o.aumid
    }
}

fn sessions() -> Result<Vec<(Sound, ISimpleAudioVolume)>> {
    unsafe {
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let speakers = all.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let manager: IAudioSessionManager2 = speakers.Activate(CLSCTX_ALL, None)?;
        let list = manager.GetSessionEnumerator()?;
        let mut out = Vec::new();
        for i in 0..list.GetCount()? {
            let s = list.GetSession(i)?;
            let pid = s.cast::<IAudioSessionControl2>()?.GetProcessId().unwrap_or(0);
            if pid == 0 {
                continue; // system sounds
            }
            let volume: ISimpleAudioVolume = s.cast()?;
            let peak = s.cast::<IAudioMeterInformation>()?.GetPeakValue().unwrap_or(0.0);
            let sound = Sound {
                aumid: feed::process_aumid(pid).unwrap_or_default().to_lowercase(),
                exe: feed::exe_path(pid).unwrap_or_default().to_lowercase(),
                volume: volume.GetMasterVolume()?,
                muted: volume.GetMute()?.as_bool(),
                playing: peak > 0.0,
            };
            out.push((sound, volume));
        }
        Ok(out)
    }
}

// one entry per app, however many sounds it has going
fn merge(list: Vec<Sound>) -> Vec<Sound> {
    let mut out: Vec<Sound> = Vec::new();
    for s in list {
        match out.iter_mut().find(|o| o.same_app(&s)) {
            Some(o) => {
                o.volume = o.volume.max(s.volume);
                o.muted &= s.muted;
                o.playing |= s.playing;
            }
            None => out.push(s),
        }
    }
    out
}

pub fn watch(tx: Sender<Feed>, target: isize) -> Sender<Sound> {
    let (send, rx) = channel::<Sound>();
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let mut last = Vec::new();
        let mut heard: HashMap<(String, String), Instant> = HashMap::new();
        loop {
            let first = match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(s) => Some(s),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            for wanted in first.into_iter().chain(rx.try_iter()) {
                for (s, volume) in sessions().unwrap_or_default() {
                    if s.same_app(&wanted) {
                        unsafe {
                            let _ = volume.SetMasterVolume(wanted.volume, std::ptr::null());
                            let _ = volume.SetMute(wanted.muted, std::ptr::null());
                        }
                    }
                }
            }
            let found = sessions().unwrap_or_default();
            let mut now = merge(found.into_iter().map(|s| s.0).collect());
            for s in &mut now {
                let key = (s.aumid.clone(), s.exe.clone());
                if s.playing {
                    heard.insert(key, Instant::now());
                } else {
                    // short gaps don't count as silence
                    let gap = heard.get(&key).map(Instant::elapsed);
                    s.playing = gap.is_some_and(|g| g < Duration::from_secs(2));
                }
            }
            if now != last {
                last = now.clone();
                if tx.send(Feed::Sounds(now)).is_err() {
                    return;
                }
                unsafe {
                    let _ =
                        PostMessageW(Some(HWND(target as *mut _)), WM_FEED, WPARAM(0), LPARAM(0));
                }
            }
        }
    });
    send
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_entry_per_app() {
        let sound = |exe: &str, volume, muted, playing| Sound {
            aumid: String::new(),
            exe: exe.into(),
            volume,
            muted,
            playing,
        };
        let got = merge(vec![
            sound("web", 0.2, true, false),
            sound("game", 1.0, false, false),
            sound("web", 0.6, false, true),
        ]);
        assert_eq!(got, [sound("web", 0.6, false, true), sound("game", 1.0, false, false)]);
    }
}
