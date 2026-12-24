use crate::downloads::{self, Download, State};
use crate::feed::*;
use crate::links::{self, Ask, Do, Info, Page};
use crate::media::{self, Media};
use crate::mixer::{self, Sound};
use crate::pins::{self, BarItem, Pin};
use crate::render::*;
use crate::settings::{
    self, Cmd, ACCEL, AUTOSTART, AWAKE, BLUETOOTH, BLUR, BRIGHTNESS, CLIPS, CLOCK, DARK, DESKTOPS,
    EXTENSIONS, FLIES, FROZEN, GAME, GLASS, HIDDEN, HOGS, METAL, METERS, MIC, MONO, MUSIC, NEON,
    NET, POPUP, QUIT, ROUND, SCALE, SECOND, SHELF, SHINE, SNAP, SNOW, SWITCHER, TICK, TINT,
    UPDATES, VOLUME, WALL, WASH, WEATHER, WIFI,
};
use crate::thumbs::{self, Thumbs};
use crate::tray::{self, TrayIcon};
use crate::{anim, apps, blit, capture, color, config, desktops, menu, recent, shelf, sound};
use crate::{calendar, second, widgets, zoom};
use crate::{theme, winbar};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const cls: PCWSTR = w!("GlintDesk");
pub const WM_APPBAR: u32 = WM_APP + 21;
const WM_PANEL_BLUR: u32 = WM_APP + 22;
const WM_MOUSELEAVE: u32 = 0x02A3;
const MK_CONTROL: usize = 8;
const HSHELL_FLASH: u32 = 0x8006;
pub const bar_h: f32 = 34.0;
pub const top_h: f32 = 26.0;

pub const max_toasts: usize = 3;
pub const max_rows: usize = 5;
pub const note_w: f32 = 290.0;
pub const note_h: f32 = 58.0;
const gap: f32 = 6.0;
const head_h: f32 = 32.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    Launcher,
    Win(usize),
    Thumb(usize),
    ThumbClose(usize),
    Quick,
    Downloads,
    Bell,
    Clock,
    Toast(usize),
    Row(usize),
    Clear,
    Drop,
    Ticker,
    Media,
    Previous,
    Play,
    Next,
    Seek,
    Tray(usize),
    Slider(usize),
    SliderIcon(usize),
    Flip(usize),
    Power(usize),
    More,
    CheckNow,
    Meters,
    Goto(Page),
    Back,
    ResetFont,
    Menu(usize),
    Item(usize),
    Download(usize),
    // a download's row, and which of its buttons
    DownloadButton(usize, usize),
    Corner,
    Drawer,
    // a file in the drawer
    Shelf(usize),
    Desktop(usize),
    NewDesktop,
}

// what sits at the right end of the taskbar, minus whatever's turned off
#[derive(Clone, Copy, Default)]
pub struct Tail {
    pub drawer: bool,
    pub desktops: Option<usize>,
    pub net: bool,
    pub corner: bool,
}

pub struct BarLayout {
    pub w: f32,
    pub h: f32,
    pub tail: Tail,
}

const corner_w: f32 = 8.0;
const net_w: f32 = 68.0;
const dot_w: f32 = 14.0;
const drawer_button: f32 = 30.0;

impl BarLayout {
    pub fn corner(&self) -> Rc {
        let w = if self.tail.corner { corner_w } else { 0.0 };
        rc(self.w - w, 0.0, w, self.h)
    }

    pub fn net(&self) -> Rc {
        let w = if self.tail.net { net_w } else { 0.0 };
        rc(self.corner().left - w - 4.0, 0.0, w, self.h)
    }

    // the dots only show once there's more than one desktop
    pub fn dots(&self) -> usize {
        self.tail.desktops.filter(|&n| n > 1).unwrap_or(0)
    }

    // the dots and the plus after them, which goes away once there are enough desktops
    pub fn spots(&self) -> usize {
        let plus = self.dots() < desktops::max_desktops;
        self.dots() + plus as usize
    }

    pub fn desktops(&self) -> Rc {
        let w = if self.tail.desktops.is_some() { self.spots() as f32 * dot_w } else { 0.0 };
        rc(self.net().left - w - 4.0, 0.0, w, self.h)
    }

    // one past the last dot is the plus that adds a desktop
    pub fn desktop(&self, i: usize) -> Rc {
        rc(self.desktops().left + i as f32 * dot_w, 0.0, dot_w, self.h)
    }

    pub fn drawer(&self) -> Rc {
        let w = if self.tail.drawer { drawer_button } else { 0.0 };
        rc(self.desktops().left - w - 4.0, 0.0, w, self.h)
    }

    pub fn cell(&self) -> f32 {
        self.h + 4.0
    }
    // diameter of the pearl: about the bar's height, like a classic start orb
    pub fn pearl(&self) -> f32 {
        (self.h + 4.0).min(44.0)
    }

    pub fn launcher(&self) -> Rc {
        rc(4.0, 0.0, self.pearl() + 8.0, self.h)
    }

    pub fn win(&self, i: usize) -> Rc {
        rc(self.pearl() + 18.0 + self.cell() * i as f32, 0.0, self.cell(), self.h)
    }

    pub fn max_wins(&self) -> usize {
        ((self.drawer().left - 12.0 - self.win(0).left) / self.cell()).max(0.0) as usize
    }

    pub fn hit(&self, wins: usize, x: f32, y: f32) -> Option<Hit> {
        if hit(&self.launcher(), x, y) {
            return Some(Hit::Launcher);
        }
        if hit(&self.corner(), x, y) {
            return Some(Hit::Corner);
        }
        if hit(&self.drawer(), x, y) {
            return Some(Hit::Drawer);
        }
        if self.tail.desktops.is_some() {
            let n = self.dots();
            if let Some(i) = (0..self.spots()).find(|&i| hit(&self.desktop(i), x, y)) {
                return Some(if i == n { Hit::NewDesktop } else { Hit::Desktop(i) });
            }
        }
        (0..wins.min(self.max_wins())).find(|&i| hit(&self.win(i), x, y)).map(Hit::Win)
    }
}

pub const meter_w: f32 = 46.0;

pub struct TopLayout {
    pub w: f32,
    pub h: f32,
}

impl TopLayout {
    pub fn clock(&self) -> Rc {
        rc(0.0, 0.0, 176.0, self.h)
    }

    pub fn bell(&self) -> Rc {
        rc(self.w - 42.0, 0.0, 38.0, self.h)
    }

    pub fn quick(&self) -> Rc {
        rc(self.bell().left - 28.0, 0.0, 28.0, self.h)
    }

    pub fn downloads(&self) -> Rc {
        rc(self.quick().left - 28.0, 0.0, 28.0, self.h)
    }

    pub fn drop(&self) -> Rc {
        rc(self.downloads().left - 28.0, 0.0, 28.0, self.h)
    }

    // processor, memory and battery when there is one, each a glyph and a percentage
    pub fn meters(&self, shown: usize) -> Rc {
        let w = shown as f32 * meter_w;
        rc(self.drop().left - w - 4.0, 0.0, w, self.h)
    }

    pub fn ticker(&self) -> Rc {
        let w = (self.w * 0.30).min(480.0);
        rc((self.w - w) / 2.0, 0.0, w, self.h)
    }
    // what's playing sits in the same place, a little smaller
    pub fn media(&self) -> Rc {
        let w = (self.w * 0.30).min(320.0);
        rc((self.w - w) / 2.0, 0.0, w, self.h)
    }

    pub fn hit(&self, ticker: bool, media: bool, meters: usize, x: f32, y: f32) -> Option<Hit> {
        if hit(&self.meters(meters), x, y) {
            return Some(Hit::Meters);
        }
        let parts = [
            (self.drop(), Hit::Drop),
            (self.downloads(), Hit::Downloads),
            (self.quick(), Hit::Quick),
            (self.bell(), Hit::Bell),
            (self.clock(), Hit::Clock),
        ];
        if ticker && hit(&self.ticker(), x, y) {
            return Some(Hit::Ticker);
        }
        if media && !ticker && hit(&self.media(), x, y) {
            return Some(Hit::Media);
        }
        parts.iter().find(|(r, _)| hit(r, x, y)).map(|p| p.1)
    }
}

// ---- the media card ----

const card_w: f32 = 330.0;
const card_h: f32 = 112.0;

pub fn card_size() -> (f32, f32) {
    (card_w + pad * 2.0, card_h + pad * 2.0)
}

pub fn card_rect() -> Rc {
    rc(pad, pad, card_w, card_h)
}

pub fn art_rect() -> Rc {
    rc(pad + 10.0, pad + 10.0, card_h - 20.0, card_h - 20.0)
}

pub fn media_button(i: usize) -> Rc {
    let a = art_rect();
    let mid = (a.right + 12.0 + pad + card_w - 12.0) / 2.0;
    let d = if i == 1 { 32.0 } else { 26.0 };
    rc(mid + (i as f32 - 1.0) * 46.0 - d / 2.0, pad + 62.0 - d / 2.0, d, d)
}

pub fn seek_rect() -> Rc {
    let left = art_rect().right + 48.0;
    rc(left, pad + card_h - 30.0, pad + card_w - 46.0 - left, 20.0)
}

// ---- the tray box ----

const box_cols: usize = 6;
const box_step: f32 = 34.0;
const tip_h: f32 = 24.0;

pub fn box_size(icons: usize) -> (f32, f32) {
    let rows = icons.div_ceil(box_cols).max(1);
    (
        box_step * box_cols as f32 + 12.0 + pad * 2.0,
        box_step * rows as f32 + 12.0 + tip_h + pad * 2.0,
    )
}

pub fn box_cell(i: usize) -> Rc {
    rc(
        pad + 6.0 + (i % box_cols) as f32 * box_step,
        pad + 6.0 + (i / box_cols) as f32 * box_step,
        box_step,
        box_step,
    )
}

pub fn box_tip(icons: usize) -> Rc {
    let (w, h) = box_size(icons);
    rc(pad + 10.0, h - pad - tip_h - 2.0, w - pad * 2.0 - 20.0, tip_h)
}

// ---- the file drawer ----

const drawer_cols: usize = 4;
const file_w: f32 = 84.0;
const file_h: f32 = 74.0;

pub fn drawer_size(files: usize) -> (f32, f32) {
    let rows = files.div_ceil(drawer_cols).max(1);
    (
        file_w * drawer_cols as f32 + 12.0 + pad * 2.0,
        file_h * rows as f32 + 12.0 + tip_h + pad * 2.0,
    )
}

pub fn drawer_file(i: usize) -> Rc {
    rc(
        pad + 6.0 + (i % drawer_cols) as f32 * file_w,
        pad + 6.0 + (i / drawer_cols) as f32 * file_h,
        file_w,
        file_h,
    )
}

pub fn drawer_tip(files: usize) -> Rc {
    let (w, h) = drawer_size(files);
    rc(pad + 10.0, h - pad - tip_h - 2.0, w - pad * 2.0 - 20.0, tip_h)
}

// how far the pearl rises above the bar, and the width of the bar's collar around it
pub const pearl_rise: f32 = 5.0;
pub const collar: f32 = 4.0;
// space above the bar in the pearl's window; left edge of that window on the bar
pub const pearl_head: f32 = pearl_rise + collar + 2.0;
pub const pearl_x: f32 = 2.0;

pub fn on_pearl(l: &BarLayout, x: f32, y: f32) -> bool {
    let (_, (cx, cy)) = pearl_window(l);
    (x - cx).powi(2) + (y - cy).powi(2) <= (l.pearl() / 2.0).powi(2)
}

// size of the pearl's own window, and the pearl's centre inside it
pub fn pearl_window(l: &BarLayout) -> ((f32, f32), (f32, f32)) {
    let d = l.pearl();
    let w = d + 12.0;
    ((w, l.h + pearl_head), (w / 2.0, pearl_head - pearl_rise + d / 2.0))
}
const set_w: f32 = 296.0;
pub const powers: [&str; 4] = ["Lock", "Sleep", "Restart", "Shut down"];

const page_h: f32 = 580.0;

// The window is always this size. Shorter pages leave the rest see-through.
pub fn settings_size() -> (f32, f32) {
    (set_w + pad * 2.0, page_h + pad * 2.0)
}

pub fn panel_h(page: Page) -> f32 {
    match page {
        Page::Main => power_rect(0).bottom + 8.0 - pad,
        p if p.is_form() => group_tops(p).last().unwrap_or(&0.0) + 2.0 - pad,
        _ => page_h,
    }
}

pub fn sliders(page: Page) -> &'static [usize] {
    match page {
        Page::Main => &[VOLUME, BRIGHTNESS],
        Page::Look => &[GLASS, ROUND, BLUR],
        Page::Effects => &[SHINE, METAL, NEON, WASH],
        Page::Options => &[SCALE, TICK],
        _ => &[],
    }
}

pub fn flips(page: Page) -> &'static [usize] {
    match page {
        Page::Main => &[WIFI, BLUETOOTH, MIC, GAME, AWAKE],
        Page::Bar => &[SECOND, SHELF, DESKTOPS, POPUP, METERS, NET],
        Page::Desktop => &[WALL, MONO, CLOCK, WEATHER, MUSIC, SNOW, FLIES],
        Page::Options => &[
            AUTOSTART, UPDATES, SWITCHER, SNAP, CLIPS, TINT, HOGS, FROZEN, QUIT, DARK, ACCEL,
            EXTENSIONS, HIDDEN,
        ],
        _ => &[],
    }
}

// The pages put their switches under headings, two to a row, so they don't read as one
// long list. The counts follow the order in flips. Look has no switches of its own, its
// rows hold buttons instead, one row each
pub fn groups(page: Page) -> &'static [(&'static str, usize)] {
    match page {
        Page::Look => &[("Style", 2), ("Menu", 2), ("More", 3)],
        Page::Bar => &[("Taskbar", 4), ("Top bar", 2)],
        Page::Desktop => &[("Color", 2), ("Widgets", 3), ("Effects", 2)],
        Page::Options => &[("Startup", 2), ("Extras", 4), ("When it lags", 3), ("Windows", 4)],
        _ => &[],
    }
}

const tile_w: f32 = (set_w - 22.0) / 2.0;

fn tile(n: usize, top: f32) -> Rc {
    rc(pad + 8.0 + (n % 2) as f32 * (tile_w + 6.0), top + (n / 2) as f32 * 39.0, tile_w, 33.0)
}

// where each heading starts, and last, where the switches end
fn group_tops(page: Page) -> Vec<f32> {
    let mut y = match sliders(page).last() {
        Some(&last) => slider_row(last) + 40.0,
        None => pad + head_h + 4.0,
    };
    let mut tops = vec![y];
    for (g, &(_, n)) in groups(page).iter().enumerate() {
        // Check now sits after the update switch
        let n = if page == Page::Options && g == 0 { n + 1 } else { n };
        y += 22.0 + n.div_ceil(2) as f32 * 39.0;
        tops.push(y);
    }
    tops
}

pub fn heading_rect(page: Page, g: usize) -> Rc {
    rc(pad + 12.0, group_tops(page)[g], set_w - 24.0, 18.0)
}

pub fn check_rect() -> Rc {
    tile(groups(Page::Options)[0].1, group_tops(Page::Options)[0] + 22.0)
}

pub fn more_rect() -> Rc {
    rc(pad + set_w - 88.0, pad + 5.0, 80.0, 22.0)
}

// outside the main page they have their name above them
pub fn slider_row(i: usize) -> f32 {
    let top = pad + head_h;
    match i {
        VOLUME => top,
        BRIGHTNESS => top + 32.0,
        SCALE | GLASS => top + 16.0,
        BLUR | NEON => top + 112.0,
        SHINE => top + 16.0,
        WASH => top + 160.0,

        _ => top + 64.0,
    }
}

pub fn slider_icon(i: usize) -> Rc {
    rc(pad + 8.0, slider_row(i) + 2.0, 28.0, 28.0)
}

