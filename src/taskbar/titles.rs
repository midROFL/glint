// Hides the title bars Windows draws, on every app window. Apps that draw their own, like
// browsers, have nothing to hide and are left alone. The edges go too, or a strip of them
// would stay along the top. That leaves nothing to grab, so holding Alt moves the window
// from anywhere, and with the right button resizes it.
//
// Each window it changes is marked with our process id, so they can all be put back later,
// even by the helper that cleans up when Glint is killed. The id keeps that helper off the
// windows of a Glint started since, like after an update.

use crate::hook::{self, magic};
use crate::{config, desk, feed, snap};
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const mark: PCWSTR = w!("GlintTitle");
const WM_SWITCH: u32 = WM_APP + 1;
const caption: u32 = WS_CAPTION.0;
const edges: u32 = WS_THICKFRAME.0;
const smallest: i32 = 160;
// pixels the mouse goes before it's a drag and not a click
const slack: i32 = 4;

static ON: AtomicBool = AtomicBool::new(false);
static WATCHER: AtomicU32 = AtomicU32::new(0);
static MOUSE: AtomicU32 = AtomicU32::new(0);

// Who changed it, and whether it could be resized. Process ids are multiples of four, so the
// last bit is free for that
fn marked(h: HWND) -> Option<(u32, bool)> {
    let id = unsafe { GetPropW(h, mark) };
    let n = id.0 as u32;
    (!id.is_invalid()).then_some((n & !1, n & 1 == 1))
}

pub fn sizable(h: HWND) -> bool {
    marked(h).is_some_and(|m| m.1)
}

fn style(h: HWND) -> u32 {
    unsafe { GetWindowLongPtrW(h, GWL_STYLE) as u32 }
}

fn restyle(h: HWND, to: u32, r: &RECT, corners: DWM_WINDOW_CORNER_PREFERENCE) {
    unsafe {
        SetWindowLongPtrW(h, GWL_STYLE, to as isize);
        let _ = DwmSetWindowAttribute(
            h,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corners as *const _ as *const _,
            size_of_val(&corners) as u32,
        );
        let keep = SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS | SWP_FRAMECHANGED;
        let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, keep);
    }
}

// whether Windows draws its title bar, which leaves room above what the app draws
fn has_bar(h: HWND) -> bool {
    if style(h) & caption != caption {
        return false;
    }
    let (mut top, mut r) = (POINT::default(), RECT::default());
    unsafe {
        if !ClientToScreen(h, &mut top).as_bool() || GetWindowRect(h, &mut r).is_err() {
            return false;
        }
        (top.y - r.top) as f32 >= 24.0 * GetDpiForWindow(h) as f32 / 96.0
    }
}

thread_local! {
    // tells when a window we changed moves. Asked for one app at a time, since every
    // mouse move counts as something moving too
    static MOVES: RefCell<Vec<(HWND, HWINEVENTHOOK)>> = const { RefCell::new(Vec::new()) };
}

fn watch(h: HWND) {
    let e = EVENT_OBJECT_LOCATIONCHANGE;
    MOVES.with_borrow_mut(|all| unsafe {
        all.retain(|&(old, hook)| {
            let open = IsWindow(Some(old)).as_bool();
            if !open {
                let _ = UnhookWinEvent(hook);
            }
            open
        });
        let mut pid = 0;
        let thread = GetWindowThreadProcessId(h, Some(&mut pid));
        all.push((
            h,
            SetWinEventHook(e, e, None, Some(on_move), pid, thread, WINEVENT_OUTOFCONTEXT),
        ));
    });
}

// Without a title bar Windows maximizes over the whole screen, bars and all
fn fit(h: HWND) {
    let mut r = RECT::default();
    unsafe {
        if !IsZoomed(h).as_bool() || marked(h).is_none() || GetWindowRect(h, &mut r).is_err() {
            return;
        }
        let mid = POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 };
        let w = desk::monitor(mid).rcWork;
        if r.left < w.left || r.top < w.top || r.right > w.right || r.bottom > w.bottom {
            let keep = SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
            let _ = SetWindowPos(h, None, w.left, w.top, w.right - w.left, w.bottom - w.top, keep);
        }
    }
}

unsafe extern "system" fn on_move(
    _: HWINEVENTHOOK,
    _: u32,
    h: HWND,
    object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if object == OBJID_WINDOW.0 {
        fit(h);
    }
}

fn hide(h: HWND) {
    unsafe {
        if !ON.load(Ordering::Relaxed)
            || IsIconic(h).as_bool()
            || IsHungAppWindow(h).as_bool()
            || !feed::is_app(h)
            || !has_bar(h)
        {
            return;
        }
        // the edges are mostly see-through, so what's left goes where the window seemed to be
        let Some(seen) = snap::visible_rect(h) else { return };
        let was = style(h);
        let id = std::process::id() | (was & edges != 0) as u32;
        // apps running as administrator refuse this, and couldn't be changed anyway
        if SetPropW(h, mark, Some(HANDLE(id as usize as *mut _))).is_ok() {
            restyle(h, was & !(caption | edges), &seen, DWMWCP_ROUND);
            watch(h);
        }
    }
}

