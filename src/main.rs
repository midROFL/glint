#![windows_subsystem = "windows"]
#![allow(non_upper_case_globals)]

mod anim;
mod launcher;
#[cfg(debug_assertions)]
mod preview;
mod render;
mod setup;
mod system;
mod taskbar;
mod topbar;

// so every part is crate::name, wherever its folder is
use launcher::{apps, calc, clips, commands, emoji, files, recent, search, thumbs, web};
use setup::{autostart, color, config, install, settings, theme, updates, zoom};
use system::{ask, firefox, guide, hogs, hook, leave, mixer, sound};
use taskbar::{desk, desktops, pins, second, shelf, snap, switcher, tray, winbar};
use topbar::{calendar, downloads, feed, fx, links, media, popup, weather, widgets};

use apps::AppEntry;
use commands::Command;
use hook::{WM_CLIPS, WM_TOGGLE};
use render::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::AddClipboardFormatListener;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_APPS: u32 = WM_APP + 2;
const WM_DISMISS: u32 = WM_APP + 3;
const WM_TRAY: u32 = WM_APP + 4;
const WM_EXIT: u32 = WM_APP + 6;
const WM_MOUSELEAVE: u32 = 0x02A3;
const cls: PCWSTR = w!("GlintLauncher");

// something the launcher can show; the numbers are places in the lists below
#[derive(Clone)]
enum Found {
    App(usize),
    Sum(String),
    Command(usize),
    File(usize),
    Bookmark(usize),
    Web,
    Weather(String),
    Emoji(usize),
    Clip(usize),
}

enum News {
    Apps(Vec<AppEntry>),
    Files(Vec<files::Entry>),
    Bookmarks(Vec<files::Entry>),
    Icon(String, Option<apps::Icon>),
}

struct App {
    hwnd: HWND,
    renderer: Renderer,
    apps: Vec<AppEntry>,
    usage: HashMap<String, u32>,
    files: Vec<files::Entry>,
    // by path, None while it's being fetched
    file_icons: HashMap<String, Option<apps::Icon>>,
    bookmarks: Vec<files::Entry>,
    clips: Vec<String>,
    // showing recent copies instead of apps
    clip_mode: bool,
    // shaped like a start menu, down by the start button
    start: bool,
    // the start menu showing every app
    all: bool,
    side: Option<Side>,
    // where to paste
    before: HWND,
    results: Vec<Found>,
    query: String,
    selected: usize,
    first: usize,
    hover: Option<usize>,
    last_mouse: POINT,
    backdrop: Option<Backdrop>,
    scale: f32,
    origin: POINT,
    visible: bool,
    shown_at: Instant,
    // where the selection highlight is, gliding toward the selected icon
    glide: f32,
    loading: bool,
    loaded_at: Option<Instant>,
    tx: Sender<News>,
    rx: Receiver<News>,
    icon: HICON,
    taskbar_created: u32,
}

// these can pump messages, so they run after the borrow ends
enum Action {
    Show,
    Hide,
    Launch(String),
    Copy(String),
    Paste(String),
    Do(Command),
    // a file or a web page
    Open(String),
    Weather(String),
    PowerMenu,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

impl App {
    fn refilter(&mut self) {
        self.results = if self.clip_mode { self.find_clips() } else { self.find() };
        self.selected = 0;
        self.first = 0;
        self.hover = None;
        self.fetch_icons();
    }

    fn find_clips(&self) -> Vec<Found> {
        let q = self.query.trim().to_lowercase();
        let hits = (0..self.clips.len()).filter(|&i| self.clips[i].to_lowercase().contains(&q));
        hits.map(Found::Clip).collect()
    }

