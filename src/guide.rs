// a few screens about what there is, shown the first time

use crate::render::{hit, pad, rc, Backdrop, Rc, Renderer, Surface};
use crate::{blit, capture, desk, sound};
use std::cell::RefCell;
use std::path::PathBuf;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const cls: PCWSTR = w!("GlintGuide");

pub const wide: f32 = 440.0;
pub const tall: f32 = 270.0;

pub struct Screen {
    pub glyph: &'static str,
    pub title: &'static str,
    // what to press, and what it does
    pub lines: &'static [(&'static str, &'static str)],
}

pub const screens: [Screen; 5] = [
    Screen {
        glyph: "\u{E721}",
        title: "Find anything",
        lines: &[
            ("Windows key", "Opens the launcher, then just type"),
            ("45*1.2", "Works out sums"),
            (":heart", "Finds emoji"),
            ("lock", "Runs commands, like sleep or mute"),
            ("Win+Shift+V", "Recent copies"),
        ],
    },
    Screen {
        glyph: "\u{E71D}",
        title: "The taskbar",
        lines: &[
            ("Hover", "Live pictures of an app's windows"),
            ("Scroll", "Switches between its windows"),
            ("Ctrl+scroll", "Changes its volume"),
            ("Middle click", "Opens another window"),
            ("Right click", "Recent files and more"),
        ],
    },
    Screen {
        glyph: "\u{E7C4}",
        title: "Your windows",
        lines: &[
            ("Alt+Tab", "Switches windows"),
            ("Shift+drag", "Drops a window into a zone"),
            ("1 to 5", "Changes the zones while dragging"),
            ("Win+Alt+\u{2190} \u{2192}", "Moves the window you're using"),
        ],
    },
    Screen {
        glyph: "\u{E823}",
        title: "The top bar",
        lines: &[
            ("Clock", "A calendar, a timer and alarms"),
            ("Song", "What's playing"),
            ("Arrow", "Tray icons"),
            ("Gear", "Settings"),
            ("Bell", "Notifications"),
        ],
    },
    Screen {
        glyph: "\u{E771}",
        title: "Make it yours",
        lines: &[
            ("Look", "Themes, widgets and other monitors, in Settings"),
            ("Options", "Everything else, in Settings"),
            ("weather Paris", "Type it in the launcher for a weather widget"),
            ("Ctrl+volume", "Changes the brightness"),
            ("Welcome", "Type it in the launcher to see this again"),
        ],
    },
];

pub fn back_rect() -> Rc {
    rc(pad + 14.0, pad + tall - 40.0, 80.0, 28.0)
}

pub fn next_rect() -> Rc {
    rc(pad + wide - 94.0, pad + tall - 40.0, 80.0, 28.0)
}

// where a line starts, from the top of the panel
pub fn line_top(i: usize) -> f32 {
    58.0 + i as f32 * 32.0
}

struct Guide {
    hwnd: HWND,
    renderer: Renderer,
    page: usize,
    // true is the next button
    hover: Option<bool>,
    back: Option<Backdrop>,
    at: POINT,
    scale: f32,
}

thread_local! {
    static GUIDE: RefCell<Option<Guide>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Guide) -> R) -> Option<R> {
    GUIDE.with(|g| g.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

// only there once it has been seen
fn file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Glint").join("guide.txt"))
}

impl Guide {
    fn px(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    fn draw(&mut self) {
        let (w, h) = (self.px(wide + pad * 2.0), self.px(tall + pad * 2.0));
        let Ok(s) = Surface::new(w, h) else { return };
        let (page, hover) = (self.page, self.hover);
        if self.renderer.draw_guide(&s, self.scale, self.back.as_ref(), page, hover).is_ok() {
            blit(self.hwnd, self.at, &s, 255);
        }
    }

    fn prepare(&mut self) {
        let (mon, scale) = desk::primary();
        self.scale = scale;
        let (w, h) = (self.px(wide + pad * 2.0), self.px(tall + pad * 2.0));
        self.at = POINT { x: (mon.left + mon.right - w) / 2, y: (mon.top + mon.bottom - h) / 2 };
        self.back = capture(self.at, w, h);
        self.page = 0;
        self.hover = None;
        self.draw();
    }

    fn button_at(&self, x: f32, y: f32) -> Option<bool> {
        if hit(&next_rect(), x, y) {
            return Some(true);
        }
        (self.page > 0 && hit(&back_rect(), x, y)).then_some(false)
    }

    fn mouse(&mut self, x: f32, y: f32) {
        let hover = self.button_at(x, y);
        if hover != self.hover {
            self.hover = hover;
            if hover.is_some() {
                sound::tick();
            }
            self.draw();
        }
    }

    // false after the last screen
    fn step(&mut self, next: bool) -> bool {
        if next && self.page + 1 == screens.len() {
            return false;
        }
        self.page = if next { self.page + 1 } else { self.page.saturating_sub(1) };
        self.draw();
        true
    }
}

pub fn show() {
    if let Some(h) = with(|g| {
        g.prepare();
        g.hwnd
    }) {
        unsafe {
            let _ = ShowWindow(h, SW_SHOW);
            let _ = SetForegroundWindow(h);
        }
    }
}

fn close(hwnd: HWND) {
    unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
    if let Some(f) = file() {
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(f, "seen");
    }
}

fn step(hwnd: HWND, next: bool) {
    if with(|g| g.step(next)) == Some(false) {
        close(hwnd);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let xy = || {
        let s = with(|g| g.scale).unwrap_or(1.0);
        ((lp.0 & 0xFFFF) as i16 as f32 / s, ((lp.0 >> 16) & 0xFFFF) as i16 as f32 / s)
    };
    match msg {
        // once, after everything else has started
        WM_TIMER => {
            let _ = KillTimer(Some(hwnd), 1);
            show();
        }
        WM_MOUSEMOVE => {
            let (x, y) = xy();
            with(|g| g.mouse(x, y));
        }
        WM_LBUTTONUP => {
            let (x, y) = xy();
            if let Some(next) = with(|g| g.button_at(x, y)).flatten() {
                step(hwnd, next);
            }
        }
        WM_KEYDOWN => match VIRTUAL_KEY(wp.0 as u16) {
            VK_ESCAPE => close(hwnd),
            VK_RIGHT | VK_RETURN => step(hwnd, true),
            VK_LEFT => step(hwnd, false),
            _ => {}
        },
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
            w!("Welcome to Glint"),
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
        let guide = Guide {
            hwnd,
            renderer: Renderer::new()?,
            page: 0,
            hover: None,
            back: None,
            at: POINT::default(),
            scale: 1.0,
        };
        GUIDE.with(|g| *g.borrow_mut() = Some(guide));
        if file().is_some_and(|f| !f.exists()) {
            SetTimer(Some(hwnd), 1, 1500, None);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_screen_fits() {
        for s in &screens {
            assert!(pad + line_top(s.lines.len()) <= back_rect().top, "{}", s.title);
        }
    }
}
