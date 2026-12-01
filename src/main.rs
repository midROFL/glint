#![windows_subsystem = "windows"]
#![allow(non_upper_case_globals)]

mod anim;
mod apps;
mod autostart;
mod color;
mod desk;
mod feed;
mod hook;
mod links;
mod media;
mod mixer;
mod pins;
#[cfg(debug_assertions)]
mod preview;
mod recent;
mod render;
mod search;
mod settings;
mod sound;
mod taskbar;
mod thumbs;
mod tint;
mod tray;
mod zoom;

use apps::AppEntry;
use hook::WM_TOGGLE;
use render::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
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

struct App {
    hwnd: HWND,
    renderer: Renderer,
    apps: Vec<AppEntry>,
    usage: HashMap<String, u32>,
    results: Vec<usize>,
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
    tx: Sender<Vec<AppEntry>>,
    rx: Receiver<Vec<AppEntry>>,
    icon: HICON,
    taskbar_created: u32,
}

// these can pump messages, so they run after the borrow ends
enum Action {
    Show,
    Hide,
    Launch(String),
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

impl App {
    fn refilter(&mut self) {
        let items: Vec<(&str, u32)> = self
            .apps
            .iter()
            .map(|a| (a.name.as_str(), self.usage.get(&a.id).copied().unwrap_or(0)))
            .collect();
        self.results = search::rank(&self.query, &items);
        self.selected = 0;
        self.first = 0;
        self.hover = None;
    }

    fn select(&mut self, i: usize) {
        let i = i.min(self.results.len().saturating_sub(1));
        if i != self.selected {
            sound::tick();
        }
        self.selected = i;
        if i < self.first {
            self.first = i;
        } else if i >= self.first + cols {
            self.first = i + 1 - cols;
        }
    }

    fn scroll(&mut self, by: i32) {
        let max = self.results.len().saturating_sub(cols) as i32;
        self.first = (self.first as i32 + by).clamp(0, max) as usize;
        self.selected = self
            .selected
            .clamp(self.first, self.first + cols - 1)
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
        let id = self.apps[*self.results.get(self.selected)?].id.clone();
        Some(Action::Launch(id))
    }

    fn load(&mut self) {
        self.loading = true;
        let (tx, hwnd) = (self.tx.clone(), self.hwnd.0 as isize);
        std::thread::spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let list = apps::list();
            CoUninitialize();
            let _ = tx.send(list);
            let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_APPS, WPARAM(0), LPARAM(0));
        });
    }

    fn surface(&self) -> Result<Surface> {
        let px = |v: f32| (v * self.scale).round() as i32;
        Surface::new(px(win_w + pad * 2.0), px(win_h + pad * 2.0))
    }

    fn render(&mut self) -> Result<Surface> {
        let s = self.surface()?;
        let start = self.first;
        let status = match self.results.get(self.selected) {
            Some(&i) => self.apps[i].name.clone(),
            None => String::new(),
        };
        let view = View {
            query: &self.query,
            cells: self
                .results
                .iter()
                .skip(start)
                .take(cols)
                .map(|&i| (self.apps[i].id.as_str(), self.apps[i].icon.as_ref()))
                .collect(),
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

    fn prepare(&mut self) {
        unsafe {
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            self.last_mouse = p;
            self.scale = desk::scale_at(p);
            let w = ((win_w + pad * 2.0) * self.scale).round() as i32;
            let h = ((win_h + pad * 2.0) * self.scale).round() as i32;
            let r = desk::monitor(p).rcWork;
            self.origin = POINT { x: (r.left + r.right - w) / 2, y: (r.top + r.bottom - h) / 2 };
            self.backdrop = capture(self.origin, w, h);
        }
        self.query.clear();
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
            VK_LEFT => self.select(self.selected.saturating_sub(1)),
            VK_RIGHT | VK_TAB => self.select(self.selected + 1),
            VK_UP | VK_PRIOR => self.select(self.selected.saturating_sub(cols)),
            VK_DOWN | VK_NEXT => self.select(self.selected + cols),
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
        (0..cols)
            .find(|&s| hit(&cell_rect(s), x, y))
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
        if self.hover_at(x, y) {
            self.present();
        }
    }

    fn click(&mut self, x: f32, y: f32) -> Option<Action> {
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

fn blit(hwnd: HWND, at: POINT, s: &Surface, alpha: u8) {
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

fn show() {
    let Some(hwnd) = with(|a| {
        a.prepare();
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
        if !SetForegroundWindow(hwnd).as_bool() || GetForegroundWindow() != hwnd {
            // Windows can refuse focus; briefly share input with the current window.
            let other = GetWindowThreadProcessId(GetForegroundWindow(), None);
            let me = GetCurrentThreadId();
            let _ = AttachThreadInput(me, other, true);
            let _ = SetForegroundWindow(hwnd);
            let _ = AttachThreadInput(me, other, false);
        }
        let _ = SetFocus(Some(hwnd));
    }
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
        Action::Show => show(),
        Action::Hide => hide(),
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
        1 => show(),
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
    match menu(hwnd, &[(1, w!("Open")), (2, place)]) {
        1 => run(Some(Action::Launch(id))),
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
                while let Ok(list) = a.rx.try_recv() {
                    a.loading = false;
                    if !list.is_empty() {
                        a.apps = list;
                        a.loaded_at = Some(Instant::now());
                    }
                    a.refilter();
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
            with(|a| a.hover = None);
        }
        WM_LBUTTONUP => {
            let (x, y) = xy();
            run(with(|a| a.click(x, y)).flatten());
        }
        WM_RBUTTONUP => {
            let (x, y) = xy();
            let id = with(|a| {
                a.selected = a.cell_at(x, y)?;
                a.present();
                Some(a.apps[a.results[a.selected]].id.clone())
            })
            .flatten();
            if let Some(id) = id {
                app_menu(hwnd, id);
            }
        }
        WM_MOUSEWHEEL => {
            let delta = (wp.0 >> 16) as i16;
            with(|a| {
                a.scroll(if delta > 0 { -1 } else { 1 });
                // wheel messages carry screen coordinates
                let (sx, sy) =
                    ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32);
                let (x, y) =
                    ((sx - a.origin.x) as f32 / a.scale, (sy - a.origin.y) as f32 / a.scale);
                a.hover_at(x, y);
                a.present();
            });
        }
        WM_TIMER => {
            with(App::frame);
        }
        WM_TRAY => match lp.0 as u32 {
            WM_LBUTTONUP => show(),
            WM_RBUTTONUP => tray_menu(),
            _ => {}
        },
        WM_DESTROY => {
            hook::remove();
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
                taskbar::wait_and_restore(pid);
            }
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

        if args.iter().any(|a| a == autostart::flag) {
            autostart::raise_priority();
        }

        // one copy at a time; a second launch just opens the first
        let _mutex = CreateMutexW(None, false, w!("GlintLauncherSingleInstance"))?;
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
        pump();
        hook::remove();
    }
    Ok(())
}