pub fn slider_track(i: usize) -> Rc {
    rc(pad + 44.0, slider_row(i), set_w - 44.0 - 48.0, 32.0)
}

pub fn flip_rect(i: usize) -> Rc {
    if let Some(n) = flips(Page::Main).iter().position(|&f| f == i) {
        return tile(n, slider_row(BRIGHTNESS) + 40.0);
    }
    let Some(page) = forms.into_iter().find(|p| flips(*p).contains(&i)) else {
        return rc(0.0, 0.0, 0.0, 0.0);
    };
    let mut n = flips(page).iter().position(|&f| f == i).unwrap_or(0);
    let tops = group_tops(page);
    for (g, &(_, count)) in groups(page).iter().enumerate() {
        if n < count {
            return tile(n, tops[g] + 22.0);
        }
        n -= count;
    }
    rc(0.0, 0.0, 0.0, 0.0)
}

pub const forms: [Page; 6] =
    [Page::Main, Page::Options, Page::Look, Page::Effects, Page::Bar, Page::Desktop];

// the Look rows, under their headings
fn look_row(g: usize) -> f32 {
    group_tops(Page::Look)[g] + 22.0
}

pub fn themes_rect() -> Rc {
    rc(pad + 8.0, look_row(0), 92.0, 33.0)
}

// Themes, the font and Reset share a row
pub fn font_rect() -> Rc {
    let t = themes_rect();
    Rc { left: t.right + 6.0, right: reset_font_rect().left - 6.0, ..t }
}

pub fn reset_font_rect() -> Rc {
    let t = themes_rect();
    Rc { left: pad + set_w - 8.0 - 58.0, right: pad + set_w - 8.0, ..t }
}

pub const menus: [(&str, &str); 2] = [("\u{E80A}", "Panel"), ("\u{E700}", "Start")];

// the launcher shape: a panel or the start menu
pub fn menu_rect(n: usize) -> Rc {
    let w = (set_w - 16.0 - 6.0) / 2.0;
    rc(pad + 8.0 + n as f32 * (w + 6.0), look_row(1), w, 33.0)
}

pub fn menu_now() -> usize {
    config::START.get() as usize
}

// the pages holding the switches
pub const subpages: [Page; 3] = [Page::Effects, Page::Bar, Page::Desktop];

pub fn more_page_rect(n: usize) -> Rc {
    tile(n, look_row(2))
}

// the part of the Wi-Fi and Bluetooth switches that opens their page
pub fn chevron_rect(i: usize) -> Rc {
    let c = flip_rect(i);
    Rc { left: c.right - 28.0, ..c }
}

// the percentage at the end of the volume slider, which opens the list of outputs
pub fn output_rect() -> Rc {
    let t = slider_track(VOLUME);
    rc(t.right + 2.0, t.top + 3.0, 44.0, 26.0)
}

pub const tools: [Page; 4] = [Page::Network, Page::System, Page::Look, Page::Options];

pub fn tool_rect(i: usize) -> Rc {
    let w = (set_w - 16.0 - 18.0) / 4.0;
    rc(pad + 8.0 + i as f32 * (w + 6.0), flip_rect(AWAKE).bottom + 6.0, w, 46.0)
}

pub fn back_rect() -> Rc {
    rc(pad + 6.0, pad + 5.0, 130.0, 22.0)
}

pub fn graph_rect() -> Rc {
    rc(pad + 8.0, pad + head_h + 44.0, set_w - 16.0, 62.0)
}

fn list_top(page: Page) -> f32 {
    if page == Page::Network {
        graph_rect().bottom + 8.0
    } else {
        pad + head_h
    }
}

fn item_height(page: Page) -> f32 {
    match page {
        Page::Network => 23.0,
        Page::System => 46.0,
        _ => 36.0,
    }
}

pub fn note_rect() -> Rc {
    rc(pad + 12.0, settings_size().1 - pad - 26.0, set_w - 24.0, 22.0)
}

pub fn items_visible(page: Page) -> usize {
    ((note_rect().top - 2.0 - list_top(page)) / item_height(page)) as usize
}

pub fn item_rect(page: Page, slot: usize) -> Rc {
    let h = item_height(page);
    rc(pad + 8.0, list_top(page) + slot as f32 * h, set_w - 16.0, h - 3.0)
}

pub fn power_rect(i: usize) -> Rc {
    let w = (set_w - 16.0 - 18.0) / 4.0;
    rc(pad + 8.0 + i as f32 * (w + 6.0), tool_rect(0).bottom + 10.0, w, 26.0)
}

pub fn toast_size() -> (f32, f32) {
    (note_w + pad * 2.0, (note_h + gap) * max_toasts as f32 - gap + pad * 2.0)
}

// slot 0 is at the top, nearest the bar
pub fn toast_rect(i: usize) -> Rc {
    rc(pad, pad + i as f32 * (note_h + gap), note_w, note_h)
}
pub fn panel_size() -> (f32, f32) {
    (note_w + 16.0 + pad * 2.0, head_h + (note_h + 2.0) * max_rows as f32 + 8.0 + pad * 2.0)
}

pub fn row_rect(i: usize) -> Rc {
    rc(pad + 8.0, pad + head_h + i as f32 * (note_h + 2.0), note_w, note_h)
}

// counted from the right
pub fn row_button(i: usize, k: usize) -> Rc {
    let r = row_rect(i);
    rc(r.right - 34.0 - k as f32 * 30.0, r.top + 8.0, 26.0, 26.0)
}

pub fn clear_rect() -> Rc {
    rc(pad + note_w + 8.0 - 50.0, pad + 5.0, 50.0, 22.0)
}

struct IconDrag {
    id: String,
    // where on the icon it was grabbed, and where the press started
    grab: f32,
    start: f32,
    left: f32,
    // false until it moves far enough to be more than a click
    moved: bool,
}

struct Desk {
    bar: HWND,
    top: HWND,
    toast: HWND,
    panel: HWND,
    sett: HWND,
    tray_box: HWND,
    drawer: HWND,
    card: HWND,
    pearl: HWND,
    peeks: HWND,
    renderer: Renderer,
    rx: Receiver<Feed>,
    snap: Snap,
    pins: Vec<Pin>,
    order: Vec<String>,
    icon_drag: Option<IconDrag>,
    // a file pressed on, which becomes a drag once the mouse moves: its path and where
    pull: Option<(String, f32, f32)>,
    thumbs: Option<Thumbs>,
    // the icon was just used, so leave it alone until the mouse moves on
    thumbs_off: bool,
    // when the mouse left the window pictures
    strayed: Option<Instant>,
    calls: HashMap<isize, Instant>,
    progress: HashMap<isize, (u32, f32)>,
    sounds: Vec<Sound>,
    sound_cmd: Sender<Sound>,
    said: Option<(String, Instant)>,
    // less than a notch, from touchpads
    wheel: i32,
    tray: Vec<TrayIcon>,
    notes: Vec<Note>,
    access: bool,
    seen: HashSet<u32>,
    seeded: bool,
    cleared: HashSet<u32>,
    toasts: Vec<(Note, Instant)>,
    hover: Option<Hit>,
    tracking: HWND,
    state: settings::State,
    cmd: Sender<Cmd>,
    sett_open: bool,
    sett_back: Option<Backdrop>,
    drag: Option<usize>,
    opening: Option<(HWND, Instant)>,
    closing: Vec<(HWND, Instant)>,
    hover_at: Instant,
    hover_in: HWND,
    // where each app's icon is now, and how far it has popped in
    slots: HashMap<String, (f32, f32)>,
    accent: Option<u32>,
    recolor: Option<(u32, u32, Instant)>,
    tint: bool,
    // windows we painted, and the color
    tinted: HashSet<isize>,
    shade: u32,
    media: Option<Media>,
    media_cmd: Sender<media::Cmd>,
    card_back: Option<Backdrop>,
    // when the card started opening, while it is open
    card_since: Option<Instant>,
    box_open: bool,
    box_back: Option<Backdrop>,
    drawer_open: bool,
    // game mode: notifications wait quietly in the panel
    quiet: bool,
    arrived: Instant,
    // the full text is dropped down under it
    peek: bool,
    ticks: u32,
    // None while they're turned off
    meters: Option<links::Meters>,
    cpu_last: (u64, u64),
    shelf: Vec<(String, Option<apps::Icon>)>,
    // how many desktops, and which one is showing
    desktops: (usize, usize),
    // bytes a second down and up, and the counts it came from
    net: (f64, f64),
    net_last: Option<(u64, u64, Instant)>,
    taskbar_created: u32,
    shell_hook: u32,
    ask: Sender<Ask>,
    page: Page,
    info: Info,
    first: usize,
    // what was typed to jump through a list, and when
    typed: (String, Option<Instant>),
    clock: (String, String),
    scale: f32,
    rect: RECT,
    wall: Option<apps::Icon>,
    // on the other monitors
    walls: Vec<(RECT, Option<apps::Icon>)>,
    top_rect: RECT,
    top_back: Option<Backdrop>,
    top_appbar: bool,
    bar_back: Option<Backdrop>,
    toast_back: Option<Backdrop>,
    panel_back: Option<Backdrop>,
    panel_open: bool,
    // the panel shows downloads instead of notifications
    panel_downloads: bool,
    downloads: Vec<Download>,
    // finished ones taken off the list
    gone: HashSet<u32>,
    // something finished that hasn't been looked at
    fresh: bool,
    replace: bool,
    guarded: bool,
    appbar: bool,
}

// what we know about the app behind an icon
pub struct AppInfo {
    wins: Vec<isize>,
    // the pin's key and what it opens
    pin: Option<(String, String)>,
    ids: Vec<String>,
    exe: String,
    // the program itself, for its folder, even while only the pin is there
    place: String,
    sound: Option<Sound>,
}

impl AppInfo {
    pub fn new(item: &BarItem, sounds: &[Sound]) -> Self {
        let win = item.wins.first();
        let exe = win.map(|w| w.exe.clone()).unwrap_or_default();
        let mut ids: Vec<String> = item.pin.iter().map(|p| p.aumid.clone()).collect();
        ids.extend(win.map(|w| w.aumid.clone()));
        if exe.ends_with("\\windows\\explorer.exe") {
            ids.push("microsoft.windows.explorer".into());
        }
        ids.extend(recent::id_of(&exe));
        ids.retain(|id| !id.is_empty());
        AppInfo {
            wins: item.wins.iter().map(|w| w.hwnd).collect(),
            pin: item.pin.map(|p| (p.key.clone(), p.target.clone())),
            ids,
            place: if exe.is_empty() {
                item.pin.map(|p| p.exe.clone()).unwrap_or_default()
            } else {
                exe.clone()
            },
            exe,
            sound: sound_of(item, sounds).cloned(),
        }
    }

    // store apps and Windows' own can't be started as administrator this way
    fn admin_target(&self) -> Option<String> {
        let pinned = self.pin.as_ref().map(|p| p.1.clone()).filter(|t| !t.starts_with("shell:"));
        let own = |p: &String| !p.is_empty() && !p.contains("\\windowsapps\\");
        pinned.or(Some(self.exe.clone())).filter(own)
    }

    // ends every process with a window here, but never Explorer, which is the desktop too
    fn end_task(&self) {
        if self.exe.ends_with("\\windows\\explorer.exe") {
            return;
        }
        let mut pids: Vec<u32> = self
            .wins
            .iter()
            .map(|&h| {
                let mut pid = 0;
                unsafe { GetWindowThreadProcessId(HWND(h as *mut _), Some(&mut pid)) };
                pid
            })
            .filter(|&p| p != 0 && p != std::process::id())
            .collect();
        pids.sort_unstable();
        pids.dedup();
        for pid in pids {
            unsafe {
                if let Ok(p) = OpenProcess(PROCESS_TERMINATE, false, pid) {
                    let _ = TerminateProcess(p, 1);
                    let _ = CloseHandle(p);
                }
            }
        }
    }

    fn open_new(&self) {
        if let Some((_, target)) = &self.pin {
            apps::open(target);
        } else if let Some(id) = self.ids.iter().find(|id| pins::identify(id).is_some()) {
            apps::launch(id);
        } else if !self.exe.is_empty() {
            apps::open(&self.exe);
        }
    }

    fn open_file(&self, path: &str) {
        // store apps can't be started by their path, and folders don't need an app
        let own = !self.exe.is_empty()
            && !self.exe.contains("\\windowsapps\\")
            && !self.exe.contains("\\windows\\");
        if own {
            apps::open_with(&self.exe, path);
        } else {
            apps::open(path);
        }
    }
}

fn sound_of<'a>(item: &BarItem, sounds: &'a [Sound]) -> Option<&'a Sound> {
    let mut own = sounds.iter().filter(|s| item.wins.iter().any(|w| s.is_from(w)));
    let first = own.next();
    first.filter(|s| s.playing).or(own.find(|s| s.playing)).or(first)
}

// these can pump messages, so they run after the borrow ends
pub enum Act {
    Pick,
    Launcher,
    Focus(isize),
    Show(isize),
    Close(isize),
    Start(String),
    // another window of an app
    New(AppInfo),
    AppMenu(AppInfo),
    Menu,
    Quick,
    // true for downloads instead of notifications
    Panel(bool),
    Calendar,
    Open(String),
    Access,
    Tray(TrayIcon, u32),
    Power(usize),
    TrayBox,
    // the right-click menu of a desktop dot
    DesktopMenu(usize),
    Uri(&'static str),
}

// what the bars on other monitors need to know
#[derive(Clone, Default)]
pub struct News {
    // false while another program has the taskbar
    pub ready: bool,
    pub snap: Snap,
    pub calls: HashMap<isize, Instant>,
    pub progress: HashMap<isize, (u32, f32)>,
    pub sounds: Vec<Sound>,
}

thread_local! {
    static DESK: RefCell<Option<Desk>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Desk) -> R) -> Option<R> {
    DESK.with(|d| d.try_borrow_mut().ok().and_then(|mut d| d.as_mut().map(f)))
}

pub fn clock_text() -> (String, String) {
    let mut t = [0u16; 64];
    let mut d = [0u16; 64];
    unsafe {
        let n = GetTimeFormatEx(PCWSTR::null(), TIME_FORMAT_FLAGS(0), None, None, Some(&mut t))
            .max(1) as usize
            - 1;
        let m = GetDateFormatEx(
            PCWSTR::null(),
            DATE_SHORTDATE,
            None,
            None,
            Some(&mut d),
            PCWSTR::null(),
        )
        .max(1) as usize
            - 1;
        (String::from_utf16_lossy(&t[..n]), String::from_utf16_lossy(&d[..m]))
    }
}

pub fn monitor(p: POINT) -> MONITORINFO {
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let _ = GetMonitorInfoW(MonitorFromPoint(p, MONITOR_DEFAULTTOPRIMARY), &mut mi);
    }
    mi
}

// pixels per unit of the interface
pub fn scale_at(p: POINT) -> f32 {
    let (mut dx, mut dy) = (96, 96);
    unsafe {
        let mon = MonitorFromPoint(p, MONITOR_DEFAULTTOPRIMARY);
        let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
    }
    dx as f32 / 96.0 * zoom::get()
}

unsafe extern "system" fn add_monitor(_: HMONITOR, _: HDC, r: *mut RECT, list: LPARAM) -> BOOL {
    (*(list.0 as *mut Vec<RECT>)).push(*r);
    true.into()
}

pub fn other_monitors() -> Vec<RECT> {
    let mut out: Vec<RECT> = Vec::new();
    unsafe {
        let list = LPARAM(&mut out as *mut _ as isize);
        let _ = EnumDisplayMonitors(None, None, Some(add_monitor), list);
    }
    let main = primary().0;
    out.retain(|m| *m != main);
    out
}

// the main monitor and its scale
pub fn primary() -> (RECT, f32) {
    let p = POINT::default();
    (monitor(p).rcMonitor, scale_at(p))
}

