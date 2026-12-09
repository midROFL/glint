// a taskbar on each of the other monitors with only the windows that are there, plus a
// plain top bar with the time

use crate::desk::{self, Act, AppInfo, BarLayout, Hit, News, TopLayout};
use crate::feed::{self, Snap};
use crate::render::{hit, pad, BarView, Renderer, Surface};
use crate::render::{Backdrop, Rc};
use crate::thumbs::{self, Thumbs};
use crate::{blit, capture, config, pins, sound, winbar};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const cls: PCWSTR = w!("GlintSecond");
const WM_NEWS: u32 = WM_APP + 1;
const WM_MOUSELEAVE: u32 = 0x02A3;
// the same number the main bar uses, since it makes the reservations
const WM_APPBAR: u32 = desk::WM_APPBAR;
static WINDOW: AtomicIsize = AtomicIsize::new(0);

struct Bar {
    mon: RECT,
    hwnd: HWND,
    pearl: HWND,
    peeks: HWND,
    renderer: Renderer,
    rect: RECT,
    joined: bool,
    top: HWND,
    top_rect: RECT,
    top_joined: bool,
    top_back: Option<Backdrop>,
    clock: (String, String),
    scale: f32,
    back: Option<Backdrop>,
    snap: Snap,
    // something fullscreen is in the way
    hidden: bool,
    hover: Option<Hit>,
    hover_at: Instant,
    tracking: HWND,
    thumbs: Option<Thumbs>,
    // the icon was just used, so leave it alone until the mouse moves on
    thumbs_off: bool,
    strayed: Option<Instant>,
    wheel: i32,
}

struct Second {
    main: HWND,
    instance: HINSTANCE,
    bars: Vec<Bar>,
    news: News,
}

thread_local! {
    static SECOND: RefCell<Option<Second>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Second) -> R) -> Option<R> {
    SECOND.with(|s| s.try_borrow_mut().ok().and_then(|mut s| s.as_mut().map(f)))
}

fn with_bar<R>(hwnd: HWND, f: impl FnOnce(&mut Bar, &News) -> R) -> Option<R> {
    with(|s| {
        let b = s.bars.iter_mut().find(|b| [b.hwnd, b.pearl, b.peeks, b.top].contains(&hwnd))?;
        Some(f(b, &s.news))
    })
    .flatten()
}

// something the bars show has changed
pub fn tell() {
    let h = HWND(WINDOW.load(Ordering::Relaxed) as *mut _);
    unsafe {
        let _ = PostMessageW(Some(h), WM_NEWS, WPARAM(0), LPARAM(0));
    }
}

impl Bar {
    fn new(instance: HINSTANCE, mon: RECT) -> Result<Bar> {
        let ex = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
        let make = |name, owner| unsafe {
            CreateWindowExW(
                ex,
                cls,
                name,
                WS_POPUP,
                0,
                0,
                10,
                10,
                owner,
                None,
                Some(instance),
                None,
            )
        };
        let hwnd = make(w!("Glint bar"), None)?;
        let mut bar = Bar {
            mon,
            hwnd,
            // owned by the bar, so windows keeps it on top of the bar
            pearl: make(w!("Glint pearl"), Some(hwnd))?,
            peeks: make(w!("Glint windows"), None)?,
            renderer: Renderer::new()?,
            rect: RECT::default(),
            joined: false,
            top: make(w!("Glint top bar"), None)?,
            top_rect: RECT::default(),
            top_joined: false,
            top_back: None,
            clock: desk::clock_text(),
            scale: 1.0,
            back: None,
            snap: Snap::default(),
            hidden: true,
            hover: None,
            hover_at: Instant::now(),
            tracking: HWND::default(),
            thumbs: None,
            thumbs_off: false,
            strayed: None,
            wheel: 0,
        };
        bar.place();
        Ok(bar)
    }

    fn close(mut self) {
        desk::release(self.hwnd, &mut self.joined);
        desk::release(self.top, &mut self.top_joined);
        unsafe {
            for h in [self.peeks, self.pearl, self.hwnd, self.top] {
                let _ = DestroyWindow(h);
            }
        }
    }

