// Desktop effects: snow falling behind the windows that piles up on top of them and can
// be brushed off with the mouse, and fireflies drifting about on the desktop. It has its
// own thread, so a busy screen never slows the menu down

use crate::render::{Renderer, Surface};
use crate::{anim, config, desk, feed, theme, widgets};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_numerics::{Matrix3x2, Vector2};

const cls: PCWSTR = w!("GlintFx");
// 30 frames a second while there's something to show, otherwise just a peek now and then
const frame: Duration = Duration::from_millis(33);
const idle: Duration = Duration::from_millis(500);
// flakes on a 1080p screen, more or fewer on others
const flakes_per_screen: f32 = 120.0;
const most_flakes: usize = 900;
const fireflies: usize = 18;
// in pixels before scaling: the width of a column of piled snow, and its tallest
const column: f32 = 3.0;
const deepest: f32 = 9.0;
const fly_size: f32 = 44.0;
// warm yellow, unless the style has a color of its own
const firefly: u32 = 0xFFC84A;
// not quite white, it reads as snow
const snow_color: u32 = 0xF6FAFF;
// how big the flakes are drawn before they're shrunk to size, from the middle out
const shape_half: f32 = 6.0;
// seconds for an untouched ledge to fill up while it snows
const fill_time: f32 = 90.0;

struct Flake {
    x: f32,
    y: f32,
    r: f32,
    vx: f32,
    vy: f32,
    phase: f32,
    // the small far ones fall past everything, only the near ones land
    lands: bool,
    // knocked off a window, so it flies before it falls
    thrown: bool,
}

struct Pile {
    rect: RECT,
    depth: Vec<f32>,
    // the columns nothing is in front of
    open: Vec<bool>,
}

struct Fly {
    hwnd: HWND,
    x: f32,
    y: f32,
    heading: f32,
    turn: f32,
    speed: f32,
    phase: f32,
    rate: f32,
}

struct Rng(u32);

impl Rng {
    // 0 to 1
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / 16_777_216.0
    }

    fn between(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.next()
    }
}

struct Fx {
    renderer: Renderer,
    snow: HWND,
    snowing: bool,
    gpu: Option<Gpu>,
    screen: RECT,
    scale: f32,
    flakes: Vec<Flake>,
    piles: HashMap<isize, Pile>,
    // the windows snow can land on, front to back, and frames drawn since
    ledges: Vec<(isize, RECT)>,
    frames: u32,
    // the desktop is over some windows, like after Win+D
    raised: bool,
    mouse: Option<(f32, f32)>,
    flies: Vec<Fly>,
    // the color the fireflies were drawn in, None while they're hidden
    fly_color: Option<u32>,
    rng: Rng,
    started: Instant,
    stacked: Instant,
}

pub fn start() {
    std::thread::spawn(|| {
        let Ok(mut fx) = Fx::new() else { return };
        let mut last = Instant::now();
        loop {
            unsafe {
                let mut m = MSG::default();
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            }
            let dt = last.elapsed().as_secs_f32().min(0.1);
            last = Instant::now();
            let wait = if fx.tick(dt) { frame } else { idle };
            std::thread::sleep(wait.saturating_sub(last.elapsed()));
        }
    });
}

unsafe extern "system" fn quiet(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    DefWindowProcW(hwnd, msg, wp, lp)
}

fn make(instance: HINSTANCE) -> Result<HWND> {
    let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    unsafe {
        CreateWindowExW(ex, cls, w!(""), WS_POPUP, 0, 0, 1, 1, None, None, Some(instance), None)
    }
}

