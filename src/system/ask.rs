// a card under the top bar like a notification, asking one thing with two buttons, or
// telling one thing with a single button. Updates and the hog warning use it
use crate::render::{hit, pad, rc, Backdrop, Rc, Renderer, Surface};
use crate::{blit, capture, desk, hogs, sound, updates};
use std::cell::RefCell;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const ask_cls: PCWSTR = w!("GlintAsk");
const WM_ASK: u32 = WM_APP + 1;
const WM_HIDE: u32 = WM_APP + 2;

static WINDOW: AtomicIsize = AtomicIsize::new(0);
// the newest one wins when another comes before the first is answered
static ASKING: Mutex<Option<Question>> = Mutex::new(None);

pub enum Question {
    // a newer release, as its tag and download link
    Update { tag: String, link: String },
    Hog { pid: u32, name: String, glyph: &'static str, body: String },
    Frozen { pid: u32, name: String },
    // just letting you know, with one button to put it away
    Told { title: String, body: String },
}

// glyph, title, body and the two buttons
pub fn words(q: &Question) -> (&str, String, String, &str, &str) {
    match q {
        Question::Update { tag, .. } => {
            let mine = env!("CARGO_PKG_VERSION");
            let body = format!("Version {tag} is out. You have {mine}.");
            ("\u{E895}", "Want to update Glint now?".into(), body, "Yes", "No")
        }
        Question::Hog { name, glyph, body, .. } => {
            (glyph, format!("{name} is slowing things down"), body.clone(), "End task", "Ignore")
        }
        Question::Frozen { name, .. } => {
            let body = "End it now, or wait for it to come back".into();
            ("\u{E916}", format!("{name} isn't responding"), body, "End task", "Wait")
        }
        Question::Told { title, body } => ("\u{E895}", title.clone(), body.clone(), "", "OK"),
    }
}

// from any thread
pub fn ask(q: Question) {
    if let Ok(mut a) = ASKING.lock() {
        *a = Some(q);
    }
    unsafe {
        let hwnd = HWND(WINDOW.load(Ordering::Relaxed) as *mut _);
        let _ = PostMessageW(Some(hwnd), WM_ASK, WPARAM(0), LPARAM(0));
    }
}

// when a frozen app comes back by itself
pub fn take_back(pid: u32) {
    let Ok(mut a) = ASKING.lock() else { return };
    if matches!(*a, Some(Question::Frozen { pid: p, .. }) if p == pid) {
        *a = None;
        unsafe {
            let hwnd = HWND(WINDOW.load(Ordering::Relaxed) as *mut _);
            let _ = PostMessageW(Some(hwnd), WM_HIDE, WPARAM(0), LPARAM(0));
        }
    }
}

pub const ask_w: f32 = 320.0;
pub const ask_h: f32 = 86.0;

pub fn yes_rect() -> Rc {
    rc(pad + ask_w - 160.0, pad + ask_h - 38.0, 76.0, 28.0)
}

pub fn no_rect() -> Rc {
    rc(pad + ask_w - 76.0, pad + ask_h - 38.0, 64.0, 28.0)
}

struct Card {
    hwnd: HWND,
    renderer: Renderer,
    back: Option<Backdrop>,
    at: POINT,
    scale: f32,
    // true is yes
    hover: Option<bool>,
}

thread_local! {
    static CARD: RefCell<Option<Card>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Card) -> R) -> Option<R> {
    CARD.with(|c| c.try_borrow_mut().ok().and_then(|mut c| c.as_mut().map(f)))
}

impl Card {
    fn px(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    fn draw(&mut self) {
        let Ok(asking) = ASKING.lock() else { return };
        let Some(q) = asking.as_ref() else { return };
        let (w, h) = (self.px(ask_w + pad * 2.0), self.px(ask_h + pad * 2.0));
        let Ok(s) = Surface::new(w, h) else { return };
        if self.renderer.draw_ask(&s, self.scale, self.back.as_ref(), q, self.hover).is_ok() {
            blit(self.hwnd, self.at, &s, 255);
        }
    }

    fn show(&mut self) {
        let (mon, scale) = desk::primary();
        self.scale = scale;
        let work = desk::monitor(POINT { x: mon.left, y: mon.top }).rcWork;
        let (w, h) = (self.px(ask_w + pad * 2.0), self.px(ask_h + pad * 2.0));
        self.at = POINT { x: (work.left + work.right - w) / 2, y: work.top };
        self.back = capture(self.at, w, h);
        self.hover = None;
        self.draw();
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
    }

    fn button_at(&self, x: f32, y: f32) -> Option<bool> {
        // a card with only one button has no yes
        let one = ASKING.lock().is_ok_and(|a| matches!(*a, Some(Question::Told { .. })));
        if !one && hit(&yes_rect(), x, y) {
            Some(true)
        } else {
            hit(&no_rect(), x, y).then_some(false)
        }
    }
}

fn answer(hwnd: HWND, yes: bool) {
    unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
    match ASKING.lock().ok().and_then(|mut a| a.take()) {
        Some(Question::Update { tag, link }) => updates::answer(tag, link, yes),
        Some(Question::Hog { pid, name, .. } | Question::Frozen { pid, name }) if yes => {
            hogs::end(pid, &name)
        }
        _ => {}
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let xy = || {
        let s = with(|c| c.scale).unwrap_or(1.0);
        ((lp.0 & 0xFFFF) as i16 as f32 / s, ((lp.0 >> 16) & 0xFFFF) as i16 as f32 / s)
    };
    match msg {
        WM_ASK => {
            with(|c| c.show());
        }
        WM_HIDE => {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        WM_MOUSEMOVE => {
            let (x, y) = xy();
            with(|c| {
                let hover = c.button_at(x, y);
                if hover != c.hover {
                    c.hover = hover;
                    if hover.is_some() {
                        sound::tick();
                    }
                    c.draw();
                }
            });
        }
        WM_LBUTTONUP => {
            let (x, y) = xy();
            if let Some(yes) = with(|c| c.button_at(x, y)).flatten() {
                answer(hwnd, yes);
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
            lpszClassName: ask_cls,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        RegisterClassW(&class);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            ask_cls,
            w!("Glint"),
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
        WINDOW.store(hwnd.0 as isize, Ordering::Relaxed);
        let card = Card {
            hwnd,
            renderer: Renderer::new()?,
            back: None,
            at: POINT::default(),
            scale: 1.0,
            hover: None,
        };
        CARD.with(|c| *c.borrow_mut() = Some(card));
    }
    Ok(())
}
