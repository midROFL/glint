// a clock, the weather and what's playing, on the desktop behind the windows

use crate::feed;
use crate::flags::{self, Flag};
use crate::media::Media;
use crate::render::{pad, Renderer, Surface};
use crate::weather::{self, Ask, Weather};
use crate::{blit, desk};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const cls: PCWSTR = w!("GlintWidget");
const WM_NEWS: u32 = WM_APP + 1;
const WM_WEATHER: u32 = WM_APP + 2;
static WINDOW: AtomicIsize = AtomicIsize::new(0);

const CLOCK: usize = 0;
const WEATHER: usize = 1;
const MUSIC: usize = 2;
static switches: [&Flag; 3] = [&flags::CLOCK, &flags::WEATHER, &flags::MUSIC];
// without the space for the shadow
pub const sizes: [(f32, f32); 3] = [(132.0, 132.0), (210.0, 72.0), (260.0, 72.0)];

#[derive(Clone, PartialEq)]
pub struct Time {
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub date: String,
}

impl Time {
    fn now() -> Time {
        let t = unsafe { GetLocalTime() };
        Time { hour: t.wHour, minute: t.wMinute, second: t.wSecond, date: desk::clock_text().1 }
    }

    // how far the hour, minute and second hands have turned, in degrees
    pub fn angles(&self) -> [f32; 3] {
        let (h, m, s) = (self.hour as f32, self.minute as f32, self.second as f32);
        [(h % 12.0 + m / 60.0) * 30.0, (m + s / 60.0) * 6.0, s * 6.0]
    }
}

pub enum Look<'a> {
    Clock(&'a Time),
    Weather(&'a Weather),
    Music(&'a Media),
}

struct Drag {
    from: POINT,
    at: POINT,
    // false until it moves far enough to be more than a click
    moved: bool,
}

struct Widgets {
    list: [HWND; 3],
    at: [POINT; 3],
    renderer: Renderer,
    clock: Time,
    media: Option<Media>,
    weather: Option<Weather>,
    ask: Sender<Ask>,
    rx: Receiver<Weather>,
    drag: Option<(usize, Drag)>,
    // in front of everything, while Windows shows the desktop
    raised: bool,
}

thread_local! {
    static WIDGETS: RefCell<Option<Widgets>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Widgets) -> R) -> Option<R> {
    WIDGETS.with(|w| w.try_borrow_mut().ok().and_then(|mut w| w.as_mut().map(f)))
}

pub fn tell() {
    let h = HWND(WINDOW.load(Ordering::Relaxed) as *mut _);
    unsafe {
        let _ = PostMessageW(Some(h), WM_NEWS, WPARAM(0), LPARAM(0));
    }
}

pub fn set(i: usize, on: bool) {
    switches[i].set(on);
    with(|w| w.ask.send(Ask::Refresh));
    tell();
}

pub fn set_place(name: String) {
    flags::WEATHER.set(true);
    with(|w| w.ask.send(Ask::Place(name)));
    tell();
}

fn file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Glint").join("places.txt"))
}

fn parse(text: &str) -> Option<[POINT; 3]> {
    let points: Vec<POINT> = text
        .lines()
        .filter_map(|l| {
            let (x, y) = l.split_once(' ')?;
            Some(POINT { x: x.parse().ok()?, y: y.parse().ok()? })
        })
        .collect();
    points.try_into().ok()
}

fn save(at: &[POINT; 3]) {
    if let Some(f) = file() {
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let text: String = at.iter().map(|p| format!("{} {}\n", p.x, p.y)).collect();
        let _ = std::fs::write(f, text);
    }
}

// down the right side of the main monitor
fn usual_places() -> [POINT; 3] {
    let work = desk::monitor(POINT::default()).rcWork;
    let scale = desk::primary().1;
    let mut y = work.top as f32 + 20.0 * scale;
    sizes.map(|(w, h)| {
        let x = work.right as f32 - (w + pad * 2.0 + 20.0) * scale;
        let at = POINT { x: x as i32, y: y as i32 };
        y += (h + pad) * scale;
        at
    })
}

fn load() -> [POINT; 3] {
    let saved = file().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| parse(&t));
    let mut at = saved.unwrap_or_else(usual_places);
    // the monitor it was on can be gone
    for (p, usual) in at.iter_mut().zip(usual_places()) {
        let mid = POINT { x: p.x + 60, y: p.y + 40 };
        if unsafe { MonitorFromPoint(mid, MONITOR_DEFAULTTONULL) }.is_invalid() {
            *p = usual;
        }
    }
    at
}

// the window that holds the desktop icons
fn desktop() -> Option<HWND> {
    feed::all_windows()
        .into_iter()
        .find(|&h| unsafe { FindWindowExW(Some(h), None, w!("SHELLDLL_DefView"), None).is_ok() })
}

fn stack(list: &[HWND; 3], after: HWND) {
    let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    for h in list {
        unsafe {
            let _ = SetWindowPos(*h, Some(after), 0, 0, 0, 0, keep);
        }
    }
}

impl Widgets {
    fn wanted(&self, i: usize) -> bool {
        switches[i].get()
            && match i {
                WEATHER => self.weather.is_some(),
                MUSIC => self.media.is_some(),
                _ => true,
            }
    }

