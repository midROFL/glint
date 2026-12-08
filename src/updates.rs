// keeps the installed Glint up to date from its GitHub releases. Only the installed
// copy updates, so a build you run yourself is never replaced

use crate::render::{hit, pad, rc, Backdrop, Rc, Renderer, Surface};
use crate::{blit, capture, desk, flags, install, sound, weather, WM_EXIT};
use std::cell::RefCell;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use windows::core::*;
use windows::Data::Json::JsonArray;
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const ask_cls: PCWSTR = w!("GlintUpdate");
const WM_ASK: u32 = WM_APP + 1;

static RESTART: AtomicBool = AtomicBool::new(false);
static WINDOW: AtomicIsize = AtomicIsize::new(0);
// the newer release found, as its tag and download link
static FOUND: Mutex<Option<(String, String)>> = Mutex::new(None);
// what was said no to, so the hourly check doesn't keep asking
static DECLINED: Mutex<String> = Mutex::new(String::new());

// release tags are versions like 1.6, and 1.6.0 is the same
fn version(text: &str) -> Option<Vec<u32>> {
    let mut v: Vec<u32> = text.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    while v.len() > 1 && v.last() == Some(&0) {
        v.pop();
    }
    Some(v)
}

// the newest release with a glint.exe, as its tag and download link. Other releases,
// like the Firefox add-on's, have tags that aren't versions
fn newest(text: &str) -> Option<(String, String)> {
    let all = JsonArray::Parse(&HSTRING::from(text)).ok()?;
    let mut best: Option<(Vec<u32>, String, String)> = None;
    for i in 0..all.Size().ok()? {
        let Ok(r) = all.GetObjectAt(i) else { continue };
        let flag = |k: &str| r.GetNamedBoolean(&k.into()).unwrap_or(false);
        if flag("draft") || flag("prerelease") {
            continue;
        }
        let tag = r.GetNamedString(&"tag_name".into()).map(|s| s.to_string()).unwrap_or_default();
        let Some(v) = version(&tag) else { continue };
        let Ok(assets) = r.GetNamedArray(&"assets".into()) else { continue };
        let link = (0..assets.Size().unwrap_or(0)).find_map(|j| {
            let a = assets.GetObjectAt(j).ok()?;
            (a.GetNamedString(&"name".into()).ok()? == "glint.exe")
                .then(|| a.GetNamedString(&"browser_download_url".into()).ok())?
        });
        if let Some(link) = link {
            if best.as_ref().is_none_or(|b| v > b.0) {
                best = Some((v, tag, link.to_string()));
            }
        }
    }
    best.map(|b| (b.1, b.2))
}

// Windows lets a running program be renamed, so the old one moves aside
fn swap(exe: &Path, link: &str) -> std::io::Result<()> {
    let bad = || std::io::Error::other("the download wasn't a program");
    let (host, path) =
        link.strip_prefix("https://").and_then(|l| l.split_once('/')).ok_or_else(bad)?;
    let body = weather::download(host, &format!("/{path}")).map_err(std::io::Error::other)?;
    if !body.starts_with(b"MZ") {
        return Err(bad());
    }
    let (new, old) = (exe.with_file_name("glint-new.exe"), exe.with_file_name("glint-old.exe"));
    std::fs::write(&new, &body)?;
    let _ = std::fs::remove_file(&old);
    std::fs::rename(exe, &old)?;
    if let Err(e) = std::fs::rename(&new, exe) {
        let _ = std::fs::rename(&old, exe);
        return Err(e);
    }
    Ok(())
}

fn say(text: &str) {
    unsafe {
        MessageBoxW(None, &HSTRING::from(text), w!("Glint"), MB_OK | MB_SETFOREGROUND);
    }
}

// by hand, it says what it found; on its own, it only speaks up to ask
fn check(by_hand: bool) {
    let me = std::env::current_exe().unwrap_or_default();
    let installed = install::installed()
        .is_some_and(|i| i.to_string_lossy().eq_ignore_ascii_case(&me.to_string_lossy()));
    if !installed {
        if by_hand {
            say("This copy of Glint isn't the installed one, so it doesn't update itself.");
        }
        return;
    }
    let text = weather::download("api.github.com", "/repos/midROFL/glint/releases")
        .map(|b| String::from_utf8_lossy(&b).into_owned());
    let Some((tag, link)) = text.ok().and_then(|t| newest(&t)) else {
        if by_hand {
            say("Glint couldn't check for updates. Is the internet on?");
        }
        return;
    };
    let mine = env!("CARGO_PKG_VERSION");
    if version(&tag) <= version(mine) {
        if by_hand {
            say(&format!("Glint {mine} is the newest version."));
        }
        return;
    }
    if !by_hand && DECLINED.lock().is_ok_and(|d| *d == tag) {
        return;
    }
    if let Ok(mut f) = FOUND.lock() {
        *f = Some((tag, link));
    }
    unsafe {
        let _ = PostMessageW(
            Some(HWND(WINDOW.load(Ordering::Relaxed) as *mut _)),
            WM_ASK,
            WPARAM(0),
            LPARAM(0),
        );
    }
}

fn update(tag: String, link: String) {
    let Some(exe) = install::installed() else { return };
    if let Err(e) = swap(&exe, &link) {
        return say(&format!("Glint couldn't update to {tag}.\n\n{e}"));
    }
    install::list_version(&tag);
    RESTART.store(true, Ordering::Relaxed);
    if let Ok(h) = unsafe { FindWindowW(crate::cls, None) } {
        unsafe {
            let _ = PostMessageW(Some(h), WM_EXIT, WPARAM(0), LPARAM(0));
        }
    }
}