impl Desk {
    fn px(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    fn layout(&self) -> BarLayout {
        let r = &self.rect;
        BarLayout {
            w: (r.right - r.left) as f32 / self.scale,
            h: (r.bottom - r.top) as f32 / self.scale,
            tail: Tail {
                drawer: config::SHELF.get(),
                desktops: config::DESKTOPS.get().then_some(self.desktops.0),
                net: config::NET.get(),
                corner: true,
            },
        }
    }

    fn add_to_shelf(&mut self, files: Vec<String>) {
        for f in files {
            self.shelf.retain(|(p, _)| *p != f);
            let icon = apps::icon_for(&f);
            self.shelf.push((f, icon));
        }
        // the oldest make room
        let extra = self.shelf.len().saturating_sub(shelf::max_files);
        self.shelf.drain(..extra);
        self.save_shelf();
    }

    fn save_shelf(&mut self) {
        let paths: Vec<String> = self.shelf.iter().map(|(p, _)| p.clone()).collect();
        shelf::save(&paths);
        if self.drawer_open {
            self.draw_drawer();
        }
    }

    // files moved out of the drawer to somewhere else are gone from it too
    fn tidy_shelf(&mut self) {
        let before = self.shelf.len();
        self.shelf.retain(|(p, _)| std::path::Path::new(p).exists());
        if self.shelf.len() != before {
            self.save_shelf();
        }
    }

    // takes a file out of the drawer. The file itself stays put
    fn forget(&mut self, i: usize) {
        if i < self.shelf.len() {
            self.shelf.remove(i);
            self.hover = None;
            self.save_shelf();
        }
    }

    // files dropped on an app open in it, and anywhere else go in the drawer
    fn dropped(&mut self, hwnd: HWND, x: f32, y: f32, files: Vec<String>) {
        if hwnd == self.bar {
            if let Some(Hit::Win(i)) = self.at(self.bar, x, y) {
                if let Some(app) = self.app_info(i) {
                    files.iter().for_each(|f| app.open_file(f));
                }
                return;
            }
        }
        if config::SHELF.get() {
            self.add_to_shelf(files);
        }
    }

    fn open_drawer(&mut self) {
        self.tidy_shelf();
        self.drawer_open = true;
        self.fade_in(self.drawer);
        self.draw_drawer();
        self.draw_bar();
        show_on_top(self.drawer);
    }

    fn close_drawer(&mut self) {
        if self.drawer_open {
            self.drawer_open = false;
            self.hover = None;
            self.draw_bar();
            self.fade_out(self.drawer);
        }
    }

    // above its button on the bar, and growing upward as files go in
    fn draw_drawer(&mut self) {
        let n = self.shelf.len();
        let size = drawer_size(n);
        let (w, h) = (self.px(size.0), self.px(size.1));
        let b = self.layout().drawer();
        let room = self.rect.right - self.rect.left - w;
        let x = (self.px((b.left + b.right) / 2.0) - w / 2).clamp(0, room.max(0));
        let at = POINT { x: self.rect.left + x, y: self.thumbs_top(h) };
        // the wallpaper shows through, like on the bar. What's really behind it keeps
        // changing while it stays open
        let spot = RECT { left: at.x, top: at.y, right: at.x + w, bottom: at.y + h };
        let back = self.wall.as_ref().map(|p| slice(p, &primary().0, &spot));
        let Ok(s) = Surface::new(w, h) else { return };
        if self.renderer.draw_drawer(&s, self.scale, back.as_ref(), &self.shelf, self.hover).is_ok()
        {
            let (at, alpha) = self.faded(self.drawer, at);
            blit(self.drawer, at, &s, alpha);
        }
    }

    // every two seconds
    fn measure_net(&mut self) {
        let now = links::traffic().map(|(down, up)| (down, up, Instant::now()));
        if let (Some(a), Some(b)) = (self.net_last, now) {
            let secs = b.2.duration_since(a.2).as_secs_f64().max(0.1);
            // the counts start over when traffic moves to another adapter
            let speed = |from: u64, to: u64| to.saturating_sub(from) as f64 / secs;
            self.net = (speed(a.0, b.0), speed(a.1, b.1));
        }
        self.net_last = now;
    }

    fn top_layout(&self) -> TopLayout {
        let r = &self.top_rect;
        TopLayout {
            w: (r.right - r.left) as f32 / self.scale,
            h: (r.bottom - r.top) as f32 / self.scale,
        }
    }

    fn tint_windows(&mut self) {
        if !self.tint || self.recolor.is_some() {
            return;
        }
        let shade = color::bar_shade();
        if shade != self.shade {
            self.shade = shade;
            self.tinted.clear();
        }
        self.tinted.retain(|h| self.snap.wins.iter().any(|w| w.hwnd == *h));
        for w in &self.snap.wins {
            if self.tinted.insert(w.hwnd) {
                color::tint_bar(w.hwnd, shade);
            }
        }
    }

    fn untint_windows(&mut self) {
        for h in self.tinted.drain() {
            color::clear_bar(h);
        }
    }

    fn set_color(&mut self, accent: Option<u32>) {
        match (self.accent, accent) {
            (Some(a), Some(b)) if a != b => {
                self.recolor = Some((a, b, Instant::now()));
                self.start_frames();
            }
            _ => color::set_accent(accent),
        }
        self.accent = accent;
    }

    fn set_tint(&mut self, on: bool) {
        self.tint = on;
        config::TINT.set(on);
        self.untint_windows();
        self.tint_windows();
    }

    fn visible_notes(&self) -> Vec<Note> {
        self.notes.iter().filter(|n| !self.cleared.contains(&n.id)).cloned().collect()
    }

    fn visible_downloads(&self) -> Vec<Download> {
        self.downloads.iter().filter(|d| !self.gone.contains(&d.id)).cloned().collect()
    }

    fn take_downloads(&mut self, list: Vec<Download>) {
        let was_going = |id| self.downloads.iter().any(|o| o.id == id && o.state != State::Done);
        let finished = list.iter().any(|d| d.state == State::Done && was_going(d.id));
        let looking = self.panel_open && self.panel_downloads;
        self.fresh |= finished && !looking;
        self.downloads = list;
        self.draw_top();
        if looking {
            self.draw_panel();
        }
    }

    fn place(&mut self) {
        let (mon, scale) = primary();
        let (old, old_top) = (self.rect, self.top_rect);
        self.scale = scale;
        let (top_px, bar_px) = (self.px(top_h), self.px(bar_h));
        self.top_rect = reserve(self.top, ABE_TOP, top_px, &mon, &mut self.top_appbar, old_top);
        // windows only keeps space for its taskbar when auto-hide is off
        let kept = winbar::rect().filter(|r| {
            self.replace
                && !winbar::auto_hides()
                && r.bottom == mon.bottom
                && r.left <= mon.left
                && r.right >= mon.right
        });
        self.rect = match kept {
            Some(r) => {
                // explorer won't give that space back, so fill it
                release(self.bar, &mut self.appbar);
                RECT { top: r.top.min(mon.bottom - bar_px), ..mon }
            }
            None => reserve(self.bar, ABE_BOTTOM, bar_px, &mon, &mut self.appbar, old),
        };
        if self.rect != old || self.top_rect != old_top {
            self.slice_wallpaper(&mon);
        }
    }

    fn slice_wallpaper(&mut self, mon: &RECT) {
        self.bar_back = self.wall.as_ref().map(|w| slice(w, mon, &self.rect));
        self.top_back = self.wall.as_ref().map(|w| slice(w, mon, &self.top_rect));
    }
    fn take_over(&mut self) {
        // never hide it without something to bring it back
        self.guarded = self.guarded || winbar::guard();
        if !self.guarded {
            return;
        }
        self.replace = true;
        self.place();
        winbar::hide();
        self.draw_bars();
    }

    fn show_bar(&self) {
        unsafe {
            for h in [self.bar, self.top, self.pearl] {
                let cmd = if self.snap.fullscreen { SW_HIDE } else { SW_SHOWNOACTIVATE };
                let _ = ShowWindow(h, cmd);
                if !self.snap.fullscreen {
                    let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
                    let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, keep);
                }
            }
        }
    }

    fn draw_bars(&mut self) {
        self.draw_bar();
        self.draw_pearl();
        self.draw_top();
        second::tell();
        widgets::tell();
    }

    fn draw_pearl(&mut self) {
        let l = self.layout();
        let (size, _) = pearl_window(&l);
        let Ok(s) = Surface::new(self.px(size.0), self.px(size.1)) else {
            return;
        };
        let at = POINT { x: self.rect.left + self.px(pearl_x), y: self.rect.bottom - s.h };
        let hover = if self.hover == Some(Hit::Launcher) { self.renderer.glow } else { 0.0 };
        if self.renderer.draw_pearl(&s, self.scale, self.bar_back.as_ref(), &l, hover).is_ok() {
            blit(self.pearl, at, &s, 255);
        }
    }

    fn draw_settings(&mut self) {
        let (at, w, h) = self.corner(settings_size());
        if self.sett_back.is_none() {
            self.sett_back = capture(at, w, h);
        }
        let Ok(s) = Surface::new(w, h) else { return };
        let hover = self.drag.map(Hit::Slider).or(self.hover);
        let back = self.sett_back.as_ref();
        let drawn = if self.page.is_form() {
            self.renderer.draw_settings(&s, self.scale, back, self.page, &self.state, hover)
        } else {
            let v = PageView { page: self.page, info: &self.info, first: self.first, hover };
            self.renderer.draw_page(&s, self.scale, back, &v)
        };
        if drawn.is_ok() {
            let (at, alpha) = self.faded(self.sett, at);
            blit(self.sett, at, &s, alpha);
        }
    }

    fn set_zoom(&mut self, z: f32) {
        let (mon, scale) = primary();
        // settings must still fit between the two bars
        let unit = scale / zoom::get();
        let tallest = settings_size().1 + top_h + bar_h;
        zoom::set(z, (mon.bottom - mon.top) as f32 / unit / tallest);
        self.state.sliders[SCALE] = Some(zoom::to_slider(zoom::get()));
        self.close_card();
        self.close_thumbs();
        self.place();
        self.slots.clear(); // icons pop in at their new places
        self.move_icons();
        self.start_frames();
        self.draw_bars();
        self.draw_toasts();
        if self.panel_open {
            self.draw_panel();
        }
        if self.box_open {
            self.draw_box();
        }
        if self.drawer_open {
            self.draw_drawer();
        }
        if self.sett_open {
            self.draw_settings();
        }
    }

    fn slide_to(&mut self, i: usize, x: f32) {
        let t = slider_track(i);
        let v = ((x - t.left) / (t.right - t.left)).clamp(0.0, 1.0);
        if i == SCALE {
            // applied on release, otherwise the slider runs away from the mouse
            self.state.sliders[i] = Some(zoom::to_slider(zoom::from_slider(v)));
            return self.draw_settings();
        }
        self.state.sliders[i] = Some(v);
        if i >= GLASS {
            theme::set_slider(i - GLASS, v);
            self.draw_bars();
        } else if i == TICK {
            sound::set_level(v);
        } else {
            let _ = self.cmd.send(Cmd::Slide(i, v));
        }
        self.draw_settings();
    }

    fn restyle(&mut self) {
        self.state.sliders[GLASS..].copy_from_slice(&theme::sliders());
        self.state.toggles[MONO] = Some(theme::tint_amount() > 0.0);
        self.slice_wallpaper(&primary().0);
        self.draw_bars();
        self.draw_settings();
    }

    fn go(&mut self, page: Page) {
        self.page = page;
        self.info = Info::default();
        self.first = 0;
        self.hover = None;
        let _ = self.ask.send(Ask::Open(page));
        if page.is_form() {
            let _ = self.cmd.send(Cmd::Refresh);
        }
        self.draw_settings();
    }

    fn back(&mut self) {
        let look = matches!(
            self.page,
            Page::Themes | Page::Fonts | Page::Effects | Page::Bar | Page::Desktop
        );
        self.go(if look { Page::Look } else { Page::Main });
    }

    fn set_font(&mut self, name: &str) {
        theme::set_font(name);
        self.restyle();
    }

    // lists work from the keyboard too: arrows pick, Enter uses, Backspace goes back
    fn list_key(&mut self, key: VIRTUAL_KEY) -> Option<Act> {
        let (n, rows) = (self.info.items.len(), items_visible(self.page));
        let now = match self.hover {
            Some(Hit::Item(i)) => i as i32,
            _ => self.first as i32 - 1,
        };
        let to = match key {
            VK_DOWN => now + 1,
            VK_UP => now - 1,
            VK_NEXT => now + rows as i32,
            VK_PRIOR => now - rows as i32,
            VK_HOME => 0,
            VK_END => n as i32 - 1,
            VK_RETURN | VK_SPACE => {
                let slot = now.checked_sub(self.first as i32)?;
                let c = item_rect(self.page, usize::try_from(slot).ok()?);
                return self.click(self.sett, (c.left + c.right) / 2.0, (c.top + c.bottom) / 2.0);
            }
            VK_BACK => {
                self.back();
                return None;
            }
            _ => return None,
        };
        self.pick(to.clamp(0, n as i32 - 1).max(0) as usize);
        None
    }

    // typing a name jumps to it, like in any Windows list
    fn list_char(&mut self, c: char) {
        if c.is_control() {
            return;
        }
        let fresh = self.typed.1.is_none_or(|t| t.elapsed() > Duration::from_millis(900));
        if fresh {
            self.typed.0.clear();
        }
        self.typed = (self.typed.0.clone() + &c.to_lowercase().to_string(), Some(Instant::now()));
        let typed = &self.typed.0;
        if let Some(i) =
            self.info.items.iter().position(|t| t.title.to_lowercase().starts_with(typed.as_str()))
        {
            self.pick(i);
        }
    }

    // lights up an item, scrolling the list to it
    fn pick(&mut self, i: usize) {
        if self.info.items.is_empty() {
            return;
        }
        let rows = items_visible(self.page);
        if i < self.first {
            self.first = i;
        } else if i >= self.first + rows {
            self.first = i + 1 - rows;
        }
        self.hover = Some(Hit::Item(i));
        self.draw_settings();
    }

    fn scroll_page(&mut self, rows: i32) {
        let max = self.info.items.len().saturating_sub(items_visible(self.page)) as i32;
        self.first = (self.first as i32 + rows).clamp(0, max) as usize;
        self.draw_settings();
    }

    fn set_quiet(&mut self, on: bool) {
        self.quiet = on;
        self.state.toggles[GAME] = Some(on);
        if on {
            self.toasts.clear();
            self.peek = false;
            self.draw_toasts();
        }
        self.draw_top();
        if self.sett_open {
            self.draw_settings();
        }
    }

    fn icon_ids(&self) -> Vec<String> {
        pins::items(&self.snap, &self.pins, &self.order)
            .iter()
            .map(|i| i.id().to_string())
            .collect()
    }

    fn drag_icon(&mut self, x: f32) {
        let l = self.layout();
        let ids = self.icon_ids();
        let last = ids.len().min(l.max_wins()).saturating_sub(1);
        let Some(d) = &mut self.icon_drag else { return };
        if !d.moved && (x - d.start).abs() < 5.0 {
            return;
        }
        d.moved = true;
        d.left = (x - d.grab).clamp(l.win(0).left, l.win(last).left);
        let to = (((d.left - l.win(0).left) / l.cell()).round() as usize).min(last);
        // it may have closed while held
        let Some(from) = ids.iter().position(|i| *i == d.id) else {
            return;
        };
        self.close_thumbs();
        if from != to {
            self.order = pins::reorder(ids, from, to, &self.order);
            sound::tick();
        }
        self.hover = Some(Hit::Win(to));
        self.move_icons();
        self.start_frames();
        self.draw_bar();
    }

    fn drop_icon(&mut self) -> bool {
        let Some(d) = self.icon_drag.take() else {
            return false;
        };
        unsafe {
            let _ = ReleaseCapture();
        }
        if d.moved {
            pins::change(pins::Change::Order(self.order.clone()));
            self.start_frames(); // settle into place
        }
        d.moved
    }