    fn px(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    fn middle(&self) -> POINT {
        let m = &self.mon;
        POINT { x: (m.left + m.right) / 2, y: (m.top + m.bottom) / 2 }
    }

    fn place(&mut self) {
        self.scale = desk::scale_at(self.middle());
        let (old, top_px) = (self.top_rect, self.px(desk::top_h));
        self.top_rect =
            desk::reserve(self.top, ABE_TOP, top_px, &self.mon, &mut self.top_joined, old);
        let height = self.px(desk::bar_h);
        // windows only keeps space for its taskbar when auto-hide is off
        let kept = winbar::other_rect(&self.mon).filter(|_| !winbar::auto_hides());
        self.rect = match kept {
            Some(r) => {
                desk::release(self.hwnd, &mut self.joined);
                RECT { top: r.top.min(self.mon.bottom - height), ..self.mon }
            }
            None => {
                let old = self.rect;
                desk::reserve(self.hwnd, ABE_BOTTOM, height, &self.mon, &mut self.joined, old)
            }
        };
    }

    fn layout(&self) -> BarLayout {
        let r = &self.rect;
        BarLayout {
            w: (r.right - r.left) as f32 / self.scale,
            h: (r.bottom - r.top) as f32 / self.scale,
            tail: Default::default(),
        }
    }

    fn ids(&self) -> Vec<String> {
        pins::items(&self.snap, &[], &[]).iter().map(|i| i.id().to_string()).collect()
    }

    // what's fullscreen here can be behind a window on another monitor
    fn covered(&self) -> bool {
        let here = |h: &HWND| self.snap.wins.iter().any(|w| w.hwnd == h.0 as isize && !w.minimized);
        feed::all_windows().into_iter().find(here).is_some_and(|h| feed::covers(h, &self.mon))
    }

    fn take(&mut self, news: &News) {
        let mid = self.middle();
        let here = unsafe { MonitorFromPoint(mid, MONITOR_DEFAULTTONEAREST) };
        let is_here = |h: isize| unsafe {
            MonitorFromWindow(HWND(h as *mut _), MONITOR_DEFAULTTONEAREST) == here
        };
        self.snap = Snap {
            wins: news.snap.wins.iter().filter(|w| is_here(w.hwnd)).cloned().collect(),
            active: news.snap.active,
            fullscreen: false,
        };
        self.update_thumbs();
        if desk::scale_at(mid) != self.scale {
            self.place();
        }
        self.back = desk::backdrop(&self.rect);
        self.top_back = desk::backdrop(&self.top_rect);
        self.show();
        self.draw(news);
    }

    fn show(&mut self) {
        self.hidden = self.covered();
        unsafe {
            for h in [self.hwnd, self.pearl, self.top] {
                let cmd = if self.hidden { SW_HIDE } else { SW_SHOWNOACTIVATE };
                let _ = ShowWindow(h, cmd);
                if !self.hidden {
                    let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
                    let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, keep);
                }
            }
        }
        if self.hidden {
            self.close_thumbs();
        }
    }

    fn draw(&mut self, news: &News) {
        let (w, h) = (self.rect.right - self.rect.left, self.rect.bottom - self.rect.top);
        let l = self.layout();
        if let Ok(s) = Surface::new(w, h) {
            let v = BarView {
                snap: &self.snap,
                pins: &[],
                order: &[],
                held: None,
                hover: self.hover,
                slots: &HashMap::new(),
                calls: &news.calls,
                progress: &news.progress,
                sounds: &news.sounds,
                say: None,
                shelf: &[],
                drawer_open: false,
                desktop: 0,
                net: (0.0, 0.0),
            };
            if self.renderer.draw_bar(&s, self.scale, self.back.as_ref(), &l, &v).is_ok() {
                blit(self.hwnd, POINT { x: self.rect.left, y: self.rect.top }, &s, 255);
            }
        }
        self.draw_top();
        let (size, _) = desk::pearl_window(&l);
        if let Ok(s) = Surface::new(self.px(size.0), self.px(size.1)) {
            let at =
                POINT { x: self.rect.left + self.px(desk::pearl_x), y: self.rect.bottom - s.h };
            let hover = (self.hover == Some(Hit::Launcher)) as u8 as f32;
            if self.renderer.draw_pearl(&s, self.scale, self.back.as_ref(), &l, hover).is_ok() {
                blit(self.pearl, at, &s, 255);
            }
        }
    }