fn in_background(f: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        f();
    });
}

pub fn check_now() {
    in_background(|| check(true));
}

// the question, in a card under the top bar like a notification
pub const ask_w: f32 = 290.0;
pub const ask_h: f32 = 86.0;

pub fn yes_rect() -> Rc {
    rc(pad + ask_w - 148.0, pad + ask_h - 38.0, 64.0, 28.0)
}

pub fn no_rect() -> Rc {
    rc(pad + ask_w - 76.0, pad + ask_h - 38.0, 64.0, 28.0)
}

struct Ask {
    hwnd: HWND,
    renderer: Renderer,
    back: Option<Backdrop>,
    at: POINT,
    scale: f32,
    body: String,
    // true is yes
    hover: Option<bool>,
}

thread_local! {
    static ASK: RefCell<Option<Ask>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Ask) -> R) -> Option<R> {
    ASK.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

impl Ask {
    fn px(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    fn draw(&mut self) {
        let (w, h) = (self.px(ask_w + pad * 2.0), self.px(ask_h + pad * 2.0));
        let Ok(s) = Surface::new(w, h) else { return };
        if self
            .renderer
            .draw_ask(&s, self.scale, self.back.as_ref(), &self.body, self.hover)
            .is_ok()
        {
            blit(self.hwnd, self.at, &s, 255);
        }
    }

    fn show(&mut self, tag: &str) {
        let (mon, scale) = desk::primary();
        self.scale = scale;
        let work = desk::monitor(POINT { x: mon.left, y: mon.top }).rcWork;
        let (w, h) = (self.px(ask_w + pad * 2.0), self.px(ask_h + pad * 2.0));
        self.at = POINT { x: (work.left + work.right - w) / 2, y: work.top };
        self.back = capture(self.at, w, h);
        self.hover = None;
        self.body = format!("Version {tag} is out. You have {}.", env!("CARGO_PKG_VERSION"));
        self.draw();
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
    }

    fn button_at(&self, x: f32, y: f32) -> Option<bool> {
        if hit(&yes_rect(), x, y) {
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
    let Some((tag, link)) = FOUND.lock().ok().and_then(|mut f| f.take()) else { return };
    if yes {
        in_background(move || update(tag, link));
    } else if let Ok(mut d) = DECLINED.lock() {
        *d = tag;
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let xy = || {
        let s = with(|a| a.scale).unwrap_or(1.0);
        ((lp.0 & 0xFFFF) as i16 as f32 / s, ((lp.0 >> 16) & 0xFFFF) as i16 as f32 / s)
    };
    match msg {
        WM_ASK => {
            let tag = FOUND.lock().ok().and_then(|f| f.as_ref().map(|f| f.0.clone()));
            if let Some(tag) = tag {
                with(|a| a.show(&tag));
            }
        }
        WM_MOUSEMOVE => {
            let (x, y) = xy();
            with(|a| {
                let hover = a.button_at(x, y);
                if hover != a.hover {
                    a.hover = hover;
                    if hover.is_some() {
                        sound::tick();
                    }
                    a.draw();
                }
            });
        }
        WM_LBUTTONUP => {
            let (x, y) = xy();
            if let Some(yes) = with(|a| a.button_at(x, y)).flatten() {
                answer(hwnd, yes);
            }
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}

// asks shortly after it starts, then every hour
pub fn start(instance: HINSTANCE) -> Result<()> {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(exe.with_file_name("glint-old.exe"));
    }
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
            w!("Glint update"),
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
        let ask = Ask {
            hwnd,
            renderer: Renderer::new()?,
            back: None,
            at: POINT::default(),
            scale: 1.0,
            body: String::new(),
            hover: None,
        };
        ASK.with(|a| *a.borrow_mut() = Some(ask));
    }
    in_background(|| {
        std::thread::sleep(Duration::from_secs(2 * 60));
        loop {
            if flags::UPDATES.get() {
                check(false);
            }
            std::thread::sleep(Duration::from_secs(60 * 60));
        }
    });
    Ok(())
}

// after Glint closes for an update, the new one takes its place
pub fn restarting() -> bool {
    RESTART.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare() {
        assert_eq!(version("1.6.0"), version("1.6"));
        assert!(version("1.10") > version("1.9"));
        assert!(version("1.5") < version("1.6.0"));
        assert_eq!(version("1.1ff"), None);
    }

    #[test]
    fn picks_the_newest_program() {
        let text = r#"[
            {"tag_name": "1.1ff", "draft": false, "prerelease": false,
             "assets": [{"name": "glint.xpi", "browser_download_url": "x"}]},
            {"tag_name": "1.5", "draft": false, "prerelease": false,
             "assets": [{"name": "glint.exe", "browser_download_url": "https://a/1.5"}]},
            {"tag_name": "1.9", "draft": false, "prerelease": true,
             "assets": [{"name": "glint.exe", "browser_download_url": "https://a/1.9"}]},
            {"tag_name": "1.10", "draft": false, "prerelease": false,
             "assets": [{"name": "glint.exe", "browser_download_url": "https://a/1.10"}]}
        ]"#;
        assert_eq!(newest(text), Some(("1.10".into(), "https://a/1.10".into())));
        assert_eq!(newest("nope"), None);
    }
}