    // a file that can be dragged out from here: one in the drawer or a finished download
    fn file_at(&self, hwnd: HWND, x: f32, y: f32) -> Option<String> {
        match self.at(hwnd, x, y)? {
            Hit::Shelf(i) => Some(self.shelf.get(i)?.0.clone()),
            Hit::Download(i) => {
                let d = self.visible_downloads().get(i)?.clone();
                (d.state == State::Done).then_some(d.path)
            }
            _ => None,
        }
    }

    // the file to drag out, once the mouse has moved far enough while pressed on it
    fn pulled(&mut self, x: f32, y: f32) -> Option<String> {
        let (_, px, py) = self.pull.as_ref()?;
        let far = unsafe { GetSystemMetrics(SM_CXDRAG) } as f32 / self.scale;
        if (x - px).abs() <= far && (y - py).abs() <= far {
            return None;
        }
        self.pull.take().map(|p| p.0)
    }

    fn press(&mut self, hwnd: HWND, x: f32, y: f32) {
        if let Some(path) = self.file_at(hwnd, x, y) {
            self.pull = Some((path, x, y));
            unsafe { SetCapture(hwnd) };
        }
        if let Some(Hit::Win(i)) = self.at(hwnd, x, y) {
            let left = self.layout().win(i).left;
            if let Some(id) = self.icon_ids().into_iter().nth(i) {
                self.icon_drag =
                    Some(IconDrag { id, grab: x - left, start: x, left, moved: false });
                unsafe { SetCapture(hwnd) };
            }
        }
        if let Some(Hit::Slider(i)) = self.at(hwnd, x, y) {
            self.drag = Some(i);
            unsafe { SetCapture(hwnd) };
            self.slide_to(i, x);
        }
    }

    fn release_drag(&mut self) -> bool {
        let Some(i) = self.drag.take() else {
            return false;
        };
        unsafe {
            let _ = ReleaseCapture();
        }
        if i == TICK {
            sound::save_level();
            sound::tick();
        }
        if i >= GLASS {
            theme::save();
            self.restyle();
        }
        if let (SCALE, Some(v)) = (i, self.state.sliders[i]) {
            self.set_zoom(zoom::from_slider(v));
        }
        self.draw_settings();
        true
    }

    // game mode is ours, so fill it in here
    fn adopt(&mut self, s: settings::State) {
        self.state = s;
        self.state.toggles[GAME] = Some(self.quiet);
    }

    fn draw_top(&mut self) {
        let r = self.top_rect;
        let Ok(s) = Surface::new(r.right - r.left, r.bottom - r.top) else {
            return;
        };
        let layout = self.top_layout();
        let notes = self.visible_notes().len();
        let going: Vec<Download> =
            self.visible_downloads().into_iter().filter(|d| d.state == State::Going).collect();
        let known: Vec<&Download> = going.iter().filter(|d| d.total > 0.0).collect();
        let got: f64 = known.iter().map(|d| d.got).sum();
        let total: f64 = known.iter().map(|d| d.total).sum();
        let downloading = (!going.is_empty()).then(|| (got / total.max(1.0)) as f32);
        let v = TopView {
            ticker: self.toasts.first().map(|t| &t.0).filter(|_| !self.panel_open),
            media: self.media.as_ref(),
            card_open: self.card_since.is_some(),
            beat: self.arrived.elapsed().as_secs_f32(),
            grow: (self.arrived.elapsed().as_secs_f32() / 0.22).min(1.0),
            waiting: self.toasts.len(),
            quiet: self.quiet,
            box_open: self.box_open,
            hover: self.hover,
            clock: &self.clock,
            notes,
            panel_open: self.panel_open && !self.panel_downloads,
            downloads_open: self.panel_open && self.panel_downloads,
            downloading,
            fresh: self.fresh,
            settings_open: self.sett_open,
            meters: self.meters,
        };
        if self.renderer.draw_top(&s, self.scale, self.top_back.as_ref(), &layout, &v).is_ok() {
            blit(self.top, POINT { x: r.left, y: r.top }, &s, 255);
        }
    }

    fn draw_bar(&mut self) {
        let (w, h) = (self.rect.right - self.rect.left, self.rect.bottom - self.rect.top);
        let Ok(s) = Surface::new(w, h) else { return };
        let layout = self.layout();
        let held = self.icon_drag.as_ref().filter(|d| d.moved).map(|d| d.id.as_str());
        let v = BarView {
            snap: &self.snap,
            pins: &self.pins,
            order: &self.order,
            held,
            hover: self.hover,
            slots: &self.slots,
            calls: &self.calls,
            progress: &self.progress,
            sounds: &self.sounds,
            say: self.said.as_ref().map(|s| s.0.as_str()),
            shelf: &self.shelf,
            drawer_open: self.drawer_open,
            desktop: self.desktops.1,
            net: self.net,
        };
        if self.renderer.draw_bar(&s, self.scale, self.bar_back.as_ref(), &layout, &v).is_ok() {
            blit(self.bar, POINT { x: self.rect.left, y: self.rect.top }, &s, 255);
        }
    }

    fn corner(&self, (w, h): (f32, f32)) -> (POINT, i32, i32) {
        let (w, h) = (self.px(w), self.px(h));
        (POINT { x: self.top_rect.right - w, y: self.top_rect.bottom }, w, h)
    }

    fn draw_toasts(&mut self) {
        let (mut at, w, h) = self.corner(toast_size());
        at.x = (self.top_rect.left + self.top_rect.right - w) / 2;
        if self.toasts.is_empty() || self.snap.fullscreen || self.panel_open || !self.peek {
            self.fade_out(self.toast);
            return;
        }
        let leaving = self.closing.iter().any(|c| c.0 == self.toast);
        if leaving || !unsafe { IsWindowVisible(self.toast).as_bool() } {
            self.fade_in(self.toast);
        }
        if self.toast_back.is_none() {
            self.toast_back = capture(at, w, h);
        }
        let Ok(s) = Surface::new(w, h) else { return };
        let list: Vec<&Note> = self.toasts.iter().map(|t| &t.0).collect();
        if self
            .renderer
            .draw_toasts(&s, self.scale, self.toast_back.as_ref(), &list, self.hover)
            .is_ok()
        {
            let (at, alpha) = self.faded(self.toast, at);
            blit(self.toast, at, &s, alpha);
            show_on_top(self.toast);
        }
    }

    fn faded(&self, hwnd: HWND, at: POINT) -> (POINT, u8) {
        match self.opening {
            Some((h, since)) if h == hwnd => {
                let e = anim::ease(since, anim::open);
                let lift = ((1.0 - e) * 10.0 * self.scale).round() as i32;
                // everything comes out of its bar
                let y = if h == self.peeks || h == self.drawer { at.y + lift } else { at.y - lift };
                (POINT { y, ..at }, (e * 255.0) as u8)
            }
            _ => (at, 255),
        }
    }

    fn start_frames(&self) {
        unsafe { SetTimer(Some(self.bar), 5, anim::frame, None) };
    }

    fn fade_in(&mut self, hwnd: HWND) {
        self.closing.retain(|c| c.0 != hwnd);
        let old = self.opening.replace((hwnd, Instant::now()));
        if let Some((h, _)) = old.filter(|o| o.0 != hwnd) {
            self.redraw_for(h); // finish the previous one
        }
        self.start_frames();
    }

    fn fade_out(&mut self, hwnd: HWND) {
        if self.opening.is_some_and(|o| o.0 == hwnd) {
            self.opening = None;
        }
        let going = self.closing.iter().any(|c| c.0 == hwnd);
        if !going && unsafe { IsWindowVisible(hwnd).as_bool() } {
            self.closing.push((hwnd, Instant::now()));
            self.start_frames();
        }
    }

    // slide icons toward their places. Returns true while any is still moving
    fn move_icons(&mut self) -> bool {
        let l = self.layout();
        let apps = self.icon_ids();
        self.slots.retain(|k, _| apps.contains(k));
        let mut moving = false;
        for (i, app) in apps.into_iter().enumerate() {
            let held = self.icon_drag.as_ref().filter(|d| d.moved && d.id == app);
            if let Some(d) = held {
                self.slots.insert(app, (d.left, 1.0));
                continue;
            }
            let to = l.win(i).left;
            let (x, pop) = self.slots.entry(app).or_insert((to, 0.0));
            moving |= anim::approach(x, to, 0.28, 0.3);
            moving |= anim::approach(pop, 1.0, 0.24, 0.01);
        }
        moving
    }

    fn frame(&mut self) {
        let mut busy = false;
        if let Some((h, since)) = self.opening {
            if anim::ease(since, anim::open) >= 1.0 {
                self.opening = None;
            } else {
                busy = true;
            }
            self.redraw_for(h);
        }
        let mut done = Vec::new();
        for (h, since) in &self.closing {
            let t = if anim::enabled() { since.elapsed().as_secs_f32() / anim::close } else { 1.0 };
            if t >= 1.0 {
                done.push(*h);
            } else {
                set_alpha(*h, ((1.0 - t) * 255.0) as u8);
                busy = true;
            }
        }
        for h in done {
            self.closing.retain(|c| c.0 != h);
            unsafe {
                let _ = ShowWindow(h, SW_HIDE);
            }
            if h == self.toast {
                self.toast_back = None;
            }
        }
        if self.renderer.glow < 1.0 {
            self.renderer.glow = anim::ease(self.hover_at, anim::hover);
            busy |= self.renderer.glow < 1.0;
            self.redraw_for(self.hover_in);
        }
        if let Some((from, to, since)) = self.recolor {
            let t = anim::ease(since, anim::recolor);
            color::set_accent(Some(color::mix(from, to, t)));
            if t >= 1.0 {
                self.recolor = None;
                self.tint_windows();
            } else {
                busy = true;
            }
            self.draw_bars();
        }
        if self.move_icons() {
            busy = true;
            self.draw_bar();
        }
        if !busy {
            unsafe {
                let _ = KillTimer(Some(self.bar), 5);
            }
            self.draw_bar();
        }
    }

    fn open_thumbs(&mut self, i: usize) {
        let items = pins::items(&self.snap, &self.pins, &self.order);
        let Some(item) = items.get(i).filter(|i| !i.wins.is_empty()) else {
            return self.close_thumbs();
        };
        let id = item.id().to_string();
        let wins = item.wins.iter().map(|w| (*w).clone()).collect();
        let (w, h) = (self.rect.right - self.rect.left, self.px(thumbs::size(1, 0.0).1));
        let old = self.thumbs.take();
        let fresh = old.is_none();
        let at = POINT { x: self.rect.left, y: self.thumbs_top(h) };
        let strip = match old {
            Some(mut t) => t.strip.take(),
            None => capture(at, w, h),
        };
        let mut t = Thumbs::new(id, wins, w as f32 / self.scale, strip);
        t.start(self.peeks);
        self.thumbs = Some(t);
        self.strayed = None;
        if fresh {
            self.fade_in(self.peeks);
        }
        self.draw_thumbs();
        unsafe {
            show_on_top(self.peeks);
            SetTimer(Some(self.bar), 7, 60, None);
        }
    }

    // their shadow is tucked under the bar, so they sit right on it
    fn thumbs_top(&self, h: i32) -> i32 {
        self.rect.top - h + self.px(pad - 4.0)
    }

    fn close_thumbs(&mut self) {
        if self.thumbs.take().is_some() {
            self.fade_out(self.peeks);
        }
    }

    fn draw_thumbs(&mut self) {
        let Some(t) = &self.thumbs else { return };
        let Some(i) = self.icon_ids().iter().position(|id| *id == t.id) else {
            return;
        };
        let size = t.size();
        let (w, h) = (self.px(size.0), self.px(size.1));
        let c = self.layout().win(i);
        let room = self.rect.right - self.rect.left - w;
        let x = (self.px((c.left + c.right) / 2.0) - w / 2).clamp(0, room.max(0));
        let Ok(s) = Surface::new(w, h) else { return };
        let back = t.strip.as_ref().map(|b| b.part(x as u32 / 4, w as u32 / 4));
        let (scale, active) = (self.scale, self.snap.active);
        let drawn =
            self.renderer.draw_thumbs(&s, scale, back.as_ref(), t, active, self.hover).is_ok();
        if drawn {
            let at = POINT { x: self.rect.left + x, y: self.thumbs_top(h) };
            let (at, alpha) = self.faded(self.peeks, at);
            blit(self.peeks, at, &s, alpha);
            t.place(scale, alpha);
        }
    }

    // open, switch or close the window pictures as the mouse moves around
    fn follow_thumbs(&mut self) {
        let over = match self.hover {
            Some(Hit::Win(i)) if !self.thumbs_off && self.icon_drag.is_none() => Some(i),
            _ => None,
        };
        if let Some(i) = over {
            self.strayed = None;
            let id = self.icon_ids().into_iter().nth(i);
            if self.thumbs.is_some() && self.thumbs.as_ref().map(|t| &t.id) == id.as_ref() {
                return;
            }
            let wait = if self.thumbs.is_some() { 120 } else { 400 };
            if self.hover_at.elapsed() > Duration::from_millis(wait) {
                self.open_thumbs(i);
            }
        } else if self.thumbs.is_some() && self.tracking == self.peeks {
            self.strayed = None;
        } else if self.thumbs.is_some() {
            let since = *self.strayed.get_or_insert(Instant::now());
            if since.elapsed() > Duration::from_millis(300) {
                self.close_thumbs();
            }
        } else {
            unsafe {
                let _ = KillTimer(Some(self.bar), 7);
            }
        }
    }

    // a window opened, closed or changed its name while its picture is up
    fn update_thumbs(&mut self) {
        let Some(t) = &self.thumbs else { return };
        let items = pins::items(&self.snap, &self.pins, &self.order);
        let found = items.iter().position(|i| i.id() == t.id);
        match found {
            None => self.close_thumbs(),
            Some(i) => {
                let same = items[i].wins.iter().copied().take(t.wins.len()).eq(&t.wins)
                    && thumbs::fit(items[i].wins.len(), self.layout().w).0 == t.wins.len();
                if same {
                    self.draw_thumbs();
                } else {
                    self.open_thumbs(i);
                }
            }
        }
    }

    fn put_away(&mut self) {
        self.thumbs_off = true;
        self.close_thumbs();
    }

    fn app_info(&self, i: usize) -> Option<AppInfo> {
        let items = pins::items(&self.snap, &self.pins, &self.order);
        Some(AppInfo::new(items.get(i)?, &self.sounds))
    }

    fn call(&mut self, h: HWND) {
        unsafe {
            // a dialog speaks for its window
            let h = GetAncestor(h, GA_ROOTOWNER);
            if h != GetForegroundWindow() {
                self.calls.entry(h.0 as isize).or_insert(Instant::now());
                self.draw_bar();
                second::tell();
                // without animations it stays lit, so there's nothing to redraw
                if anim::enabled() {
                    SetTimer(Some(self.bar), 6, 40, None);
                }
            }
        }
    }

    fn pulse(&mut self) {
        if !self.calls.values().any(|t| t.elapsed().as_secs_f32() < call_pulse) {
            unsafe {
                let _ = KillTimer(Some(self.bar), 6);
            }
        }
        if !self.snap.fullscreen {
            self.draw_bar();
        }
        second::tell();
    }

    fn say(&mut self, s: String) {
        self.said = Some((s, Instant::now()));
        self.draw_bar();
    }

    fn scroll_icon(&mut self, delta: i32, ctrl: bool) -> Option<Act> {
        let Some(Hit::Win(i)) = self.hover else {
            return None;
        };
        self.wheel += delta;
        let notches = self.wheel / 120;
        self.wheel -= notches * 120;
        if notches == 0 {
            return None;
        }
        if ctrl {
            self.change_volume(i, notches as f32 * 0.05);
            return None;
        }
        let items = pins::items(&self.snap, &self.pins, &self.order);
        scrolled(&items.get(i)?.wins, notches)
    }