// the ones a certain Glint changed, or all of them
pub fn restore(by: Option<u32>) {
    for h in feed::all_windows() {
        let Some((id, sizable)) = marked(h) else { continue };
        let mut r = RECT::default();
        unsafe {
            if by.is_some_and(|b| b != id)
                || IsHungAppWindow(h).as_bool()
                || GetWindowRect(h, &mut r).is_err()
            {
                continue;
            }
            let mut to = style(h) | caption;
            if sizable {
                to |= edges;
                let dpi = GetDpiForWindow(h);
                // one pixel of an edge is the outline, the rest can't be seen
                let edge = GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi)
                    + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
                    - 1;
                r.left -= edge;
                r.right += edge;
                r.bottom += edge;
                if IsZoomed(h).as_bool() {
                    r.top -= edge;
                }
            }
            // where a minimized one is now isn't where it belongs
            if IsIconic(h).as_bool() {
                SetWindowLongPtrW(h, GWL_STYLE, to as isize);
            } else {
                restyle(h, to, &r, DWMWCP_DEFAULT);
            }
            let _ = RemovePropW(h, mark);
        }
    }
}

unsafe extern "system" fn on_event(
    _: HWINEVENTHOOK,
    _: u32,
    h: HWND,
    object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if object == OBJID_WINDOW.0 {
        hide(h);
    }
}

fn switch(on: bool) {
    if on {
        feed::all_windows().into_iter().for_each(hide);
        if MOUSE.load(Ordering::Relaxed) == 0 {
            std::thread::spawn(watch_mouse);
        }
    } else {
        for (_, hook) in MOVES.take() {
            unsafe {
                let _ = UnhookWinEvent(hook);
            }
        }
        restore(None);
        let id = MOUSE.swap(0, Ordering::Relaxed);
        if id != 0 {
            unsafe {
                let _ = PostThreadMessageW(id, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
    }
}

pub fn set(on: bool) {
    config::TITLES.set(on);
    ON.store(on, Ordering::Relaxed);
    unsafe {
        let id = WATCHER.load(Ordering::Relaxed);
        let _ = PostThreadMessageW(id, WM_SWITCH, WPARAM(on as usize), LPARAM(0));
    }
}

// On its own thread, since a slow app would hold everything up
pub fn start() {
    ON.store(config::TITLES.get(), Ordering::Relaxed);
    std::thread::spawn(|| unsafe {
        let mut m = MSG::default();
        // makes the queue, so nothing sent from here on gets lost
        let _ = PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE);
        WATCHER.store(GetCurrentThreadId(), Ordering::Relaxed);
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        for e in [EVENT_OBJECT_SHOW, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND] {
            SetWinEventHook(e, e, None, Some(on_event), 0, 0, flags);
        }
        switch(ON.load(Ordering::Relaxed));
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            if m.message == WM_SWITCH && m.hwnd.is_invalid() {
                switch(m.wParam.0 == 1);
            }
            DispatchMessageW(&m);
        }
    });
}

pub fn stop() {
    ON.store(false, Ordering::Relaxed);
    restore(None);
}

// ---- Alt and drag, with the right button to resize ----

#[derive(Clone, Copy)]
struct Drag {
    h: HWND,
    from: POINT,
    // where the window's corner is from the mouse
    corner: POINT,
    // how it was at the start, and whether the left and top sides move, when resizing
    size: Option<(RECT, bool, bool)>,
    moved: bool,
    last: Instant,
}

thread_local! {
    static DRAG: Cell<Option<Drag>> = const { Cell::new(None) };
}

// Not on the thread above, or a slow app would freeze the mouse too
fn watch_mouse() {
    unsafe {
        MOUSE.store(GetCurrentThreadId(), Ordering::Relaxed);
        let Ok(hook) = SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), None, 0) else {
            MOUSE.store(0, Ordering::Relaxed);
            return;
        };
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {}
        let _ = UnhookWindowsHookEx(hook);
    }
}

unsafe extern "system" fn on_mouse(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let m = &*(lp.0 as *const MSLLHOOKSTRUCT);
        if m.dwExtraInfo != magic && take(wp.0 as u32, m.pt) {
            return LRESULT(1);
        }
    }
    CallNextHookEx(None, code, wp, lp)
}

