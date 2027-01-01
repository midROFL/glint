// all of it runs on a worker thread: monitors and radios can be slow to answer

use crate::feed::{Feed, WM_FEED};
use crate::{autostart, config, sound, theme, zoom};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use windows::core::*;
use windows::Devices::Radios::{Radio, RadioAccessStatus, RadioKind, RadioState};
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Power::{
    SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
};
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
use windows::Win32::UI::WindowsAndMessaging::*;

pub const max_sliders: usize = 11;
pub const VOLUME: usize = 0;
pub const BRIGHTNESS: usize = 1;
pub const TICK: usize = 2;
pub const SCALE: usize = 3;
// from here on they belong to the theme, in its order
pub const GLASS: usize = 4;
pub const ROUND: usize = 5;
pub const BLUR: usize = 6;
// and these to its style, on the Effects page
pub const SHINE: usize = 7;
pub const METAL: usize = 8;
pub const NEON: usize = 9;
pub const WASH: usize = 10;
pub const slider_glyphs: [&str; max_sliders] = [
    "\u{E767}", "\u{E706}", "\u{E8D6}", "\u{E71E}", "\u{E790}", "\u{E71A}", "\u{E7B3}", "\u{E7E6}",
    "\u{E90F}", "\u{E945}", "\u{E771}",
];
pub const slider_names: [&str; max_sliders] = [
    "Volume",
    "Brightness",
    "Tick sound",
    "Interface size",
    "Glass darkness",
    "Round corners",
    "Blur",
    "Shine",
    "Brushed metal",
    "Neon glow",
    "Color wash",
];

pub const max_toggles: usize = 32;
pub const WIFI: usize = 0;
pub const BLUETOOTH: usize = 1;
pub const MIC: usize = 2;
pub const DARK: usize = 3;
pub const ACCEL: usize = 4;
pub const EXTENSIONS: usize = 5;
pub const HIDDEN: usize = 6;
pub const GAME: usize = 7;
// wide, on a row of its own
pub const AUTOSTART: usize = 8;
pub const TINT: usize = 9;
pub const SWITCHER: usize = 10;
pub const SNAP: usize = 11;
pub const CLIPS: usize = 12;
pub const SECOND: usize = 13;
pub const POPUP: usize = 14;
// the widgets, in their own order
pub const CLOCK: usize = 15;
pub const WEATHER: usize = 16;
pub const MUSIC: usize = 17;
pub const MONO: usize = 18;
pub const TITLES: usize = 19;
pub const WALL: usize = 20;
pub const UPDATES: usize = 21;
pub const AWAKE: usize = 22;
pub const METERS: usize = 23;
pub const HOGS: usize = 24;
pub const FROZEN: usize = 25;
pub const QUIT: usize = 26;
pub const SHELF: usize = 27;
pub const DESKTOPS: usize = 28;
pub const NET: usize = 29;
pub const SNOW: usize = 30;
pub const FLIES: usize = 31;

pub const toggle_look: [(&str, &str); max_toggles] = [
    ("\u{E701}", "Wi-Fi"),
    ("\u{E702}", "Bluetooth"),
    ("\u{E720}", "Microphone"),
    ("\u{E793}", "Dark mode"),
    ("\u{E962}", "Mouse accel"),
    ("\u{E8A5}", "Extensions"),
    ("\u{E7B3}", "Hidden files"),
    ("\u{E7FC}", "Game mode"),
    ("\u{E7E8}", "Start at sign-in"),
    ("\u{E790}", "Color title bars"),
    ("\u{E7C4}", "Glass Alt+Tab"),
    ("\u{E740}", "Shift-snapping"),
    ("\u{E77F}", "Clipboard"),
    ("\u{E7F4}", "Other monitors"),
    ("\u{E767}", "Volume popup"),
    ("\u{E823}", "Clock"),
    ("\u{E753}", "Weather"),
    ("\u{E8D6}", "Music"),
    ("\u{E790}", "Icon tint"),
    ("\u{E9A6}", "Hide title bars"),
    ("\u{E771}", "From wallpaper"),
    ("\u{E895}", "Auto-update"),
    ("\u{EC32}", "Keep awake"),
    ("\u{E950}", "System meters"),
    ("\u{E7BA}", "Hog warning"),
    ("\u{E916}", "Frozen apps"),
    ("\u{E711}", "Ctrl+Alt+End"),
    ("\u{E7B8}", "File drawer"),
    ("\u{E7C4}", "Desktops"),
    ("\u{E8AB}", "Network speed"),
    ("\u{E9CA}", "Snow"),
    ("\u{E82F}", "Fireflies"),
];

