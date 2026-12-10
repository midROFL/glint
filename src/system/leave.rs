// The screen for restarting and shutting down. It covers the main monitor, offers every way
// out in one row and counts down to the one that was asked for, so walking away still gets
// it done. Esc, Cancel or a click on the empty part backs out

use crate::render::{hit, rc, Backdrop, Rc, Renderer, Surface};
use crate::{anim, blit, capture, desk, sound, to_front};
use std::cell::RefCell;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::Instant;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const cls: PCWSTR = w!("GlintLeave");
const WM_SHOW: u32 = WM_APP + 1;
static WINDOW: AtomicIsize = AtomicIsize::new(0);

// glyph, name, and how the countdown says it
pub const choices: [(&str, &str, &str); 5] = [
    ("\u{E72E}", "Lock", "Locking"),
    ("\u{E708}", "Sleep", "Going to sleep"),
    ("\u{E777}", "Restart", "Restarting"),
    ("\u{E7E8}", "Shut down", "Shutting down"),
    ("\u{F3B1}", "Sign out", "Signing out"),
];
const wait: u64 = 30;

const step: f32 = 124.0;
pub const ring: f32 = 76.0;

// where each choice's circle is, on a screen `w` by `h`
pub fn circle(i: usize, w: f32, h: f32) -> Rc {
    let left = (w - step * choices.len() as f32) / 2.0;
    rc(left + step * i as f32 + (step - ring) / 2.0, h * 0.42 - ring / 2.0, ring, ring)
}

// the name under it, which can be clicked too
pub fn name(i: usize, w: f32, h: f32) -> Rc {
    let c = circle(i, w, h);
    rc(c.left - 20.0, c.bottom + 8.0, ring + 40.0, 22.0)
}

pub fn countdown(w: f32, h: f32) -> Rc {
    rc(0.0, circle(0, w, h).bottom + 64.0, w, 24.0)
}

pub fn cancel(w: f32, h: f32) -> Rc {
    rc((w - 120.0) / 2.0, countdown(w, h).bottom + 18.0, 120.0, 34.0)
}

// choices go 0 to 4, and one past them is Cancel
pub fn spot(x: f32, y: f32, w: f32, h: f32) -> Option<usize> {
    let n = choices.len();
    let on = |i| hit(&circle(i, w, h), x, y) || hit(&name(i, w, h), x, y);
    (0..n).find(|&i| on(i)).or(hit(&cancel(w, h), x, y).then_some(n))
}

pub struct View {
    // the one the countdown is for
    pub asked: usize,
    // where the keyboard is
    pub picked: usize,
    pub hover: Option<usize>,
    pub left: u64,
}

pub fn act(i: usize) {
    unsafe {
        match i {
            0 => {
                let _ = LockWorkStation();
            }
            1 => {
                let _ = SetSuspendState(false, false, false);
            }
            _ => {
                let flag = ["/r", "/s", "/l"][i - 2];
                let mut args = vec![flag];
                // signing out takes no wait
                if flag != "/l" {
                    args.extend(["/t", "0"]);
                }
                let _ = std::process::Command::new("shutdown").args(args).spawn();
            }
        }
    }
}

struct Leave {
    hwnd: HWND,
    renderer: Renderer,
    back: Option<Backdrop>,
    mon: RECT,
    scale: f32,
    view: View,
    since: Instant,
}

thread_local! {
    static LEAVE: RefCell<Option<Leave>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Leave) -> R) -> Option<R> {
    LEAVE.with(|l| l.try_borrow_mut().ok().and_then(|mut l| l.as_mut().map(f)))
}

impl Leave {
    fn size(&self) -> (f32, f32) {
        let m = &self.mon;
        ((m.right - m.left) as f32 / self.scale, (m.bottom - m.top) as f32 / self.scale)
    }

