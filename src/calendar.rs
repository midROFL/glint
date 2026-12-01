// the panel under the clock: a month, a timer and alarms

use crate::render::{hit, pad, rc, Backdrop, Rc, Renderer, Surface};
use crate::{blit, capture, desk, media, sound};
use std::cell::RefCell;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const cls: PCWSTR = w!("GlintCalendar");
const WM_BLUR: u32 = WM_APP + 1;
const WM_MOUSELEAVE: u32 = 0x02A3;
const longest: u64 = 24 * 60 * 60;
// how long something rings when nobody stops it
const patience: Duration = Duration::from_secs(60);

pub const wide: f32 = 236.0;
pub const tall: f32 = 384.0;
pub const ring_w: f32 = 260.0;
pub const ring_h: f32 = 50.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Spot {
    Title,
    Before,
    After,
    Time,
    // minutes to add
    Add(i32),
    Go,
    Reset,
    Hour(usize),
    Minute(usize),
    Switch(usize),
}

pub const adds: [i32; 3] = [-5, 1, 5];

pub fn title_rect() -> Rc {
    rc(pad + 8.0, pad + 4.0, 150.0, 24.0)
}

pub fn before_rect() -> Rc {
    rc(pad + wide - 60.0, pad + 4.0, 26.0, 24.0)
}

pub fn after_rect() -> Rc {
    rc(pad + wide - 32.0, pad + 4.0, 26.0, 24.0)
}

pub fn day_rect(i: usize) -> Rc {
    let w = (wide - 16.0) / 7.0;
    rc(pad + 8.0 + (i % 7) as f32 * w, pad + 52.0 + (i / 7) as f32 * 24.0, w, 24.0)
}

pub fn name_rect(i: usize) -> Rc {
    Rc { top: pad + 32.0, bottom: pad + 50.0, ..day_rect(i) }
}

pub fn time_rect() -> Rc {
    rc(pad + 10.0, pad + 226.0, 72.0, 28.0)
}

// the three for adding time, then start and reset
pub fn button_rect(i: usize) -> Rc {
    rc(pad + 86.0 + i as f32 * 29.0, pad + 227.0, 26.0, 26.0)
}

fn row(i: usize) -> f32 {
    pad + 286.0 + i as f32 * 30.0
}

pub fn hour_rect(i: usize) -> Rc {
    rc(pad + 12.0, row(i), 30.0, 26.0)
}

pub fn minute_rect(i: usize) -> Rc {
    rc(pad + 46.0, row(i), 30.0, 26.0)
}

pub fn switch_rect(i: usize) -> Rc {
    rc(pad + wide - 70.0, row(i), 60.0, 26.0)
}

fn spot_at(x: f32, y: f32) -> Option<Spot> {
    let mut all = vec![
        (title_rect(), Spot::Title),
        (before_rect(), Spot::Before),
        (after_rect(), Spot::After),
        (time_rect(), Spot::Time),
        (button_rect(3), Spot::Go),
        (button_rect(4), Spot::Reset),
    ];
    all.extend((0..3).map(|i| (button_rect(i), Spot::Add(adds[i]))));
    for i in 0..3 {
        all.push((hour_rect(i), Spot::Hour(i)));
        all.push((minute_rect(i), Spot::Minute(i)));
        all.push((switch_rect(i), Spot::Switch(i)));
    }
    all.into_iter().find(|(r, _)| hit(r, x, y)).map(|s| s.1)
}

// ---- dates ----

fn days_in(year: i32, month: u32) -> u32 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => 31,
    }
}

// 0 is Monday
fn weekday(year: i32, month: u32, day: u32) -> u32 {
    let shift = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4][month as usize - 1];
    let y = if month < 3 { year - 1 } else { year };
    (y + y / 4 - y / 100 + y / 400 + shift + day as i32 + 6).rem_euclid(7) as u32
}

fn step_month((year, month): (i32, u32), by: i32) -> (i32, u32) {
    let n = year * 12 + month as i32 - 1 + by;
    (n.div_euclid(12), n.rem_euclid(12) as u32 + 1)
}