static AWAKE_ON: AtomicBool = AtomicBool::new(false);

// stops sleep and the screen going dark. Windows ties this to the thread that asks,
// so it's the desk's, which lasts as long as Glint
pub fn keep_awake(on: bool) {
    AWAKE_ON.store(on, Ordering::Relaxed);
    let mut want = ES_CONTINUOUS;
    if on {
        want |= ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED;
    }
    unsafe { SetThreadExecutionState(want) };
}

// `None` means this PC doesn't have it.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct State {
    pub sliders: [Option<f32>; max_sliders],
    pub muted: bool,
    pub toggles: [Option<bool>; max_toggles],
}

pub enum Cmd {
    Refresh,
    Slide(usize, f32),
    Mute(bool),
    Toggle(usize, bool),
}

// ---- sound ----

fn endpoint(flow: EDataFlow) -> Result<IAudioEndpointVolume> {
    unsafe {
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        all.GetDefaultAudioEndpoint(flow, eConsole)?.Activate(CLSCTX_ALL, None)
    }
}

fn muted(flow: EDataFlow) -> Option<bool> {
    unsafe { endpoint(flow).ok()?.GetMute().ok().map(|b| b.as_bool()) }
}

fn set_muted(flow: EDataFlow, on: bool) {
    if let Ok(e) = endpoint(flow) {
        unsafe {
            let _ = e.SetMute(on, std::ptr::null());
        }
    }
}

pub fn flip_mute() {
    if let Some(on) = muted(eRender) {
        set_muted(eRender, !on);
    }
}

pub fn volume() -> (Option<f32>, bool) {
    let now = endpoint(eRender).and_then(|e| unsafe { e.GetMasterVolumeLevelScalar() });
    (now.ok(), muted(eRender).unwrap_or(false))
}

pub fn nudge_volume(by: f32) {
    let Some(now) = volume().0 else { return };
    if by > 0.0 {
        set_muted(eRender, false);
    }
    slide(VOLUME, (now + by).clamp(0.0, 1.0));
}

// ---- brightness, over the monitor cable ----

fn with_monitor<R>(f: impl FnOnce(HANDLE) -> Option<R>) -> Option<R> {
    unsafe {
        let mon = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        let mut n = 0;
        GetNumberOfPhysicalMonitorsFromHMONITOR(mon, &mut n).ok()?;
        let mut list = vec![PHYSICAL_MONITOR::default(); n as usize];
        GetPhysicalMonitorsFromHMONITOR(mon, &mut list).ok()?;
        let r = list.first().and_then(|m| f(m.hPhysicalMonitor));
        let _ = DestroyPhysicalMonitors(&list);
        r
    }
}

fn brightness_range(h: HANDLE) -> Option<(u32, u32, u32)> {
    let (mut lo, mut now, mut hi) = (0, 0, 0);
    let ok = unsafe { GetMonitorBrightness(h, &mut lo, &mut now, &mut hi) };
    (ok != 0 && hi > lo).then_some((lo, now, hi))
}

pub fn brightness() -> Option<f32> {
    with_monitor(|h| {
        brightness_range(h).map(|(lo, now, hi)| (now.saturating_sub(lo)) as f32 / (hi - lo) as f32)
    })
}

fn set_brightness(v: f32) {
    with_monitor(|h| {
        let (lo, _, hi) = brightness_range(h)?;
        unsafe { SetMonitorBrightness(h, lo + (v * (hi - lo) as f32).round() as u32) };
        Some(())
    });
}

// the new brightness
pub fn nudge_brightness(by: f32) -> Option<f32> {
    let v = (brightness()? + by).clamp(0.0, 1.0);
    set_brightness(v);
    Some(v)
}

// ---- radios ----