    fn open(&mut self, asked: usize) {
        let (mon, scale) = desk::primary();
        self.mon = mon;
        self.scale = scale;
        let at = POINT { x: mon.left, y: mon.top };
        // before showing up, so it's the screen and not this
        self.back = capture(at, mon.right - mon.left, mon.bottom - mon.top);
        self.view = View { asked, picked: asked, hover: None, left: wait };
        self.since = Instant::now();
        self.draw(0);
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOW);
            // the bars are always on top too, so get in front of them
            let keep = SWP_NOMOVE | SWP_NOSIZE;
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, keep);
            SetTimer(Some(self.hwnd), 1, anim::frame, None);
            SetTimer(Some(self.hwnd), 2, 1000, None);
        }
        to_front(self.hwnd);
    }

    fn draw(&mut self, alpha: u8) {
        let m = self.mon;
        let Ok(s) = Surface::new(m.right - m.left, m.bottom - m.top) else { return };
        let (w, h) = self.size();
        if self.renderer.draw_leave(&s, self.scale, self.back.as_ref(), (w, h), &self.view).is_ok()
        {
            blit(self.hwnd, POINT { x: m.left, y: m.top }, &s, alpha);
        }
    }

    fn redraw(&mut self) {
        let alpha = (anim::ease(self.since, anim::open) * 255.0) as u8;
        self.draw(alpha);
    }

    fn close(&mut self) {
        self.back = None;
        unsafe {
            let _ = KillTimer(Some(self.hwnd), 1);
            let _ = KillTimer(Some(self.hwnd), 2);
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    fn at(&self, x: f32, y: f32) -> Option<usize> {
        let (w, h) = self.size();
        spot(x, y, w, h)
    }
}

// from any thread. `asked` is which of the choices to count down to
pub fn show(asked: usize) {
    unsafe {
        let hwnd = HWND(WINDOW.load(Ordering::Relaxed) as *mut _);
        let _ = PostMessageW(Some(hwnd), WM_SHOW, WPARAM(asked), LPARAM(0));
    }
}

// the screen goes away first, so it isn't in the way of what comes next
fn choose(i: usize) {
    with(Leave::close);
    if i < choices.len() {
        act(i);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let xy = || {
        let s = with(|l| l.scale).unwrap_or(1.0);
        ((lp.0 & 0xFFFF) as i16 as f32 / s, ((lp.0 >> 16) & 0xFFFF) as i16 as f32 / s)
    };
    match msg {
        WM_SHOW => {
            with(|l| l.open(wp.0.min(choices.len() - 1)));
        }
        // fading in
        WM_TIMER if wp.0 == 1 => {
            with(|l| {
                l.redraw();
                if anim::ease(l.since, anim::open) >= 1.0 {
                    let _ = KillTimer(Some(hwnd), 1);
                }
            });
        }
        WM_TIMER => {
            let due = with(|l| {
                l.view.left = l.view.left.saturating_sub(1);
                l.redraw();
                (l.view.left == 0).then_some(l.view.asked)
            });
            if let Some(i) = due.flatten() {
                choose(i);
            }
        }
        WM_MOUSEMOVE => {
            let (x, y) = xy();
            with(|l| {
                let hover = l.at(x, y);
                if hover != l.view.hover {
                    l.view.hover = hover;
                    if hover.is_some() {
                        sound::tick();
                    }
                    l.redraw();
                }
            });
        }
        WM_LBUTTONUP => {
            let (x, y) = xy();
            // the empty part backs out too
            let i = with(|l| l.at(x, y)).flatten().unwrap_or(choices.len());
            choose(i);
        }
        WM_KEYDOWN => {
            let key = VIRTUAL_KEY(wp.0 as u16);
            let n = choices.len();
            let pick = with(|l| {
                let p = &mut l.view.picked;
                match key {
                    VK_ESCAPE => return Some(n),
                    VK_RETURN | VK_SPACE => return Some(*p),
                    VK_LEFT => *p = (*p + n - 1) % n,
                    VK_RIGHT | VK_TAB => *p = (*p + 1) % n,
                    _ => return None,
                }
                sound::tick();
                l.redraw();
                None
            });
            if let Some(i) = pick.flatten() {
                choose(i);
            }
        }
        // clicking somewhere else, like the other monitor, backs out
        WM_ACTIVATE if wp.0 & 0xFFFF == WA_INACTIVE as usize => {
            with(Leave::close);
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
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        RegisterClassW(&class);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            cls,
            w!("Glint leave"),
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
        let leave = Leave {
            hwnd,
            renderer: Renderer::new()?,
            back: None,
            mon: RECT::default(),
            scale: 1.0,
            view: View { asked: 3, picked: 3, hover: None, left: wait },
            since: Instant::now(),
        };
        LEAVE.with(|l| *l.borrow_mut() = Some(leave));
        WINDOW.store(hwnd.0 as isize, Ordering::Relaxed);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_spot_can_be_hit() {
        for (w, h) in [(1280.0, 720.0), (2560.0, 1440.0), (1024.0, 768.0)] {
            for i in 0..choices.len() {
                let c = circle(i, w, h);
                let mid = ((c.left + c.right) / 2.0, (c.top + c.bottom) / 2.0);
                assert_eq!(spot(mid.0, mid.1, w, h), Some(i));
                assert!(c.left >= 0.0 && c.right <= w);
                if i > 0 {
                    assert!(name(i - 1, w, h).right <= name(i, w, h).left);
                }
            }
            let c = cancel(w, h);
            assert_eq!(spot(c.left + 2.0, c.top + 2.0, w, h), Some(choices.len()));
            assert_eq!(spot(2.0, 2.0, w, h), None);
            assert!(c.bottom < h);
        }
    }
}