    fn find(&self) -> Vec<Found> {
        if let Some(q) = self.query.strip_prefix(':') {
            return emoji::search(q).into_iter().map(Found::Emoji).collect();
        }
        let used = |a: &AppEntry| self.usage.get(&a.id).copied().unwrap_or(0);
        let mut items: Vec<(&str, u32)> =
            self.apps.iter().map(|a| (a.name.as_str(), used(a))).collect();
        if !self.query.trim().is_empty() {
            items.extend(commands::all.iter().map(|c| (c.0, 0)));
        }
        let apps = self.apps.len();
        if self.start && self.query.trim().is_empty() {
            let mut order: Vec<usize> = search::rank("", &items);
            if self.all {
                order.sort_by_key(|&i| self.apps[i].name.to_lowercase());
            } else {
                order.truncate(start_rows);
            }
            return order.into_iter().map(Found::App).collect();
        }
        let mut out: Vec<Found> = calc::answer(&self.query).map(Found::Sum).into_iter().collect();
        let place =
            self.query.to_lowercase().strip_prefix("weather ").map(|p| p.trim().to_string());
        out.extend(place.filter(|p| !p.is_empty()).map(Found::Weather));
        for i in search::rank(&self.query, &items) {
            out.push(if i < apps { Found::App(i) } else { Found::Command(i - apps) });
        }
        out.extend(files::search(&self.query, &self.files).into_iter().map(Found::File));
        out.extend(files::search(&self.query, &self.bookmarks).into_iter().map(Found::Bookmark));
        if !self.query.trim().is_empty() {
            out.push(Found::Web);
        }
        out
    }