fn virtual_screen() -> RECT {
    unsafe {
        let (x, y) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
        let (w, h) = (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
        RECT { left: x, top: y, right: x + w, bottom: y + h }
    }
}

// Glint's bar along the bottom of a screen
fn is_taskbar(h: HWND, r: &RECT) -> bool {
    let m = desk::monitor(POINT { x: (r.left + r.right) / 2, y: r.bottom - 1 }).rcMonitor;
    matches!(feed::class_of(h).as_str(), "GlintDesk" | "GlintSecond")
        && m.bottom - r.bottom <= 24
        && r.bottom - r.top <= 90
}

// What snow can land on, front to back: the top edges of the windows on screen. Win+D
// lifts the desktop over the windows, so the ones behind it don't count
fn ledges(all: &[HWND], desktop: Option<HWND>) -> Vec<(isize, RECT)> {
    let me = unsafe { GetCurrentProcessId() };
    let ledge = |h: HWND| unsafe {
        if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() || feed::is_desktop(h) {
            return None;
        }
        let ex = WINDOW_EX_STYLE(GetWindowLongPtrW(h, GWL_EXSTYLE) as u32);
        if ex.contains(WS_EX_TRANSPARENT) {
            return None;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
        if cloaked != 0 {
            return None;
        }
        // without the invisible resize border around most windows
        let mut r = RECT::default();
        let size = size_of::<RECT>() as u32;
        let p = &mut r as *mut _ as *mut _;
        if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, p, size).is_err() {
            GetWindowRect(h, &mut r).ok()?;
        }
        if r.right - r.left < 80 || r.bottom - r.top < 40 {
            return None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        // Glint's other windows are mostly see-through, there'd be nothing to stand on
        if pid == me && !is_taskbar(h, &r) {
            return None;
        }
        Some((h.0 as isize, r))
    };
    all.iter().take_while(|h| Some(**h) != desktop).filter_map(|h| ledge(*h)).collect()
}

// whether this point is in sight, with none of the windows in front of `i` over it
fn seen(ledges: &[(isize, RECT)], i: usize, x: f32, y: f32) -> bool {
    !ledges[..i].iter().any(|(_, r)| {
        x >= r.left as f32 && x < r.right as f32 && y >= r.top as f32 && y < r.bottom as f32
    })
}

impl Fx {
    fn new() -> Result<Self> {
        unsafe {
            let instance: HINSTANCE = GetModuleHandleW(None)?.into();
            let class = WNDCLASSW {
                lpfnWndProc: Some(quiet),
                hInstance: instance,
                lpszClassName: cls,
                ..Default::default()
            };
            RegisterClassW(&class);
            let snow = make(instance)?;
            let mut rng = Rng(GetTickCount() | 1);
            let mut flies = Vec::new();
            for _ in 0..fireflies {
                flies.push(Fly {
                    hwnd: make(instance)?,
                    x: 0.0,
                    y: 0.0,
                    heading: rng.between(0.0, std::f32::consts::TAU),
                    turn: 0.0,
                    speed: rng.between(14.0, 34.0),
                    phase: rng.between(0.0, 10.0),
                    rate: rng.between(0.5, 1.3),
                });
            }
            Ok(Fx {
                renderer: Renderer::new()?,
                snow,
                snowing: false,
                gpu: None,
                screen: RECT::default(),
                scale: 1.0,
                flakes: Vec::new(),
                piles: HashMap::new(),
                ledges: Vec::new(),
                frames: 0,
                raised: false,
                mouse: None,
                flies,
                fly_color: None,
                rng,
                started: Instant::now(),
                stacked: Instant::now(),
            })
        }
    }

    // true while anything is moving
    fn tick(&mut self, dt: f32) -> bool {
        // full screen games and videos get the screen to themselves. Windows' own panels
        // like search are full screen see-through windows too, but they don't count
        let fg = unsafe { GetForegroundWindow() };
        let shell = feed::class_of(fg) == "Windows.UI.Core.CoreWindow";
        let moving = anim::enabled() && (shell || !feed::is_fullscreen(fg));
        let snow = config::SNOW.get() && moving;
        let flies = config::FIREFLIES.get() && moving;
        if snow {
            self.snow(dt);
        } else {
            self.stop_snow(!config::SNOW.get());
        }
        if flies {
            self.fly(dt);
        } else {
            self.hide_flies();
        }
        snow || flies
    }

    fn stop_snow(&mut self, forget: bool) {
        if self.snowing {
            unsafe {
                let _ = ShowWindow(self.snow, SW_HIDE);
            }
            self.snowing = false;
        }
        if forget {
            self.flakes.clear();
            self.piles.clear();
            self.ledges.clear();
            self.gpu = None;
            self.mouse = None;
        }
    }

    fn snow(&mut self, dt: f32) {
        let screen = virtual_screen();
        if self.gpu.is_none() || screen != self.screen {
            self.screen = screen;
            self.scale = desk::scale_at(POINT::default());
            let (w, h) = (screen.right - screen.left, screen.bottom - screen.top);
            self.gpu = Gpu::new(self.snow, w as u32, h as u32).ok();
            self.snowing = false;
        }
        // Where the windows are only changes now and then, and finding out is most of the
        // work, so it's looked at every few frames instead of every one. Not after Win+D
        // though, the snow would be in front for a moment when the windows come back
        self.frames = self.frames.wrapping_add(1);
        if self.frames % 4 == 1 || self.raised {
            let all = feed::all_windows();
            let desktop = widgets::desktop();
            let found = ledges(&all, desktop);
            self.stack(&all, desktop, &found);
            self.follow(&found);
            self.look(&found);
            self.ledges = found;
        }
        let ledges = std::mem::take(&mut self.ledges);
        self.grow(dt, &ledges);
        self.spawn();
        self.brush(dt, &ledges);
        self.fall(dt, &ledges);
        self.settle();
        self.paint(&ledges);
        self.ledges = ledges;
        if !self.snowing && self.gpu.is_some() {
            self.snowing = true;
            let r = self.screen;
            unsafe {
                let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
                let (w, h) = (r.right - r.left, r.bottom - r.top);
                let _ = SetWindowPos(self.snow, Some(HWND_BOTTOM), r.left, r.top, w, h, flags);
            }
        }
    }

    // Keeps the snow right on top of the desktop, so it's behind every window
    fn stack(&mut self, all: &[HWND], desktop: Option<HWND>, ledges: &[(isize, RECT)]) {
        let place = |h: HWND| all.iter().position(|w| *w == h);
        let (Some(snow), Some(desktop)) = (place(self.snow), desktop.and_then(place)) else {
            return;
        };
        let put = |after: HWND| unsafe {
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
            let _ = SetWindowPos(self.snow, Some(after), 0, 0, 0, 0, flags);
        };
        if desktop < snow {
            // Windows won't always put it above the window in use when just asked to
            put(HWND_TOPMOST);
            put(HWND_NOTOPMOST);
        } else if ledges.iter().any(|(h, _)| place(HWND(*h as *mut _)) > Some(snow)) {
            put(HWND_BOTTOM);
        }
        self.raised = all[desktop + 1..].iter().any(|h| unsafe {
            IsWindowVisible(*h).as_bool() && !IsIconic(*h).as_bool() && !feed::is_desktop(*h)
        });
    }

    fn columns(&self, r: &RECT) -> usize {
        ((r.right - r.left) as f32 / (column * self.scale)).max(1.0) as usize
    }

    // which parts of each window's top are in sight
    fn look(&mut self, ledges: &[(isize, RECT)]) {
        let w = column * self.scale;
        for (i, (h, r)) in ledges.iter().enumerate() {
            let Some(p) = self.piles.get_mut(h) else { continue };
            let (left, top) = (r.left as f32, r.top as f32 - 1.0);
            let at = |c: usize| left + (c as f32 + 0.5) * w;
            p.open = (0..p.depth.len()).map(|c| seen(ledges, i, at(c), top)).collect();
        }
    }

    // a window that moved, changed size or went away drops its snow
    fn follow(&mut self, ledges: &[(isize, RECT)]) {
        let gone: Vec<isize> =
            self.piles.keys().filter(|k| !ledges.iter().any(|l| l.0 == **k)).copied().collect();
        for k in gone {
            if let Some(p) = self.piles.remove(&k) {
                self.shake(&p);
            }
        }
        for (h, r) in ledges {
            if self.piles.get(h).is_some_and(|p| p.rect == *r) {
                continue;
            }
            if let Some(p) = self.piles.remove(h) {
                self.shake(&p);
            }
            let n = self.columns(r);
            self.piles.insert(*h, Pile { rect: *r, depth: vec![0.0; n], open: vec![false; n] });
        }
    }

    fn shake(&mut self, p: &Pile) {
        let w = column * self.scale;
        for (i, &d) in p.depth.iter().enumerate() {
            let n = (d / (2.0 * self.scale)).ceil().min(3.0) as usize;
            for _ in 0..n {
                let x = p.rect.left as f32 + (i as f32 + 0.5) * w;
                let y = p.rect.top as f32 - self.rng.next() * d;
                let v = (self.rng.between(-25.0, 25.0), self.rng.between(-40.0, 0.0));
                self.throw(x, y, v);
            }
        }
    }

    fn throw(&mut self, x: f32, y: f32, (vx, vy): (f32, f32)) {
        if self.flakes.len() >= most_flakes {
            return;
        }
        let s = self.scale;
        let r = self.rng.between(1.2, 2.4) * s;
        let phase = self.rng.between(0.0, 10.0);
        let f = Flake { x, y, r, vx: vx * s, vy: vy * s, phase, lands: true, thrown: true };
        self.flakes.push(f);
    }

    fn spawn(&mut self) {
        let (w, h) = (
            (self.screen.right - self.screen.left) as f32,
            (self.screen.bottom - self.screen.top) as f32,
        );
        let want = (flakes_per_screen * w * h / (1920.0 * 1080.0)) as usize;
        let first = self.flakes.is_empty();
        let mut have = self.flakes.iter().filter(|f| !f.thrown).count();
        let s = self.scale;
        while have < want.min(most_flakes) {
            let rng = &mut self.rng;
            // the first ones are spread over the screen, so it doesn't start as a curtain
            let y = if first { rng.between(0.0, h) } else { -rng.between(0.0, 20.0) };
            let near = rng.next() < 0.45;
            let (r, vy) = if near {
                (rng.between(2.4, 4.6), rng.between(30.0, 50.0))
            } else {
                (rng.between(1.3, 2.4), rng.between(16.0, 28.0))
            };
            self.flakes.push(Flake {
                x: self.screen.left as f32 + rng.between(0.0, w),
                y: self.screen.top as f32 + y,
                r: r * s,
                vx: 0.0,
                vy: vy * s,
                phase: rng.between(0.0, 10.0),
                lands: near,
                thrown: false,
            });
            have += 1;
        }
    }

    // a quick sweep of the mouse through a pile throws the snow the way it went
    fn brush(&mut self, dt: f32, ledges: &[(isize, RECT)]) {
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        let (x, y) = (p.x as f32, p.y as f32);
        let Some((ox, oy)) = self.mouse.replace((x, y)) else { return };
        let s = self.scale;
        let (dx, dy) = (x - ox, y - oy);
        let moved = (dx * dx + dy * dy).sqrt();
        // a jump this big is the mouse coming back from somewhere, not a sweep
        if moved > 400.0 * s {
            return;
        }
        let speed = moved / dt.max(0.001);
        if speed < 120.0 * s {
            return;
        }
        let (vx, vy) = (dx / dt.max(0.001) / s, dy / dt.max(0.001) / s);
        let strength = (speed / (900.0 * s)).clamp(0.25, 1.0);
        let (reach, w) = (14.0 * s, column * s);
        let mut thrown = Vec::new();
        for (i, (h, r)) in ledges.iter().enumerate() {
            let top = r.top as f32;
            if x < r.left as f32 - reach || x > r.right as f32 + reach {
                continue;
            }
            if y < top - deepest * s - reach || y > top + 6.0 * s || !seen(ledges, i, x, top - 1.0)
            {
                continue;
            }
            let Some(pile) = self.piles.get_mut(h) else { continue };
            for (c, d) in pile.depth.iter_mut().enumerate() {
                let cx = r.left as f32 + (c as f32 + 0.5) * w;
                let take = *d * strength;
                if (cx - x).abs() > reach || take < 0.3 {
                    continue;
                }
                *d -= take;
                let n = (take / (1.2 * s)).ceil().min(3.0) as usize;
                thrown.extend((0..n).map(|_| (cx, top - *d - take * 0.5)));
            }
        }
        for (cx, cy) in thrown {
            let kick = (
                vx * 0.35 + self.rng.between(-30.0, 30.0),
                vy * 0.35 - self.rng.between(40.0, 110.0),
            );
            self.throw(cx, cy, kick);
        }
    }

    fn fall(&mut self, dt: f32, ledges: &[(isize, RECT)]) {
        let (s, t) = (self.scale, self.started.elapsed().as_secs_f32());
        let w = column * s;
        let screen = self.screen;
        let piles = &mut self.piles;
        self.flakes.retain_mut(|f| {
            let before = f.y;
            if f.thrown {
                f.vx *= 1.0 - (2.0 * dt).min(1.0);
                f.vy = (f.vy + 420.0 * s * dt).min(160.0 * s);
                f.x += f.vx * dt;
            } else {
                // a gentle wind, and each flake sways on its own
                f.x += ((t * 0.7 + f.phase).sin() * 14.0 + 6.0) * s * dt;
            }
            f.y += f.vy * dt;
            if f.lands && f.vy > 0.0 {
                for (h, r) in ledges {
                    if f.x < r.left as f32 || f.x >= r.right as f32 {
                        continue;
                    }
                    let Some(p) = piles.get_mut(h) else { continue };
                    let c = (((f.x - r.left as f32) / w) as usize).min(p.depth.len() - 1);
                    let surface = r.top as f32 - p.depth[c];
                    if before < surface && f.y >= surface && p.open[c] {
                        // lower toward the ends, so the piles have round edges
                        let edge = c.min(p.depth.len() - 1 - c) as f32 + 1.0;
                        let most = (deepest * s).min(edge * 1.2 * s);
                        p.depth[c] = (p.depth[c] + f.r * 0.4).min(most);
                        return false;
                    }
                }
            }
            if f.x > screen.right as f32 + 20.0 {
                f.x -= (screen.right - screen.left) as f32 + 40.0;
            }
            f.y < screen.bottom as f32 + 10.0 && f.x > screen.left as f32 - 40.0
        });
    }

    // Snow settles everywhere it can reach while it falls, a little unevenly. Flakes
    // seen landing only add bumps, there are far too few of them to fill a ledge
    fn grow(&mut self, dt: f32, ledges: &[(isize, RECT)]) {
        let s = self.scale;
        let rate = deepest * s / fill_time * dt;
        for (h, _) in ledges {
            let Some(p) = self.piles.get_mut(h) else { continue };
            let n = p.depth.len();
            for (c, d) in p.depth.iter_mut().enumerate() {
                if !p.open[c] {
                    continue;
                }
                let edge = c.min(n - 1 - c) as f32 + 1.0;
                let most = (deepest * s).min(edge * 1.2 * s);
                *d = (*d + rate * self.rng.between(0.0, 2.0)).min(most);
            }
        }
    }

    // snow slides off anything steeper than a gentle slope, which makes little mounds
    fn settle(&mut self) {
        let slope = 1.2 * self.scale;
        for p in self.piles.values_mut() {
            for c in 0..p.depth.len().saturating_sub(1) {
                let diff = p.depth[c] - p.depth[c + 1];
                if diff.abs() > slope {
                    let m = (diff.abs() - slope) * 0.25 * diff.signum();
                    p.depth[c] -= m;
                    p.depth[c + 1] += m;
                }
            }
        }
    }

    fn paint(&mut self, ledges: &[(isize, RECT)]) {
        let Some(gpu) = &self.gpu else { return };
        let (ox, oy) = (self.screen.left as f32, self.screen.top as f32);
        let t = self.started.elapsed().as_secs_f32();
        let flakes: Vec<_> = self
            .flakes
            .iter()
            .map(|f| {
                // the far ones and what's brushed off are too small for lumps to show
                let near = f.lands && !f.thrown;
                let shape = if near { 1 + (f.phase * 10.0) as usize % 3 } else { 0 };
                let way = if f.phase > 5.0 { 1.0 } else { -1.0 };
                Drawn {
                    x: f.x - ox,
                    y: f.y - oy,
                    r: f.r,
                    alpha: if f.lands { 0.9 } else { 0.4 },
                    angle: f.phase + t * way * (0.2 + f.phase * 0.05),
                    shape,
                }
            })
            .collect();
        let w = column * self.scale;
        let mut piles = Vec::new();
        for (h, r) in ledges {
            let Some(p) = self.piles.get(h) else { continue };
            let top = r.top as f32;
            // only the parts nothing is in front of, each as its own mound
            let mut from = None;
            for c in 0..=p.depth.len() {
                let shows = c < p.depth.len() && p.depth[c] > 0.2 && p.open[c];
                match (shows, from) {
                    (true, None) => from = Some(c),
                    (false, Some(a)) => {
                        let left = r.left as f32 + a as f32 * w - ox;
                        piles.push((left, top - oy, w, &p.depth[a..c]));
                        from = None;
                    }
                    _ => {}
                }
            }
        }
        // a lost graphics card, after a driver update say, starts over next frame
        if gpu.draw(&flakes, &piles).is_err() {
            self.gpu = None;
        }
    }

    fn fly(&mut self, dt: f32) {
        let color = theme::style().lit.unwrap_or(firefly);
        let area = desk::monitor(POINT::default()).rcWork;
        let s = desk::scale_at(POINT::default());
        let size = (fly_size * s).round();
        let (l, t, r, b) =
            (area.left as f32, area.top as f32, area.right as f32, area.bottom as f32);
        if self.fly_color != Some(color) {
            // drawn once, after that each one only moves and fades
            let Ok(sprite) = Surface::new(size as i32, size as i32) else { return };
            if self.renderer.draw_firefly(&sprite, color).is_err() {
                return;
            }
            let shown = self.fly_color.is_some();
            for f in &mut self.flies {
                if !shown {
                    f.x = self.rng.between(l, r);
                    f.y = self.rng.between(t + (b - t) * 0.3, b);
                }
                let at = POINT { x: f.x as i32, y: f.y as i32 };
                crate::blit(f.hwnd, at, &sprite, 0);
                unsafe {
                    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
                    let _ = SetWindowPos(f.hwnd, Some(HWND_BOTTOM), 0, 0, 0, 0, flags);
                }
            }
            self.fly_color = Some(color);
        }
        let now = self.started.elapsed().as_secs_f32();
        // other windows coming and going can push them up, so tuck them back down
        let restack = self.stacked.elapsed() > Duration::from_secs(2);
        if restack {
            self.stacked = Instant::now();
        }
        for f in &mut self.flies {
            f.turn = (f.turn + self.rng.between(-3.0, 3.0) * dt).clamp(-1.0, 1.0);
            f.heading += f.turn * dt;
            // wandering off, so head back in toward the middle
            if f.x < l || f.x > r || f.y < t + (b - t) * 0.2 || f.y > b {
                let back = ((t + b) / 2.0 - f.y).atan2((l + r) / 2.0 - f.x);
                f.heading += (back - f.heading).sin() * 2.0 * dt;
            }
            f.x += f.heading.cos() * f.speed * s * dt;
            f.y += f.heading.sin() * f.speed * s * dt;
            // they light up now and then, and are only faintly there in between
            let glow = (now * f.rate + f.phase).sin().max(0.0).powi(3);
            let alpha = ((0.1 + 0.9 * glow) * 255.0) as u8;
            let at = POINT { x: (f.x - size / 2.0) as i32, y: (f.y - size / 2.0) as i32 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: alpha,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            unsafe {
                let _ = UpdateLayeredWindow(
                    f.hwnd,
                    None,
                    Some(&at),
                    None,
                    None,
                    None,
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                );
                if restack {
                    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
                    let _ = SetWindowPos(f.hwnd, Some(HWND_BOTTOM), 0, 0, 0, 0, flags);
                }
            }
        }
    }

    fn hide_flies(&mut self) {
        if self.fly_color.take().is_some() {
            for f in &self.flies {
                unsafe {
                    let _ = ShowWindow(f.hwnd, SW_HIDE);
                }
            }
        }
    }
}

// a flake where it is right now
struct Drawn {
    x: f32,
    y: f32,
    r: f32,
    alpha: f32,
    angle: f32,
    shape: usize,
}

// Drawn once and stamped after that: a few soft puffs stuck together. Anything with arms
// looks like a star at this size
fn shape(dc: &ID2D1DeviceContext, i: usize) -> Result<ID2D1Bitmap> {
    // where each puff is and how big, from the middle out
    let puffs: &[(f32, f32, f32)] = match i {
        0 => &[(0.0, 0.0, 1.0)],
        1 => &[(-0.2, 0.1, 0.75), (0.35, -0.2, 0.6), (0.2, 0.4, 0.5)],
        2 => &[(0.0, -0.25, 0.7), (-0.35, 0.25, 0.6), (0.4, 0.2, 0.55)],
        _ => &[(-0.3, 0.0, 0.65), (0.3, 0.1, 0.68)],
    };
    let stops = [(0.0, 1.0), (0.5, 0.8), (1.0, 0.0)].map(|(position, a)| D2D1_GRADIENT_STOP {
        position,
        color: D2D1_COLOR_F {
            r: (snow_color >> 16 & 0xFF) as f32 / 255.0,
            g: (snow_color >> 8 & 0xFF) as f32 / 255.0,
            b: (snow_color & 0xFF) as f32 / 255.0,
            a,
        },
    });
    unsafe {
        let size = D2D_SIZE_F { width: shape_half * 2.0, height: shape_half * 2.0 };
        let none = D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE;
        let rt = dc.CreateCompatibleRenderTarget(Some(&size), None, None, none)?;
        let g = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
        rt.BeginDraw();
        rt.Clear(Some(&D2D1_COLOR_F::default()));
        for &(x, y, r) in puffs {
            let at = Vector2 { X: shape_half * (1.0 + x), Y: shape_half * (1.0 + y) };
            let r = shape_half * r;
            let p = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                center: at,
                radiusX: r,
                radiusY: r,
                ..Default::default()
            };
            let soft = rt.CreateRadialGradientBrush(&p, None, &g)?;
            rt.FillEllipse(&D2D1_ELLIPSE { point: at, radiusX: r, radiusY: r }, &soft);
        }
        rt.EndDraw(None, None)?;
        rt.GetBitmap()
    }
}

// The snow layer is drawn on the graphics card and handed straight to the compositor.
// Copying a whole screen of see-through pixels 30 times a second costs far too much
struct Gpu {
    swap: IDXGISwapChain1,
    dc: ID2D1DeviceContext,
    // a single puff, then the lumpier ones
    shapes: Vec<ID2D1Bitmap>,
    // kept alive, they're what puts the picture on the window
    _comp: IDCompositionDevice,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
}

impl Gpu {
    fn new(hwnd: HWND, w: u32, h: u32) -> Result<Self> {
        unsafe {
            let mut d3d = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut d3d),
                None,
                None,
            )?;
            let dxgi: IDXGIDevice = d3d.ok_or_else(|| Error::from(E_FAIL))?.cast()?;
            let factory: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
            let format = DXGI_FORMAT_B8G8R8A8_UNORM;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: w,
                Height: h,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                ..Default::default()
            };
            let swap = factory.CreateSwapChainForComposition(&dxgi, &desc, None)?;
            let d2d: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dc =
                d2d.CreateDevice(&dxgi)?.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let surface: IDXGISurface = swap.GetBuffer(0)?;
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT { format, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            };
            dc.SetTarget(&dc.CreateBitmapFromDxgiSurface(&surface, Some(&props))?);
            let comp: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
            let target = comp.CreateTargetForHwnd(hwnd, true)?;
            let visual = comp.CreateVisual()?;
            visual.SetContent(&swap)?;
            target.SetRoot(&visual)?;
            comp.Commit()?;
            let shapes = (0..4).map(|i| shape(&dc, i)).collect::<Result<_>>()?;
            Ok(Gpu { swap, dc, shapes, _comp: comp, _target: target, _visual: visual })
        }
    }

    // each pile is where it starts, the top of its window, how wide a column is and how
    // deep each one is
    fn draw(&self, flakes: &[Drawn], piles: &[(f32, f32, f32, &[f32])]) -> Result<()> {
        let paint = |rgb: u32, a: f32| {
            let c = D2D1_COLOR_F {
                r: (rgb >> 16 & 0xFF) as f32 / 255.0,
                g: (rgb >> 8 & 0xFF) as f32 / 255.0,
                b: (rgb & 0xFF) as f32 / 255.0,
                a,
            };
            unsafe { self.dc.CreateSolidColorBrush(&c, None) }
        };
        unsafe {
            let rt = &self.dc;
            rt.BeginDraw();
            rt.Clear(Some(&D2D1_COLOR_F::default()));
            for f in flakes {
                let (sin, cos) = f.angle.sin_cos();
                let k = f.r / shape_half;
                rt.SetTransform(&Matrix3x2 {
                    M11: cos * k,
                    M12: sin * k,
                    M21: -sin * k,
                    M22: cos * k,
                    M31: f.x,
                    M32: f.y,
                });
                let to = D2D_RECT_F {
                    left: -shape_half,
                    top: -shape_half,
                    right: shape_half,
                    bottom: shape_half,
                };
                let smooth = D2D1_INTERPOLATION_MODE_LINEAR;
                rt.DrawBitmap(&self.shapes[f.shape], Some(&to), f.alpha, smooth, None, None);
            }
            rt.SetTransform(&Matrix3x2::identity());
            let white = paint(snow_color, 1.0)?;
            white.SetOpacity(0.96);
            let edge = paint(0x8A98AC, 0.35)?;
            let factory = rt.GetFactory()?;
            for &(left, top, w, depth) in piles {
                let path = factory.CreatePathGeometry()?;
                let sink = path.Open()?;
                sink.BeginFigure(Vector2 { X: left, Y: top }, D2D1_FIGURE_BEGIN_FILLED);
                for (i, d) in depth.iter().enumerate() {
                    sink.AddLine(Vector2 { X: left + (i as f32 + 0.5) * w, Y: top - d });
                }
                sink.AddLine(Vector2 { X: left + depth.len() as f32 * w, Y: top });
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                sink.Close()?;
                rt.FillGeometry(&path, &white, None);
                rt.DrawGeometry(&path, &edge, 0.8, None);
            }
            rt.EndDraw(None, None)?;
            self.swap.Present(1, DXGI_PRESENT(0)).ok()
        }
    }
}
