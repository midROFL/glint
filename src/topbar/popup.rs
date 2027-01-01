// What shows when the volume keys are pressed. The keyboard hook keeps those keys from
// Windows, so its own popup stays away. Ctrl and the volume keys change the brightness.
// Some keyboards, knobs and headsets go around the hook though, so when Windows' popup
// shows up anyway it gets hidden and this one shows instead.

use crate::render::{pad, Backdrop, Renderer, Surface};
use crate::{anim, blit, capture, config, desk, links, settings, winbar};
use std::cell::RefCell;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Instant;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq)]
pub enum Key {
    Mute,
    Volume(f32),
    Brightness(f32),
    // Windows' own popup tried to show
    Shown,
}

// what a key did
pub struct Level {
    pub glyph: &'static str,
    pub name: String,
    // None when it can't be changed
    pub value: Option<f32>,
    pub muted: bool,
}

const cls: PCWSTR = w!("GlintPopup");
const WM_KEY: u32 = WM_APP + 1;
const WM_LEVEL: u32 = WM_APP + 2;
const stays: u32 = 1600;
static WINDOW: AtomicIsize = AtomicIsize::new(0);

pub const wide: f32 = 250.0;
pub const tall: f32 = 56.0;

struct Popup {
    hwnd: HWND,
    renderer: Renderer,
    keys: Sender<Key>,
    levels: Receiver<Level>,
    level: Option<Level>,
    back: Option<Backdrop>,
    at: POINT,
    scale: f32,
    shown: bool,
    leaving: Option<Instant>,
}

thread_local! {
    static POPUP: RefCell<Option<Popup>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Popup) -> R) -> Option<R> {
    POPUP.with(|p| p.try_borrow_mut().ok().and_then(|mut p| p.as_mut().map(f)))
}

// from the keyboard hook, so it can't wait for anything
pub fn press(key: Key) {
    let (kind, by) = match key {
        Key::Mute => (0, 0.0),
        Key::Volume(by) => (1, by),
        Key::Brightness(by) => (2, by),
        Key::Shown => (3, 0.0),
    };
    let h = HWND(WINDOW.load(Ordering::Relaxed) as *mut _);
    unsafe {
        let _ = PostMessageW(Some(h), WM_KEY, WPARAM(kind), LPARAM((by * 100.0).round() as isize));
    }
}

// `last` is the volume from last time. If Windows' popup shows and it hasn't changed,
// it was probably for brightness
fn act(keys: &[Key], last: &mut (Option<f32>, bool)) -> Level {
    let (mut volume, mut brightness, mut mute) = (0.0, None, false);
    for k in keys {
        match k {
            Key::Mute => mute = !mute,
            Key::Volume(by) => volume += by,
            Key::Brightness(by) => *brightness.get_or_insert(0.0) += by,
            Key::Shown => {}
        }
    }
    if mute {
        settings::flip_mute();
    }
    if volume != 0.0 {
        settings::nudge_volume(volume);
    }
    if let Some(by) = brightness {
        let value = settings::nudge_brightness(by);
        return Level { glyph: "\u{E706}", name: "Brightness".into(), value, muted: false };
    }
    let before = *last;
    *last = settings::volume();
    let (value, muted) = *last;
    if keys.iter().all(|k| *k == Key::Shown) && *last == before {
        if let Some(value) = settings::brightness() {
            let name = "Brightness".into();
            return Level { glyph: "\u{E706}", name, value: Some(value), muted: false };
        }
    }
    let name = links::output_name().unwrap_or("No sound output".into());
    Level { glyph: if muted { "\u{E74F}" } else { "\u{E767}" }, name, value, muted }
}

fn work(keys: Receiver<Key>, levels: Sender<Level>, target: isize) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let mut last = settings::volume();
    while let Ok(first) = keys.recv() {
        // a held key comes faster than some monitors can follow
        let all: Vec<Key> = std::iter::once(first).chain(keys.try_iter()).collect();
        if levels.send(act(&all, &mut last)).is_err() {
            return;
        }
        unsafe {
            let h = HWND(target as *mut _);
            let _ = PostMessageW(Some(h), WM_LEVEL, WPARAM(0), LPARAM(0));
        }
    }
}