fn radio(kind: RadioKind) -> Option<Radio> {
    let all = Radio::GetRadiosAsync().ok()?.join().ok()?;
    (&all).into_iter().find(|r| r.Kind() == Ok(kind))
}

fn radio_on(kind: RadioKind) -> Option<bool> {
    radio(kind)?.State().ok().map(|s| s == RadioState::On)
}

fn set_radio(kind: RadioKind, on: bool) -> Option<()> {
    if Radio::RequestAccessAsync().ok()?.join().ok()? != RadioAccessStatus::Allowed {
        return None;
    }
    let to = if on { RadioState::On } else { RadioState::Off };
    radio(kind)?.SetStateAsync(to).ok()?.join().ok().map(|_| ())
}

// ---- registry ----

const theme: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
const explorer: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced");

fn get(key: PCWSTR, name: PCWSTR) -> Option<u32> {
    let (mut v, mut n) = (0u32, 4u32);
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut _ as *mut _),
            Some(&mut n),
        )
    };
    (r == ERROR_SUCCESS).then_some(v)
}

fn set(key: PCWSTR, name: PCWSTR, v: u32) {
    unsafe {
        let _ = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            REG_DWORD.0,
            Some(&v as *const _ as *const _),
            4,
        );
    }
}

fn announce(what: PCWSTR) {
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(what.0 as isize),
            SMTO_ABORTIFHUNG,
            100,
            None,
        );
    }
}

fn refresh_folders() {
    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
        let mut last = None;
        while let Ok(h) = FindWindowExW(None, last, w!("CabinetWClass"), None) {
            let _ = PostMessageW(Some(h), WM_COMMAND, WPARAM(41504), LPARAM(0)); // Refresh
            last = Some(h);
        }
    }
}

// ---- mouse ----

fn acceleration() -> Option<bool> {
    let mut m = [0i32; 3];
    unsafe {
        SystemParametersInfoW(SPI_GETMOUSE, 0, Some(m.as_mut_ptr() as *mut _), Default::default())
            .ok()?;
    }
    Some(m[2] != 0)
}

fn set_acceleration(on: bool) {
    let mut m = if on { [6i32, 10, 1] } else { [0; 3] };
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_SETMOUSE,
            0,
            Some(m.as_mut_ptr() as *mut _),
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        );
    }
}

// only reads. Game mode belongs to Glint's bar, so it stays `None` here
fn read() -> State {
    let mut s = State::default();
    if let Ok(e) = endpoint(eRender) {
        s.sliders[VOLUME] = unsafe { e.GetMasterVolumeLevelScalar().ok() };
    }
    s.sliders[BRIGHTNESS] = brightness();
    s.sliders[TICK] = Some(sound::level());
    s.sliders[SCALE] = Some(zoom::to_slider(zoom::get()));
    s.muted = muted(eRender).unwrap_or(false);
    s.toggles[WIFI] = radio_on(RadioKind::WiFi);
    s.toggles[BLUETOOTH] = radio_on(RadioKind::Bluetooth);
    s.toggles[MIC] = muted(eCapture).map(|m| !m);
    s.toggles[DARK] = Some(get(theme, w!("AppsUseLightTheme")) == Some(0));
    s.toggles[ACCEL] = acceleration();
    s.toggles[EXTENSIONS] = Some(get(explorer, w!("HideFileExt")) == Some(0));
    s.toggles[HIDDEN] = Some(get(explorer, w!("Hidden")) == Some(1));
    s.toggles[AUTOSTART] = Some(autostart::enabled());
    s.toggles[TINT] = Some(config::TINT.get());
    s.toggles[SWITCHER] = Some(config::SWITCHER.get());
    s.toggles[SNAP] = Some(config::SNAP.get());
    s.toggles[CLIPS] = Some(config::CLIPS.get());
    s.toggles[SECOND] = Some(config::SECOND.get());
    s.toggles[POPUP] = Some(config::POPUP.get());
    s.toggles[CLOCK] = Some(config::CLOCK.get());
    s.toggles[WEATHER] = Some(config::WEATHER.get());
    s.toggles[MUSIC] = Some(config::MUSIC.get());
    s.toggles[MONO] = Some(theme::tint_amount() > 0.0);
    s.toggles[TITLES] = Some(config::TITLES.get());
    s.toggles[WALL] = Some(config::WALL.get());
    s.toggles[UPDATES] = Some(config::UPDATES.get());
    s.toggles[AWAKE] = Some(AWAKE_ON.load(Ordering::Relaxed));
    s.toggles[HOGS] = Some(config::HOGS.get());
    s.toggles[FROZEN] = Some(config::FROZEN.get());
    s.toggles[QUIT] = Some(config::QUIT.get());
    s.toggles[SHELF] = Some(config::SHELF.get());
    s.toggles[DESKTOPS] = Some(config::DESKTOPS.get());
    s.toggles[NET] = Some(config::NET.get());
    s.toggles[METERS] = Some(config::METERS.get());
    s.toggles[SNOW] = Some(config::SNOW.get());
    s.toggles[FLIES] = Some(config::FIREFLIES.get());
    s.sliders[GLASS..].copy_from_slice(&theme::sliders());
    s
}