    fn fetch_icons(&mut self) {
        let mut wanted = Vec::new();
        for f in &self.results {
            if let Found::File(i) = f {
                let path = &self.files[*i].path;
                if !self.file_icons.contains_key(path) {
                    wanted.push(path.clone());
                }
            }
        }
        if wanted.is_empty() {
            return;
        }
        self.file_icons.extend(wanted.iter().map(|p| (p.clone(), None)));
        let (tx, hwnd) = (self.tx.clone(), self.hwnd.0 as isize);
        std::thread::spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            for path in wanted {
                let icon = apps::icon_for(&path);
                let _ = tx.send(News::Icon(path, icon));
                let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_APPS, WPARAM(0), LPARAM(0));
            }
            CoUninitialize();
        });
    }

    fn per_row(&self) -> usize {
        if self.start {
            start_rows
        } else if self.clip_mode {
            clip_cols
        } else {
            cols
        }
    }

    fn name(&self, f: &Found) -> String {
        match f {
            Found::App(i) => self.apps[*i].name.clone(),
            Found::Sum(s) => format!("= {s}"),
            Found::Command(i) => commands::all[*i].0.to_string(),
            Found::File(i) => self.files[*i].name.clone(),
            Found::Bookmark(i) => self.bookmarks[*i].name.clone(),
            Found::Web => "Search the web".to_string(),
            Found::Weather(_) => "Show on the desktop".to_string(),
            Found::Emoji(i) => emoji::all()[*i].name.clone(),
            Found::Clip(i) => format!("{} of {}", i + 1, self.clips.len()),
        }
    }

    fn status(&self) -> String {
        self.results.get(self.selected).map(|f| self.name(f)).unwrap_or_default()
    }

    fn select(&mut self, i: usize) {
        let i = i.min(self.results.len().saturating_sub(1));
        if i != self.selected {
            sound::tick();
        }
        self.selected = i;
        if i < self.first {
            self.first = i;
        } else if i >= self.first + self.per_row() {
            self.first = i + 1 - self.per_row();
        }
    }

    fn scroll(&mut self, by: i32) {
        let n = self.per_row();
        let max = self.results.len().saturating_sub(n) as i32;
        self.first = (self.first as i32 + by).clamp(0, max) as usize;
        self.selected = self
            .selected
            .clamp(self.first, self.first + n - 1)
            .min(self.results.len().saturating_sub(1));
    }

    // select whatever is under the pointer, ticking when it is something new
    fn hover_at(&mut self, x: f32, y: f32) -> bool {
        let hover = self.cell_at(x, y);
        if hover == self.hover {
            return false;
        }
        self.hover = hover;
        if let Some(i) = hover {
            self.selected = i;
            sound::tick();
        }
        hover.is_some()
    }

    fn launch_selected(&mut self) -> Option<Action> {
        Some(match self.results.get(self.selected)? {
            Found::App(i) => Action::Launch(self.apps[*i].id.clone()),
            Found::Sum(s) => Action::Copy(s.clone()),
            Found::Command(i) => Action::Do(commands::all[*i].2),
            Found::File(i) => Action::Open(self.files[*i].path.clone()),
            Found::Bookmark(i) => Action::Open(self.bookmarks[*i].path.clone()),
            Found::Web => Action::Open(web::search_url(&self.query)),
            Found::Weather(place) => Action::Weather(place.clone()),
            Found::Emoji(i) => Action::Paste(emoji::all()[*i].text.clone()),
            Found::Clip(i) => Action::Paste(self.clips[*i].clone()),
        })
    }

    fn load(&mut self) {
        self.loading = true;
        let (tx, hwnd) = (self.tx.clone(), self.hwnd.0 as isize);
        std::thread::spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let list = apps::list();
            CoUninitialize();
            let _ = tx.send(News::Apps(list));
            let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_APPS, WPARAM(0), LPARAM(0));
            let _ = tx.send(News::Files(files::list()));
            let _ = tx.send(News::Bookmarks(web::bookmarks()));
            let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_APPS, WPARAM(0), LPARAM(0));
        });
    }

    // with room for the shadow
    fn size(&self) -> (i32, i32) {
        let (w, h) = if self.start { (start_w, start_h) } else { (win_w, win_h) };
        let px = |v: f32| ((v + pad * 2.0) * self.scale).round() as i32;
        (px(w), px(h))
    }

    fn surface(&self) -> Result<Surface> {
        let (w, h) = self.size();
        Surface::new(w, h)
    }

    fn render(&mut self) -> Result<Surface> {
        let s = self.surface()?;
        let start = self.first;
        let status = self.status();
        let cell = |f: &'_ Found| match f {
            Found::App(i) => {
                let a = &self.apps[*i];
                Cell::Icon(&a.id, [&a.id, &a.name], a.icon.as_ref())
            }
            Found::Sum(_) => Cell::Glyph("\u{E8EF}"),
            Found::Command(i) => Cell::Glyph(commands::all[*i].1),
            Found::File(i) => {
                let path = self.files[*i].path.as_str();
                Cell::Icon(path, ["", ""], self.file_icons.get(path).and_then(Option::as_ref))
            }
            Found::Bookmark(_) => Cell::Glyph("\u{E734}"),
            Found::Web => Cell::Glyph("\u{E774}"),
            Found::Weather(_) => Cell::Emoji("\u{26C5}"),
            Found::Emoji(i) => Cell::Emoji(&emoji::all()[*i].text),
            Found::Clip(i) => Cell::Text(self.clips[*i].trim()),
        };
        let shown = self.results.iter().skip(start).take(self.per_row());
        let view = View {
            query: &self.query,
            names: if self.start { shown.clone().map(|f| self.name(f)).collect() } else { vec![] },
            cells: shown.map(cell).collect(),
            start: self.start,
            all: self.all,
            side: self.side,
            clips: self.clip_mode,
            selected_slot: self.selected.checked_sub(start),
            glide: self.glide,
            status: &status,
            loading: self.loading,
        };
        self.renderer.draw(&s, self.scale, self.backdrop.as_ref(), &view)?;
        Ok(s)
    }

    fn present(&mut self) {
        let target = self.selected.saturating_sub(self.first) as f32;
        if !anim::enabled() {
            self.glide = target;
        }
        let e = anim::ease(self.shown_at, anim::open);
        if e < 1.0 || self.glide != target {
            unsafe { SetTimer(Some(self.hwnd), 1, anim::frame, None) };
        }
        if let Ok(s) = self.render() {
            let rise = ((1.0 - e) * 12.0 * self.scale).round() as i32;
            let at = POINT { y: self.origin.y + rise, ..self.origin };
            blit(self.hwnd, at, &s, (e * 255.0) as u8);
        }
    }

    fn frame(&mut self) {
        let target = self.selected.saturating_sub(self.first) as f32;
        let moving = anim::approach(&mut self.glide, target, 0.35, 0.01);
        let opening = anim::ease(self.shown_at, anim::open) < 1.0;
        if !self.visible || !(moving || opening) {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), 1);
            }
        }
        if self.visible {
            self.present();
        }
    }

    fn place(&mut self) {
        unsafe {
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            self.last_mouse = p;
            self.scale = desk::scale_at(p);
            let (w, h) = self.size();
            let r = desk::monitor(p).rcWork;
            self.origin = if self.start {
                POINT { x: r.left, y: r.bottom - h }
            } else {
                POINT { x: (r.left + r.right - w) / 2, y: (r.top + r.bottom - h) / 2 }
            };
            self.backdrop = capture(self.origin, w, h);
        }
    }

    fn prepare(&mut self, clips: bool) {
        self.clip_mode = clips;
        // recent copies keep the launcher's shape
        self.start = config::START.get() && !clips;
        self.all = false;
        self.side = None;
        self.place();
        self.query.clear();
        self.file_icons.clear();
        self.renderer.forget_files();
        if !config::CLIPS.get() {
            self.clips.clear();
        }
        self.refilter();
        let stale = self.loaded_at.is_none_or(|t| t.elapsed() > Duration::from_secs(300));
        if stale && !self.loading {
            self.load();
        }
    }

    fn key(&mut self, vk: VIRTUAL_KEY) -> Option<Action> {
        let n = self.results.len();
        match vk {
            VK_ESCAPE if self.query.is_empty() => return Some(Action::Hide),
            VK_ESCAPE => {
                self.query.clear();
                self.refilter();
            }
            VK_RETURN => return self.launch_selected(),
            VK_UP if self.start => self.select(self.selected.saturating_sub(1)),
            VK_DOWN if self.start => self.select(self.selected + 1),
            VK_LEFT => self.select(self.selected.saturating_sub(1)),
            VK_RIGHT | VK_TAB => self.select(self.selected + 1),
            VK_UP | VK_PRIOR => self.select(self.selected.saturating_sub(self.per_row())),
            VK_DOWN | VK_NEXT => self.select(self.selected + self.per_row()),
            VK_HOME => self.select(0),
            VK_END => self.select(n),
            _ => return None,
        }
        self.present();
        None
    }

    fn char(&mut self, c: char) {
        match c {
            '\u{8}' => {
                self.query.pop();
            }
            '\u{7f}' => self.query.clear(), // Ctrl+Backspace
            c if !c.is_control() && self.query.chars().count() < 100 => self.query.push(c),
            _ => return,
        }
        self.refilter();
        self.present();
    }

    fn cell_at(&self, x: f32, y: f32) -> Option<usize> {
        let rect = |s| if self.start { start_row(s) } else { cell_rect(s, self.clip_mode) };
        (0..self.per_row())
            .find(|&s| hit(&rect(s), x, y))
            .map(|s| s + self.first)
            .filter(|&i| i < self.results.len())
    }

    fn mouse_move(&mut self, x: f32, y: f32) {
        // ignore the fake move Windows sends when the window appears under the cursor
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        if p == self.last_mouse {
            return;
        }
        self.last_mouse = p;
        unsafe {
            let mut t = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            let _ = TrackMouseEvent(&mut t);
        }
        let side = if self.start { side_at(x, y) } else { None };
        let moved = side != self.side;
        self.side = side;
        if self.hover_at(x, y) || moved {
            self.present();
        }
    }

    fn click(&mut self, x: f32, y: f32) -> Option<Action> {
        if self.start {
            match side_at(x, y) {
                Some(Side::Place(i)) => return Some(Action::Do(commands::places[i].2)),
                Some(Side::Shut) => return Some(Action::Do(Command::Power(3))),
                Some(Side::More) => return Some(Action::PowerMenu),
                Some(Side::All) if self.query.is_empty() => {
                    self.all = !self.all;
                    self.refilter();
                    self.present();
                    return None;
                }
                _ => {}
            }
        }
        self.selected = self.cell_at(x, y)?;
        self.launch_selected()
    }

    fn tray(&self) {
        unsafe {
            let mut d = NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.hwnd,
                uID: 1,
                uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
                uCallbackMessage: WM_TRAY,
                hIcon: self.icon,
                ..Default::default()
            };
            for (o, c) in d.szTip.iter_mut().zip("Glint".encode_utf16()) {
                *o = c;
            }
            let _ = Shell_NotifyIconW(NIM_ADD, &d);
        }
    }
}