    fn change_volume(&mut self, i: usize, by: f32) {
        let items = pins::items(&self.snap, &self.pins, &self.order);
        let Some(item) = items.get(i) else { return };
        let Some(mut s) = sound_of(item, &self.sounds).cloned() else {
            return self.say("No sound from this app".into());
        };
        s.volume = ((s.volume + by) * 20.0).round().clamp(0.0, 20.0) / 20.0;
        s.muted &= by < 0.0;
        let text = format!("Volume {:.0}%", s.volume * 100.0);
        self.set_sound(s);
        self.say(text);
    }

    fn set_sound(&mut self, s: Sound) {
        // show it now, the real state comes in a moment
        if let Some(o) = self.sounds.iter_mut().find(|o| o.same_app(&s)) {
            *o = s.clone();
        }
        let _ = self.sound_cmd.send(s);
    }

    fn open_card(&mut self) {
        if self.card_since.is_some() || self.media.is_none() || self.snap.fullscreen {
            return;
        }
        self.closing.retain(|c| c.0 != self.card);
        self.card_since = Some(Instant::now());
        self.card_back = None;
        self.draw_card();
        unsafe {
            show_on_top(self.card);
            SetTimer(Some(self.bar), 3, anim::frame, None);
        }
    }

    fn play_pause(&mut self) {
        // show it now, the real state comes in a moment
        if let Some(m) = &mut self.media {
            m.position = m.now();
            m.at = Instant::now();
            m.playing = !m.playing;
        }
        let _ = self.media_cmd.send(media::Cmd::Toggle);
        self.draw_card();
        self.draw_top();
    }

    fn close_card(&mut self) {
        if self.card_since.take().is_some() {
            unsafe {
                let _ = KillTimer(Some(self.bar), 3);
            }
            self.fade_out(self.card);
            self.draw_top();
        }
    }

    fn draw_card(&mut self) {
        let (Some(since), Some(m)) = (self.card_since, &self.media) else {
            return;
        };
        let size = card_size();
        let (w, h) = (self.px(size.0), self.px(size.1));
        // tuck the shadow under the bar so the card sits right below it
        let at = POINT {
            x: (self.top_rect.left + self.top_rect.right - w) / 2,
            y: self.top_rect.bottom - self.px(pad - 4.0),
        };
        if self.card_back.is_none() {
            self.card_back = capture(at, w, h);
        }
        let Ok(s) = Surface::new(w, h) else { return };
        let grow = (since.elapsed().as_secs_f32() / 0.20).min(1.0);
        if self
            .renderer
            .draw_card(&s, self.scale, self.card_back.as_ref(), m, grow, self.hover)
            .is_ok()
        {
            blit(self.card, at, &s, 255);
        }
    }

    fn draw_box(&mut self) {
        let n = self.tray.len();
        let size = box_size(n);
        let (w, h) = (self.px(size.0), self.px(size.1));
        let d = self.top_layout().drop();
        let x = self.top_rect.left + self.px((d.left + d.right) / 2.0) - w / 2;
        let at = POINT { x: x.min(self.top_rect.right - w), y: self.top_rect.bottom };
        if self.box_back.is_none() {
            self.box_back = capture(at, w, h);
        }
        let Ok(s) = Surface::new(w, h) else { return };
        if self
            .renderer
            .draw_box(&s, self.scale, self.box_back.as_ref(), &self.tray, self.hover)
            .is_ok()
        {
            let (at, alpha) = self.faded(self.tray_box, at);
            blit(self.tray_box, at, &s, alpha);
        }
    }

    fn draw_panel(&mut self) {
        let (at, w, h) = self.corner(panel_size());
        if self.panel_back.is_none() {
            self.panel_back = capture(at, w, h);
        }
        let Ok(s) = Surface::new(w, h) else { return };
        if self.panel_downloads {
            let list = self.visible_downloads();
            let (back, hover) = (self.panel_back.as_ref(), self.hover);
            if self.renderer.draw_downloads(&s, self.scale, back, &list, hover).is_ok() {
                let (at, alpha) = self.faded(self.panel, at);
                blit(self.panel, at, &s, alpha);
            }
            return;
        }
        let notes = self.visible_notes();
        let empty =
            if self.access { "No notifications" } else { "Click to allow notification access" };
        if self
            .renderer
            .draw_panel(&s, self.scale, self.panel_back.as_ref(), &notes, empty, self.hover)
            .is_ok()
        {
            let (at, alpha) = self.faded(self.panel, at);
            blit(self.panel, at, &s, alpha);
        }
    }

    fn redraw_for(&mut self, hwnd: HWND) {
        if hwnd == self.bar {
            self.draw_bar();
            self.draw_pearl();
        } else if hwnd == self.pearl {
            self.draw_pearl();
        } else if hwnd == self.card {
            self.draw_card();
        } else if hwnd == self.peeks {
            self.draw_thumbs();
        } else if hwnd == self.tray_box {
            if self.box_open {
                self.draw_box();
            }
        } else if hwnd == self.drawer {
            if self.drawer_open {
                self.draw_drawer();
            }
        } else if hwnd == self.sett {
            if self.sett_open {
                self.draw_settings();
            }
        } else if hwnd == self.top {
            self.draw_top();
        } else if hwnd == self.toast {
            self.draw_toasts();
        } else if self.panel_open {
            self.draw_panel();
        }
    }

    fn absorb(&mut self) {
        while let Ok(f) = self.rx.try_recv() {
            match f {
                Feed::Snap(s) => {
                    let changed = s.fullscreen != self.snap.fullscreen;
                    self.snap = s;
                    let (wins, active) = (&self.snap.wins, self.snap.active);
                    let here = |h: &isize| wins.iter().any(|w| w.hwnd == *h);
                    self.calls.retain(|h, _| here(h) && *h != active);
                    self.progress.retain(|h, _| here(h));
                    self.update_thumbs();
                    if self.move_icons() {
                        self.start_frames();
                    }
                    if changed {
                        self.close_card();
                        self.close_thumbs();
                        self.show_bar();
                        self.draw_toasts();
                    }
                }
                Feed::Media(m) => {
                    self.media = m;
                    unsafe {
                        // the bars only move while something plays
                        if self.media.as_ref().is_some_and(|m| m.playing) {
                            SetTimer(Some(self.bar), 4, 90, None);
                        } else {
                            let _ = KillTimer(Some(self.bar), 4);
                        }
                    }
                    if self.media.is_none() {
                        self.close_card();
                    }
                    self.draw_card();
                }
                Feed::Pins(p, order) => {
                    self.pins = p;
                    if self.icon_drag.is_none() {
                        self.order = order;
                    }
                    if self.move_icons() {
                        self.start_frames();
                    }
                }
                Feed::Sounds(s) => self.sounds = s,
                Feed::Progress(h, step) => {
                    let (state, value) = self.progress.get(&h).copied().unwrap_or((2, 0.0));
                    match step {
                        Step::State(0) => {
                            self.progress.remove(&h);
                        }
                        Step::State(s) => {
                            self.progress.insert(h, (s, value));
                        }
                        // an amount means it's no longer indeterminate
                        Step::Value(v) => {
                            let state = if state == 1 { 2 } else { state };
                            self.progress.insert(h, (state, v));
                        }
                    }
                }
                Feed::Page(page, info) => {
                    if page == self.page {
                        self.info = info;
                        let max = self.info.items.len().saturating_sub(items_visible(page));
                        self.first = self.first.min(max);
                    }
                }
                Feed::Wall(picture, accent) => {
                    self.wall = picture;
                    let accent = if config::WALL.get() { accent } else { Some(color::own()) };
                    self.set_color(accent);
                    self.slice_wallpaper(&primary().0);
                }
                Feed::Walls(list) => self.walls = list,
                Feed::Tray(t) => self.tray = t,
                Feed::Settings(s) => {
                    if self.drag.is_none() {
                        self.adopt(s);
                    }
                }
                Feed::Notes(None) => self.access = false,
                Feed::Notes(Some(list)) => {
                    self.access = true;
                    for n in list.iter().rev() {
                        // whatever was already there at startup doesn't pop up
                        if self.seen.insert(n.id)
                            && self.seeded
                            && !self.snap.fullscreen
                            && !self.quiet
                        {
                            self.toasts.insert(0, (n.clone(), Instant::now()));
                            self.arrived = Instant::now();
                            unsafe { SetTimer(Some(self.bar), 2, anim::frame, None) };
                        }
                    }
                    self.seeded = true;
                    self.toasts.truncate(max_toasts);
                    self.toasts.retain(|t| list.iter().any(|n| n.id == t.0.id));
                    self.notes = list;
                    let live: HashSet<u32> = self.notes.iter().map(|n| n.id).collect();
                    self.seen.retain(|id| live.contains(id));
                    self.cleared.retain(|id| live.contains(id));
                    self.draw_toasts();
                }
            }
        }
        self.tint_windows();
        self.draw_bars();
        if self.box_open {
            self.draw_box();
        }
        if self.drawer_open {
            self.draw_drawer();
        }
        if self.sett_open {
            self.draw_settings();
        }
        if self.panel_open {
            self.draw_panel();
        }
    }

    fn timer(&mut self) {
        self.ticks = self.ticks.wrapping_add(1);
        // every two seconds
        if self.ticks.is_multiple_of(8) {
            let m = config::METERS.get().then(|| links::meters(&mut self.cpu_last));
            if m != self.meters {
                self.meters = m;
                self.draw_top();
            }
            if config::NET.get() {
                let before = self.net;
                self.measure_net();
                if self.net != before {
                    self.draw_bar();
                }
            }
        }
        if config::DESKTOPS.get() {
            let d = desktops::read();
            if d != self.desktops {
                self.desktops = d;
                self.draw_bar();
            }
        }
        if self.replace {
            winbar::hide(); // Explorer sometimes shows it again
        } else if self.ticks.is_multiple_of(4) && winbar::available() {
            self.take_over(); // another taskbar app has gone
        }
        if self.card_since.is_some() && self.hover != Some(Hit::Media) && self.tracking != self.card
        {
            self.close_card();
        }
        if self.said.as_ref().is_some_and(|s| s.1.elapsed() > Duration::from_millis(1500)) {
            self.said = None;
            self.draw_bar();
        }
        let before = self.toasts.len();
        // the mouse crosses the margin on its way from the pill to a card
        let held = matches!(self.hover, Some(Hit::Toast(_) | Hit::Ticker))
            || (self.peek && self.tracking == self.toast);
        if !held {
            self.toasts.retain(|t| t.1.elapsed() < Duration::from_secs(6));
            if self.peek {
                self.peek = false;
                self.draw_toasts();
            }
        }
        if self.toasts.len() != before {
            self.draw_toasts();
            self.draw_top();
        }
        let c = clock_text();
        if c != self.clock {
            self.clock = c;
            self.draw_top();
        }
    }

    fn at(&self, hwnd: HWND, x: f32, y: f32) -> Option<Hit> {
        if hwnd == self.bar {
            self.layout().hit(self.icon_ids().len(), x, y)
        } else if hwnd == self.top {
            self.top_layout().hit(
                !self.toasts.is_empty() && !self.panel_open,
                self.media.is_some(),
                self.meters.map_or(0, |m| if m.battery.is_some() { 3 } else { 2 }),
                x,
                y,
            )
        } else if hwnd == self.pearl {
            on_pearl(&self.layout(), x, y).then_some(Hit::Launcher)
        } else if hwnd == self.card {
            let buttons = [Hit::Previous, Hit::Play, Hit::Next];
            if let Some(i) = (0..3).find(|&i| hit(&media_button(i), x, y)) {
                return Some(buttons[i]);
            }
            let can_seek = self.media.as_ref().is_some_and(|m| m.length > 0.0);
            (can_seek && hit(&seek_rect(), x, y)).then_some(Hit::Seek)
        } else if hwnd == self.peeks {
            let t = self.thumbs.as_ref()?;
            let i = (0..t.wins.len()).find(|&i| hit(&thumbs::card(i, t.wide), x, y))?;
            let over_close = hit(&thumbs::close(i, t.wide), x, y);
            Some(if over_close { Hit::ThumbClose(i) } else { Hit::Thumb(i) })
        } else if hwnd == self.tray_box {
            (0..self.tray.len()).find(|&i| hit(&box_cell(i), x, y)).map(Hit::Tray)
        } else if hwnd == self.drawer {
            (0..self.shelf.len()).find(|&i| hit(&drawer_file(i), x, y)).map(Hit::Shelf)
        } else if hwnd == self.sett {
            if !self.sett_open {
                return None; // fading away
            }
            if self.page != Page::Main && hit(&back_rect(), x, y) {
                return Some(Hit::Back);
            }
            if hit(&more_rect(), x, y) {
                return Some(Hit::More);
            }
            if !self.page.is_form() {
                return (0..items_visible(self.page))
                    .find(|&i| hit(&item_rect(self.page, i), x, y))
                    .map(|i| i + self.first)
                    .filter(|&i| self.info.items.get(i).is_some_and(|t| t.act != Do::Nothing))
                    .map(Hit::Item);
            }
            let s = &self.state;
            for &i in sliders(self.page).iter().filter(|&&i| s.sliders[i].is_some()) {
                if hit(&slider_track(i), x, y) {
                    return Some(Hit::Slider(i));
                }
                if [VOLUME, SCALE].contains(&i) && hit(&slider_icon(i), x, y) {
                    return Some(Hit::SliderIcon(i));
                }
            }
            if self.page == Page::Look && hit(&themes_rect(), x, y) {
                return Some(Hit::Goto(Page::Themes));
            }
            if self.page == Page::Look && hit(&font_rect(), x, y) {
                return Some(Hit::Goto(Page::Fonts));
            }
            if self.page == Page::Look && hit(&reset_font_rect(), x, y) {
                return Some(Hit::ResetFont);
            }
            if self.page == Page::Look {
                if let Some(n) = (0..menus.len()).find(|&n| hit(&menu_rect(n), x, y)) {
                    return Some(Hit::Menu(n));
                }
                if let Some(n) = (0..subpages.len()).find(|&n| hit(&more_page_rect(n), x, y)) {
                    return Some(Hit::Goto(subpages[n]));
                }
            }
            if self.page == Page::Main {
                if hit(&output_rect(), x, y) {
                    return Some(Hit::Goto(Page::Sound));
                }
                for (i, page) in [(WIFI, Page::Wifi), (BLUETOOTH, Page::Bluetooth)] {
                    if hit(&chevron_rect(i), x, y) {
                        return Some(Hit::Goto(page));
                    }
                }
                if let Some(i) = (0..tools.len()).find(|&i| hit(&tool_rect(i), x, y)) {
                    return Some(Hit::Goto(tools[i]));
                }
                if let Some(i) = (0..powers.len()).find(|&i| hit(&power_rect(i), x, y)) {
                    return Some(Hit::Power(i));
                }
            }
            if self.page == Page::Options && hit(&check_rect(), x, y) {
                return Some(Hit::CheckNow);
            }
            flips(self.page)
                .iter()
                .find(|&&i| s.toggles[i].is_some() && hit(&flip_rect(i), x, y))
                .map(|&i| Hit::Flip(i))
        } else if hwnd == self.toast {
            (0..self.toasts.len()).find(|&i| hit(&toast_rect(i), x, y)).map(Hit::Toast)
        } else if self.panel_downloads {
            let list = self.visible_downloads();
            let done = |d: &Download| matches!(d.state, State::Done | State::Failed);
            if list.iter().any(done) && hit(&clear_rect(), x, y) {
                return Some(Hit::Clear);
            }
            for (i, d) in list.iter().enumerate().take(max_rows) {
                let k = (0..d.buttons().len()).find(|&k| hit(&row_button(i, k), x, y));
                if let Some(k) = k {
                    return Some(Hit::DownloadButton(i, k));
                }
                if d.state == State::Done && hit(&row_rect(i), x, y) {
                    return Some(Hit::Download(i));
                }
            }
            None
        } else {
            let n = self.visible_notes().len().min(max_rows);
            if n > 0 && hit(&clear_rect(), x, y) {
                return Some(Hit::Clear);
            }
            let rows = if n == 0 && !self.access { max_rows } else { n };
            (0..rows).find(|&i| hit(&row_rect(i), x, y)).map(Hit::Row)
        }
    }