    fn draw(&mut self, i: usize) {
        let look = match i {
            CLOCK => Look::Clock(&self.clock),
            WEATHER => match &self.weather {
                Some(w) => Look::Weather(w),
                None => return,
            },
            _ => match &self.media {
                Some(m) => Look::Music(m),
                None => return,
            },
        };
        let at = self.at[i];
        let scale = desk::scale_at(POINT { x: at.x + 60, y: at.y + 40 });
        let px = |v: f32| ((v + pad * 2.0) * scale).round() as i32;
        let (w, h) = (px(sizes[i].0), px(sizes[i].1));
        let back =
            desk::backdrop(&RECT { left: at.x, top: at.y, right: at.x + w, bottom: at.y + h });
        let Ok(s) = Surface::new(w, h) else { return };
        if self.renderer.draw_widget(&s, scale, back.as_ref(), sizes[i], &look).is_ok() {
            blit(self.list[i], at, &s, 255);
        }
    }

    fn update(&mut self, media: Option<Media>) {
        self.media = media;
        while let Ok(w) = self.rx.try_recv() {
            self.weather = Some(w);
        }
        for i in 0..3 {
            let on = self.wanted(i);
            let h = self.list[i];
            let shown = unsafe { IsWindowVisible(h).as_bool() };
            if on {
                self.draw(i);
            }
            if on != shown {
                unsafe {
                    let _ = ShowWindow(h, if on { SW_SHOWNOACTIVATE } else { SW_HIDE });
                }
                if on {
                    stack(&self.list, if self.raised { HWND_TOPMOST } else { HWND_BOTTOM });
                }
            }
        }
        unsafe {
            if switches.iter().any(|s| s.get()) {
                SetTimer(Some(self.list[0]), 1, 250, None);
            } else {
                let _ = KillTimer(Some(self.list[0]), 1);
            }
        }
    }

    fn tick(&mut self) {
        let c = Time::now();
        if c != self.clock && self.wanted(CLOCK) {
            self.clock = c;
            self.draw(CLOCK);
        }
        // Win+D lifts the desktop over everything behind the windows
        let Some(desktop) = desktop() else { return };
        let raise = if self.raised {
            unsafe { GetForegroundWindow() == desktop || feed::is_desktop(GetForegroundWindow()) }
        } else {
            let all = feed::all_windows();
            let place = |h| all.iter().position(|w| *w == h);
            place(desktop) < place(self.list[CLOCK])
        };
        if raise == self.raised {
            return;
        }
        self.raised = raise;
        if raise {
            stack(&self.list, HWND_TOPMOST);
        } else {
            stack(&self.list, HWND_NOTOPMOST);
            stack(&self.list, HWND_BOTTOM);
        }
    }

    fn press(&mut self, i: usize) {
        let mut from = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut from);
            SetCapture(self.list[i]);
        }
        self.drag = Some((i, Drag { from, at: self.at[i], moved: false }));
    }

    fn mouse(&mut self) {
        let Some((i, d)) = &mut self.drag else { return };
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        let (dx, dy) = (p.x - d.from.x, p.y - d.from.y);
        d.moved |= dx.abs() + dy.abs() > 5;
        if d.moved {
            let i = *i;
            self.at[i] = POINT { x: d.at.x + dx, y: d.at.y + dy };
            self.draw(i);
        }
    }

    // true when it was only a click
    fn drop(&mut self) -> Option<usize> {
        let (i, d) = self.drag.take()?;
        unsafe {
            let _ = ReleaseCapture();
        }
        if d.moved {
            save(&self.at);
            return None;
        }
        Some(i)
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NEWS | WM_WEATHER => {
            let media = desk::media();
            with(|w| w.update(media));
        }
        WM_TIMER => {
            with(Widgets::tick);
        }
        WM_DISPLAYCHANGE => {
            with(|w| w.at = load());
            tell();
        }
        WM_LBUTTONDOWN => {
            with(|w| {
                if let Some(i) = w.list.iter().position(|h| *h == hwnd) {
                    w.press(i);
                }
            });
        }
        WM_MOUSEMOVE => {
            with(Widgets::mouse);
        }
        WM_LBUTTONUP => {
            if with(Widgets::drop).flatten() == Some(MUSIC) {
                desk::play_pause();
            }
        }
        WM_CAPTURECHANGED => {
            with(Widgets::drop);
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
        let make = || {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                cls,
                w!("Glint widget"),
                WS_POPUP,
                0,
                0,
                10,
                10,
                None,
                None,
                Some(instance),
                None,
            )
        };
        let list = [make()?, make()?, make()?];
        let (ask, rx) = weather::watch(list[0].0 as isize, WM_WEATHER);
        let widgets = Widgets {
            list,
            at: load(),
            renderer: Renderer::new()?,
            clock: Time::now(),
            media: None,
            weather: None,
            ask,
            rx,
            drag: None,
            raised: false,
        };
        WIDGETS.with(|w| *w.borrow_mut() = Some(widgets));
        WINDOW.store(list[0].0 as isize, Ordering::Relaxed);
    }
    tell();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hands_point_the_right_way() {
        let t = |hour, minute, second| Time { hour, minute, second, date: String::new() };
        assert_eq!(t(15, 0, 0).angles(), [90.0, 0.0, 0.0]);
        assert_eq!(t(0, 30, 0).angles(), [15.0, 180.0, 0.0]);
        assert_eq!(t(6, 0, 30).angles(), [180.0, 3.0, 180.0]);
    }

    #[test]
    fn reads_saved_places() {
        let at = parse("10 20\n-300 40\n5 6\n").unwrap();
        assert_eq!((at[1].x, at[2].y), (-300, 6));
        assert!(parse("10 20\n").is_none());
        assert!(parse("a b\n1 2\n3 4").is_none());
    }
}