impl Popup {
    fn px(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    fn show(&mut self) {
        while let Ok(l) = self.levels.try_recv() {
            self.level = Some(l);
        }
        self.leaving = None;
        if !self.shown {
            let mut p = POINT::default();
            unsafe {
                let _ = GetCursorPos(&mut p);
            }
            self.scale = desk::scale_at(p);
            let work = desk::monitor(p).rcWork;
            let (w, h) = (self.px(wide + pad * 2.0), self.px(tall + pad * 2.0));
            self.at =
                POINT { x: (work.left + work.right - w) / 2, y: work.bottom - h - self.px(16.0) };
            self.back = capture(self.at, w, h);
            self.shown = true;
        }
        self.draw();
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, keep);
            let _ = KillTimer(Some(self.hwnd), 2);
            SetTimer(Some(self.hwnd), 1, stays, None);
        }
    }

    fn draw(&mut self) {
        let Some(level) = &self.level else { return };
        let (w, h) = (self.px(wide + pad * 2.0), self.px(tall + pad * 2.0));
        let Ok(s) = Surface::new(w, h) else { return };
        if self.renderer.draw_popup(&s, self.scale, self.back.as_ref(), level).is_ok() {
            blit(self.hwnd, self.at, &s, 255);
        }
    }

    fn leave(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), 1);
            SetTimer(Some(self.hwnd), 2, anim::frame, None);
        }
        self.leaving = Some(Instant::now());
    }

    fn fade(&mut self) {
        let Some(since) = self.leaving else { return };
        let t = anim::ease(since, anim::close);
        desk::set_alpha(self.hwnd, ((1.0 - t) * 255.0) as u8);
        if t >= 1.0 {
            self.shown = false;
            self.leaving = None;
            unsafe {
                let _ = KillTimer(Some(self.hwnd), 2);
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_KEY => {
            let by = lp.0 as f32 / 100.0;
            let key = match wp.0 {
                0 => Key::Mute,
                1 => Key::Volume(by),
                2 => Key::Brightness(by),
                _ => Key::Shown,
            };
            with(|p| p.keys.send(key));
        }
        WM_LEVEL => {
            with(Popup::show);
        }
        WM_TIMER if wp.0 == 1 => {
            with(Popup::leave);
        }
        WM_TIMER => {
            with(Popup::fade);
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}

// Windows' volume popup is a small strip near the bottom middle of a screen. Alt+Tab
// and Snap layouts use the same window class, so size and spot tell them apart
fn is_windows_popup(h: HWND) -> bool {
    let mut name = [0u16; 64];
    let n = unsafe { GetClassNameW(h, &mut name) } as usize;
    if String::from_utf16_lossy(&name[..n]) != "XamlExplorerHostIslandWindow" {
        return false;
    }
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(h, &mut r);
    }
    let mon =
        desk::monitor(POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 }).rcMonitor;
    let scale = unsafe { GetDpiForWindow(h) } as f32 / 96.0;
    let off_middle = (r.left + r.right) - (mon.left + mon.right);
    off_middle.abs() <= 4
        && ((r.bottom - r.top) as f32) <= 100.0 * scale
        && r.top > (mon.top + mon.bottom) / 2
}

unsafe extern "system" fn on_show(
    _: HWINEVENTHOOK,
    _: u32,
    h: HWND,
    object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if object != OBJID_WINDOW.0 {
        return;
    }
    winbar::showed(h);
    if config::POPUP.get() && is_windows_popup(h) {
        let _ = ShowWindow(h, SW_HIDE);
        press(Key::Shown);
    }
}

pub fn start(instance: HINSTANCE) -> Result<()> {
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            lpszClassName: cls,
            ..Default::default()
        };
        RegisterClassW(&class);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            cls,
            w!("Glint volume"),
            WS_POPUP,
            0,
            0,
            10,
            10,
            None,
            None,
            Some(instance),
            None,
        )?;
        let (keys, key_rx) = channel();
        let (level_tx, levels) = channel();
        let target = hwnd.0 as isize;
        std::thread::spawn(move || work(key_rx, level_tx, target));
        let popup = Popup {
            hwnd,
            renderer: Renderer::new()?,
            keys,
            levels,
            level: None,
            back: None,
            at: POINT::default(),
            scale: 1.0,
            shown: false,
            leaving: None,
        };
        POPUP.with(|p| *p.borrow_mut() = Some(popup));
        WINDOW.store(target, Ordering::Relaxed);
        SetWinEventHook(
            EVENT_OBJECT_SHOW,
            EVENT_OBJECT_SHOW,
            None,
            Some(on_show),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
    }
    Ok(())
}