    fn mouse(&mut self, hwnd: HWND, x: f32, y: f32) {
        if let Some(i) = self.drag {
            return self.slide_to(i, x);
        }
        if self.icon_drag.is_some() {
            return self.drag_icon(x);
        }
        if self.tracking != hwnd {
            let mut t = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            if unsafe { TrackMouseEvent(&mut t).is_ok() } {
                // clear what the previous window was highlighting
                let old = std::mem::replace(&mut self.tracking, hwnd);
                if self.hover.is_some() && !old.is_invalid() {
                    let keep = self.hover.take();
                    self.redraw_for(old);
                    self.hover = keep;
                }
            }
        }
        let h = self.at(hwnd, x, y);
        if h != self.hover {
            self.hover = h;
            self.hover_at = Instant::now();
            self.hover_in = hwnd;
            self.thumbs_off = false;
            self.wheel = 0;
            self.said = None;
            if matches!(h, Some(Hit::Win(_))) {
                unsafe { SetTimer(Some(self.bar), 7, 60, None) };
            }
            self.renderer.glow = if anim::enabled() { 0.0 } else { 1.0 };
            self.start_frames();
            if h.is_some() {
                sound::tick();
            }
            if h == Some(Hit::Media) {
                self.open_card();
            }
            if h == Some(Hit::Ticker) && !self.peek {
                self.peek = true;
                self.draw_toasts();
            }
            self.redraw_for(hwnd);
        }
    }

    fn click(&mut self, hwnd: HWND, x: f32, y: f32) -> Option<Act> {
        if self.drop_icon() || self.release_drag() {
            return None;
        }
        // it didn't move, so it was only a click
        if self.pull.take().is_some() {
            unsafe {
                let _ = ReleaseCapture();
            }
        }
        match self.at(hwnd, x, y)? {
            Hit::Slider(_) => None,
            Hit::SliderIcon(SCALE) => {
                self.set_zoom(1.0);
                None
            }
            Hit::SliderIcon(_) => {
                self.state.muted = !self.state.muted;
                let _ = self.cmd.send(Cmd::Mute(self.state.muted));
                self.draw_settings();
                None
            }
            Hit::Flip(i) => {
                let on = !self.state.toggles[i]?;
                self.state.toggles[i] = Some(on);
                self.draw_settings();
                if i == GAME {
                    self.set_quiet(on);
                    return None;
                }
                if i == TINT {
                    self.set_tint(on);
                    return None;
                }
                if i == MONO {
                    theme::set_tint(on);
                    theme::save();
                    self.restyle();
                    second::tell();
                    return None;
                }
                if i == WALL {
                    config::WALL.set(on);
                    if on {
                        self.set_color(wallpaper_accent(self.wall.as_ref()));
                        return None;
                    }
                    return Some(Act::Pick);
                }
                if i == AWAKE {
                    settings::keep_awake(on);
                    return None;
                }
                if i == METERS {
                    config::METERS.set(on);
                    self.meters = on.then(|| links::meters(&mut self.cpu_last));
                    self.draw_top();
                    return None;
                }
                if i == UPDATES {
                    config::UPDATES.set(on);
                    return None;
                }
                if i == HOGS {
                    config::HOGS.set(on);
                    return None;
                }
                if i == FROZEN {
                    config::FROZEN.set(on);
                    return None;
                }
                if i == QUIT {
                    config::QUIT.set(on);
                    return None;
                }
                if i == SHELF || i == DESKTOPS || i == NET {
                    let flag = [&config::SHELF, &config::DESKTOPS, &config::NET][i - SHELF];
                    flag.set(on);
                    if !config::SHELF.get() {
                        self.close_drawer();
                    }
                    self.desktops = desktops::read();
                    self.net_last = None;
                    self.net = (0.0, 0.0);
                    self.draw_bar();
                    return None;
                }
                if i == SNOW || i == FLIES {
                    [&config::SNOW, &config::FIREFLIES][i - SNOW].set(on);
                    return None;
                }
                if i >= CLOCK {
                    widgets::set(i - CLOCK, on);
                    return None;
                }
                if i == SECOND {
                    config::SECOND.set(on);
                    second::tell();
                    return None;
                }
                let _ = self.cmd.send(Cmd::Toggle(i, on));
                None
            }
            Hit::Power(i) => Some(Act::Power(i)),
            Hit::More => Some(Act::Uri(self.page.uri())),
            Hit::Meters => Some(Act::Uri("taskmgr.exe")),
            Hit::CheckNow => {
                crate::updates::check_now();
                None
            }
            Hit::Goto(page) => {
                self.go(page);
                None
            }
            Hit::ResetFont => {
                self.set_font("");
                None
            }
            Hit::Menu(n) => {
                config::START.set(n == 1);
                self.draw_settings();
                None
            }
            Hit::Back => {
                self.back();
                None
            }
            Hit::Item(i) => match self.info.items.get(i)?.act.clone() {
                Do::Open(uri) => Some(Act::Uri(uri)),
                Do::Theme(text) => {
                    theme::apply(&text);
                    self.restyle();
                    let _ = self.ask.send(Ask::Open(Page::Themes));
                    None
                }
                Do::KeepTheme => {
                    theme::keep();
                    let _ = self.ask.send(Ask::Open(Page::Themes));
                    None
                }
                Do::Font(name) => {
                    self.set_font(&name);
                    let _ = self.ask.send(Ask::Open(Page::Fonts));
                    None
                }
                Do::ThemeFolder => Some(Act::Start(theme::folder()?.to_string_lossy().into())),
                act => {
                    let _ = self.ask.send(Ask::Act(act));
                    self.info.note = "Working...".into();
                    self.draw_settings();
                    None
                }
            },
            Hit::Launcher => Some(Act::Launcher),
            Hit::Win(i) => {
                let items = pins::items(&self.snap, &self.pins, &self.order);
                let item = items.get(i)?;
                let act = match item.wins.as_slice() {
                    [] => Act::Start(item.pin?.target.clone()),
                    [one] => Act::Focus(one.hwnd),
                    _ => {
                        if self.thumbs.as_ref().is_none_or(|t| t.id != item.id()) {
                            self.open_thumbs(i);
                        }
                        return None;
                    }
                };
                self.put_away();
                Some(act)
            }
            Hit::Thumb(i) => {
                let h = self.thumbs.as_ref()?.wins.get(i)?.hwnd;
                self.close_thumbs();
                Some(Act::Show(h))
            }
            Hit::ThumbClose(i) => Some(Act::Close(self.thumbs.as_ref()?.wins.get(i)?.hwnd)),
            Hit::Media | Hit::Play => {
                self.play_pause();
                None
            }
            Hit::Previous => {
                let _ = self.media_cmd.send(media::Cmd::Previous);
                None
            }
            Hit::Next => {
                let _ = self.media_cmd.send(media::Cmd::Next);
                None
            }
            Hit::Seek => {
                let r = seek_rect();
                let f = ((x - r.left) / (r.right - r.left)).clamp(0.0, 1.0);
                if let Some(m) = &mut self.media {
                    m.position = f * m.length;
                    m.at = Instant::now();
                }
                let _ = self.media_cmd.send(media::Cmd::Seek(f));
                self.draw_card();
                None
            }
            Hit::Drop => Some(Act::TrayBox),
            Hit::Ticker => {
                let n = self.toasts.remove(0).0;
                self.hover = None;
                self.peek = false;
                self.cleared.insert(n.id);
                self.draw_toasts();
                self.draw_top();
                Some(Act::Open(n.aumid))
            }
            Hit::Tray(i) => Some(Act::Tray(self.tray.get(i)?.clone(), WM_LBUTTONUP)),
            Hit::Quick => Some(Act::Quick),
            Hit::Downloads => Some(Act::Panel(true)),
            Hit::Bell => Some(Act::Panel(false)),
            Hit::Download(i) => Some(Act::Start(self.visible_downloads().get(i)?.path.clone())),
            Hit::DownloadButton(i, k) => {
                let d = self.visible_downloads().get(i)?.clone();
                match *d.buttons().get(k)? {
                    downloads::folder => downloads::show_in_folder(&d.path),
                    what => downloads::order(d.id, what),
                }
                None
            }
            Hit::Clock => Some(Act::Calendar),
            Hit::Corner => {
                desktops::show_desktop();
                None
            }
            Hit::Desktop(i) => {
                desktops::switch(i);
                None
            }
            Hit::NewDesktop => {
                desktops::add();
                None
            }
            Hit::Drawer => {
                if self.drawer_open {
                    self.close_drawer();
                } else {
                    self.open_drawer();
                }
                None
            }
            Hit::Shelf(i) => Some(Act::Start(self.shelf.get(i)?.0.clone())),
            Hit::Toast(i) => {
                let n = self.toasts.remove(i).0;
                self.hover = None;
                self.cleared.insert(n.id);
                self.draw_toasts();
                self.draw_top();
                Some(Act::Open(n.aumid))
            }
            Hit::Row(_) if !self.access => Some(Act::Access),
            Hit::Row(i) => {
                let n = self.visible_notes().get(i)?.clone();
                self.cleared.insert(n.id);
                Some(Act::Open(n.aumid))
            }
            Hit::Clear if self.panel_downloads => {
                let done = |d: &&Download| matches!(d.state, State::Done | State::Failed);
                self.gone.extend(self.downloads.iter().filter(done).map(|d| d.id));
                self.draw_panel();
                None
            }
            Hit::Clear => {
                self.cleared.extend(self.notes.iter().map(|n| n.id));
                self.draw_panel();
                self.draw_top();
                None
            }
        }
    }
}

// Reserve a strip along one edge and return it. Asking again for the strip we
// already hold does nothing, otherwise our two bars would nudge each other forever.
pub fn reserve(
    hwnd: HWND,
    edge: u32,
    height: i32,
    mon: &RECT,
    joined: &mut bool,
    current: RECT,
) -> RECT {
    let mut d = APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: hwnd,
        uCallbackMessage: WM_APPBAR,
        uEdge: edge,
        ..Default::default()
    };
    unsafe {
        let fresh = !*joined;
        if fresh {
            SHAppBarMessage(ABM_NEW, &mut d);
            *joined = true;
        }
        d.rc = match edge {
            ABE_TOP => RECT { bottom: mon.top + height, ..*mon },
            _ => RECT { top: mon.bottom - height, ..*mon },
        };
        SHAppBarMessage(ABM_QUERYPOS, &mut d);
        match edge {
            ABE_TOP => d.rc.bottom = d.rc.top + height,
            _ => d.rc.top = d.rc.bottom - height,
        }
        if fresh || d.rc != current {
            SHAppBarMessage(ABM_SETPOS, &mut d);
        }
    }
    d.rc
}

pub fn release(hwnd: HWND, joined: &mut bool) {
    if std::mem::take(joined) {
        let mut d =
            APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: hwnd, ..Default::default() };
        unsafe { SHAppBarMessage(ABM_REMOVE, &mut d) };
    }
}

// the window to switch to after scrolling over an icon
pub fn scrolled(wins: &[&Win], notches: i32) -> Option<Act> {
    let now = unsafe { GetForegroundWindow() }.0 as isize;
    let at = wins.iter().position(|w| w.hwnd == now);
    let to = next_window(wins.len(), at, -notches)?;
    Some(Act::Show(wins[to].hwnd))
}

// the one to show after scrolling, from the one in use. None when it wouldn't change
fn next_window(n: usize, now: Option<usize>, by: i32) -> Option<usize> {
    let to = match now {
        Some(i) => (i as i32 + by).rem_euclid(n.max(1) as i32) as usize,
        None if by > 0 => 0,
        None => n.checked_sub(1)?,
    };
    (to < n && now != Some(to)).then_some(to)
}

fn wallpaper_path(mon: &RECT) -> Option<String> {
    unsafe {
        let dw: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL).ok()?;
        for i in 0..dw.GetMonitorDevicePathCount().ok()? {
            let Ok(id) = dw.GetMonitorDevicePathAt(i) else {
                continue;
            };
            let mut found = None;
            if dw.GetMonitorRECT(id).is_ok_and(|r| r == *mon) {
                if let Ok(p) = dw.GetWallpaper(id) {
                    found = p.to_string().ok();
                    CoTaskMemFree(Some(p.0 as *const _));
                }
            }
            CoTaskMemFree(Some(id.0 as *const _));
            if found.is_some() {
                return found;
            }
        }
        None
    }
}

pub fn load_wallpaper(mon: &RECT) -> Option<apps::Icon> {
    apps::picture(&wallpaper_path(mon)?, 1024)
}

// the interface color for this wallpaper; a plain desktop uses its own color
pub fn wallpaper_accent(picture: Option<&apps::Icon>) -> Option<u32> {
    match picture {
        Some(p) => color::dominant(&p.px),
        None => color::dominant(
            &unsafe { GetSysColor(COLOR_DESKTOP) }.swap_bytes().rotate_right(8).to_le_bytes(),
        ),
    }
}

