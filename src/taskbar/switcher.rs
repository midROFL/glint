// Alt+Tab with live pictures of the windows. The keyboard hook tells us what was pressed

use crate::desk::{self, Hit};
use crate::feed::{self, Win};
use crate::render::{hit, Backdrop, Renderer, Surface};
use crate::thumbs::{self, Thumbs};
use crate::{blit, capture, hook, sound, to_front};
use std::cell::RefCell;
use std::sync::atomic::{AtomicIsize, Ordering};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_MENU};
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_STEP: u32 = WM_APP + 1;
pub const WM_DONE: u32 = WM_APP + 2;
pub const WM_CANCEL: u32 = WM_APP + 3;
const cls: PCWSTR = w!("GlintSwitcher");
// a quick tap switches without showing anything
const patience: u32 = 50;
static WINDOW: AtomicIsize = AtomicIsize::new(0);

struct Switcher {
    hwnd: HWND,
    renderer: Renderer,
    wins: Vec<Win>,
    selected: usize,
    thumbs: Option<Thumbs>,
    back: Option<Backdrop>,
    at: POINT,
    scale: f32,
    // windows in the order they were last used, newest first
    used: Vec<isize>,
}

thread_local! {
    static SWITCHER: RefCell<Option<Switcher>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Switcher) -> R) -> Option<R> {
    SWITCHER.with(|s| s.try_borrow_mut().ok().and_then(|mut s| s.as_mut().map(f)))
}

pub fn tell(msg: u32, back: bool) {
    let h = HWND(WINDOW.load(Ordering::Relaxed) as *mut _);
    unsafe {
        let _ = PostMessageW(Some(h), msg, WPARAM(back as usize), LPARAM(0));
    }
}

fn next(now: usize, n: usize, back: bool) -> usize {
    (now + if back { n - 1 } else { 1 }) % n
}

// Last used first, like Windows does it. Stacking order alone doesn't work, since a
// minimized window drops to the bottom and Alt+Tab would get to it last. Windows that
// haven't been used since Glint started go after, in stacking order
fn recent(used: &[isize]) -> Vec<Win> {
    let order = feed::all_windows();
    let mut wins = desk::windows();
    wins.sort_by_key(|w| {
        let last = used.iter().position(|&h| h == w.hwnd).unwrap_or(usize::MAX);
        (last, order.iter().position(|h| h.0 as isize == w.hwnd))
    });
    wins
}

unsafe extern "system" fn on_front(
    _: HWINEVENTHOOK,
    _: u32,
    h: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    with(|s| {
        s.used.retain(|&u| u != h.0 as isize);
        s.used.insert(0, h.0 as isize);
        s.used.truncate(100);
    });
}

impl Switcher {
    fn step(&mut self, back: bool) {
        if self.wins.is_empty() {
            let mut p = POINT::default();
            unsafe {
                let _ = GetCursorPos(&mut p);
            }
            self.scale = desk::scale_at(p);
            let work = desk::monitor(p).rcWork;
            let room = (work.right - work.left) as f32 / self.scale;
            self.wins = recent(&self.used);
            let (n, wide) = thumbs::fit(self.wins.len(), room);
            self.wins.truncate(n);
            let (w, h) = self.pixels(thumbs::size(n, wide));
            self.at =
                POINT { x: (work.left + work.right - w) / 2, y: (work.top + work.bottom - h) / 2 };
            unsafe { SetTimer(Some(self.hwnd), 1, patience, None) };
            // slow, so get it done while waiting anyway
            self.back = capture(self.at, w, h);
            let front = unsafe { GetForegroundWindow() }.0 as isize;
            // with nothing in front, the first one is where to go
            let Some(first) = self.wins.first() else { return };
            let away = !back && first.hwnd != front;
            self.selected = if away { self.wins.len() - 1 } else { 0 };
        }
        self.selected = next(self.selected, self.wins.len(), back);
        if self.thumbs.is_some() {
            sound::tick();
            self.draw();
        }
    }