// six weeks of days, and whether each is in this month
fn cells((year, month): (i32, u32), first_day: u32) -> Vec<(u32, bool)> {
    let blank = (weekday(year, month, 1) + 7 - first_day) % 7;
    let (y, m) = step_month((year, month), -1);
    let (before, here) = (days_in(y, m), days_in(year, month));
    (1..=42u32)
        .map(|i| match i.checked_sub(blank) {
            None | Some(0) => (before + i - blank, false),
            Some(d) if d > here => (d - here, false),
            Some(d) => (d, true),
        })
        .collect()
}

fn locale(what: u32) -> String {
    let mut b = [0u16; 32];
    let n = unsafe { GetLocaleInfoEx(PCWSTR::null(), what, Some(&mut b)) };
    String::from_utf16_lossy(&b[..(n.max(1) - 1) as usize])
}

// the day weeks start on here
fn first_day() -> u32 {
    locale(LOCALE_IFIRSTDAYOFWEEK).parse().unwrap_or(0)
}

fn month_name((year, month): (i32, u32)) -> String {
    let t = SYSTEMTIME { wYear: year as u16, wMonth: month as u16, wDay: 1, ..Default::default() };
    let mut b = [0u16; 64];
    let n = unsafe {
        GetDateFormatEx(
            PCWSTR::null(),
            ENUM_DATE_FORMATS_FLAGS(0),
            Some(&t),
            w!("MMMM yyyy"),
            Some(&mut b),
            PCWSTR::null(),
        )
    };
    String::from_utf16_lossy(&b[..(n.max(1) - 1) as usize])
}

// ---- the timer ----

#[derive(Default)]
struct Timer {
    left: Duration,
    ends: Option<Instant>,
}

impl Timer {
    fn left(&self, now: Instant) -> Duration {
        self.ends.map_or(self.left, |e| e.saturating_duration_since(now))
    }

    fn add(&mut self, minutes: i32, now: Instant) {
        let left = self.left(now).as_secs() as i64 + minutes as i64 * 60;
        let left = Duration::from_secs(left.clamp(0, longest as i64) as u64);
        if self.ends.is_some() {
            self.ends = Some(now + left);
        }
        self.left = left;
    }

    fn go(&mut self, now: Instant) {
        let left = self.left(now);
        self.ends = match self.ends {
            Some(_) => None,
            None => (!left.is_zero()).then(|| now + left),
        };
        self.left = left;
    }

    // true once when it runs out
    fn done(&mut self, now: Instant) -> bool {
        let done = self.ends.is_some_and(|e| e <= now);
        if done {
            *self = Timer::default();
        }
        done
    }
}

// ---- alarms ----

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Alarm {
    pub hour: u32,
    pub minute: u32,
    pub on: bool,
}

pub const usual: [Alarm; 3] = [
    Alarm { hour: 7, minute: 0, on: false },
    Alarm { hour: 8, minute: 0, on: false },
    Alarm { hour: 9, minute: 0, on: false },
];

fn file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Glint").join("alarms.txt"))
}

fn parse(text: &str) -> [Alarm; 3] {
    let mut out = usual;
    for (slot, line) in out.iter_mut().zip(text.lines()) {
        let mut words = line.split_whitespace();
        let mut number = || words.next()?.parse::<u32>().ok();
        if let (Some(hour), Some(minute)) = (number(), number()) {
            let on = words.next() == Some("on");
            *slot = Alarm { hour: hour % 24, minute: minute % 60, on };
        }
    }
    out
}

fn write(alarms: &[Alarm]) -> String {
    let line = |a: &Alarm| format!("{} {} {}\n", a.hour, a.minute, if a.on { "on" } else { "off" });
    alarms.iter().map(line).collect()
}

fn load() -> [Alarm; 3] {
    let text = file().and_then(|f| std::fs::read_to_string(f).ok());
    parse(&text.unwrap_or_default())
}

fn save(alarms: &[Alarm]) {
    if let Some(f) = file() {
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(f, write(alarms));
    }
}

fn ring_sound() {
    let dir = std::env::var("SystemRoot").unwrap_or("C:\\Windows".into());
    let file = HSTRING::from(format!("{dir}\\Media\\Alarm01.wav"));
    unsafe {
        let _ = PlaySoundW(&file, None, SND_FILENAME | SND_ASYNC | SND_LOOP);
    }
}

// ---- the window ----