pub fn blit(hwnd: HWND, at: POINT, s: &Surface, alpha: u8) {
    unsafe {
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let size = SIZE { cx: s.w, cy: s.h };
        let _ = UpdateLayeredWindow(
            hwnd,
            None,
            Some(&at),
            Some(&size),
            Some(s.dc),
            Some(&POINT::default()),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
    }
}

fn capture(at: POINT, w: i32, h: i32) -> Option<Backdrop> {
    unsafe {
        let (sw, sh) = ((w / 4).max(1), (h / 4).max(1));
        let s = Surface::new(sw, sh).ok()?;
        let screen = GetDC(None);
        SetStretchBltMode(s.dc, HALFTONE);
        let ok = StretchBlt(s.dc, 0, 0, sw, sh, Some(screen), at.x, at.y, w, h, SRCCOPY).as_bool();
        ReleaseDC(None, screen);
        if !ok {
            return None;
        }
        let mut b = Backdrop { w: sw as u32, h: sh as u32, px: s.pixels().to_vec() };
        b.blur();
        Some(b)
    }
}

fn show(clips: bool) {
    let Some(hwnd) = with(|a| {
        a.before = unsafe { GetForegroundWindow() };
        a.prepare(clips);
        a.shown_at = Instant::now();
        a.glide = 0.0;
        a.present();
        a.visible = true;
        a.hwnd
    }) else {
        return;
    };
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        to_front(hwnd);
        let _ = SetFocus(Some(hwnd));
    }
}

