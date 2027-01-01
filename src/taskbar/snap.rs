// Window snapping: hold Shift while dragging a window to drop it into a zone, or
// move the window in use between zones with Win+Alt+Left and Right.

use crate::config;
use crate::desk;
use crate::render::{Rc, Renderer, Surface};
use crate::{blit, sound, titles};
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_LAYOUT: u32 = WM_APP + 1;
pub const WM_STEP: u32 = WM_APP + 2;
// for Alt+drag, since Windows doesn't know that's a drag
pub const WM_GRAB: u32 = WM_APP + 3;
pub const WM_DROP: u32 = WM_APP + 4;
const cls: PCWSTR = w!("GlintSnap");

static DRAGGING: AtomicBool = AtomicBool::new(false);
static WINDOW: AtomicIsize = AtomicIsize::new(0);

type Zone = (f32, f32, f32, f32);

// parts of the screen as left, top, right, bottom
const third: f32 = 1.0 / 3.0;
pub const layouts: [&[Zone]; 5] = [
    &[(0.0, 0.0, 0.5, 1.0), (0.5, 0.0, 1.0, 1.0)],
    &[(0.0, 0.0, third, 1.0), (third, 0.0, 2.0 * third, 1.0), (2.0 * third, 0.0, 1.0, 1.0)],
    &[(0.0, 0.0, 2.0 * third, 1.0), (2.0 * third, 0.0, 1.0, 1.0)],
    &[(0.0, 0.0, 0.25, 1.0), (0.25, 0.0, 0.75, 1.0), (0.75, 0.0, 1.0, 1.0)],
    &[(0.0, 0.0, 0.5, 0.5), (0.5, 0.0, 1.0, 0.5), (0.0, 0.5, 0.5, 1.0), (0.5, 0.5, 1.0, 1.0)],
];

fn saved() -> usize {
    let n = config::get("layout").and_then(|s| s.parse().ok());
    n.filter(|&n| n < layouts.len()).unwrap_or(0)
}

fn save(n: usize) {
    config::set("layout", &n.to_string());
}

fn zone_rects(layout: usize, work: &RECT) -> Vec<RECT> {
    let (w, h) = ((work.right - work.left) as f32, (work.bottom - work.top) as f32);
    let x = |f: f32| work.left + (w * f).round() as i32;
    let y = |f: f32| work.top + (h * f).round() as i32;
    layouts[layout]
        .iter()
        .map(|z| RECT { left: x(z.0), top: y(z.1), right: x(z.2), bottom: y(z.3) })
        .collect()
}

fn zone_at(zones: &[RECT], p: POINT) -> Option<usize> {
    zones.iter().position(|z| p.x >= z.left && p.x < z.right && p.y >= z.top && p.y < z.bottom)
}

// where the window goes next, counting from the zone it's in now, if any
fn neighbor(zones: &[RECT], now: &RECT, right: bool) -> usize {
    let near = |a: i32, b: i32| (a - b).abs() < 12;
    let inside = zones.iter().position(|z| {
        near(z.left, now.left)
            && near(z.top, now.top)
            && near(z.right, now.right)
            && near(z.bottom, now.bottom)
    });
    let n = zones.len();
    match (inside, right) {
        (Some(i), true) => (i + 1) % n,
        (Some(i), false) => (i + n - 1) % n,
        (None, true) => n - 1,
        (None, false) => 0,
    }
}

struct Snap {
    hwnd: HWND,
    renderer: Renderer,
    layout: usize,
    // the window being dragged
    held: Option<HWND>,
    // what's on screen: monitor, zones, the one under the mouse
    shown: Option<(RECT, Vec<RECT>, Option<usize>)>,
}

thread_local! {
    static SNAP: RefCell<Option<Snap>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Snap) -> R) -> Option<R> {
    SNAP.with(|s| s.try_borrow_mut().ok().and_then(|mut s| s.as_mut().map(f)))
}