    fn pixels(&self, (w, h): (f32, f32)) -> (i32, i32) {
        ((w * self.scale).round() as i32, (h * self.scale).round() as i32)
    }

    fn show(&mut self) {
        if self.wins.is_empty() {
            return;
        }
        let mut t = Thumbs::new(String::new(), self.wins.clone(), self.room(), None);
        t.start(self.hwnd);
        self.thumbs = Some(t);
        self.draw();
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, keep);
        }
    }

    fn room(&self) -> f32 {
        let work = desk::monitor(self.at).rcWork;
        (work.right - work.left) as f32 / self.scale
    }

    fn draw(&mut self) {
        let Some(t) = &self.thumbs else { return };
        let (w, h) = self.pixels(t.size());
        let Ok(s) = Surface::new(w, h) else { return };
        let (back, hover) = (self.back.as_ref(), Some(Hit::Thumb(self.selected)));
        if self.renderer.draw_thumbs(&s, self.scale, back, t, 0, hover).is_ok() {
            blit(self.hwnd, self.at, &s, 255);
            t.place(self.scale, 255);
        }
    }

    fn close(&mut self) -> Option<HWND> {
        let chosen = self.wins.get(self.selected).map(|w| HWND(w.hwnd as *mut _));
        self.wins.clear();
        self.thumbs = None;
        self.back = None;
        unsafe {
            let _ = KillTimer(Some(self.hwnd), 1);
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        chosen
    }

    fn pick(&mut self, x: f32, y: f32) -> bool {
        let Some(t) = &self.thumbs else { return false };
        let found = (0..t.wins.len()).find(|&i| hit(&thumbs::card(i, t.wide), x, y));
        self.selected = found.unwrap_or(self.selected);
        found.is_some()
    }
}

fn done() {
    hook::stop_switching();
    // after the borrow ends, since this can pump messages
    if let Some(h) = with(Switcher::close).flatten() {
        unsafe {
            if IsIconic(h).as_bool() {
                let _ = ShowWindowAsync(h, SW_RESTORE);
            }
        }
        to_front(h);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_STEP => {
            with(|s| s.step(wp.0 != 0));
        }
        WM_DONE => done(),
        WM_CANCEL => {
            with(Switcher::close);
        }
        WM_TIMER => {
            // the release can go unseen, on the lock screen for example
            if GetAsyncKeyState(VK_MENU.0 as i32) >= 0 {
                done();
            } else if with(|s| s.thumbs.is_none()).unwrap_or(false) {
                with(Switcher::show);
            }
        }
        WM_LBUTTONUP => {
            let picked = with(|s| {
                let (x, y) = ((lp.0 & 0xFFFF) as i16, ((lp.0 >> 16) & 0xFFFF) as i16);
                s.pick(x as f32 / s.scale, y as f32 / s.scale)
            });
            if picked == Some(true) {
                done();
            }
        }
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}

pub fn start(instance: HINSTANCE) -> Result<()> {
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            lpszClassName: cls,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        RegisterClassW(&class);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            cls,
            w!("Glint windows"),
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
        let switcher = Switcher {
            hwnd,
            renderer: Renderer::new()?,
            wins: Vec::new(),
            selected: 0,
            thumbs: None,
            back: None,
            at: POINT::default(),
            scale: 1.0,
            used: Vec::new(),
        };
        SWITCHER.with(|s| *s.borrow_mut() = Some(switcher));
        WINDOW.store(hwnd.0 as isize, Ordering::Relaxed);
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(on_front),
            0,
            0,
            flags,
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn goes_around_both_ways() {
        assert_eq!((next(0, 3, false), next(2, 3, false)), (1, 0));
        assert_eq!((next(0, 3, true), next(2, 3, true)), (2, 1));
        assert_eq!((next(0, 1, false), next(0, 1, true)), (0, 0));
    }
}