fn to_front(hwnd: HWND) {
    unsafe {
        if !SetForegroundWindow(hwnd).as_bool() || GetForegroundWindow() != hwnd {
            // Windows can refuse focus; briefly share input with the current window.
            let other = GetWindowThreadProcessId(GetForegroundWindow(), None);
            let me = GetCurrentThreadId();
            let _ = AttachThreadInput(me, other, true);
            let _ = SetForegroundWindow(hwnd);
            let _ = AttachThreadInput(me, other, false);
        }
    }
}

fn show_clips() {
    if !with(|a| a.visible).unwrap_or(false) {
        show(true);
        return;
    }
    with(|a| {
        a.clip_mode = true;
        if a.start {
            a.start = false;
            a.place();
        }
        a.query.clear();
        a.refilter();
        a.present();
    });
}

fn hide() {
    if let Some(hwnd) = with(|a| {
        a.visible = false;
        a.hwnd
    }) {
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
}

fn run(action: Option<Action>) {
    let Some(action) = action else { return };
    match action {
        Action::Show => show(false),
        Action::Hide => hide(),
        Action::Copy(text) => {
            hide();
            with(|a| clips::write(a.hwnd, &text));
        }
        Action::Paste(text) => {
            hide();
            // once the window it goes to has the keyboard again
            with(|a| unsafe {
                if clips::write(a.hwnd, &text) {
                    let _ = SetForegroundWindow(a.before);
                    SetTimer(Some(a.hwnd), 2, 80, None);
                }
            });
        }
        Action::Do(Command::Clips) => show_clips(),
        Action::Do(Command::Quit) => {
            if let Some(h) = with(|a| a.hwnd) {
                unsafe {
                    let _ = DestroyWindow(h);
                }
            }
        }
        Action::Do(c) => {
            hide();
            commands::run(c);
        }
        Action::Weather(place) => {
            hide();
            widgets::set_place(place);
        }
        Action::Open(what) => {
            hide();
            apps::open(&what);
        }
        Action::PowerMenu => {
            let Some(hwnd) = with(|a| a.hwnd) else { return };
            let picked = menu(hwnd, &[(1, w!("Lock")), (2, w!("Sleep")), (3, w!("Restart"))]);
            if picked > 0 {
                run(Some(Action::Do(Command::Power(picked - 1))));
            }
        }
        Action::Launch(id) => {
            hide();
            if apps::launch(&id) {
                with(|a| {
                    *a.usage.entry(id).or_insert(0) += 1;
                    apps::save_usage(&a.usage);
                });
            } else {
                unsafe {
                    MessageBoxW(
                        None,
                        w!("Windows could not open that app."),
                        w!("Glint"),
                        MB_ICONWARNING,
                    )
                };
            }
        }
    }
}

fn menu(hwnd: HWND, items: &[(usize, PCWSTR)]) -> usize {
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return 0 };
        for (id, text) in items {
            let kind = if text.is_null() { MF_SEPARATOR } else { MF_STRING };
            let _ = AppendMenuW(m, kind, *id, *text);
        }
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let _ = SetForegroundWindow(hwnd);
        let picked = TrackPopupMenu(
            m,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_BOTTOMALIGN,
            p.x,
            p.y,
            None,
            hwnd,
            None,
        );
        let _ = DestroyMenu(m);
        picked.0 as usize
    }
}