    fn draw_top(&mut self) {
        let r = self.top_rect;
        let l = TopLayout {
            w: (r.right - r.left) as f32 / self.scale,
            h: (r.bottom - r.top) as f32 / self.scale,
        };
        let Ok(s) = Surface::new(r.right - r.left, r.bottom - r.top) else { return };
        let back = self.top_back.as_ref();
        if self.renderer.draw_top_simple(&s, self.scale, back, &l, &self.clock).is_ok() {
            blit(self.top, POINT { x: r.left, y: r.top }, &s, 255);
        }
    }

    fn at(&self, hwnd: HWND, x: f32, y: f32) -> Option<Hit> {
        if hwnd == self.top {
            return None;
        }
        if hwnd == self.hwnd {
            return self.layout().hit(self.ids().len(), x, y);
        }
        if hwnd == self.pearl {
            return desk::on_pearl(&self.layout(), x, y).then_some(Hit::Launcher);
        }
        let t = self.thumbs.as_ref()?;
        let i = (0..t.wins.len()).find(|&i| hit(&thumbs::card(i, t.wide), x, y))?;
        let over_close = hit(&thumbs::close(i, t.wide), x, y);
        Some(if over_close { Hit::ThumbClose(i) } else { Hit::Thumb(i) })
    }

    fn mouse(&mut self, hwnd: HWND, x: f32, y: f32, news: &News) {
        if self.tracking != hwnd {
            let mut t = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            if unsafe { TrackMouseEvent(&mut t).is_ok() } {
                self.tracking = hwnd;
            }
        }
        let h = self.at(hwnd, x, y);
        if h == self.hover {
            return;
        }
        self.hover = h;
        self.hover_at = Instant::now();
        self.thumbs_off = false;
        self.wheel = 0;
        if matches!(h, Some(Hit::Win(_))) {
            unsafe { SetTimer(Some(self.hwnd), 1, 60, None) };
        }
        if h.is_some() {
            sound::tick();
        }
        self.draw(news);
        self.draw_thumbs();
    }

    fn leave(&mut self, hwnd: HWND, news: &News) {
        if self.tracking == hwnd {
            self.tracking = HWND::default();
            if self.hover.take().is_some() {
                self.draw(news);
                self.draw_thumbs();
            }
        }
    }

    fn app_info(&self, i: usize, news: &News) -> Option<AppInfo> {
        let items = pins::items(&self.snap, &[], &[]);
        Some(AppInfo::new(items.get(i)?, &news.sounds))
    }

    fn click(&mut self, hwnd: HWND, x: f32, y: f32) -> Option<Act> {
        match self.at(hwnd, x, y)? {
            Hit::Launcher => Some(Act::Launcher),
            Hit::Win(i) => {
                let items = pins::items(&self.snap, &[], &[]);
                let item = items.get(i)?;
                let [one] = item.wins.as_slice() else {
                    if self.thumbs.as_ref().is_none_or(|t| t.id != item.id()) {
                        self.open_thumbs(i);
                    }
                    return None;
                };
                let h = one.hwnd;
                self.put_away();
                Some(Act::Focus(h))
            }
            Hit::Thumb(i) => {
                let h = self.thumbs.as_ref()?.wins.get(i)?.hwnd;
                self.close_thumbs();
                Some(Act::Show(h))
            }
            Hit::ThumbClose(i) => Some(Act::Close(self.thumbs.as_ref()?.wins.get(i)?.hwnd)),
            _ => None,
        }
    }

    fn right_click(&mut self, hwnd: HWND, x: f32, y: f32, news: &News) -> Option<Act> {
        match self.at(hwnd, x, y) {
            Some(Hit::Win(i)) => {
                self.put_away();
                self.app_info(i, news).map(Act::AppMenu)
            }
            _ if hwnd == self.peeks => None,
            _ => Some(Act::Menu),
        }
    }