pub struct View {
    pub title: String,
    pub names: Vec<String>,
    // day, in this month, today
    pub days: Vec<(u32, bool, bool)>,
    pub time: String,
    pub running: bool,
    pub alarms: [Alarm; 3],
    pub hover: Option<Spot>,
}

struct Calendar {
    hwnd: HWND,
    ring: HWND,
    renderer: Renderer,
    open: bool,
    at: POINT,
    scale: f32,
    back: Option<Backdrop>,
    month: (i32, u32),
    timer: Timer,
    alarms: [Alarm; 3],
    // the last minute alarms were looked at
    checked: (u16, u16),
    ringing: Option<Instant>,
    hover: Option<Spot>,
    // less than a notch, from touchpads
    wheel: i32,
}

thread_local! {
    static CALENDAR: RefCell<Option<Calendar>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Calendar) -> R) -> Option<R> {
    CALENDAR.with(|c| c.try_borrow_mut().ok().and_then(|mut c| c.as_mut().map(f)))
}

fn today() -> SYSTEMTIME {
    unsafe { GetLocalTime() }
}

pub fn view(month: (i32, u32), time: String, running: bool, alarms: [Alarm; 3]) -> View {
    let now = today();
    let this = month == (now.wYear as i32, now.wMonth as u32);
    let start = first_day();
    View {
        title: month_name(month),
        names: (0..7).map(|i| locale(LOCALE_SSHORTESTDAYNAME1 + (start + i) % 7)).collect(),
        days: cells(month, start)
            .into_iter()
            .map(|(d, here)| (d, here, here && this && d == now.wDay as u32))
            .collect(),
        time,
        running,
        alarms,
        hover: None,
    }
}