fn tray_menu() {
    let Some(hwnd) = with(|a| a.hwnd) else { return };
    match menu(hwnd, &[(1, w!("Open Glint")), (3, w!("Quit"))]) {
        1 => show(false),
        3 => {
            if let Some(h) = with(|a| a.hwnd) {
                unsafe {
                    let _ = DestroyWindow(h);
                }
            }
        }
        _ => {}
    }
}

fn app_menu(hwnd: HWND, id: String) {
    let pin = desk::pin_of(&id);
    let place = if pin.is_some() { w!("Remove from taskbar") } else { w!("Add to taskbar") };
    // Store apps can't be run as administrator or shown in a folder. For the rest the
    // shortcut is better when there is one, it keeps the app's settings
    let own = |p: &String| !p.is_empty() && !p.contains("\\windowsapps\\");
    let found = pins::identify(&id);
    let program = found.as_ref().map(|p| p.exe.clone()).filter(own);
    let admin = found
        .map(|p| p.target)
        .filter(|t| !t.starts_with("shell:"))
        .or(program.clone())
        .filter(own);
    let mut items = vec![(1, w!("Open"))];
    if admin.is_some() {
        items.push((3, w!("Run as administrator")));
    }
    if program.is_some() {
        items.push((4, w!("Open file location")));
    }
    items.extend([(0, PCWSTR::null()), (2, place)]);
    match menu(hwnd, &items) {
        1 => run(Some(Action::Launch(id))),
        3 => {
            hide();
            apps::open_as_admin(&admin.unwrap_or_default());
        }
        4 => {
            hide();
            downloads::show_in_folder(&program.unwrap_or_default());
        }
        2 => pins::change(match pin {
            Some(key) => pins::Change::Remove(key),
            None => pins::Change::Add(id),
        }),
        _ => {}
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let xy = || {
        let s = with(|a| a.scale).unwrap_or(1.0);
        ((lp.0 & 0xFFFF) as i16 as f32 / s, ((lp.0 >> 16) & 0xFFFF) as i16 as f32 / s)
    };
    match msg {
        WM_TOGGLE => {
            let visible = with(|a| a.visible).unwrap_or(false);
            run(Some(if visible { Action::Hide } else { Action::Show }));
        }
        WM_EXIT => {
            let _ = DestroyWindow(hwnd);
        }
        WM_APPS => {
            with(|a| {
                while let Ok(news) = a.rx.try_recv() {
                    match news {
                        News::Apps(list) => {
                            a.loading = false;
                            if !list.is_empty() {
                                a.apps = list;
                                a.loaded_at = Some(Instant::now());
                            }
                            a.refilter();
                        }
                        News::Files(list) => {
                            a.files = list;
                            a.refilter();
                        }
                        News::Bookmarks(list) => {
                            a.bookmarks = list;
                            a.refilter();
                        }
                        News::Icon(path, icon) => {
                            if let Some(slot) = a.file_icons.get_mut(&path) {
                                *slot = icon;
                            }
                        }
                    }
                }
                if a.visible {
                    a.present();
                }
            });
        }
        // posted, since this can arrive while App is borrowed
        WM_ACTIVATE if wp.0 & 0xFFFF == WA_INACTIVE as usize => {
            let _ = PostMessageW(Some(hwnd), WM_DISMISS, WPARAM(0), LPARAM(0));
        }
        WM_DISMISS => {
            if GetForegroundWindow() != hwnd {
                hide();
            }
        }
        WM_KEYDOWN => run(with(|a| a.key(VIRTUAL_KEY(wp.0 as u16))).flatten()),
        WM_CHAR => {
            if let Some(c) = char::from_u32(wp.0 as u32) {
                with(|a| a.char(c));
            }
        }
        WM_MOUSEMOVE => {
            let (x, y) = xy();
            with(|a| a.mouse_move(x, y));
        }
        WM_MOUSELEAVE => {
            with(|a| {
                a.hover = None;
                if a.side.take().is_some() {
                    a.present();
                }
            });
        }
        WM_LBUTTONUP => {
            let (x, y) = xy();
            run(with(|a| a.click(x, y)).flatten());
        }
        WM_RBUTTONUP => {
            let (x, y) = xy();
            let id = with(|a| {
                let Found::App(i) = a.results[a.cell_at(x, y)?] else {
                    return None;
                };
                a.selected = a.cell_at(x, y)?;
                a.present();
                Some(a.apps[i].id.clone())
            })
            .flatten();
            if let Some(id) = id {
                app_menu(hwnd, id);
            }
        }
        WM_MOUSEWHEEL => {
            let delta = (wp.0 >> 16) as i16;
            with(|a| {
                let by = if a.start { 3 } else { 1 };
                a.scroll(if delta > 0 { -by } else { by });
                // wheel messages carry screen coordinates
                let (sx, sy) =
                    ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32);
                let (x, y) =
                    ((sx - a.origin.x) as f32 / a.scale, (sy - a.origin.y) as f32 / a.scale);
                a.hover_at(x, y);
                a.present();
            });
        }
        WM_TIMER if wp.0 == 2 => {
            let _ = KillTimer(Some(hwnd), 2);
            if with(|a| GetForegroundWindow() == a.before).unwrap_or(false) {
                hook::paste();
            }
        }
        WM_TIMER => {
            with(App::frame);
        }
        firefox::WM_ACCENT => return LRESULT(desk::accent().unwrap_or(0) as isize),
        firefox::WM_ORDER => return LRESULT(downloads::next_order()),
        WM_CLIPS => show_clips(),
        WM_CLIPBOARDUPDATE => {
            with(|a| {
                if config::CLIPS.get() {
                    if let Some(text) = clips::read(hwnd) {
                        clips::add(&mut a.clips, text);
                        if a.clip_mode {
                            a.refilter();
                        }
                    }
                }
            });
        }
        WM_TRAY => match lp.0 as u32 {
            WM_LBUTTONUP => show(false),
            WM_RBUTTONUP => tray_menu(),
            _ => {}
        },
        WM_DESTROY => {
            hook::remove();
            second::stop();
            desk::stop();
            let d = NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: 1,
                ..Default::default()
            };
            let _ = Shell_NotifyIconW(NIM_DELETE, &d);
            PostQuitMessage(0);
        }
        _ => {
            // Explorer restarted: put the tray icon back.
            if with(|a| a.taskbar_created == msg).unwrap_or(false) {
                with(|a| a.tray());
            }
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
    }
    LRESULT(0)
}