    fn middle_click(&mut self, hwnd: HWND, x: f32, y: f32, news: &News) -> Option<Act> {
        match self.at(hwnd, x, y)? {
            Hit::Win(i) => {
                self.put_away();
                self.app_info(i, news).map(Act::New)
            }
            Hit::Thumb(i) | Hit::ThumbClose(i) => {
                Some(Act::Close(self.thumbs.as_ref()?.wins.get(i)?.hwnd))
            }
            _ => None,
        }
    }

    fn scroll(&mut self, delta: i32) -> Option<Act> {
        let Some(Hit::Win(i)) = self.hover else {
            return None;
        };
        self.wheel += delta;
        let notches = self.wheel / 120;
        self.wheel -= notches * 120;
        let items = pins::items(&self.snap, &[], &[]);
        desk::scrolled(&items.get(i)?.wins, notches)
    }

    fn open_thumbs(&mut self, i: usize) {
        let items = pins::items(&self.snap, &[], &[]);
        let Some(item) = items.get(i) else { return };
        let id = item.id().to_string();
        let wins = item.wins.iter().map(|w| (*w).clone()).collect();
        let (w, h) = (self.rect.right - self.rect.left, self.px(thumbs::size(1, 0.0).1));
        let strip = match self.thumbs.take() {
            Some(mut t) => t.strip.take(),
            None => capture(POINT { x: self.rect.left, y: self.thumbs_top(h) }, w, h),
        };
        let mut t = Thumbs::new(id, wins, w as f32 / self.scale, strip);
        t.start(self.peeks);
        self.thumbs = Some(t);
        self.strayed = None;
        self.draw_thumbs();
        unsafe {
            let _ = ShowWindow(self.peeks, SW_SHOWNOACTIVATE);
            SetTimer(Some(self.hwnd), 1, 60, None);
        }
    }

    // their shadow is tucked under the bar, so they sit right on it
    fn thumbs_top(&self, h: i32) -> i32 {
        self.rect.top - h + self.px(pad - 4.0)
    }

    fn draw_thumbs(&mut self) {
        let Some(t) = &self.thumbs else { return };
        let Some(i) = self.ids().iter().position(|id| *id == t.id) else { return };
        let size = t.size();
        let (w, h) = (self.px(size.0), self.px(size.1));
        let c: Rc = self.layout().win(i);
        let room = self.rect.right - self.rect.left - w;
        let x = (self.px((c.left + c.right) / 2.0) - w / 2).clamp(0, room.max(0));
        let Ok(s) = Surface::new(w, h) else { return };
        let back = t.strip.as_ref().map(|b| b.part(x as u32 / 4, w as u32 / 4));
        let (scale, active) = (self.scale, self.snap.active);
        if self.renderer.draw_thumbs(&s, scale, back.as_ref(), t, active, self.hover).is_ok() {
            let at = POINT { x: self.rect.left + x, y: self.thumbs_top(h) };
            blit(self.peeks, at, &s, 255);
            t.place(scale, 255);
        }
    }

    fn close_thumbs(&mut self) {
        if self.thumbs.take().is_some() {
            unsafe {
                let _ = ShowWindow(self.peeks, SW_HIDE);
            }
        }
    }

    fn put_away(&mut self) {
        self.thumbs_off = true;
        self.close_thumbs();
    }

    // a window opened, closed or changed its name while its picture is up
    fn update_thumbs(&mut self) {
        let Some(t) = &self.thumbs else { return };
        let items = pins::items(&self.snap, &[], &[]);
        match items.iter().position(|i| i.id() == t.id) {
            None => self.close_thumbs(),
            Some(i) => {
                let shown = items[i].wins.iter().copied().take(t.wins.len());
                let fits = thumbs::fit(items[i].wins.len(), self.layout().w).0 == t.wins.len();
                if shown.eq(&t.wins) && fits {
                    self.draw_thumbs();
                } else {
                    self.open_thumbs(i);
                }
            }
        }
    }