pub fn dragging() -> bool {
    DRAGGING.load(Ordering::Relaxed)
}

pub fn tell(msg: u32, n: usize) {
    let h = HWND(WINDOW.load(Ordering::Relaxed) as *mut _);
    unsafe {
        let _ = PostMessageW(Some(h), msg, WPARAM(n), LPARAM(0));
    }
}

fn cursor() -> POINT {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    p
}

fn can_resize(h: HWND) -> bool {
    let style = unsafe { GetWindowLongPtrW(h, GWL_STYLE) } as u32;
    style & WS_THICKFRAME.0 != 0 || titles::sizable(h)
}

// whether the mouse has it by an edge
fn resizing(h: HWND, p: POINT) -> bool {
    let at = (p.x as u16 as u32) | ((p.y as u16 as u32) << 16);
    let mut r = 0usize;
    unsafe {
        let lp = LPARAM(at as i32 as isize);
        SendMessageTimeoutW(h, WM_NCHITTEST, WPARAM(0), lp, SMTO_ABORTIFHUNG, 50, Some(&mut r));
    }
    (HTLEFT..=HTBOTTOMRIGHT).contains(&(r as u32))
}

pub fn visible_rect(h: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    unsafe {
        DwmGetWindowAttribute(
            h,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut _ as *mut _,
            size_of::<RECT>() as u32,
        )
        .ok()?;
    }
    Some(r)
}

fn place(h: HWND, to: &RECT) {
    unsafe {
        if IsHungAppWindow(h).as_bool() {
            return;
        }
        if IsZoomed(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        let mut whole = RECT::default();
        let Some(seen) = visible_rect(h).filter(|_| GetWindowRect(h, &mut whole).is_ok()) else {
            return;
        };
        // windows are a little bigger than they look
        let x = to.left - (seen.left - whole.left);
        let y = to.top - (seen.top - whole.top);
        let w = to.right + (whole.right - seen.right) - x;
        let tall = to.bottom + (whole.bottom - seen.bottom) - y;
        let keep = SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
        let _ = SetWindowPos(h, None, x, y, w, tall, keep);
    }
}

impl Snap {
    fn start(&mut self, h: HWND) {
        if !config::SNAP.get() || !can_resize(h) || resizing(h, cursor()) {
            return;
        }
        self.held = Some(h);
        DRAGGING.store(true, Ordering::Relaxed);
        unsafe { SetTimer(Some(self.hwnd), 1, 15, None) };
    }

    fn follow(&mut self) {
        let shift = unsafe { GetAsyncKeyState(VK_SHIFT.0 as i32) } < 0;
        if !shift {
            return self.hide();
        }
        let p = cursor();
        let work = desk::monitor(p).rcWork;
        let zones = zone_rects(self.layout, &work);
        let on = zone_at(&zones, p);
        let now = Some((work, zones, on));
        if now != self.shown {
            if on.is_some() && on != self.shown.as_ref().and_then(|s| s.2) {
                sound::tick();
            }
            self.shown = now;
            self.draw();
        }
    }

    fn draw(&mut self) {
        let Some((work, zones, on)) = &self.shown else { return };
        let Ok(s) = Surface::new(work.right - work.left, work.bottom - work.top) else {
            return;
        };
        let at = POINT { x: work.left, y: work.top };
        let k = desk::scale_at(at);
        let local: Vec<Rc> = zones
            .iter()
            .map(|z| Rc {
                left: (z.left - work.left) as f32 / k,
                top: (z.top - work.top) as f32 / k,
                right: (z.right - work.left) as f32 / k,
                bottom: (z.bottom - work.top) as f32 / k,
            })
            .collect();
        if self.renderer.draw_zones(&s, k, &local, *on, self.layout).is_ok() {
            blit(self.hwnd, at, &s, 255);
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
                let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, keep);
            }
        }
    }

    fn hide(&mut self) {
        if self.shown.take().is_some() {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }

    // the window to move and where, if it was dropped on a zone
    fn drop(&mut self) -> Option<(HWND, RECT)> {
        DRAGGING.store(false, Ordering::Relaxed);
        unsafe {
            let _ = KillTimer(Some(self.hwnd), 1);
        }
        let h = self.held.take()?;
        let to = self.shown.as_ref().and_then(|(_, zones, on)| zones.get((*on)?).copied());
        self.hide();
        Some((h, to?))
    }

    fn set_layout(&mut self, n: usize) {
        if n < layouts.len() && n != self.layout {
            self.layout = n;
            save(n);
            self.follow();
        }
    }

    fn step(&self, right: bool) -> Option<(HWND, RECT)> {
        let h = unsafe { GetForegroundWindow() };
        if !config::SNAP.get()
            || !can_resize(h)
            || !desk::windows().iter().any(|w| w.hwnd == h.0 as isize)
        {
            return None;
        }
        let now = visible_rect(h)?;
        let mid = POINT { x: (now.left + now.right) / 2, y: (now.top + now.bottom) / 2 };
        let zones = zone_rects(self.layout, &desk::monitor(mid).rcWork);
        Some((h, zones[neighbor(&zones, &now, right)]))
    }
}