fn orb_icon() -> Result<HICON> {
    let n = 32;
    let mut px = vec![0u8; (n * n * 4) as usize];
    for y in 0..n {
        for x in 0..n {
            let (dx, dy) = (x as f32 - 15.5, y as f32 - 15.5);
            let a = (15.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0);
            let t = y as f32 / n as f32;
            let gloss = if (dx / 11.0).powi(2) + ((dy + 6.5) / 7.5).powi(2) < 1.0 {
                0.65 * (1.0 - t * 1.5)
            } else {
                0.0
            };
            let mix = |lo: f32, hi: f32| {
                let c = lo + (hi - lo) * t;
                (c + (255.0 - c) * gloss).clamp(0.0, 255.0) as u8
            };
            let o = ((y * n + x) * 4) as usize;
            px[o..o + 4].copy_from_slice(&[
                mix(168.0, 255.0),
                mix(95.0, 230.0),
                mix(28.0, 80.0),
                (a * 255.0) as u8,
            ]);
        }
    }
    unsafe {
        let color = CreateBitmap(n, n, 1, 32, Some(px.as_ptr() as *const _));
        let mask_bits = vec![0u8; (n * n / 8) as usize];
        let mask = CreateBitmap(n, n, 1, 1, Some(mask_bits.as_ptr() as *const _));
        let info = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        let icon = CreateIconIndirect(&info);
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        icon
    }
}