    // open, switch or close the window pictures as the mouse moves around
    fn follow(&mut self) {
        match self.hover {
            Some(Hit::Win(i)) if !self.thumbs_off => {
                self.strayed = None;
                let id = self.ids().into_iter().nth(i);
                if self.thumbs.is_some() && self.thumbs.as_ref().map(|t| &t.id) == id.as_ref() {
                    return;
                }
                let wait = if self.thumbs.is_some() { 120 } else { 400 };
                if self.hover_at.elapsed() > Duration::from_millis(wait) {
                    self.open_thumbs(i);
                }
            }
            _ if self.thumbs.is_none() => unsafe {
                let _ = KillTimer(Some(self.hwnd), 1);
            },
            _ if self.tracking == self.peeks => self.strayed = None,
            _ => {
                let since = *self.strayed.get_or_insert(Instant::now());
                if since.elapsed() > Duration::from_millis(300) {
                    self.close_thumbs();
                }
            }
        }
    }
}

impl Second {
    fn update(&mut self, news: News) {
        self.news = news;
        let on = config::SECOND.get() && self.news.ready;
        let wanted = if on { desk::other_monitors() } else { Vec::new() };
        if !self.bars.iter().map(|b| &b.mon).eq(&wanted) {
            let had = !self.bars.is_empty();
            self.bars.drain(..).for_each(Bar::close);
            let made = wanted.into_iter().filter_map(|m| Bar::new(self.instance, m).ok());
            self.bars = made.collect();
            unsafe {
                if !self.bars.is_empty() {
                    SetTimer(Some(self.main), 1, 250, None);
                } else if had {
                    let _ = KillTimer(Some(self.main), 1);
                    winbar::restore_others();
                }
            }
        }
        for b in &mut self.bars {
            b.take(&self.news);
        }
    }

    fn check(&mut self) {
        winbar::hide_others(); // Explorer sometimes shows them again
        let clock = desk::clock_text();
        for b in &mut self.bars {
            if b.covered() != b.hidden {
                b.show();
            }
            if b.clock != clock {
                b.clock = clock.clone();
                b.draw_top();
            }
        }
    }
}

pub fn stop() {
    with(|s| {
        if !s.bars.is_empty() {
            s.bars.drain(..).for_each(Bar::close);
            winbar::restore_others();
        }
    });
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let xy = || {
        let s = with_bar(hwnd, |b, _| b.scale).unwrap_or(1.0);
        ((lp.0 & 0xFFFF) as i16 as f32 / s, ((lp.0 >> 16) & 0xFFFF) as i16 as f32 / s)
    };
    match msg {
        WM_NEWS => {
            if let Some(news) = desk::news() {
                with(|s| s.update(news));
            }
        }
        WM_DISPLAYCHANGE => tell(),
        WM_TIMER => {
            let main = with(|s| s.main) == Some(hwnd);
            if main {
                with(Second::check);
            } else {
                with_bar(hwnd, |b, _| b.follow());
            }
        }
        WM_APPBAR if wp.0 as u32 == ABN_POSCHANGED => {
            with_bar(hwnd, |b, _| b.place());
            tell();
        }
        WM_MOUSEMOVE => {
            let (x, y) = xy();
            with_bar(hwnd, |b, news| b.mouse(hwnd, x, y, news));
        }
        WM_MOUSELEAVE => {
            with_bar(hwnd, |b, news| b.leave(hwnd, news));
        }
        WM_LBUTTONUP => {
            let (x, y) = xy();
            desk::run(with_bar(hwnd, |b, _| b.click(hwnd, x, y)).flatten());
        }
        WM_RBUTTONUP => {
            let (x, y) = xy();
            desk::run(with_bar(hwnd, |b, news| b.right_click(hwnd, x, y, news)).flatten());
        }
        WM_MBUTTONUP => {
            let (x, y) = xy();
            desk::run(with_bar(hwnd, |b, news| b.middle_click(hwnd, x, y, news)).flatten());
        }
        WM_MOUSEWHEEL => {
            let delta = (wp.0 >> 16) as i16 as i32;
            desk::run(with_bar(hwnd, |b, _| b.scroll(delta)).flatten());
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
        // never shown, it only hears about changes
        let main = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            cls,
            w!("Glint other bars"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )?;
        let second = Second { main, instance, bars: Vec::new(), news: News::default() };
        SECOND.with(|s| *s.borrow_mut() = Some(second));
        WINDOW.store(main.0 as isize, Ordering::Relaxed);
    }
    tell();
    Ok(())
}