// true when it's ours and the app shouldn't see it
fn take(msg: u32, p: POINT) -> bool {
    match (msg, DRAG.get()) {
        (WM_LBUTTONDOWN | WM_RBUTTONDOWN, None) => grab(p, msg == WM_RBUTTONDOWN),
        (WM_MOUSEMOVE, Some(mut d)) => {
            let far = (p.x - d.from.x).abs().max((p.y - d.from.y).abs());
            if !d.moved && far < slack {
                return false;
            }
            if !d.moved {
                d.moved = true;
                if d.size.is_none() {
                    d.corner = loosen(d.h, d.corner);
                    snap::tell(snap::WM_GRAB, d.h.0 as usize);
                }
            }
            // some mice report a thousand times a second
            if d.last.elapsed() > Duration::from_millis(8) {
                d.last = Instant::now();
                carry(&d, p);
            }
            DRAG.set(Some(d));
            false
        }
        (WM_LBUTTONUP | WM_RBUTTONUP, Some(d)) if d.size.is_some() == (msg == WM_RBUTTONUP) => {
            DRAG.set(None);
            if d.moved {
                carry(&d, p);
                if d.size.is_none() {
                    snap::tell(snap::WM_DROP, 0);
                }
            } else {
                click(d.size.is_some());
            }
            true
        }
        _ => false,
    }
}

fn grab(p: POINT, right: bool) -> bool {
    let held = |k: VIRTUAL_KEY| unsafe { GetAsyncKeyState(k.0 as i32) } < 0;
    if !held(VK_MENU) || held(VK_CONTROL) {
        return false;
    }
    let mut r = RECT::default();
    unsafe {
        let h = GetAncestor(WindowFromPoint(p), GA_ROOT);
        if marked(h).is_none() || GetWindowRect(h, &mut r).is_err() {
            return false;
        }
        if right && (!sizable(h) || IsZoomed(h).as_bool()) {
            return false;
        }
        hook::mask();
        let _ = SetForegroundWindow(h);
        let corner = POINT { x: r.left - p.x, y: r.top - p.y };
        // the sides nearest the mouse are the ones that move
        let size = right.then_some((r, p.x < (r.left + r.right) / 2, p.y < (r.top + r.bottom) / 2));
        DRAG.set(Some(Drag { h, from: p, corner, size, moved: false, last: Instant::now() }));
    }
    true
}

// a maximized window goes back to its own size first, with its top middle at the mouse
fn loosen(h: HWND, corner: POINT) -> POINT {
    unsafe {
        let mut w =
            WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        if !IsZoomed(h).as_bool() || GetWindowPlacement(h, &mut w).is_err() {
            return corner;
        }
        let _ = ShowWindowAsync(h, SW_RESTORE);
        let r = w.rcNormalPosition;
        POINT { x: (r.left - r.right) / 2, y: -20 }
    }
}

fn resized(d: &Drag, p: POINT) -> Option<RECT> {
    let (mut r, left, top) = d.size?;
    let (x, y) = (p.x - d.from.x, p.y - d.from.y);
    if left {
        r.left = (r.left + x).min(r.right - smallest);
    } else {
        r.right = (r.right + x).max(r.left + smallest);
    }
    if top {
        r.top = (r.top + y).min(r.bottom - smallest);
    } else {
        r.bottom = (r.bottom + y).max(r.top + smallest);
    }
    Some(r)
}

fn carry(d: &Drag, p: POINT) {
    let mut keep = SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
    let r = resized(d, p).unwrap_or_else(|| {
        keep |= SWP_NOSIZE;
        RECT { left: p.x + d.corner.x, top: p.y + d.corner.y, right: 0, bottom: 0 }
    });
    unsafe {
        let _ = SetWindowPos(d.h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, keep);
    }
}

// It never moved, so it was just an Alt+click. Hand it to the app
fn click(right: bool) {
    let button = |flags| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT { dwFlags: flags, dwExtraInfo: magic, ..Default::default() },
        },
    };
    let (down, up) = if right {
        (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP)
    } else {
        (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP)
    };
    let seq = [button(down), button(up)];
    unsafe { SendInput(&seq, size_of::<INPUT>() as i32) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resizing_moves_the_nearest_corner() {
        let r = RECT { left: 100, top: 100, right: 600, bottom: 500 };
        let go = |left, top, x, y| {
            let d = Drag {
                h: HWND::default(),
                from: POINT { x: 300, y: 300 },
                corner: POINT::default(),
                size: Some((r, left, top)),
                moved: true,
                last: Instant::now(),
            };
            resized(&d, POINT { x: 300 + x, y: 300 + y }).unwrap()
        };
        assert_eq!(go(false, false, 50, 20), RECT { right: 650, bottom: 520, ..r });
        assert_eq!(go(true, true, 50, -20), RECT { left: 150, top: 80, ..r });
        // never turned inside out
        assert_eq!(go(true, false, 9000, 0).left, 600 - smallest);
        assert_eq!(go(false, false, -9000, 0).right, 100 + smallest);
    }
}