impl Calendar {
    fn px(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    fn draw(&mut self) {
        let (w, h) = (self.px(wide + pad * 2.0), self.px(tall + pad * 2.0));
        let Ok(s) = Surface::new(w, h) else { return };
        // rounded up, so it starts on the number that was set
        let left = self.timer.left(Instant::now()).as_secs_f32().ceil();
        let running = self.timer.ends.is_some();
        let v = View {
            hover: self.hover,
            ..view(self.month, media::clock(left), running, self.alarms)
        };
        if self.renderer.draw_calendar(&s, self.scale, self.back.as_ref(), &v).is_ok() {
            blit(self.hwnd, self.at, &s, 255);
        }
    }

    fn show(&mut self, at: POINT, scale: f32) {
        self.scale = scale;
        self.at = at;
        let now = today();
        self.month = (now.wYear as i32, now.wMonth as u32);
        self.back = capture(at, self.px(wide + pad * 2.0), self.px(tall + pad * 2.0));
        self.open = true;
        self.draw();
    }

    fn change(&mut self, spot: Spot, by: i32) {
        match spot {
            Spot::Time => self.timer.add(by, Instant::now()),
            Spot::Hour(i) => {
                let a = &mut self.alarms[i];
                a.hour = (a.hour as i32 + by).rem_euclid(24) as u32;
                save(&self.alarms);
            }
            Spot::Minute(i) => {
                let a = &mut self.alarms[i];
                a.minute = (a.minute as i32 + by).rem_euclid(60) as u32;
                save(&self.alarms);
            }
            _ => self.month = step_month(self.month, -by),
        }
        self.draw();
    }

    fn click(&mut self, x: f32, y: f32) {
        let Some(spot) = spot_at(x, y) else { return };
        let now = Instant::now();
        match spot {
            Spot::Title => {
                let t = today();
                self.month = (t.wYear as i32, t.wMonth as u32);
            }
            Spot::Before => self.month = step_month(self.month, -1),
            Spot::After => self.month = step_month(self.month, 1),
            Spot::Add(m) => self.timer.add(m, now),
            Spot::Go => self.timer.go(now),
            Spot::Reset => self.timer = Timer::default(),
            Spot::Switch(i) => {
                self.alarms[i].on = !self.alarms[i].on;
                save(&self.alarms);
            }
            Spot::Time | Spot::Hour(_) | Spot::Minute(_) => return self.change(spot, 1),
        }
        self.draw();
    }

    fn mouse(&mut self, x: f32, y: f32) {
        let spot = spot_at(x, y);
        if spot != self.hover {
            self.hover = spot;
            self.wheel = 0;
            if spot.is_some() {
                sound::tick();
            }
            let mut t = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            unsafe {
                let _ = TrackMouseEvent(&mut t);
            }
            self.draw();
        }
    }

    fn scroll(&mut self, delta: i32) {
        self.wheel += delta;
        let notches = self.wheel / 120;
        self.wheel -= notches * 120;
        if notches != 0 {
            self.change(self.hover.unwrap_or(Spot::Title), notches);
        }
    }

    fn tick(&mut self) {
        let now = today();
        let minute = (now.wHour, now.wMinute);
        if self.timer.done(Instant::now()) {
            self.start_ringing("Timer is done");
        }
        if minute != self.checked {
            self.checked = minute;
            let is_due =
                |a: &&Alarm| a.on && (a.hour, a.minute) == (minute.0 as u32, minute.1 as u32);
            if let Some(a) = self.alarms.iter().find(is_due) {
                let text = format!("Alarm {:02}:{:02}", a.hour, a.minute);
                self.start_ringing(&text);
            }
        }
        if self.ringing.is_some_and(|t| t.elapsed() > patience) {
            self.stop_ringing();
        }
        if self.open && (self.timer.ends.is_some() || self.ringing.is_some()) {
            self.draw();
        }
    }

    fn start_ringing(&mut self, text: &str) {
        let (mon, scale) = desk::primary();
        let px = |v: f32| (v * scale).round() as i32;
        let (w, h) = (px(ring_w + pad * 2.0), px(ring_h + pad * 2.0));
        let at = POINT { x: (mon.left + mon.right - w) / 2, y: mon.top + px(desk::top_h) };
        let back = capture(at, w, h);
        let Ok(s) = Surface::new(w, h) else { return };
        if self.renderer.draw_ring(&s, scale, back.as_ref(), text).is_ok() {
            blit(self.ring, at, &s, 255);
        }
        self.ringing = Some(Instant::now());
        unsafe {
            let _ = ShowWindow(self.ring, SW_SHOWNOACTIVATE);
            let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
            let _ = SetWindowPos(self.ring, Some(HWND_TOPMOST), 0, 0, 0, 0, keep);
        }
        ring_sound();
    }

    fn stop_ringing(&mut self) {
        self.ringing = None;
        unsafe {
            let _ = PlaySoundW(PCWSTR::null(), None, SND_FLAGS(0));
            let _ = ShowWindow(self.ring, SW_HIDE);
        }
    }
}

fn close() {
    // after the borrow ends, since hiding can send messages
    if let Some(h) = with(|c| {
        c.open = false;
        c.hover = None;
        c.back = None;
        c.hwnd
    }) {
        unsafe {
            let _ = ShowWindow(h, SW_HIDE);
        }
    }
}

pub fn toggle() {
    if with(|c| c.open).unwrap_or(false) {
        return close();
    }
    let Some((at, scale)) = desk::below_clock() else { return };
    if let Some(h) = with(|c| {
        c.show(at, scale);
        c.hwnd
    }) {
        unsafe {
            let _ = ShowWindow(h, SW_SHOW);
            let _ = SetForegroundWindow(h);
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let xy = || {
        let s = with(|c| c.scale).unwrap_or(1.0);
        ((lp.0 & 0xFFFF) as i16 as f32 / s, ((lp.0 >> 16) & 0xFFFF) as i16 as f32 / s)
    };
    let is_ring = with(|c| c.ring) == Some(hwnd);
    match msg {
        WM_TIMER => {
            with(Calendar::tick);
        }
        WM_LBUTTONUP if is_ring => {
            with(Calendar::stop_ringing);
        }
        WM_MOUSEACTIVATE if is_ring => return LRESULT(MA_NOACTIVATE as isize),
        WM_LBUTTONUP => {
            let (x, y) = xy();
            with(|c| c.click(x, y));
        }
        WM_MOUSEMOVE if !is_ring => {
            let (x, y) = xy();
            with(|c| c.mouse(x, y));
        }
        WM_MOUSELEAVE => {
            with(|c| {
                c.hover = None;
                if c.open {
                    c.draw();
                }
            });
        }
        WM_MOUSEWHEEL => {
            let delta = (wp.0 >> 16) as i16 as i32;
            with(|c| c.scroll(delta));
        }
        WM_KEYDOWN if wp.0 as u16 == VK_ESCAPE.0 => close(),
        WM_ACTIVATE if wp.0 & 0xFFFF == WA_INACTIVE as usize => {
            let _ = PostMessageW(Some(hwnd), WM_BLUR, WPARAM(0), LPARAM(0));
        }
        WM_BLUR => {
            if GetForegroundWindow() != hwnd {
                close();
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
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        RegisterClassW(&class);
        let base = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
        let make = |name, ex| {
            CreateWindowExW(ex, cls, name, WS_POPUP, 0, 0, 10, 10, None, None, Some(instance), None)
        };
        let hwnd = make(w!("Glint calendar"), base)?;
        let ring = make(w!("Glint alarm"), base | WS_EX_NOACTIVATE)?;
        let now = today();
        let calendar = Calendar {
            hwnd,
            ring,
            renderer: Renderer::new()?,
            open: false,
            at: POINT::default(),
            scale: 1.0,
            back: None,
            month: (now.wYear as i32, now.wMonth as u32),
            timer: Timer::default(),
            alarms: load(),
            checked: (now.wHour, now.wMinute),
            ringing: None,
            hover: None,
            wheel: 0,
        };
        CALENDAR.with(|c| *c.borrow_mut() = Some(calendar));
        SetTimer(Some(hwnd), 1, 250, None);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn months_are_laid_out_right() {
        assert_eq!((days_in(2024, 2), days_in(2026, 2), days_in(1900, 2)), (29, 28, 28));
        assert_eq!(weekday(2026, 12, 1), 1); // a Tuesday
        assert_eq!(weekday(2024, 2, 29), 3);
        let c = cells((2026, 12), 0);
        assert_eq!((c[0], c[1], c[31], c[32]), ((30, false), (1, true), (31, true), (1, false)));
        // weeks starting on Sunday
        assert_eq!(cells((2026, 12), 6)[..3], [(29, false), (30, false), (1, true)]);
        // a month that starts on the first day of the week
        assert_eq!(cells((2026, 6), 0)[0], (1, true));
    }

    #[test]
    fn months_go_past_the_year() {
        assert_eq!(step_month((2026, 12), 1), (2027, 1));
        assert_eq!(step_month((2026, 1), -1), (2025, 12));
        assert_eq!(step_month((2026, 5), 12), (2027, 5));
    }

    #[test]
    fn timer_counts_down_and_pauses() {
        let t0 = Instant::now();
        let later = |s| t0 + Duration::from_secs(s);
        let mut t = Timer::default();
        t.go(t0);
        assert!(t.ends.is_none()); // nothing to count
        t.add(5, t0);
        t.add(-9, t0);
        t.add(1, t0);
        assert_eq!(t.left(t0).as_secs(), 60);
        t.go(t0);
        t.go(later(20));
        assert_eq!(t.left(later(500)).as_secs(), 40);
        t.go(later(600));
        t.add(1, later(610));
        assert!(!t.done(later(699)) && t.done(later(700)) && !t.done(later(701)));
    }

    #[test]
    fn alarms_survive_saving() {
        let mut a = usual;
        a[1] = Alarm { hour: 23, minute: 59, on: true };
        assert_eq!(parse(&write(&a)), a);
        assert_eq!(parse("junk\n99 99 on")[0], usual[0]);
        assert_eq!(parse("25 61 on")[0], Alarm { hour: 1, minute: 1, on: true });
    }

    #[test]
    fn parts_never_overlap() {
        let mut all = vec![title_rect(), before_rect(), after_rect(), time_rect()];
        all.extend((0..42).map(day_rect));
        all.extend((0..5).map(button_rect));
        all.extend((0..3).flat_map(|i| [hour_rect(i), minute_rect(i), switch_rect(i)]));
        for (i, a) in all.iter().enumerate() {
            assert!(a.left >= pad && a.right <= pad + wide && a.bottom <= pad + tall, "{a:?}");
            for b in &all[i + 1..] {
                let apart = a.right <= b.left + 0.01
                    || b.right <= a.left + 0.01
                    || a.bottom <= b.top
                    || b.bottom <= a.top;
                assert!(apart, "{a:?} {b:?}");
            }
        }
    }
}