fn new_app(hwnd: HWND) -> Result<App> {
    let (tx, rx) = channel();
    Ok(App {
        hwnd,
        renderer: Renderer::new()?,
        apps: Vec::new(),
        usage: apps::load_usage(),
        files: Vec::new(),
        file_icons: HashMap::new(),
        bookmarks: Vec::new(),
        clips: Vec::new(),
        clip_mode: false,
        start: false,
        all: false,
        side: None,
        before: HWND::default(),
        results: Vec::new(),
        query: String::new(),
        selected: 0,
        first: 0,
        hover: None,
        last_mouse: POINT::default(),
        backdrop: None,
        scale: 1.0,
        origin: POINT::default(),
        visible: false,
        shown_at: Instant::now(),
        glide: 0.0,
        loading: false,
        loaded_at: None,
        tx,
        rx,
        icon: orb_icon()?,
        taskbar_created: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
    })
}

fn pump() {
    let mut m = MSG::default();
    unsafe {
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}

fn main() -> Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);

        let args: Vec<String> = std::env::args().collect();
        if args.len() >= 3 && args[1] == "--restore" {
            if let Ok(pid) = args[2].parse() {
                winbar::wait_and_restore(pid);
            }
            return Ok(());
        }
        if args.len() >= 3 && args[2] == firefox::addon {
            firefox::talk();
            return Ok(());
        }
        #[cfg(debug_assertions)]
        if args.len() >= 3 && args[1] == "--preview" {
            return preview::launcher(&args[2], args.get(3).map_or("", String::as_str));
        }
        #[cfg(debug_assertions)]
        if args.len() >= 3 && args[1] == "--preview-desk" {
            return preview::desktop(&args[2]);
        }

        if install::is_setup() {
            install::install(false);
            return Ok(());
        }
        // a copy that's the same as the installed one hands over to it, so there's only
        // ever one copy running and updating
        if !install::running_installed() && install::matches_installed() {
            if let Some(exe) = install::installed() {
                let _ = std::process::Command::new(exe).args(args.iter().skip(1)).spawn();
                return Ok(());
            }
        }
        if install::should_move() && install::install(true) {
            return Ok(());
        }
        if args.iter().any(|a| a == "--uninstall") {
            install::uninstall();
            return Ok(());
        }
        if install::running_installed() {
            install::add_run_name();
        }
        if args.iter().any(|a| a == autostart::turn_on) {
            autostart::set(true);
        }
        theme::load();
        if args.iter().any(|a| a == autostart::flag) {
            autostart::raise_priority();
        }

        // one copy at a time; a second launch just opens the first
        let mutex = CreateMutexW(None, false, w!("GlintLauncherSingleInstance"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(h) = FindWindowW(cls, None) {
                let _ = PostMessageW(Some(h), WM_TOGGLE, WPARAM(0), LPARAM(0));
            }
            return Ok(());
        }

        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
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
            w!("Glint"),
            WS_POPUP,
            0,
            0,
            100,
            100,
            None,
            None,
            Some(instance),
            None,
        )?;
        let mut app = new_app(hwnd)?;
        app.tray();
        app.load();
        let hooked = hook::install(hwnd);
        let _ = AddClipboardFormatListener(hwnd);

        APP.with(|a| *a.borrow_mut() = Some(app));
        if !hooked {
            MessageBoxW(
                None,
                w!("Could not listen for the Windows key. Use the tray icon to open Glint."),
                w!("Glint"),
                MB_ICONWARNING,
            );
        }

        desk::start(instance)?;
        switcher::start(instance)?;
        snap::start(instance)?;
        second::start(instance)?;
        popup::start(instance)?;
        calendar::start(instance)?;
        widgets::start(instance)?;
        fx::start();
        guide::start(instance)?;
        firefox::register();
        ask::start(instance)?;
        leave::start(instance)?;
        updates::start();
        hogs::start();
        pump();
        hook::remove();
        if updates::restarting() {
            // let go first, or the new one would think Glint is already running
            let _ = CloseHandle(mutex);
            if let Some(exe) = install::installed() {
                let args = args.iter().skip(1).filter(|a| *a != autostart::turn_on);
                let _ = std::process::Command::new(exe).args(args).spawn();
            }
        }
    }
    Ok(())
}