unsafe extern "system" fn on_event(
    _: HWINEVENTHOOK,
    event: u32,
    h: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if event == EVENT_SYSTEM_MOVESIZESTART {
        with(|s| s.start(h));
    } else if let Some((h, to)) = with(Snap::drop).flatten() {
        place(h, &to);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            with(Snap::follow);
        }
        WM_LAYOUT => {
            with(|s| s.set_layout(wp.0));
        }
        WM_STEP => {
            if let Some((h, to)) = with(|s| s.step(wp.0 == 1)).flatten() {
                place(h, &to);
            }
        }
        WM_GRAB => {
            with(|s| s.start(HWND(wp.0 as *mut _)));
        }
        WM_DROP => {
            if let Some((h, to)) = with(Snap::drop).flatten() {
                place(h, &to);
            }
        }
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
            ..Default::default()
        };
        RegisterClassW(&class);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            cls,
            w!("Glint zones"),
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
        let snap =
            Snap { hwnd, renderer: Renderer::new()?, layout: saved(), held: None, shown: None };
        SNAP.with(|s| *s.borrow_mut() = Some(snap));
        WINDOW.store(hwnd.0 as isize, Ordering::Relaxed);

        let (from, to) = (EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND);
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        SetWinEventHook(from, to, None, Some(on_event), 0, 0, flags);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const work: RECT = RECT { left: 100, top: 26, right: 2020, bottom: 1046 };

    #[test]
    fn zones_cover_the_screen_once() {
        for layout in 0..layouts.len() {
            let zones = zone_rects(layout, &work);
            let area = |r: &RECT| (r.right - r.left) as i64 * (r.bottom - r.top) as i64;
            assert_eq!(zones.iter().map(area).sum::<i64>(), area(&work));
            for (i, z) in zones.iter().enumerate() {
                let mid = POINT { x: (z.left + z.right) / 2, y: (z.top + z.bottom) / 2 };
                assert_eq!(zone_at(&zones, mid), Some(i));
            }
            assert_eq!(zone_at(&zones, POINT { x: 0, y: 0 }), None);
        }
    }

    #[test]
    fn moving_between_zones_goes_around() {
        let zones = zone_rects(1, &work);
        assert_eq!(neighbor(&zones, &zones[0], true), 1);
        assert_eq!(neighbor(&zones, &zones[2], true), 0);
        assert_eq!(neighbor(&zones, &zones[0], false), 2);
        // from anywhere else, the nearest side it's headed for
        assert_eq!(neighbor(&zones, &work, true), 2);
        assert_eq!(neighbor(&zones, &work, false), 0);
    }
}