fn watch_wallpaper(tx: Sender<Feed>, target: isize) {
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let look = |mon: &RECT| {
            let path = wallpaper_path(mon);
            let saved = path.as_ref().and_then(|p| std::fs::metadata(p).ok()?.modified().ok());
            (path, saved, unsafe { GetSysColor(COLOR_DESKTOP) })
        };
        let (mut last, mut last_others) = (None, Vec::new());
        loop {
            let others: Vec<_> = other_monitors().into_iter().map(|m| (m, look(&m))).collect();
            if others != last_others {
                let list = others.iter().map(|o| (o.0, load_wallpaper(&o.0))).collect();
                last_others = others;
                if tx.send(Feed::Walls(list)).is_err() {
                    return;
                }
                unsafe {
                    let _ =
                        PostMessageW(Some(HWND(target as *mut _)), WM_FEED, WPARAM(0), LPARAM(0));
                }
            }
            let (mon, _) = primary();
            let now = Some(look(&mon));
            if now != last {
                last = now;
                let picture = load_wallpaper(&mon);
                let accent = wallpaper_accent(picture.as_ref());
                if tx.send(Feed::Wall(picture, accent)).is_err() {
                    return;
                }
                unsafe {
                    let _ =
                        PostMessageW(Some(HWND(target as *mut _)), WM_FEED, WPARAM(0), LPARAM(0));
                }
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}

// blurred slice of the wallpaper that sits behind a bar, assuming the "Fill" fit
pub fn slice(pic: &apps::Icon, mon: &RECT, bar: &RECT) -> Backdrop {
    let (mw, mh) = ((mon.right - mon.left) as f32, (mon.bottom - mon.top) as f32);
    let k = (mw / pic.w as f32).max(mh / pic.h as f32); // screen pixels per picture pixel
    let (ox, oy) = ((pic.w as f32 - mw / k) / 2.0, (pic.h as f32 - mh / k) / 2.0);
    let (bw, bh) = ((bar.right - bar.left) / 4, ((bar.bottom - bar.top) / 4).max(1));
    let mut out = Vec::with_capacity((bw * bh * 4) as usize);
    for y in 0..bh {
        for x in 0..bw {
            let sx = ox + ((bar.left - mon.left + x * 4) as f32) / k;
            let sy = oy + ((bar.top - mon.top + y * 4) as f32) / k;
            let sx = sx.clamp(0.0, pic.w as f32 - 1.0) as usize;
            let sy = sy.clamp(0.0, pic.h as f32 - 1.0) as usize;
            let o = (sy * pic.w as usize + sx) * 4;
            out.extend_from_slice(&pic.px[o..o + 4]);
        }
    }
    let mut b = Backdrop { w: bw as u32, h: bh as u32, px: out };
    b.blur();
    b
}

// just showing a popup puts it back where it was, so anything else on top that opened
// since would cover it
pub fn show_on_top(hwnd: HWND) {
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
    unsafe {
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
    }
}

pub fn set_alpha(hwnd: HWND, alpha: u8) {
    unsafe {
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let _ = UpdateLayeredWindow(
            hwnd,
            None,
            None,
            None,
            None,
            None,
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
    }
}

fn close_panel() {
    if let Some(h) = with(|d| {
        d.panel_open = false;
        d.hover = None;
        d.panel_back = None;
        d.draw_top();
        d.panel
    }) {
        with(|d| d.fade_out(h));
    }
}

fn close_box() {
    if let Some(h) = with(|d| {
        d.box_open = false;
        d.hover = None;
        d.box_back = None;
        d.draw_top();
        d.tray_box
    }) {
        with(|d| d.fade_out(h));
    }
}

pub fn pin_of(id: &str) -> Option<String> {
    let app = pins::identify(id)?;
    with(|d| d.pins.iter().find(|p| p.same_app(&app)).map(|p| p.key.clone())).flatten()
}
fn close_settings() {
    if let Some(h) = with(|d| {
        d.release_drag();
        d.sett_open = false;
        d.page = Page::Main;
        let _ = d.ask.send(Ask::Open(Page::Main));
        d.hover = None;
        d.sett_back = None;
        d.draw_top();
        d.sett
    }) {
        with(|d| d.fade_out(h));
    }
}

pub fn windows() -> Vec<Win> {
    with(|d| d.snap.wins.clone()).unwrap_or_default()
}

// where the calendar hangs, and how big things are there
pub fn below_clock() -> Option<(POINT, f32)> {
    with(|d| (POINT { x: d.top_rect.left, y: d.top_rect.bottom }, d.scale))
}

pub fn news() -> Option<News> {
    with(|d| News {
        ready: d.replace,
        snap: d.snap.clone(),
        calls: d.calls.clone(),
        progress: d.progress.clone(),
        sounds: d.sounds.clone(),
    })
}

pub fn media() -> Option<Media> {
    with(|d| d.media.clone()).flatten()
}

pub fn play_pause() {
    with(|d| {
        d.play_pause();
        widgets::tell();
    });
}

// the blurred wallpaper behind this part of the screen
pub fn backdrop(r: &RECT) -> Option<Backdrop> {
    let mon = monitor(POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 }).rcMonitor;
    with(|d| {
        let other = d.walls.iter().find(|w| w.0 == mon);
        let picture = match other {
            Some(w) => w.1.as_ref(),
            None => d.wall.as_ref(),
        };
        picture.map(|p| slice(p, &mon, r))
    })
    .flatten()
}

pub fn accent() -> Option<u32> {
    with(|d| d.accent).flatten()
}

pub fn fullscreen() -> bool {
    with(|d| d.snap.fullscreen).unwrap_or(false)
}

pub fn power(which: usize) {
    close_settings();
    // lock and sleep are easy to undo, the rest get the screen with a countdown
    if which < 2 {
        crate::leave::act(which);
    } else {
        crate::leave::show(which);
    }
}

fn launcher() -> Option<HWND> {
    unsafe { FindWindowW(w!("GlintLauncher"), None).ok() }
}

fn tell_launcher(msg: u32) {
    if let Some(h) = launcher() {
        unsafe {
            let _ = PostMessageW(Some(h), msg, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn run(act: Option<Act>) {
    match act {
        None => {}
        Some(Act::Launcher) => tell_launcher(crate::WM_TOGGLE),
        Some(Act::Pick) => {
            let rgb = color::pick();
            with(|d| d.set_color(Some(rgb)));
        }
        Some(Act::Focus(h)) => unsafe {
            let win = HWND(h as *mut _);
            if GetForegroundWindow() == win && !IsIconic(win).as_bool() {
                let _ = ShowWindowAsync(win, SW_MINIMIZE);
            } else {
                run(Some(Act::Show(h)));
            }
        },
        Some(Act::Show(h)) => unsafe {
            let h = HWND(h as *mut _);
            if IsIconic(h).as_bool() {
                let _ = ShowWindowAsync(h, SW_RESTORE);
            }
            let _ = SetForegroundWindow(h);
        },
        Some(Act::Close(h)) => unsafe {
            let _ = PostMessageW(Some(HWND(h as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
        },
        Some(Act::New(app)) => app.open_new(),
        Some(Act::Tray(icon, mouse)) => tray::send(&icon, mouse),
        Some(Act::Power(i)) => power(i),
        Some(Act::Uri(uri)) => {
            close_settings();
            apps::open(uri);
        }
        Some(Act::TrayBox) => {
            if with(|d| d.box_open).unwrap_or(false) {
                return close_box();
            }
            if let Some(h) = with(|d| {
                d.box_open = true;
                d.box_back = None;
                d.fade_in(d.tray_box);
                d.draw_box();
                d.draw_top();
                d.tray_box
            }) {
                unsafe {
                    let _ = ShowWindow(h, SW_SHOW);
                    let _ = SetForegroundWindow(h);
                }
            }
        }
        Some(Act::Quick) => {
            if with(|d| d.sett_open).unwrap_or(false) {
                return close_settings();
            }
            if let Some(h) = with(|d| {
                d.sett_open = true;
                let known = d.state.clone();
                d.adopt(known);
                let _ = d.cmd.send(Cmd::Refresh);
                d.toasts.clear();
                d.draw_toasts();
                d.sett_back = None;
                d.fade_in(d.sett);
                d.draw_settings();
                d.draw_top();
                d.sett
            }) {
                unsafe {
                    let _ = ShowWindow(h, SW_SHOW);
                    let _ = SetForegroundWindow(h);
                }
            }
        }
        Some(Act::Open(id)) => {
            close_panel();
            if !id.is_empty() {
                apps::launch(&id);
            }
        }
        Some(Act::Access) => {
            close_panel();
            apps::open("ms-settings:privacy-notifications");
        }
        Some(Act::Calendar) => calendar::toggle(),
        Some(Act::Panel(want)) => {
            let open = with(|d| d.panel_open.then_some(d.panel_downloads)).flatten();
            if open == Some(want) {
                return close_panel();
            }
            // already open with the other list, so just swap
            if open.is_some() {
                with(|d| {
                    d.panel_downloads = want;
                    d.fresh &= !want;
                    d.hover = None;
                    d.draw_panel();
                    d.draw_top();
                });
                return;
            }
            if let Some(h) = with(|d| {
                d.panel_open = true;
                d.panel_downloads = want;
                d.panel_back = None;
                d.fade_in(d.panel);
                if want {
                    d.fresh = false;
                } else {
                    d.toasts.clear();
                    d.draw_toasts();
                }
                d.draw_panel();
                d.draw_top();
                d.panel
            }) {
                unsafe {
                    let _ = ShowWindow(h, SW_SHOW);
                    let _ = SetForegroundWindow(h);
                }
            }
        }
        Some(Act::Start(target)) => {
            apps::open(&target);
        }
        Some(Act::AppMenu(app)) => {
            let Some(bar) = with(|d| d.bar) else { return };
            let files = recent::list(app.ids.clone());
            let names: Vec<HSTRING> = files
                .iter()
                .map(|f| {
                    let mut short: String = f.name.chars().take(60).collect();
                    if f.name.chars().count() > 60 {
                        short.push('\u{2026}');
                    }
                    HSTRING::from(short.replace('&', "&&"))
                })
                .collect();
            let close = match app.wins.len() {
                1 => HSTRING::from("Close window"),
                n => HSTRING::from(format!("Close all {n} windows")),
            };
            let mut list: Vec<(usize, PCWSTR)> =
                names.iter().enumerate().map(|(i, t)| (10 + i, PCWSTR(t.as_ptr()))).collect();
            if !list.is_empty() {
                list.push((0, PCWSTR::null()));
            }
            list.push((3, if app.wins.is_empty() { w!("Open") } else { w!("New window") }));
            let admin = app.admin_target();
            if admin.is_some() {
                list.push((6, w!("Run as administrator")));
            }
            if !app.place.is_empty() && !app.place.contains("\\windowsapps\\") {
                list.push((7, w!("Open file location")));
            }
            list.push((0, PCWSTR::null()));
            if let Some(s) = &app.sound {
                list.push((4, if s.muted { w!("Unmute") } else { w!("Mute") }));
            }
            // an open app that isn't pinned yet, by the id the launcher knows it by
            let pin_id = match app.pin {
                Some(_) => None,
                None => app.ids.iter().find(|id| pins::identify(id).is_some()).cloned(),
            };
            if app.pin.is_some() {
                list.push((2, w!("Remove from taskbar")));
            } else if pin_id.is_some() {
                list.push((5, w!("Pin to taskbar")));
            }
            if !app.wins.is_empty() {
                list.push((1, PCWSTR(close.as_ptr())));
                if !app.exe.ends_with("\\windows\\explorer.exe") {
                    list.push((8, w!("End task")));
                }
            }
            match menu(bar, &list) {
                1 => app.wins.iter().for_each(|&h| run(Some(Act::Close(h)))),
                2 => {
                    if let Some((key, _)) = app.pin {
                        pins::change(pins::Change::Remove(key));
                    }
                }
                5 => {
                    if let Some(id) = pin_id {
                        pins::change(pins::Change::Add(id));
                    }
                }
                6 => {
                    if let Some(t) = admin {
                        apps::open_as_admin(&t);
                    }
                }
                7 => downloads::show_in_folder(&app.place),
                8 => app.end_task(),
                3 => app.open_new(),
                4 => {
                    if let Some(s) = app.sound {
                        let muted = !s.muted;
                        with(|d| {
                            d.set_sound(Sound { muted, ..s });
                            d.draw_bar();
                        });
                    }
                }
                n => {
                    if let Some(f) = n.checked_sub(10).and_then(|i| files.get(i)) {
                        app.open_file(&f.path);
                    }
                }
            }
        }
        Some(Act::DesktopMenu(i)) => {
            let Some(bar) = with(|d| d.bar) else { return };
            if menu(bar, &[(1, w!("Close desktop"))]) == 1 {
                desktops::close(i);
            }
        }
        Some(Act::Menu) => {
            let Some(bar) = with(|d| d.bar) else { return };
            match menu(bar, &[(3, w!("Task Manager")), (4, w!("Quit Glint"))]) {
                3 => {
                    apps::open("taskmgr.exe");
                }
                4 => {
                    tell_launcher(crate::WM_EXIT);
                    if launcher().is_none() {
                        unsafe { PostQuitMessage(0) };
                    }
                }
                _ => {}
            }
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let xy = || {
        let s = with(|d| d.scale).unwrap_or(1.0);
        ((lp.0 & 0xFFFF) as i16 as f32 / s, ((lp.0 >> 16) & 0xFFFF) as i16 as f32 / s)
    };
    match msg {
        WM_FEED => {
            with(Desk::absorb);
        }
        // the Firefox add-on's downloads, from firefox::talk
        WM_COPYDATA => {
            let data = &*(lp.0 as *const COPYDATASTRUCT);
            if data.dwData == 1 && !data.lpData.is_null() {
                let bytes =
                    std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize);
                if let Some(list) = downloads::parse(&String::from_utf8_lossy(bytes)) {
                    with(|d| d.take_downloads(list));
                }
            }
            return LRESULT(1);
        }
        WM_TIMER if wp.0 == 7 => {
            with(Desk::follow_thumbs);
        }
        WM_TIMER if wp.0 == 6 => {
            with(Desk::pulse);
        }
        WM_TIMER if wp.0 == 5 => {
            with(Desk::frame);
        }
        WM_TIMER if wp.0 == 3 => {
            with(|d| {
                d.draw_card();
                if d.card_since.is_some_and(|t| t.elapsed() > Duration::from_millis(260)) {
                    SetTimer(Some(d.bar), 3, 250, None);
                }
            });
        }
        WM_TIMER if wp.0 == 4 => {
            with(|d| {
                if !d.snap.fullscreen {
                    d.draw_top();
                }
            });
        }
        WM_TIMER if wp.0 == 2 => {
            with(|d| {
                d.draw_top();
                if d.arrived.elapsed() > Duration::from_millis(300) {
                    let _ = KillTimer(Some(d.bar), 2);
                }
            });
        }
        WM_TIMER => {
            with(Desk::timer);
        }
        WM_MOUSEMOVE => {
            let (x, y) = xy();
            // the drag runs its own loop until the drop, so it can't be inside the borrow
            if let Some(path) = with(|d| d.pulled(x, y)).flatten() {
                let _ = ReleaseCapture();
                shelf::drag_out(&path);
                with(Desk::tidy_shelf);
                return LRESULT(0);
            }
            with(|d| d.mouse(hwnd, x, y));
        }
        WM_DROPFILES => {
            let drop = HDROP(wp.0 as *mut _);
            let mut files = Vec::new();
            for i in 0..DragQueryFileW(drop, u32::MAX, None) {
                let mut buf = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
                let n = DragQueryFileW(drop, i, Some(&mut buf)) as usize;
                files.push(String::from_utf16_lossy(&buf[..n]));
            }
            let mut p = POINT::default();
            let _ = DragQueryPoint(drop, &mut p);
            DragFinish(drop);
            let s = with(|d| d.scale).unwrap_or(1.0);
            with(|d| d.dropped(hwnd, p.x as f32 / s, p.y as f32 / s, files));
        }
        WM_MOUSELEAVE => {
            with(|d| {
                if d.tracking == hwnd {
                    d.tracking = HWND::default();
                    if d.hover.take().is_some() {
                        d.redraw_for(hwnd);
                    }
                }
            });
        }
        WM_LBUTTONUP => {
            let (x, y) = xy();
            run(with(|d| d.click(hwnd, x, y)).flatten());
        }
        // tray icons need the press too, everything else acts on release
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDBLCLK => {
            let (x, y) = xy();
            if msg == WM_LBUTTONDOWN || msg == WM_LBUTTONDBLCLK {
                with(|d| d.press(hwnd, x, y));
            }
            run(with(|d| match d.at(hwnd, x, y) {
                Some(Hit::Tray(i)) => d.tray.get(i).map(|t| Act::Tray(t.clone(), msg)),
                _ => None,
            })
            .flatten());
        }
        WM_RBUTTONUP => {
            let (x, y) = xy();
            run(with(|d| {
                if hwnd == d.drawer {
                    if let Some(Hit::Shelf(i)) = d.at(hwnd, x, y) {
                        d.forget(i);
                    }
                    return None;
                }
                if ![d.bar, d.top, d.pearl, d.tray_box].contains(&hwnd) {
                    return None;
                }
                Some(match d.at(hwnd, x, y) {
                    Some(Hit::Tray(i)) => {
                        d.tray.get(i).map_or(Act::Menu, |t| Act::Tray(t.clone(), WM_RBUTTONUP))
                    }
                    _ if hwnd == d.tray_box => return None,
                    Some(Hit::Desktop(i)) => Act::DesktopMenu(i),
                    Some(Hit::Win(i)) => {
                        d.put_away();
                        d.app_info(i).map_or(Act::Menu, Act::AppMenu)
                    }
                    _ => Act::Menu,
                })
            })
            .flatten());
        }
        WM_MBUTTONUP => {
            let (x, y) = xy();
            run(with(|d| match d.at(hwnd, x, y)? {
                Hit::Win(i) => {
                    d.put_away();
                    d.app_info(i).map(Act::New)
                }
                Hit::Thumb(i) | Hit::ThumbClose(i) => {
                    Some(Act::Close(d.thumbs.as_ref()?.wins.get(i)?.hwnd))
                }
                _ => None,
            })
            .flatten());
        }
        WM_MOUSEWHEEL => {
            let delta = (wp.0 >> 16) as i16;
            run(with(|d| {
                if hwnd == d.sett && d.page != Page::Main {
                    d.scroll_page(if delta > 0 { -3 } else { 3 });
                }
                if hwnd != d.bar {
                    return None;
                }
                d.scroll_icon(delta as i32, wp.0 & MK_CONTROL != 0)
            })
            .flatten());
        }
        WM_CAPTURECHANGED => {
            with(|d| {
                d.drag = None;
                d.pull = None;
                // something else took the mouse, keep the order so far
                d.drop_icon();
            });
        }
        WM_KEYDOWN | WM_CHAR
            if wp.0 as u16 != VK_ESCAPE.0
                && with(|d| hwnd == d.sett && !d.page.is_form()) == Some(true) =>
        {
            if msg == WM_CHAR {
                let c = char::from_u32(wp.0 as u32).unwrap_or('\0');
                with(|d| d.list_char(c));
            } else {
                run(with(|d| d.list_key(VIRTUAL_KEY(wp.0 as u16))).flatten());
            }
        }
        WM_KEYDOWN if wp.0 as u16 == VK_ESCAPE.0 => {
            close_panel();
            close_settings();
            close_box();
        }
        WM_ACTIVATE if wp.0 & 0xFFFF == WA_INACTIVE as usize => {
            let _ = PostMessageW(Some(hwnd), WM_PANEL_BLUR, WPARAM(0), LPARAM(0));
        }
        WM_PANEL_BLUR => {
            if with(|d| d.panel_open && d.panel == hwnd && GetForegroundWindow() != hwnd)
                .unwrap_or(false)
            {
                close_panel();
            }
            if with(|d| d.box_open && d.tray_box == hwnd && GetForegroundWindow() != hwnd)
                .unwrap_or(false)
            {
                close_box();
            }
            if with(|d| d.sett_open && d.sett == hwnd && GetForegroundWindow() != hwnd)
                .unwrap_or(false)
            {
                close_settings();
            }
        }
        WM_MOUSEACTIVATE
            if with(|d| ![d.panel, d.sett, d.tray_box].contains(&hwnd)).unwrap_or(true) =>
        {
            return LRESULT(MA_NOACTIVATE as isize)
        }
        WM_APPBAR if [ABN_POSCHANGED, ABN_STATECHANGE].contains(&(wp.0 as u32)) => {
            with(|d| {
                d.place();
                d.draw_bars();
            });
        }
        WM_DISPLAYCHANGE if with(|d| d.bar == hwnd).unwrap_or(false) => {
            with(|d| {
                d.place();
                d.draw_bars();
            });
        }
        _ => {
            // explorer restarted and forgot the space we reserved
            with(|d| {
                if msg == d.shell_hook && hwnd == d.bar && wp.0 as u32 == HSHELL_FLASH {
                    d.call(HWND(lp.0 as *mut _));
                }
                if msg == d.taskbar_created && hwnd == d.bar {
                    d.appbar = false;
                    d.top_appbar = false;
                    d.place();
                    d.draw_bars();
                }
            });
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
    }
    LRESULT(0)
}

pub fn start(instance: HINSTANCE) -> Result<()> {
    unsafe {
        let class = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            lpszClassName: cls,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        RegisterClassW(&class);
        let base = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
        let make = |name: PCWSTR, ex| {
            CreateWindowExW(ex, cls, name, WS_POPUP, 0, 0, 10, 10, None, None, Some(instance), None)
        };
        let bar = make(w!("Glint bar"), base | WS_EX_NOACTIVATE)?;
        let top = make(w!("Glint top bar"), base | WS_EX_NOACTIVATE)?;
        let toast = make(w!("Glint toasts"), base | WS_EX_NOACTIVATE)?;
        let panel = make(w!("Glint panel"), base)?;
        let sett = make(w!("Glint settings"), base)?;
        let tray_box = make(w!("Glint tray"), base)?;
        let drawer = make(w!("Glint drawer"), base | WS_EX_NOACTIVATE)?;
        let card = make(w!("Glint media"), base | WS_EX_NOACTIVATE)?;
        // owned by the bar, so windows keeps it on top of the bar
        let pearl = CreateWindowExW(
            base | WS_EX_NOACTIVATE,
            cls,
            w!("Glint pearl"),
            WS_POPUP,
            0,
            0,
            10,
            10,
            Some(bar),
            None,
            Some(instance),
            None,
        )?;
        let peeks = make(w!("Glint windows"), base | WS_EX_NOACTIVATE)?;
        let _ = RegisterShellHookWindow(bar);
        // files dropped on the bar or the drawer go in the drawer, and dragging them back out
        // needs OLE
        DragAcceptFiles(bar, true);
        DragAcceptFiles(drawer, true);
        let _ = OleInitialize(None);
        let (tx, rx) = channel();
        let sound_cmd = mixer::watch(tx.clone(), bar.0 as isize);
        let cmd = settings::watch(tx.clone(), bar.0 as isize);
        let media_cmd = media::watch(tx.clone(), bar.0 as isize);
        let ask = links::watch(tx.clone(), bar.0 as isize);
        let desk = Desk {
            bar,
            top,
            toast,
            panel,
            sett,
            tray_box,
            drawer,
            card,
            pearl,
            peeks,
            renderer: Renderer::new()?,
            rx,
            snap: Snap::default(),
            pins: Vec::new(),
            order: Vec::new(),
            icon_drag: None,
            pull: None,
            thumbs: None,
            thumbs_off: false,
            strayed: None,
            calls: HashMap::new(),
            progress: HashMap::new(),
            sounds: Vec::new(),
            sound_cmd,
            said: None,
            wheel: 0,
            tray: Vec::new(),
            notes: Vec::new(),
            access: true,
            seen: HashSet::new(),
            seeded: false,
            cleared: HashSet::new(),
            toasts: Vec::new(),
            hover: None,
            tracking: HWND::default(),
            state: settings::State::default(),
            cmd,
            sett_open: false,
            sett_back: None,
            drag: None,
            opening: None,
            closing: Vec::new(),
            hover_at: Instant::now(),
            hover_in: HWND::default(),
            slots: HashMap::new(),
            accent: None,
            recolor: None,
            tint: config::TINT.get(),
            tinted: HashSet::new(),
            shade: 0,
            media: None,
            media_cmd,
            card_back: None,
            card_since: None,
            box_open: false,
            box_back: None,
            drawer_open: false,
            quiet: false,
            arrived: Instant::now(),
            peek: false,
            ticks: 0,
            meters: None,
            cpu_last: (0, 0),
            shelf: shelf::load().into_iter().map(|p| (p.clone(), apps::icon_for(&p))).collect(),
            desktops: desktops::read(),
            net: (0.0, 0.0),
            net_last: None,
            taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
            shell_hook: RegisterWindowMessageW(w!("SHELLHOOK")),
            ask,
            page: Page::Main,
            info: Info::default(),
            first: 0,
            typed: (String::new(), None),
            clock: clock_text(),
            scale: 1.0,
            rect: RECT::default(),
            wall: None,
            walls: Vec::new(),
            top_rect: RECT::default(),
            top_back: None,
            top_appbar: false,
            bar_back: None,
            toast_back: None,
            panel_back: None,
            panel_open: false,
            panel_downloads: false,
            downloads: Vec::new(),
            gone: HashSet::new(),
            fresh: false,
            replace: false,
            guarded: false,
            appbar: false,
        };
        DESK.with(|d| *d.borrow_mut() = Some(desk));
        with(|d| {
            // if another taskbar app is running, the timer keeps checking
            if winbar::available() {
                d.take_over();
            }
            if !d.replace {
                d.place();
                d.draw_bars();
            }
            d.show_bar();
        });
        SetTimer(Some(bar), 1, 250, None);
        watch_windows(tx.clone(), bar.0 as isize);
        pins::watch(tx.clone(), bar.0 as isize);
        tray::watch(tx.clone(), bar.0 as isize);
        watch_wallpaper(tx.clone(), bar.0 as isize);
        watch_notes(tx, bar.0 as isize);
    }
    Ok(())
}

pub fn stop() {
    with(|d| {
        d.untint_windows();
        release(d.bar, &mut d.appbar);
        release(d.top, &mut d.top_appbar);
        if d.replace {
            winbar::restore();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{max_sliders, max_toggles};

    #[test]
    fn bar_parts_never_overlap() {
        for (w, h) in [(2560.0, 30.0), (1280.0, 34.0), (800.0, 48.0)] {
            let tail = Tail { drawer: true, desktops: Some(4), net: true, corner: true };
            let l = BarLayout { w, h, tail };
            let n = l.max_wins();
            assert!(n > 5);
            assert!(l.win(n - 1).right <= l.drawer().left && l.launcher().right <= l.win(0).left);
            assert!(l.drawer().right <= l.desktops().left);
            assert!(l.desktop(4).right <= l.net().left && l.net().right <= l.corner().left);
            assert!(l.corner().right <= w);
            assert_eq!(l.hit(99, l.win(2).left + 1.0, 1.0), Some(Hit::Win(2)));
            assert_eq!(l.hit(2, l.win(2).left + 1.0, 1.0), None);
            assert_eq!(l.hit(0, l.drawer().left + 1.0, 1.0), Some(Hit::Drawer));
            assert_eq!(l.hit(0, l.desktop(2).left + 1.0, 1.0), Some(Hit::Desktop(2)));
            assert_eq!(l.hit(0, l.desktop(4).left + 1.0, 1.0), Some(Hit::NewDesktop));
            let full = BarLayout { w, h, tail: Tail { desktops: Some(5), ..tail } };
            assert_eq!(full.spots(), 5); // no plus
            assert_eq!(full.hit(0, full.desktop(4).left + 1.0, 1.0), Some(Hit::Desktop(4)));
            assert_eq!(l.hit(0, w - 1.0, 1.0), Some(Hit::Corner));
        }
    }

    #[test]
    fn scrolling_goes_around() {
        assert_eq!(next_window(3, Some(2), 1), Some(0));
        assert_eq!(next_window(3, Some(0), -1), Some(2));
        assert_eq!(next_window(3, None, 1), Some(0));
        assert_eq!(next_window(3, None, -1), Some(2));
        assert_eq!(next_window(1, Some(0), 1), None);
        assert_eq!(next_window(0, None, 1), None);
        assert_eq!(next_window(0, None, -1), None);
    }

    #[test]
    fn top_bar_parts_never_overlap() {
        for w in [2560.0, 1280.0, 800.0] {
            let l = TopLayout { w, h: 26.0 };
            assert!(l.ticker().right <= l.drop().left && l.ticker().left >= 0.0);
            assert!(l.drop().right <= l.quick().left);
            assert!(l.quick().right <= l.bell().left && l.bell().right <= w);
            assert!(l.clock().right <= l.ticker().left && l.clock().right <= l.media().left);
            let mid = l.ticker().left + 5.0;
            assert_eq!(l.hit(true, true, 3, mid, 1.0), Some(Hit::Ticker));
            assert_eq!(l.hit(false, false, 0, mid, 1.0), None);
            assert_eq!(l.hit(false, true, 3, w / 2.0, 1.0), Some(Hit::Media));
            let m = l.meters(3);
            assert!(l.media().right <= m.left && l.ticker().right <= m.left);
            assert!(m.right <= l.drop().left);
        }
    }

    #[test]
    fn settings_parts_never_overlap() {
        for page in forms {
            let mut all = vec![more_rect()];
            all.extend(sliders(page).iter().flat_map(|&i| [slider_icon(i), slider_track(i)]));
            if page == Page::Look {
                all.extend([themes_rect(), font_rect(), reset_font_rect()]);
                all.extend((0..menus.len()).map(menu_rect));
                all.extend((0..subpages.len()).map(more_page_rect));
            }
            all.extend(flips(page).iter().map(|&i| flip_rect(i)));
            all.extend((0..groups(page).len()).map(|g| heading_rect(page, g)));
            if page == Page::Options {
                all.push(check_rect());
            }
            if page == Page::Main {
                all.push(output_rect());
                all.extend((0..powers.len()).map(power_rect));
                all.extend((0..tools.len()).map(tool_rect));
            }
            let right = pad + set_w;
            let bottom = pad + panel_h(page);
            assert!(panel_h(page) <= page_h);
            for (i, a) in all.iter().enumerate() {
                assert!(a.left >= pad && a.top >= pad && a.right <= right && a.bottom <= bottom);
                for b in &all[i + 1..] {
                    let apart = a.right <= b.left
                        || b.right <= a.left
                        || a.bottom <= b.top
                        || b.bottom <= a.top;
                    assert!(apart, "{a:?} {b:?}");
                }
            }
        }
    }

    #[test]
    fn every_setting_is_on_one_page() {
        for i in 0..max_toggles {
            // the menu picker on Look took over this one
            if i == settings::START {
                continue;
            }
            assert_eq!(forms.iter().filter(|&&p| flips(p).contains(&i)).count(), 1);
        }
        for i in 0..max_sliders {
            assert_eq!(forms.iter().filter(|&&p| sliders(p).contains(&i)).count(), 1);
        }
    }

    #[test]
    fn media_card_parts_never_overlap() {
        let c = card_rect();
        let all = [art_rect(), media_button(0), media_button(1), media_button(2), seek_rect()];
        for (i, a) in all.iter().enumerate() {
            assert!(
                a.left >= c.left && a.top >= c.top && a.right <= c.right && a.bottom <= c.bottom,
                "{a:?}"
            );
            for b in &all[i + 1..] {
                let apart = a.right <= b.left
                    || b.right <= a.left
                    || a.bottom <= b.top
                    || b.bottom <= a.top;
                assert!(apart, "{a:?} {b:?}");
            }
        }
    }

    #[test]
    fn tray_box_holds_every_icon() {
        for n in [0, 1, 6, 7, 13, 30] {
            let (w, h) = box_size(n);
            let tip = box_tip(n);
            assert!(tip.right <= w - pad && tip.bottom <= h - pad);
            for i in 0..n {
                let c = box_cell(i);
                assert!(c.right <= w - pad && c.bottom <= tip.top + 4.0, "{i} of {n}");
            }
        }
    }

    #[test]
    fn drawer_holds_every_file() {
        for n in [0, 1, 4, 5, shelf::max_files] {
            let (w, h) = drawer_size(n);
            let tip = drawer_tip(n);
            assert!(tip.right <= w - pad && tip.bottom <= h - pad);
            for i in 0..n {
                let c = drawer_file(i);
                assert!(c.right <= w - pad && c.bottom <= tip.top + 4.0, "{i} of {n}");
            }
        }
    }

    #[test]
    fn pages_fit_the_panel() {
        let lists = [
            Page::Themes,
            Page::Fonts,
            Page::Wifi,
            Page::Bluetooth,
            Page::Sound,
            Page::Network,
            Page::System,
        ];
        for page in lists {
            let n = items_visible(page);
            assert!(n >= 5, "{page:?} {n}");
            assert!(item_rect(page, n - 1).bottom <= note_rect().top);
            assert!(item_rect(page, 0).top >= back_rect().bottom);
        }
        assert!(note_rect().bottom <= settings_size().1 - pad);
        assert!(back_rect().right <= more_rect().left);
    }

    #[test]
    fn pearl_rises_above_the_bar() {
        for h in [30.0, 34.0, 48.0] {
            let l = BarLayout { w: 2560.0, h, tail: Default::default() };
            let r = l.pearl() / 2.0;
            let (size, (cx, cy)) = pearl_window(&l);
            let above_bar = pearl_head - (cy - r);
            assert_eq!(above_bar, pearl_rise);
            assert!(cy + r <= size.1, "pearl is cut off at the bottom");
            assert!(cy - r - collar >= 1.0 && cx - r - collar >= 1.0, "collar is cut off");
            // the pearl is centred on the spot the bar reserves for it
            let spot = l.launcher();
            assert!((pearl_x + cx - (spot.left + spot.right) / 2.0).abs() < 0.01);
            assert!(pearl_x + size.0 <= l.win(0).left);
        }
    }
    #[test]
    fn notes_fit_their_windows() {
        assert!(toast_rect(max_toasts - 1).bottom <= toast_size().1 - pad + 0.01);
        assert!(row_rect(max_rows - 1).bottom <= panel_size().1 - pad);
        assert!(clear_rect().bottom <= row_rect(0).top);
    }
}