fn slide(which: usize, v: f32) {
    match which {
        VOLUME => {
            if let Ok(e) = endpoint(eRender) {
                unsafe {
                    let _ = e.SetMasterVolumeLevelScalar(v, std::ptr::null());
                }
            }
        }
        BRIGHTNESS => set_brightness(v),
        _ => {}
    }
}

fn toggle(which: usize, on: bool) {
    match which {
        WIFI => {
            set_radio(RadioKind::WiFi, on);
        }
        BLUETOOTH => {
            set_radio(RadioKind::Bluetooth, on);
        }
        MIC => set_muted(eCapture, !on),
        DARK => {
            set(theme, w!("AppsUseLightTheme"), !on as u32);
            set(theme, w!("SystemUsesLightTheme"), !on as u32);
            announce(w!("ImmersiveColorSet"));
        }
        ACCEL => set_acceleration(on),
        AUTOSTART => autostart::set(on),
        SWITCHER => config::SWITCHER.set(on),
        SNAP => config::SNAP.set(on),
        CLIPS => config::CLIPS.set(on),
        POPUP => config::POPUP.set(on),
        EXTENSIONS => {
            set(explorer, w!("HideFileExt"), !on as u32);
            refresh_folders();
        }
        HIDDEN => {
            set(explorer, w!("Hidden"), if on { 1 } else { 2 });
            refresh_folders();
        }
        _ => {}
    }
}

// keep only the newest position of each slider, so dragging never lags behind
fn coalesce(cmds: Vec<Cmd>) -> ([Option<f32>; max_sliders], Vec<Cmd>) {
    let mut latest = [None; max_sliders];
    let mut rest = Vec::new();
    for c in cmds {
        match c {
            Cmd::Slide(i, v) => latest[i] = Some(v),
            c => rest.push(c),
        }
    }
    (latest, rest)
}

pub fn watch(tx: Sender<Feed>, target: isize) -> Sender<Cmd> {
    let (send, rx) = channel::<Cmd>();
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        while let Ok(first) = rx.recv() {
            let cmds = std::iter::once(first).chain(rx.try_iter()).collect();
            let (latest, rest) = coalesce(cmds);
            for (i, v) in latest.into_iter().enumerate() {
                if let Some(v) = v {
                    slide(i, v);
                }
            }
            if rest.is_empty() {
                continue;
            }
            for c in rest {
                match c {
                    Cmd::Mute(on) => set_muted(eRender, on),
                    Cmd::Toggle(i, on) => toggle(i, on),
                    _ => {}
                }
            }
            // report what really happened, not what was asked
            if tx.send(Feed::Settings(read())).is_err() {
                return;
            }
            unsafe {
                let _ = PostMessageW(Some(HWND(target as *mut _)), WM_FEED, WPARAM(0), LPARAM(0));
            }
        }
    });
    send
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragging_keeps_only_the_latest() {
        let (latest, rest) = coalesce(vec![
            Cmd::Slide(VOLUME, 0.1),
            Cmd::Refresh,
            Cmd::Slide(VOLUME, 0.9),
            Cmd::Slide(BRIGHTNESS, 0.5),
        ]);
        assert_eq!(latest[..2], [Some(0.9), Some(0.5)]);
        assert!(latest[2..].iter().all(Option::is_none));
        assert_eq!(rest.len(), 1);
    }
}
