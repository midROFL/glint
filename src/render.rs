use crate::anim;
use crate::apps::Icon;
use crate::ask;
use crate::calendar::{self, Spot};
use crate::color::{accent, accent_or, tint_icon, tinted};
use crate::commands;
use crate::desk::{
    art_rect, back_rect, box_cell, box_size, box_tip, card_rect, card_size, check_rect,
    chevron_rect, clear_rect, collar, drawer_file, drawer_size, drawer_tip, flip_rect, flips,
    font_rect, graph_rect, groups, heading_rect, item_rect, items_visible, max_rows, max_toasts,
    media_button, menu_now, menu_rect, menus, meter_w, more_page_rect, more_rect, note_rect,
    output_rect, panel_h, panel_size, pearl_head, pearl_window, pearl_x, power_rect, powers,
    reset_font_rect, row_button, row_rect, seek_rect, settings_size, slider_icon, slider_row,
    slider_track, sliders, subpages, themes_rect, toast_rect, toast_size, tool_rect, tools,
    BarLayout, Hit, TopLayout,
};
use crate::downloads::{self, Download, State};
use crate::feed::{Note, Snap};
use crate::guide;
use crate::leave;
use crate::links::{max_points, rate, Info, Meters, Page};
use crate::media::{self, Media};
use crate::mixer::Sound;
use crate::pins::{self, Pin};
use crate::popup::{self, Level};
use crate::settings::{self, slider_glyphs, slider_names, toggle_look};
use crate::shelf;
use crate::theme;
use crate::thumbs::{self, Thumbs};
use crate::tray::TrayIcon;
use crate::widgets::{Look, Time};
use crate::zoom;
use std::collections::HashMap;
use std::time::Instant;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Gdi::*;
use windows_numerics::{Matrix3x2, Vector2};

pub const pad: f32 = 14.0; // room for the shadow
pub const win_w: f32 = 352.0;
pub const win_h: f32 = 94.0;
pub const cols: usize = 7;
pub const clip_cols: usize = 3;
const cell_w: f32 = 48.0;
const cell_h: f32 = 46.0;
const grid_x: f32 = pad + 8.0;
const grid_y: f32 = pad + 42.0;
const corner_r: f32 = 11.0;
const icon_size: f32 = 34.0;
pub type Rc = D2D_RECT_F;

pub fn rc(x: f32, y: f32, w: f32, h: f32) -> Rc {
    Rc { left: x, top: y, right: x + w, bottom: y + h }
}

fn cell_width(clips: bool) -> f32 {
    if clips {
        cell_w * cols as f32 / clip_cols as f32
    } else {
        cell_w
    }
}

pub fn cell_rect(slot: usize, clips: bool) -> Rc {
    let w = cell_width(clips);
    rc(grid_x + slot as f32 * w, grid_y, w, cell_h)
}

fn search_rect() -> Rc {
    rc(pad + 8.0, pad + 8.0, win_w - 16.0, 30.0)
}

// the start menu: a list of apps with search under it, and places down the right
pub const start_w: f32 = 392.0;
pub const start_h: f32 = 444.0;
pub const start_rows: usize = 10;
const list_w: f32 = 236.0;
const line_h: f32 = 34.0;
// its colors, as 0xRRGGBB. Some(0x3070C0) would wash the whole menu in that blue
const start_tint: Option<u32> = None;
// behind the apps
const start_list: u32 = 0x000000;
const start_text: u32 = 0xFFFFFF;

fn list_rect() -> Rc {
    rc(pad + 8.0, pad + 8.0, list_w, 388.0)
}

pub fn start_row(slot: usize) -> Rc {
    rc(pad + 12.0, pad + 12.0 + slot as f32 * line_h, list_w - 8.0, line_h)
}

fn all_rect() -> Rc {
    rc(pad + 12.0, start_row(start_rows).top + 4.0, list_w - 8.0, 32.0)
}

fn start_search() -> Rc {
    rc(pad + 8.0, pad + 404.0, list_w, 30.0)
}

fn place_rect(i: usize) -> Rc {
    rc(pad + list_w + 16.0, pad + 12.0 + i as f32 * line_h, start_w - list_w - 24.0, 32.0)
}

fn shut_rect() -> Rc {
    rc(pad + list_w + 16.0, start_search().top, start_w - list_w - 58.0, 30.0)
}

fn shut_more() -> Rc {
    rc(pad + start_w - 38.0, start_search().top, 30.0, 30.0)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Side {
    Place(usize),
    Shut,
    More,
    All,
}

pub fn side_at(x: f32, y: f32) -> Option<Side> {
    if let Some(i) = (0..commands::places.len()).find(|&i| hit(&place_rect(i), x, y)) {
        return Some(Side::Place(i));
    }
    let spots = [(shut_rect(), Side::Shut), (shut_more(), Side::More), (all_rect(), Side::All)];
    spots.into_iter().find(|(r, _)| hit(r, x, y)).map(|(_, s)| s)
}

pub fn hit(r: &Rc, x: f32, y: f32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

pub enum Cell<'a> {
    // what to remember the picture by, the app's names for icon packs, and the picture
    Icon(&'a str, [&'a str; 2], Option<&'a Icon>),
    Glyph(&'a str),
    Emoji(&'a str),
    Text(&'a str),
}

pub struct View<'a> {
    pub query: &'a str,
    // visible ones only
    pub cells: Vec<Cell<'a>>,
    // showing recent copies, which are wider
    pub clips: bool,
    pub selected_slot: Option<usize>,
    pub glide: f32,
    pub status: &'a str,
    pub loading: bool,
    pub start: bool,
    // the start menu's names for the visible cells
    pub names: Vec<String>,
    // showing every app instead of the ones used most
    pub all: bool,
    pub side: Option<Side>,
}
pub struct BarView<'a> {
    pub snap: &'a Snap,
    pub pins: &'a [Pin],
    pub order: &'a [String],
    // the icon being dragged, drawn above the others
    pub held: Option<&'a str>,
    pub hover: Option<Hit>,
    pub slots: &'a HashMap<String, (f32, f32)>,
    // windows asking for attention, and since when
    pub calls: &'a HashMap<isize, Instant>,
    pub progress: &'a HashMap<isize, (u32, f32)>,
    pub sounds: &'a [Sound],
    // shown instead of the hovered icon's title
    pub say: Option<&'a str>,
    pub shelf: &'a [(String, Option<Icon>)],
    pub drawer_open: bool,
    // which desktop is showing
    pub desktop: usize,
    // bytes a second, down and up
    pub net: (f64, f64),
}

pub struct TopView<'a> {
    pub ticker: Option<&'a Note>,
    pub media: Option<&'a Media>,
    pub card_open: bool,
    pub beat: f32,
    // 0 to 1 while it grows into place.
    pub grow: f32,
    pub waiting: usize,
    pub quiet: bool,
    pub box_open: bool,
    pub hover: Option<Hit>,
    pub clock: &'a (String, String),
    pub notes: usize,
    pub panel_open: bool,
    pub downloads_open: bool,
    // how far along the downloads going now are, together
    pub downloading: Option<f32>,
    // a download finished that hasn't been looked at
    pub fresh: bool,
    pub settings_open: bool,
    pub meters: Option<Meters>,
}
pub struct PageView<'a> {
    pub page: Page,
    pub info: &'a Info,
    pub first: usize,
    pub hover: Option<Hit>,
}

pub struct Backdrop {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
}

impl Backdrop {
    // the part between two columns
    pub fn part(&self, x: u32, w: u32) -> Backdrop {
        let w = w.clamp(1, self.w);
        let x = x.min(self.w - w);
        let rows = self.px.chunks_exact(self.w as usize * 4);
        let cut = (x as usize * 4)..((x + w) as usize * 4);
        let px = rows.flat_map(|r| r[cut.clone()].to_vec()).collect();
        Backdrop { w, h: self.h, px }
    }

    pub fn blur(&mut self) {
        let (w, h, size) = (self.w as usize, self.h as usize, theme::blur());
        for _ in 0..3 {
            box_blur(&mut self.px, w, h, size, true);
            box_blur(&mut self.px, w, h, size, false);
        }
        // drop all color so the glass stays neutral
        for p in self.px.as_chunks_mut::<4>().0 {
            let gray = (p[0] as u32 * 11 + p[1] as u32 * 59 + p[2] as u32 * 30) / 100;
            p[..3].fill(gray as u8);
            p[3] = 255;
        }
    }
}

fn box_blur(px: &mut [u8], w: usize, h: usize, r: usize, horizontal: bool) {
    let (lines, len) = if horizontal { (h, w) } else { (w, h) };
    if len == 0 {
        return;
    }
    let at = |line: usize, i: usize| {
        if horizontal {
            (line * w + i) * 4
        } else {
            (i * w + line) * 4
        }
    };
    let mut src = vec![[0u32; 3]; len];
    for line in 0..lines {
        for (i, s) in src.iter_mut().enumerate() {
            let o = at(line, i);
            *s = [px[o] as u32, px[o + 1] as u32, px[o + 2] as u32];
        }
        let clamp = |i: isize| src[i.clamp(0, len as isize - 1) as usize];
        let n = (2 * r + 1) as u32;
        let mut sum = [0u32; 3];
        for i in -(r as isize)..=(r as isize) {
            let s = clamp(i);
            (0..3).for_each(|c| sum[c] += s[c]);
        }
        for i in 0..len {
            let o = at(line, i);
            let (add, sub) = (clamp(i as isize + r as isize + 1), clamp(i as isize - r as isize));
            for c in 0..3 {
                px[o + c] = (sum[c] / n) as u8;
                sum[c] = sum[c] + add[c] - sub[c];
            }
        }
    }
}

pub struct Surface {
    pub dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    pub w: i32,
    pub h: i32,
}

impl Surface {
    pub fn new(w: i32, h: i32) -> Result<Self> {
        unsafe {
            let mut bi = BITMAPINFO::default();
            bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            bi.bmiHeader.biWidth = w;
            bi.bmiHeader.biHeight = -h;
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            let dc = CreateCompatibleDC(None);
            let mut bits = std::ptr::null_mut();
            match CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
                Ok(bmp) => {
                    let old = SelectObject(dc, bmp.into());
                    Ok(Self { dc, bmp, old, bits: bits as *mut u8, w, h })
                }
                Err(e) => {
                    let _ = DeleteDC(dc);
                    Err(e)
                }
            }
        }
    }

    pub fn pixels(&self) -> &[u8] {
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts(self.bits, (self.w * self.h * 4) as usize)
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

pub struct Renderer {
    rt: ID2D1DCRenderTarget,
    search: IDWriteTextFormat,
    label: IDWriteTextFormat,
    status: IDWriteTextFormat,
    glyph: IDWriteTextFormat,
    title: IDWriteTextFormat,
    body: IDWriteTextFormat,
    label_left: IDWriteTextFormat,
    clock: IDWriteTextFormat,
    tiny: IDWriteTextFormat,
    big_glyph: IDWriteTextFormat,
    big: IDWriteTextFormat,
    day: IDWriteTextFormat,
    heading: IDWriteTextFormat,
    emoji: IDWriteTextFormat,
    icons: HashMap<String, ID2D1Bitmap>,
    // the theme's icon tint and pack, and the accent, the icons were made with
    look: ((u32, String), Option<u32>),
    // the theme's font the text styles were made with
    font: String,
    pub glow: f32,
}

// The theme's font, from a font file in the themes folder or one Windows has, as the
// family, where it was found, and the family and weight for bold text. Anything else
// gets the usual Segoe UI
fn font(
    dw: &IDWriteFactory,
) -> (HSTRING, Option<IDWriteFontCollection>, HSTRING, DWRITE_FONT_WEIGHT) {
    let usual =
        (h!("Segoe UI").clone(), None, h!("Segoe UI Semibold").clone(), DWRITE_FONT_WEIGHT_NORMAL);
    let want = HSTRING::from(theme::font());
    if want.is_empty() {
        return usual;
    }
    let has = |c: &IDWriteFontCollection| unsafe {
        let (mut i, mut found) = (0, BOOL(0));
        c.FindFamilyName(&want, &mut i, &mut found).is_ok() && found.as_bool()
    };
    let found = file_fonts(dw).filter(has).map(Some);
    match found.or_else(|| windows_fonts(dw).filter(has).map(|_| None)) {
        Some(mine) => (want.clone(), mine, want, DWRITE_FONT_WEIGHT_SEMI_BOLD),
        None => usual,
    }
}

// the font files dropped in the themes folder
fn file_fonts(dw: &IDWriteFactory) -> Option<IDWriteFontCollection> {
    unsafe {
        let set = dw.cast::<IDWriteFactory5>().ok()?;
        let b = set.CreateFontSetBuilder().ok()?;
        for f in theme::font_files() {
            if let Ok(file) = dw.CreateFontFileReference(&HSTRING::from(f.as_path()), None) {
                let _ = b.AddFontFile(&file);
            }
        }
        set.CreateFontCollectionFromFontSet(&b.CreateFontSet().ok()?).ok()?.cast().ok()
    }
}

fn windows_fonts(dw: &IDWriteFactory) -> Option<IDWriteFontCollection> {
    let mut c = None;
    unsafe { dw.GetSystemFontCollection(&mut c, false).ok().and(c) }
}

// the names of every font to pick from, sorted, the dropped in ones too
pub fn families() -> Vec<String> {
    let Ok(dw) = (unsafe { DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED) })
    else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for c in [windows_fonts(&dw), file_fonts(&dw)].into_iter().flatten() {
        for i in 0..unsafe { c.GetFontFamilyCount() } {
            let name = unsafe { c.GetFontFamily(i).and_then(|f| f.GetFamilyNames()) };
            if let Ok(n) = name {
                out.extend(english(&n));
            }
        }
    }
    // the @ ones are the same fonts turned sideways for vertical writing
    out.retain(|n| !n.starts_with('@'));
    out.sort_by_key(|n| n.to_lowercase());
    out.dedup();
    out
}

// a font's name in English when it has one, or else its first
fn english(names: &IDWriteLocalizedStrings) -> Option<String> {
    unsafe {
        let (mut i, mut found) = (0, BOOL(0));
        let _ = names.FindLocaleName(w!("en-us"), &mut i, &mut found);
        if !found.as_bool() {
            i = 0;
        }
        let n = names.GetStringLength(i).ok()? as usize;
        let mut b = vec![0u16; n + 1];
        names.GetString(i, &mut b).ok()?;
        Some(String::from_utf16_lossy(&b[..n]))
    }
}

fn dark() -> [(f32, u32, f32); 2] {
    let k = theme::strength();
    let (top, bottom) = theme::style().panel;
    [(0.0, top, 0.46 * k), (1.0, bottom, (0.56 * k).min(1.0))]
}

// the wallpaper's color laid over the gray glass. Dark enough for white text
fn wash() -> Option<[(f32, u32, f32); 2]> {
    let k = theme::style().wash as f32 / 100.0;
    (k > 0.0).then_some([(0.0, accent(0.42)?, 0.42 * k), (1.0, accent(0.30)?, 0.36 * k)])
}

// pulses for a while, then stays lit
pub const call_pulse: f32 = 8.0;

fn call_light(since: Instant) -> f32 {
    let t = since.elapsed().as_secs_f32();
    if t > call_pulse || !anim::enabled() {
        return 0.8;
    }
    0.6 - 0.4 * (t * 4.0).cos()
}

fn col(rgb: u32, a: f32) -> D2D1_COLOR_F {
    let rgb = theme::recolor(rgb);
    D2D1_COLOR_F {
        r: ((rgb >> 16) & 255) as f32 / 255.0,
        g: ((rgb >> 8) & 255) as f32 / 255.0,
        b: (rgb & 255) as f32 / 255.0,
        a,
    }
}

fn rr(r: Rc, radius: f32) -> D2D1_ROUNDED_RECT {
    let radius = radius * theme::roundness();
    D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius }
}

pub fn inset(r: Rc, d: f32) -> Rc {
    Rc { left: r.left + d, top: r.top + d, right: r.right - d, bottom: r.bottom - d }
}

fn shift(r: Rc, dx: f32, dy: f32) -> Rc {
    Rc { left: r.left + dx, top: r.top + dy, right: r.right + dx, bottom: r.bottom + dy }
}

impl Renderer {
    pub fn new() -> Result<Self> {
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                ..Default::default()
            };
            let rt = factory.CreateDCRenderTarget(&props)?;
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let (family, mine, strong_name, weight) = font(&dw);
            let make_in = |font: PCWSTR,
                           mine: Option<&IDWriteFontCollection>,
                           weight,
                           size: f32,
                           align|
             -> Result<IDWriteTextFormat> {
                let f = dw.CreateTextFormat(
                    font,
                    mine,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!("en-us"),
                )?;
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                f.SetTextAlignment(align)?;
                let trim = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    ..Default::default()
                };
                let sign = dw.CreateEllipsisTrimmingSign(&f)?;
                f.SetTrimming(&trim, &sign)?;
                Ok(f)
            };
            let make =
                |font, size, align| make_in(font, None, DWRITE_FONT_WEIGHT_NORMAL, size, align);
            let ui = PCWSTR(family.as_ptr());
            let text =
                |size, align| make_in(ui, mine.as_ref(), DWRITE_FONT_WEIGHT_NORMAL, size, align);
            let strong = |size| {
                let at = DWRITE_TEXT_ALIGNMENT_LEADING;
                make_in(PCWSTR(strong_name.as_ptr()), mine.as_ref(), weight, size, at)
            };
            let body = text(11.0, DWRITE_TEXT_ALIGNMENT_LEADING)?;
            body.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            body.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
            Ok(Self {
                rt,
                body,
                clock: text(12.0, DWRITE_TEXT_ALIGNMENT_LEADING)?,
                label_left: text(11.5, DWRITE_TEXT_ALIGNMENT_LEADING)?,
                title: strong(12.0)?,
                search: text(13.0, DWRITE_TEXT_ALIGNMENT_LEADING)?,
                label: text(12.0, DWRITE_TEXT_ALIGNMENT_CENTER)?,
                status: text(11.0, DWRITE_TEXT_ALIGNMENT_TRAILING)?,
                glyph: make(w!("Segoe MDL2 Assets"), 12.0, DWRITE_TEXT_ALIGNMENT_CENTER)?,
                big_glyph: make(w!("Segoe MDL2 Assets"), 22.0, DWRITE_TEXT_ALIGNMENT_CENTER)?,
                heading: strong(18.0)?,
                day: text(10.0, DWRITE_TEXT_ALIGNMENT_CENTER)?,
                big: text(17.0, DWRITE_TEXT_ALIGNMENT_CENTER)?,
                emoji: make(w!("Segoe UI Emoji"), 24.0, DWRITE_TEXT_ALIGNMENT_CENTER)?,
                tiny: make(w!("Segoe MDL2 Assets"), 8.0, DWRITE_TEXT_ALIGNMENT_CENTER)?,
                icons: HashMap::new(),
                look: (theme::icon_look(), accent(0.5)),
                font: theme::font(),
                glow: 1.0,
            })
        }
    }

    // files only show up while searching, so their pictures aren't worth keeping
    pub fn forget_files(&mut self) {
        self.icons.retain(|k, _| !k.contains(":\\"));
    }

    fn solid(&self, rgb: u32, a: f32) -> Result<ID2D1SolidColorBrush> {
        unsafe { self.rt.CreateSolidColorBrush(&col(rgb, a), None) }
    }

    // vertical gradient; stops are (position, rgb, alpha)
    fn grad(
        &self,
        y0: f32,
        y1: f32,
        stops: &[(f32, u32, f32)],
    ) -> Result<ID2D1LinearGradientBrush> {
        let stops: Vec<_> = stops
            .iter()
            .map(|s| D2D1_GRADIENT_STOP { position: s.0, color: col(s.1, s.2) })
            .collect();
        unsafe {
            let c = self.rt.CreateGradientStopCollection(
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )?;
            let p = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { X: 0.0, Y: y0 },
                endPoint: Vector2 { X: 0.0, Y: y1 },
            };
            self.rt.CreateLinearGradientBrush(&p, None, &c)
        }
    }

    fn fill_grad(&self, r: Rc, radius: f32, stops: &[(f32, u32, f32)]) -> Result<()> {
        let b = self.grad(r.top, r.bottom, stops)?;
        unsafe { self.rt.FillRoundedRectangle(&rr(r, radius), &b) };
        Ok(())
    }

    fn stroke(&self, r: Rc, radius: f32, rgb: u32, a: f32) -> Result<()> {
        let b = self.solid(rgb, a)?;
        unsafe { self.rt.DrawRoundedRectangle(&rr(inset(r, 0.5), radius), &b, 1.0, None) };
        Ok(())
    }

    fn text(&self, s: &str, f: &IDWriteTextFormat, r: Rc, rgb: u32, a: f32) -> Result<()> {
        let t: Vec<u16> = s.encode_utf16().collect();
        let b = self.solid(rgb, a)?;
        unsafe {
            self.rt.DrawText(
                &t,
                f,
                &r,
                &b,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            )
        };
        Ok(())
    }

    fn emoji(&self, s: &str, r: Rc) -> Result<()> {
        let t: Vec<u16> = s.encode_utf16().collect();
        let b = self.solid(0xFFFFFF, 1.0)?;
        let options = D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT;
        unsafe {
            self.rt.DrawText(&t, &self.emoji, &r, &b, options, DWRITE_MEASURING_MODE_NATURAL)
        };
        Ok(())
    }

    fn bitmap(&self, w: u32, h: u32, px: &[u8], alpha: D2D1_ALPHA_MODE) -> Result<ID2D1Bitmap> {
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: alpha },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        unsafe {
            self.rt.CreateBitmap(
                D2D_SIZE_U { width: w, height: h },
                Some(px.as_ptr() as *const _),
                w * 4,
                &props,
            )
        }
    }

    pub fn draw(
        &mut self,
        s: &Surface,
        scale: f32,
        back: Option<&Backdrop>,
        v: &View,
    ) -> Result<()> {
        self.frame(s, scale, |r| r.paint(back, v))
    }

    fn frame(
        &mut self,
        s: &Surface,
        scale: f32,
        paint: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        unsafe {
            let look = (theme::icon_look(), accent(0.5));
            if look != self.look {
                self.icons.clear();
                self.look = look;
            }
            if theme::font() != self.font {
                let glow = self.glow;
                *self = Self::new()?;
                self.glow = glow;
            }
            let bounds = RECT { left: 0, top: 0, right: s.w, bottom: s.h };
            self.rt.BindDC(s.dc, &bounds)?;
            self.rt.SetDpi(96.0 * scale, 96.0 * scale);
            self.rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            self.rt.BeginDraw();
            self.rt.Clear(Some(&col(0, 0.0)));
            let painted = paint(self);
            let ended = self.rt.EndDraw(None, None);
            if ended.is_err() {
                self.icons.clear();
            }
            painted.and(ended)
        }
    }
    // the neutral frosted panel everything sits on. `full` is the size the backdrop covers
    fn glass(
        &self,
        panel: Rc,
        radius: f32,
        back: Option<&Backdrop>,
        full: (f32, f32),
    ) -> Result<()> {
        for i in 1..=10 {
            let d = i as f32;
            let b = self.solid(0x000000, 0.032 * (1.0 - d / 12.0))?;
            unsafe {
                self.rt.FillRoundedRectangle(&rr(shift(inset(panel, -d), 0.0, 2.0), radius + d), &b)
            };
        }
        self.frost(panel, radius, back, full)?;
        let style = theme::style();
        if style.streaks > 0 {
            self.streaks(panel, radius, style.streaks as f32 / 100.0)?;
        }
        let g = style.gloss as f32 / 100.0;
        let gloss =
            Rc { bottom: panel.top + (panel.bottom - panel.top) * 0.42, ..inset(panel, 1.0) };
        self.fill_grad(
            gloss,
            radius - 1.0,
            &[(0.0, 0xFFFFFF, 0.22 * g), (1.0, 0xFFFFFF, 0.02 * g)],
        )?;
        self.stroke(inset(panel, 1.0), radius - 1.0, 0xFFFFFF, 0.28 * g.max(0.3))?;
        self.stroke(panel, radius, 0x000000, 0.60)?;
        self.neon(panel, radius, 1.0)
    }

    // brushed metal: fine lines of light across the panel, kept inside its corners
    fn streaks(&self, panel: Rc, radius: f32, k: f32) -> Result<()> {
        let r = radius * theme::roundness();
        let b = self.solid(0xFFFFFF, 1.0)?;
        // the same lines every time, or they'd crawl whenever something redraws
        let mut n: u32 = 7;
        let mut y = panel.top + 1.0;
        while y < panel.bottom - 1.0 {
            let dy = (panel.top + r - y).max(y - (panel.bottom - r)).max(0.0);
            let x = r - (r * r - dy * dy).max(0.0).sqrt();
            n = n.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let a = ((n >> 16) & 255) as f32 / 255.0;
            let line = Rc { left: panel.left + x, top: y, right: panel.right - x, bottom: y + 1.0 };
            unsafe {
                b.SetOpacity(k * (0.015 + 0.09 * a * a));
                self.rt.FillRectangle(&line, &b);
            }
            y += 1.5;
        }
        Ok(())
    }

    // the glowing edge some styles have, fading out from the shape
    fn neon(&self, shape: Rc, radius: f32, k: f32) -> Result<()> {
        let style = theme::style();
        // themes without a color of their own glow in the wallpaper's
        let c = style.glow.or(style.lit).or_else(|| accent(0.7)).unwrap_or(0xFFFFFF);
        if style.neon == 0 {
            return Ok(());
        }
        let k = k * style.neon as f32 / 100.0;
        for i in 1..=5 {
            let d = i as f32;
            self.stroke(inset(shape, -d), radius + d, c, k * 0.22 * (1.0 - d / 6.0))?;
        }
        self.stroke(shape, radius, c, k * 0.95)
    }

    fn frost(
        &self,
        panel: Rc,
        radius: f32,
        back: Option<&Backdrop>,
        full: (f32, f32),
    ) -> Result<()> {
        if let Some(b) = back {
            let brush = self.back_brush(b, full, (0.0, 0.0))?;
            unsafe { self.rt.FillRoundedRectangle(&rr(panel, radius), &brush) };
        } else {
            let b = self.solid(0x6A6A6A, 1.0)?;
            unsafe { self.rt.FillRoundedRectangle(&rr(panel, radius), &b) };
        }
        self.fill_grad(panel, radius, &dark())?;
        match wash() {
            Some(w) => self.fill_grad(panel, radius, &w),
            None => Ok(()),
        }
    }

    fn back_brush(
        &self,
        b: &Backdrop,
        size: (f32, f32),
        at: (f32, f32),
    ) -> Result<ID2D1BitmapBrush> {
        let bmp = self.bitmap(b.w, b.h, &b.px, D2D1_ALPHA_MODE_IGNORE)?;
        unsafe {
            let brush = self.rt.CreateBitmapBrush(&bmp, None, None)?;
            brush.SetTransform(&Matrix3x2 {
                M11: size.0 / b.w as f32,
                M12: 0.0,
                M21: 0.0,
                M22: size.1 / b.h as f32,
                M31: at.0,
                M32: at.1,
            });
            brush.SetExtendModeX(D2D1_EXTEND_MODE_CLAMP);
            brush.SetExtendModeY(D2D1_EXTEND_MODE_CLAMP);
            Ok(brush)
        }
    }

    fn highlight(&self, tile: Rc, k: f32) -> Result<()> {
        // without much shine the color has to carry it, so it's laid on thicker
        let solid = 0.5 + 0.25 * (1.0 - theme::style().gloss as f32 / 100.0);
        if let (Some(a), Some(b)) = (accent(0.62), accent(0.46)) {
            self.fill_grad(tile, 6.0, &[(0.0, a, solid * k), (1.0, b, solid * k)])?;
        }
        // flat styles still need something to show what's lit
        let g = k * (theme::style().gloss as f32 / 100.0).max(0.3);
        self.fill_grad(
            tile,
            6.0,
            &[
                (0.0, 0xFFFFFF, 0.42 * g),
                (0.49, 0xFFFFFF, 0.20 * g),
                (0.51, 0xFFFFFF, 0.12 * g),
                (1.0, 0xFFFFFF, 0.26 * g),
            ],
        )?;
        self.stroke(inset(tile, 1.0), 5.0, 0xFFFFFF, 0.28 * g)?;
        self.stroke(tile, 6.0, 0x000000, 0.45 * k)?;
        self.neon(tile, 6.0, k.min(1.0))
    }

    fn hover_light(&self, tile: Rc, strength: f32) -> Result<()> {
        self.highlight(tile, strength * self.glow)
    }

    // made once and kept by its key, with the theme's own picture and tint
    fn icon_bitmap(&mut self, key: &str, app: [&str; 2], icon: &Icon) -> Result<ID2D1Bitmap> {
        if !self.icons.contains_key(key) {
            let own = theme::icon(app);
            let icon = own.as_ref().unwrap_or(icon);
            let mut px = icon.px.clone();
            let amount = theme::tint_amount();
            if amount > 0.0 {
                tint_icon(&mut px, amount);
            }
            let b = self.bitmap(icon.w, icon.h, &px, D2D1_ALPHA_MODE_PREMULTIPLIED)?;
            self.icons.insert(key.to_string(), b);
        }
        Ok(self.icons[key].clone())
    }

    fn draw_icon(
        &mut self,
        key: &str,
        app: [&str; 2],
        icon: Option<&Icon>,
        at: Rc,
        opacity: f32,
    ) -> Result<()> {
        let Some(icon) = icon else {
            return self.fill_grad(at, 5.0, &[(0.0, 0xFFFFFF, 0.5), (1.0, 0xFFFFFF, 0.15)]);
        };
        let b = self.icon_bitmap(key, app, icon)?;
        unsafe {
            self.rt.DrawBitmap(&b, Some(&at), opacity, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None)
        };
        Ok(())
    }

    // a colored light behind an icon
    fn lamp(&self, tile: Rc, rgb: u32, k: f32) -> Result<()> {
        self.fill_grad(tile, 6.0, &[(0.0, rgb, 0.30 * k), (1.0, rgb, 0.75 * k)])?;
        self.fill_grad(
            Rc { bottom: (tile.top + tile.bottom) / 2.0, ..tile },
            6.0,
            &[(0.0, 0xFFFFFF, 0.40 * k), (1.0, 0xFFFFFF, 0.10 * k)],
        )?;
        self.stroke(inset(tile, 1.0), 5.0, 0xFFFFFF, 0.28 * k)?;
        self.stroke(tile, 6.0, 0x000000, 0.45 * k)
    }

    fn progress_light(&self, tile: Rc, state: u32, value: f32) -> Result<()> {
        // indeterminate has no amount, so it's a faint full one
        let (rgb, part, k) = match state {
            1 => (accent_or(0.62, 0xFFFFFF), 1.0, 0.45),
            4 => (0xE0523F, value, 1.0),
            8 => (0xE6B422, value, 1.0),
            _ => (accent_or(0.62, 0xFFFFFF), value, 1.0),
        };
        self.fill_grad(tile, 6.0, &[(0.0, 0x000000, 0.35), (1.0, 0x000000, 0.20)])?;
        let full = Rc { right: tile.left + (tile.right - tile.left) * part, ..tile };
        unsafe { self.rt.PushAxisAlignedClip(&full, D2D1_ANTIALIAS_MODE_ALIASED) };
        let lit = self.lamp(tile, rgb, k);
        unsafe { self.rt.PopAxisAlignedClip() };
        lit
    }

    pub fn draw_bar(
        &mut self,
        s: &Surface,
        scale: f32,
        back: Option<&Backdrop>,
        l: &BarLayout,
        v: &BarView,
    ) -> Result<()> {
        self.icons.retain(|k, _| !k.starts_with("win-") || v.snap.wins.iter().any(|w| &w.key == k));
        self.icons.retain(|k, _| !k.starts_with("pin-") || v.pins.iter().any(|p| &p.key == k));
        self.frame(s, scale, |r| {
            let bar = rc(0.0, 0.0, l.w, l.h);
            r.frost(bar, 0.0, back, (l.w, l.h))?;
            r.fill_grad(
                Rc { bottom: l.h * 0.45, ..bar },
                0.0,
                &[(0.0, 0xFFFFFF, 0.20), (1.0, 0xFFFFFF, 0.03)],
            )?;
            r.fill_grad(
                Rc { bottom: 1.0, ..bar },
                0.0,
                &[(0.0, 0x000000, 0.6), (1.0, 0x000000, 0.6)],
            )?;
            r.fill_grad(
                rc(0.0, 1.0, l.w, 1.0),
                0.0,
                &[(0.0, 0xFFFFFF, 0.28), (1.0, 0xFFFFFF, 0.28)],
            )?;
            let square = |c: Rc| {
                let n = l.h - 4.0;
                rc((c.left + c.right - n) / 2.0, 2.5, n, n)
            };

            let items = pins::items(v.snap, v.pins, v.order);
            let mut drawn: Vec<_> = items.iter().take(l.max_wins()).enumerate().collect();
            drawn.sort_by_key(|(_, item)| v.held == Some(item.id()));
            for (i, item) in drawn {
                let (x, pop) = v.slots.get(item.id()).copied().unwrap_or((l.win(i).left, 1.0));
                let c = rc(x, 0.0, l.cell(), l.h);
                let running = !item.wins.is_empty();
                let active = item.wins.iter().any(|w| w.hwnd == v.snap.active);
                let minimized = item.wins.iter().all(|w| w.minimized);
                let step = item.wins.iter().find_map(|w| v.progress.get(&w.hwnd));
                if let Some(&(state, value)) = step {
                    r.progress_light(square(c), state, value)?;
                }
                let call = item.wins.iter().filter_map(|w| v.calls.get(&w.hwnd)).max();
                if let Some(&since) = call {
                    r.lamp(square(c), 0xFFA931, call_light(since))?;
                }
                if active || v.hover == Some(Hit::Win(i)) {
                    r.highlight(square(c), if active { 1.0 } else { 0.45 * r.glow })?;
                }
                let swell = if v.hover == Some(Hit::Win(i)) { 1.0 + 0.14 * r.glow } else { 1.0 };
                let n = (l.h - 14.0).clamp(14.0, 28.0) * swell * (0.4 + 0.6 * pop);
                let cx = (c.left + c.right) / 2.0;
                let at = rc(cx - n / 2.0, (l.h - n) / 2.0 - 1.0, n, n);
                // closed pins are faintest, but wake up under the pointer
                let fade = match (running, minimized) {
                    (false, _) if v.hover == Some(Hit::Win(i)) => 0.38 + 0.40 * r.glow,
                    (false, _) => 0.38,
                    (true, true) => 0.68,
                    (true, false) => 1.0,
                };
                // tinted icons have no color left to stand out with, so fade them less
                let fade = 1.0 - (1.0 - fade) * (1.0 - 0.5 * theme::tint_amount());
                let (key, app, icon) = item.picture();
                r.draw_icon(key, app, icon, at, fade * pop)?;
                let heard = |s: &&Sound| item.wins.iter().any(|w| s.is_from(w));
                let loud = v.sounds.iter().filter(|s| s.playing || s.muted).find(heard);
                if let Some(s) = loud {
                    let glyph = if s.muted { "\u{E74F}" } else { "\u{E767}" };
                    let spot = rc(c.right - 15.0, 2.5, 13.0, 13.0);
                    r.fill_grad(spot, 6.5, &[(0.0, 0x000000, 0.65), (1.0, 0x000000, 0.65)])?;
                    r.text(glyph, &r.tiny, spot, 0xFFFFFF, pop)?;
                }

                // Underneath: a line for the app in use, dots for running apps (one per
                // window, up to three; dim when all are minimized), nothing when closed.
                let y = l.h - 5.5;
                if active {
                    let b = r.solid(accent_or(0.86, 0xFFFFFF), 0.95)?;
                    unsafe { r.rt.FillRoundedRectangle(&rr(rc(cx - 7.0, y, 14.0, 2.0), 1.0), &b) };
                } else if running {
                    let b = r.solid(0xFFFFFF, if minimized { 0.38 } else { 0.85 })?;
                    let dots = item.wins.len().min(3);
                    for k in 0..dots {
                        let x = cx + (k as f32 - (dots as f32 - 1.0) / 2.0) * 5.0;
                        unsafe {
                            r.rt.FillRoundedRectangle(
                                &rr(rc(x - 1.25, y - 0.25, 2.5, 2.5), 1.25),
                                &b,
                            )
                        };
                    }
                }
            }
            r.bar_tail(l, v)?;
            let said = match v.hover {
                Some(Hit::Win(i)) => {
                    items.get(i).map(|item| v.say.map_or_else(|| item.title(), str::to_string))
                }
                Some(Hit::Drawer) => Some(match v.shelf.len() {
                    0 => "File drawer, drop files here to keep them handy".into(),
                    1 => "File drawer, 1 file".into(),
                    n => format!("File drawer, {n} files"),
                }),
                Some(Hit::Desktop(i)) => Some(format!("Desktop {}", i + 1)),
                Some(Hit::NewDesktop) => Some("New desktop".into()),
                Some(Hit::Corner) => Some("Show desktop".into()),
                _ => None,
            };
            if let Some(text) = said {
                let x = l.win(items.len().min(l.max_wins())).left + 8.0;
                let room = l.drawer().left - 10.0 - x;
                if room > 60.0 {
                    r.text(&text, &r.search, rc(x, 0.0, room, l.h), 0xFFFFFF, 0.85)?;
                }
            }
            Ok(())
        })
    }

    // the drawer button, the desktops, the network speed and the show desktop corner
    fn bar_tail(&mut self, l: &BarLayout, v: &BarView) -> Result<()> {
        let square = |c: Rc| {
            let n = (c.right - c.left).min(l.h) - 4.0;
            rc((c.left + c.right - n) / 2.0, (l.h - n) / 2.0, n, n)
        };
        if l.tail.drawer {
            let c = l.drawer();
            let over = v.hover == Some(Hit::Drawer);
            if over || v.drawer_open {
                self.highlight(square(c), 0.45 * self.glow)?;
            }
            let a = if over || v.drawer_open { 0.95 } else { 0.7 };
            self.text("\u{E7B8}", &self.glyph, c, 0xFFFFFF, a)?;
        }
        if l.tail.desktops.is_some() {
            let n = l.dots();
            for i in 0..l.spots() {
                let c = l.desktop(i);
                let over = matches!(v.hover, Some(Hit::Desktop(k)) if k == i)
                    || (i == n && v.hover == Some(Hit::NewDesktop));
                let (cx, cy) = ((c.left + c.right) / 2.0, l.h / 2.0);
                if i == n {
                    let a = if over { 0.95 } else { 0.5 };
                    self.text("\u{E710}", &self.tiny, c, 0xFFFFFF, a)?;
                } else if i == v.desktop {
                    let b = self.solid(accent_or(0.86, 0xFFFFFF), 0.95)?;
                    unsafe {
                        self.rt.FillRoundedRectangle(&rr(rc(cx - 4.0, cy - 3.0, 8.0, 6.0), 3.0), &b)
                    };
                } else {
                    let b = self.solid(0xFFFFFF, if over { 0.85 } else { 0.45 })?;
                    unsafe {
                        self.rt.FillRoundedRectangle(&rr(rc(cx - 2.5, cy - 2.5, 5.0, 5.0), 2.5), &b)
                    };
                }
            }
        }
        if l.tail.net {
            let c = l.net();
            let speed = |b: f64| format!("{}/s", downloads::size(b));
            let half = l.h / 2.0;
            let (down, up) = (
                rc(c.left, 1.0, c.right - c.left - 6.0, half - 1.0),
                rc(c.left, half - 1.0, c.right - c.left - 6.0, half - 1.0),
            );
            self.text(&format!("\u{2193} {}", speed(v.net.0)), &self.status, down, 0xFFFFFF, 0.8)?;
            self.text(&format!("\u{2191} {}", speed(v.net.1)), &self.status, up, 0xFFFFFF, 0.6)?;
        }
        if l.tail.corner {
            let c = l.corner();
            let k = if v.hover == Some(Hit::Corner) { 0.35 * self.glow + 0.1 } else { 0.0 };
            if k > 0.0 {
                self.fill_grad(c, 0.0, &[(0.0, 0xFFFFFF, k), (1.0, 0xFFFFFF, k * 0.6)])?;
            }
            // a thin line, so it's findable
            let line = rc(c.left, l.h * 0.25, 1.0, l.h * 0.5);
            self.fill_grad(line, 0.0, &[(0.0, 0xFFFFFF, 0.3), (1.0, 0xFFFFFF, 0.3)])?;
        }
        Ok(())
    }

    pub fn draw_top(
        &mut self,
        s: &Surface,
        scale: f32,
        back: Option<&Backdrop>,
        l: &TopLayout,
        v: &TopView,
    ) -> Result<()> {
        self.frame(s, scale, |r| {
            r.top_glass(l, back)?;
            let tile = |c: Rc| Rc {
                left: c.left + 1.5,
                top: c.top + 2.0,
                right: c.right - 1.5,
                bottom: c.bottom - 3.0,
            };

            if let (Some(m), None) = (v.media, v.ticker) {
                r.media_pill(l, m, v)?;
            }
            if let Some(n) = v.ticker {
                let e = 1.0 - (1.0 - v.grow).powi(3);
                let full = l.ticker();
                let (mid, half) = (
                    (full.left + full.right) / 2.0,
                    (full.right - full.left) / 2.0 * (0.35 + 0.65 * e),
                );
                let pill = Rc { left: mid - half, right: mid + half, top: 2.0, bottom: l.h - 3.0 };
                let round = (pill.bottom - pill.top) / 2.0;
                r.fill_grad(pill, round, &[(0.0, 0x000000, 0.50 * e), (1.0, 0x000000, 0.30 * e)])?;
                let shine = if v.hover == Some(Hit::Ticker) { 0.34 } else { 0.16 };
                r.fill_grad(
                    Rc { bottom: pill.top + round, ..pill },
                    round / 2.0,
                    &[(0.0, 0xFFFFFF, shine * e), (1.0, 0xFFFFFF, 0.02)],
                )?;
                r.stroke(pill, round, accent_or(0.75, 0xFFFFFF), 0.65 * e)?;
                let mut app = n.app.clone();
                if v.waiting > 1 {
                    app += &format!("  +{}", v.waiting - 1);
                }
                let split = pill.right - 120.0;
                let body = if n.body.is_empty() {
                    n.title.clone()
                } else {
                    format!("{}:  {}", n.title, n.body)
                };
                r.text(
                    "\u{EA8F}",
                    &r.glyph,
                    rc(pill.left + 4.0, pill.top, 22.0, round * 2.0),
                    0xFFFFFF,
                    e,
                )?;
                r.text(
                    &body,
                    &r.label_left,
                    Rc { left: pill.left + 28.0, right: split - 6.0, ..pill },
                    0xFFFFFF,
                    e,
                )?;
                r.text(
                    &app,
                    &r.status,
                    Rc { left: split, right: pill.right - 12.0, ..pill },
                    0xFFFFFF,
                    0.65 * e,
                )?;
            }

            for (c, h, on) in [
                (l.drop(), Hit::Drop, v.box_open),
                (l.downloads(), Hit::Downloads, v.downloads_open),
                (l.quick(), Hit::Quick, v.settings_open),
                (l.bell(), Hit::Bell, v.panel_open),
                (l.clock(), Hit::Clock, false),
            ] {
                if on || v.hover == Some(h) {
                    r.highlight(tile(c), if on { 1.0 } else { 0.6 * r.glow })?;
                }
            }
            let lift = |c: Rc| Rc { bottom: c.bottom - 1.0, ..c };
            if let Some(m) = v.meters {
                let mut shown =
                    vec![("\u{E950}".to_string(), m.cpu), ("\u{E964}".into(), m.memory)];
                if let Some((left, charging)) = m.battery {
                    // the battery glyphs come in tenths, the charging ones after the others
                    let first = if charging { 0xEBAB } else { 0xEBA0 };
                    let glyph = char::from_u32(first + (left * 10.0).round() as u32);
                    shown.push((glyph.map(String::from).unwrap_or_default(), left));
                }
                let c = l.meters(shown.len());
                if v.hover == Some(Hit::Meters) {
                    r.highlight(tile(c), 0.6 * r.glow)?;
                }
                for (k, (glyph, part)) in shown.iter().rev().enumerate() {
                    let x = c.right - (k + 1) as f32 * meter_w;
                    r.text(glyph, &r.glyph, lift(rc(x + 2.0, 0.0, 16.0, l.h)), 0xFFFFFF, 0.85)?;
                    let pct = format!("{:.0}%", part * 100.0);
                    let at = lift(rc(x + 19.0, 0.0, meter_w - 19.0, l.h));
                    r.text(&pct, &r.label_left, at, 0xFFFFFF, 0.85)?;
                }
            }
            r.text(
                if v.box_open { "\u{E70E}" } else { "\u{E70D}" },
                &r.glyph,
                lift(l.drop()),
                0xFFFFFF,
                0.85,
            )?;
            r.text("\u{E713}", &r.glyph, lift(l.quick()), 0xFFFFFF, 0.85)?;
            let d = lift(l.downloads());
            r.text("\u{E896}", &r.glyph, d, 0xFFFFFF, 0.85)?;
            if let Some(part) = v.downloading {
                let track = rc(d.left + 7.0, d.bottom - 5.0, d.right - d.left - 14.0, 2.0);
                r.fill_grad(track, 1.0, &[(0.0, 0xFFFFFF, 0.25), (1.0, 0xFFFFFF, 0.25)])?;
                let full = Rc { right: track.left + (track.right - track.left) * part, ..track };
                let light = accent_or(0.7, 0xFFFFFF);
                r.fill_grad(full, 1.0, &[(0.0, light, 1.0), (1.0, light, 1.0)])?;
            }
            if v.fresh {
                let dot = rc(d.right - 9.0, d.top + 6.0, 5.0, 5.0);
                let light = accent_or(0.7, 0xFFFFFF);
                r.fill_grad(dot, 2.5, &[(0.0, light, 1.0), (1.0, light, 1.0)])?;
            }
            // A moon replaces the bell while game mode keeps things quiet.
            let bell = if v.quiet { "\u{E708}" } else { "\u{EA8F}" };
            let b = lift(l.bell());
            if v.notes == 0 {
                r.text(bell, &r.glyph, b, 0xFFFFFF, 0.85)?;
            } else {
                r.text(bell, &r.glyph, Rc { right: b.right - 14.0, ..b }, 0xFFFFFF, 1.0)?;
                let n = if v.notes > 9 { "9+".to_string() } else { v.notes.to_string() };
                r.text(&n, &r.label, Rc { left: b.left + 18.0, ..b }, 0xFFFFFF, 1.0)?;
            }
            r.top_clock(l, v.clock)
        })
    }

    // the top bar on other monitors, just the time and date
    pub fn draw_top_simple(
        &mut self,
        s: &Surface,
        scale: f32,
        back: Option<&Backdrop>,
        l: &TopLayout,
        clock: &(String, String),
    ) -> Result<()> {
        self.frame(s, scale, |r| {
            r.top_glass(l, back)?;
            r.top_clock(l, clock)
        })
    }

    fn top_glass(&self, l: &TopLayout, back: Option<&Backdrop>) -> Result<()> {
        let bar = rc(0.0, 0.0, l.w, l.h);
        self.frost(bar, 0.0, back, (l.w, l.h))?;
        self.fill_grad(
            Rc { bottom: l.h * 0.45, ..bar },
            0.0,
            &[(0.0, 0xFFFFFF, 0.20), (1.0, 0xFFFFFF, 0.03)],
        )?;
        self.fill_grad(
            rc(0.0, l.h - 2.0, l.w, 1.0),
            0.0,
            &[(0.0, 0xFFFFFF, 0.18), (1.0, 0xFFFFFF, 0.18)],
        )?;
        self.fill_grad(
            rc(0.0, l.h - 1.0, l.w, 1.0),
            0.0,
            &[(0.0, 0x000000, 0.6), (1.0, 0x000000, 0.6)],
        )
    }

    fn top_clock(&self, l: &TopLayout, clock: &(String, String)) -> Result<()> {
        let c = l.clock();
        self.text(
            &format!("{}   {}", clock.0, clock.1),
            &self.clock,
            Rc { left: c.left + 10.0, bottom: c.bottom - 1.0, ..c },
            0xFFFFFF,
            0.95,
        )
    }
    // circular gradient lit from `origin`, given as an offset from the centre
    fn radial(
        &self,
        c: (f32, f32),
        r: f32,
        origin: (f32, f32),
        stops: &[(f32, u32, f32)],
    ) -> Result<ID2D1RadialGradientBrush> {
        let stops: Vec<_> = stops
            .iter()
            .map(|s| D2D1_GRADIENT_STOP { position: s.0, color: col(s.1, s.2) })
            .collect();
        unsafe {
            let g = self.rt.CreateGradientStopCollection(
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )?;
            let p = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                center: Vector2 { X: c.0, Y: c.1 },
                gradientOriginOffset: Vector2 { X: origin.0, Y: origin.1 },
                radiusX: r,
                radiusY: r,
            };
            self.rt.CreateRadialGradientBrush(&p, None, &g)
        }
    }

    pub fn draw_pearl(
        &mut self,
        s: &Surface,
        scale: f32,
        back: Option<&Backdrop>,
        l: &BarLayout,
        hover: f32,
    ) -> Result<()> {
        self.frame(s, scale, |p| {
            let (size, (x, y)) = pearl_window(l);
            let r = l.pearl() / 2.0;
            let e = |x: f32, y: f32, rx: f32, ry: f32| D2D1_ELLIPSE {
                point: Vector2 { X: x, Y: y },
                radiusX: rx,
                radiusY: ry,
            };
            unsafe {
                // Collar: the bar's own glass, continued up and around the pearl. The
                // fills line up with the bar's, so inside the bar it is seamless.
                let big = r + collar;
                let disc = e(x, y, big, big);
                let (top, end) = (pearl_head, pearl_head + l.h);
                match back {
                    Some(b) => {
                        let brush = p.back_brush(b, (l.w, l.h), (-pearl_x, top))?;
                        p.rt.FillEllipse(&disc, &brush);
                    }
                    None => p.rt.FillEllipse(&disc, &p.solid(0x6A6A6A, 1.0)?),
                }
                p.rt.FillEllipse(&disc, &p.grad(top, end, &dark())?);
                if let Some(w) = wash() {
                    p.rt.FillEllipse(&disc, &p.grad(top, end, &w)?);
                }
                let gloss = [
                    (0.0, 0xFFFFFF, 0.20),
                    (0.45, 0xFFFFFF, 0.03),
                    (0.451, 0xFFFFFF, 0.0),
                    (1.0, 0xFFFFFF, 0.0),
                ];
                p.rt.FillEllipse(&disc, &p.grad(top, end, &gloss)?);
                let clip = rc(0.0, 0.0, size.0, top + 1.5);
                p.rt.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                p.rt.DrawEllipse(
                    &e(x, y, big - 0.5, big - 0.5),
                    &p.solid(0x000000, 0.60)?,
                    1.0,
                    None,
                );
                p.rt.DrawEllipse(
                    &e(x, y, big - 1.5, big - 1.5),
                    &p.solid(0xFFFFFF, 0.28)?,
                    1.0,
                    None,
                );
                p.rt.PopAxisAlignedClip();
                // socket: a dark recess with light catching its lower lip
                if hover > 0.0 {
                    let a = 0.55 * hover;
                    let glow = p.radial(
                        (x, y),
                        big,
                        (0.0, 0.0),
                        &[(0.0, 0xFFFFFF, a), (r / big, 0xFFFFFF, a), (1.0, 0xFFFFFF, 0.0)],
                    )?;
                    p.rt.FillEllipse(&e(x, y, big - 1.0, big - 1.0), &glow);
                }
                p.rt.FillEllipse(&e(x, y, r + 1.5, r + 1.5), &p.solid(0x000000, 0.55)?);
                let lip = p.grad(
                    y - r,
                    y + r,
                    &[(0.0, 0xFFFFFF, 0.0), (0.55, 0xFFFFFF, 0.04), (1.0, 0xFFFFFF, 0.40)],
                )?;
                p.rt.DrawEllipse(&e(x, y, r + 1.8, r + 1.8), &lip, 1.0, None);
                let body = p.radial(
                    (x, y),
                    r * 1.05,
                    (-r * 0.28, -r * 0.36),
                    &[
                        (0.0, 0xFFFFFF, 1.0),
                        (0.35, tinted(0xF1F1F1, 0.55), 1.0),
                        (0.68, tinted(0xC9C9C9, 0.50), 1.0),
                        (0.90, tinted(0x8C8C8C, 0.55), 1.0),
                        (1.0, tinted(0x6A6A6A, 0.60), 1.0),
                    ],
                )?;
                p.rt.FillEllipse(&e(x, y, r, r), &body);
                let bounce = p.radial(
                    (x + r * 0.16, y + r * 0.62),
                    r * 0.62,
                    (0.0, 0.0),
                    &[(0.0, 0xFFFFFF, 0.60), (1.0, 0xFFFFFF, 0.0)],
                )?;
                p.rt.FillEllipse(&e(x, y, r - 0.5, r - 0.5), &bounce);
                let sheen = p.radial(
                    (x - r * 0.1, y - r * 0.1),
                    r * 0.95,
                    (0.0, 0.0),
                    &[
                        (0.0, 0xFFFFFF, 0.0),
                        (0.55, 0xFFFFFF, 0.0),
                        (0.72, 0xFFFFFF, 0.26),
                        (0.86, 0xFFFFFF, 0.0),
                        (1.0, 0xFFFFFF, 0.0),
                    ],
                )?;
                p.rt.FillEllipse(&e(x, y, r - 1.0, r - 1.0), &sheen);
                let top = p.grad(
                    y - r * 0.86,
                    y - r * 0.08,
                    &[(0.0, 0xFFFFFF, 0.95), (1.0, 0xFFFFFF, 0.0)],
                )?;
                p.rt.FillEllipse(&e(x - r * 0.06, y - r * 0.47, r * 0.60, r * 0.40), &top);
                let spark = p.radial(
                    (x - r * 0.34, y - r * 0.48),
                    r * 0.20,
                    (0.0, 0.0),
                    &[(0.0, 0xFFFFFF, 1.0), (1.0, 0xFFFFFF, 0.0)],
                )?;
                p.rt.FillEllipse(&e(x - r * 0.34, y - r * 0.48, r * 0.20, r * 0.20), &spark);
                if hover > 0.0 {
                    let glow = p.solid(0xFFFFFF, 0.22 * hover)?;
                    p.rt.FillEllipse(&e(x, y, r, r), &glow);
                }
                p.rt.DrawEllipse(&e(x, y, r - 1.0, r - 1.0), &p.solid(0xFFFFFF, 0.18)?, 1.0, None);
                p.rt.DrawEllipse(
                    &e(x, y, r - 0.25, r - 0.25),
                    &p.solid(0x1A1A1A, 0.38)?,
                    1.0,
                    None,
                );
            }
            Ok(())
        })
    }

    fn page_head(&self, page: Page, hover: Option<Hit>) -> Result<()> {
        let b = back_rect();
        let mut more = "In Windows";
        if page == Page::Main {
            more = "All settings";
            self.text(page.title(), &self.title, Rc { left: b.left + 8.0, ..b }, 0xFFFFFF, 1.0)?;
        } else {
            if hover == Some(Hit::Back) {
                self.hover_light(b, 0.6)?;
            }
            self.text("\u{E76B}", &self.glyph, Rc { right: b.left + 24.0, ..b }, 0xFFFFFF, 0.95)?;
            self.text(page.title(), &self.title, Rc { left: b.left + 26.0, ..b }, 0xFFFFFF, 1.0)?;
        }
        if hover == Some(Hit::More) {
            self.hover_light(more_rect(), 0.6)?;
        }
        self.text(more, &self.label, more_rect(), 0xFFFFFF, 0.85)
    }

    pub fn draw_settings(
        &mut self,
        s: &Surface,
        scale: f32,
        back: Option<&Backdrop>,
        page: Page,
        v: &settings::State,
        hover: Option<Hit>,
    ) -> Result<()> {
        self.frame(s, scale, |r| {
            let (w, h) = settings_size();
            r.glass(rc(pad, pad, w - pad * 2.0, panel_h(page)), corner_r, back, (w, h))?;
            r.page_head(page, hover)?;

            for &i in sliders(page) {
                if page != Page::Main {
                    let name = rc(pad + 14.0, slider_row(i) - 14.0, 200.0, 18.0);
                    r.text(slider_names[i], &r.label_left, name, 0xFFFFFF, 0.8)?;
                }
                let (icon, t) = (slider_icon(i), slider_track(i));
                let y = (t.top + t.bottom) / 2.0;
                let muted = i == settings::VOLUME && v.muted;
                if hover == Some(Hit::SliderIcon(i)) {
                    r.hover_light(icon, 0.6)?;
                }
                let glyph = if muted { "\u{E74F}" } else { slider_glyphs[i] };
                let Some(value) = v.sliders[i] else {
                    r.text(glyph, &r.glyph, icon, 0xFFFFFF, 0.35)?;
                    r.text(
                        &format!("{} not available", slider_names[i]),
                        &r.label,
                        t,
                        0xFFFFFF,
                        0.40,
                    )?;
                    continue;
                };
                let dim = if muted { 0.4 } else { 1.0 };
                r.text(glyph, &r.glyph, icon, 0xFFFFFF, 0.95)?;
                let groove = rc(t.left, y - 3.0, t.right - t.left, 6.0);
                r.fill_grad(groove, 3.0, &[(0.0, 0x000000, 0.62), (1.0, 0x000000, 0.34)])?;
                r.stroke(shift(groove, 0.0, 1.0), 3.0, 0xFFFFFF, 0.14)?;
                let x = t.left + 7.0 + (t.right - t.left - 14.0) * value;
                r.fill_grad(
                    rc(t.left, y - 3.0, x - t.left, 6.0),
                    3.0,
                    &[
                        (0.0, accent_or(0.80, 0xFFFFFF), 0.90 * dim),
                        (1.0, accent_or(0.60, 0xB8B8B8), 0.80 * dim),
                    ],
                )?;
                let e =
                    |d: f32| D2D1_ELLIPSE { point: Vector2 { X: x, Y: y }, radiusX: d, radiusY: d };
                let big = if hover == Some(Hit::Slider(i)) { 8.0 } else { 7.0 };
                let body = r.radial(
                    (x, y),
                    big,
                    (-2.0, -2.6),
                    &[
                        (0.0, 0xFFFFFF, 1.0),
                        (0.55, tinted(0xD6D6D6, 0.5), 1.0),
                        (1.0, tinted(0x7C7C7C, 0.55), 1.0),
                    ],
                )?;
                unsafe {
                    r.rt.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { X: x, Y: y + 1.0 },
                            radiusX: big + 0.5,
                            radiusY: big + 0.5,
                        },
                        &r.solid(0x000000, 0.35)?,
                    );
                    r.rt.FillEllipse(&e(big), &body);
                    r.rt.DrawEllipse(&e(big - 0.25), &r.solid(0x1A1A1A, 0.7)?, 1.0, None);
                }
                let shown = if i == settings::SCALE { zoom::from_slider(value) } else { value };
                let pct = format!("{}%", (shown * 100.0).round() as i32);
                let mut spot = rc(t.right + 4.0, t.top, 40.0, 32.0);
                if i == settings::VOLUME {
                    let more = output_rect();
                    if hover == Some(Hit::Goto(Page::Sound)) {
                        r.hover_light(more, 0.45)?;
                    }
                    spot.right = more.right - 10.0;
                    let arrow = Rc { left: more.right - 13.0, right: more.right, ..more };
                    r.text("\u{E76C}", &r.tiny, arrow, 0xFFFFFF, 0.7)?;
                }
                r.text(&pct, &r.label, spot, 0xFFFFFF, 0.85)?;
            }

            for (g, &(name, _)) in groups(page).iter().enumerate() {
                r.text(name, &r.label_left, heading_rect(page, g), 0xFFFFFF, 0.6)?;
            }
            if page == Page::Options {
                let c = check_rect();
                r.fill_grad(c, 6.0, &[(0.0, 0x000000, 0.26), (1.0, 0x000000, 0.16)])?;
                if hover == Some(Hit::CheckNow) {
                    r.hover_light(c, 0.45)?;
                }
                r.text("\u{E895}", &r.glyph, rc(c.left + 4.0, c.top, 26.0, 33.0), 0xFFFFFF, 0.9)?;
                let words = rc(c.left + 34.0, c.top, c.right - c.left - 40.0, 33.0);
                r.text("Check now", &r.clock, words, 0xFFFFFF, 0.9)?;
            }
            // the main page's switches have more room for their names
            let font = if page == Page::Main { &r.search } else { &r.clock };
            for &i in flips(page) {
                let (glyph, label) = toggle_look[i];
                let c = flip_rect(i);
                let on = v.toggles[i] == Some(true);
                r.fill_grad(c, 6.0, &[(0.0, 0x000000, 0.26), (1.0, 0x000000, 0.16)])?;
                if on {
                    r.highlight(c, 1.0)?;
                } else if hover == Some(Hit::Flip(i)) {
                    r.hover_light(c, 0.45)?;
                }
                let a = match v.toggles[i] {
                    None => 0.30,
                    Some(false) => 0.65,
                    Some(true) => 1.0,
                };
                r.text(glyph, &r.glyph, rc(c.left + 4.0, c.top, 26.0, 33.0), 0xFFFFFF, a)?;
                r.text(
                    label,
                    font,
                    rc(c.left + 34.0, c.top, c.right - c.left - 52.0, 33.0),
                    0xFFFFFF,
                    a,
                )?;
                let opens = [(settings::WIFI, Page::Wifi), (settings::BLUETOOTH, Page::Bluetooth)]
                    .iter()
                    .find(|o| o.0 == i)
                    .map(|o| o.1);
                if let Some(page) = opens {
                    let arrow = chevron_rect(i);
                    if hover == Some(Hit::Goto(page)) {
                        r.hover_light(inset(arrow, 2.0), 0.8)?;
                    }
                    r.text("\u{E76C}", &r.glyph, arrow, 0xFFFFFF, 0.9)?;
                }
                let lamp_x = c.right - if opens.is_some() { 36.0 } else { 12.0 };
                let lamp = D2D1_ELLIPSE {
                    point: Vector2 { X: lamp_x, Y: c.top + 16.5 },
                    radiusX: 3.0,
                    radiusY: 3.0,
                };
                unsafe {
                    let (rgb, la) =
                        if on { (accent_or(0.90, 0xFFFFFF), 1.0) } else { (0x000000, 0.45) };
                    r.rt.FillEllipse(&lamp, &r.solid(rgb, la)?);
                    r.rt.DrawEllipse(&lamp, &r.solid(0x000000, 0.5)?, 1.0, None);
                }
            }

            if page == Page::Look {
                let c = themes_rect();
                r.fill_grad(c, 6.0, &[(0.0, 0x000000, 0.26), (1.0, 0x000000, 0.16)])?;
                if hover == Some(Hit::Goto(Page::Themes)) {
                    r.hover_light(c, 0.6)?;
                }
                let part = |x: f32, w: f32| rc(c.left + x, c.top, w, 33.0);
                r.text("\u{E790}", &r.glyph, part(4.0, 26.0), 0xFFFFFF, 0.95)?;
                r.text("Themes", &r.search, part(32.0, c.right - c.left - 34.0), 0xFFFFFF, 0.95)?;

                let c = font_rect();
                r.fill_grad(c, 6.0, &[(0.0, 0x000000, 0.26), (1.0, 0x000000, 0.16)])?;
                if hover == Some(Hit::Goto(Page::Fonts)) {
                    r.hover_light(c, 0.6)?;
                }
                let part = |x: f32, w: f32| rc(c.left + x, c.top, w, 33.0);
                let name = Some(theme::font()).filter(|f| !f.is_empty());
                r.text("\u{E8D2}", &r.glyph, part(4.0, 26.0), 0xFFFFFF, 0.95)?;
                // the font in use stands in for the word Font, it's more use to see
                let shown = name.as_deref().unwrap_or("Segoe UI");
                r.text(shown, &r.search, part(32.0, c.right - c.left - 36.0), 0xFFFFFF, 0.95)?;
                // there's nothing to reset while it's the usual font
                let alpha = if name.is_some() { 1.0 } else { 0.4 };
                let c = reset_font_rect();
                r.fill_grad(c, 6.0, &[(0.0, 0x000000, 0.26), (1.0, 0x000000, 0.16)])?;
                if hover == Some(Hit::ResetFont) {
                    r.hover_light(c, 0.6)?;
                }
                r.text("Reset", &r.label, c, 0xFFFFFF, 0.95 * alpha)?;

                let now = menu_now();
                for (n, &(glyph, name)) in menus.iter().enumerate() {
                    let c = menu_rect(n);
                    r.fill_grad(c, 6.0, &[(0.0, 0x000000, 0.26), (1.0, 0x000000, 0.16)])?;
                    if n == now {
                        r.highlight(c, 1.0)?;
                    } else if hover == Some(Hit::Menu(n)) {
                        r.hover_light(c, 0.6)?;
                    }
                    let a = if n == now { 1.0 } else { 0.7 };
                    let part = |x: f32, w: f32| rc(c.left + x, c.top, w, 33.0);
                    r.text(glyph, &r.glyph, part(4.0, 26.0), 0xFFFFFF, a)?;
                    r.text(name, &r.search, part(32.0, c.right - c.left - 34.0), 0xFFFFFF, a)?;
                }
                for (n, page) in subpages.into_iter().enumerate() {
                    let c = more_page_rect(n);
                    r.fill_grad(c, 6.0, &[(0.0, 0x000000, 0.26), (1.0, 0x000000, 0.16)])?;
                    if hover == Some(Hit::Goto(page)) {
                        r.hover_light(c, 0.6)?;
                    }
                    let glyph = match page {
                        Page::Effects => "\u{E945}",
                        Page::Bar => "\u{E90E}",
                        _ => "\u{E7F4}",
                    };
                    let part = |x: f32, w: f32| rc(c.left + x, c.top, w, 33.0);
                    r.text(glyph, &r.glyph, part(4.0, 26.0), 0xFFFFFF, 0.95)?;
                    r.text(
                        page.title(),
                        &r.search,
                        part(32.0, c.right - c.left - 58.0),
                        0xFFFFFF,
                        0.95,
                    )?;
                    r.text(
                        "\u{E76C}",
                        &r.glyph,
                        part(c.right - c.left - 28.0, 26.0),
                        0xFFFFFF,
                        0.8,
                    )?;
                }
            }
            if page != Page::Main {
                return Ok(());
            }
            let looks = ["\u{E968}", "\u{E9D9}", "\u{E771}", "\u{E713}"];
            for (i, (page, glyph)) in tools.into_iter().zip(looks).enumerate() {
                let c = tool_rect(i);
                r.fill_grad(c, 6.0, &[(0.0, 0x000000, 0.26), (1.0, 0x000000, 0.16)])?;
                if hover == Some(Hit::Goto(page)) {
                    r.hover_light(c, 0.6)?;
                }
                r.text(glyph, &r.glyph, Rc { bottom: c.top + 27.0, ..c }, 0xFFFFFF, 0.95)?;
                r.text(page.title(), &r.label, Rc { top: c.top + 22.0, ..c }, 0xFFFFFF, 0.95)?;
            }

            for (i, label) in powers.iter().enumerate() {
                let c = power_rect(i);
                r.fill_grad(
                    c,
                    6.0,
                    &[
                        (0.0, 0xFFFFFF, 0.24),
                        (0.49, 0xFFFFFF, 0.12),
                        (0.51, 0x000000, 0.06),
                        (1.0, 0xFFFFFF, 0.10),
                    ],
                )?;
                if hover == Some(Hit::Power(i)) {
                    r.hover_light(c, 0.8)?;
                }
                r.stroke(c, 6.0, 0x000000, 0.45)?;
                r.text(label, &r.label, c, 0xFFFFFF, 0.95)?;
            }
            Ok(())
        })
    }

    pub fn draw_page(
        &mut self,
        s: &Surface,
        scale: f32,
        back: Option<&Backdrop>,
        v: &PageView,
    ) -> Result<()> {
        self.frame(s, scale, |r| {
            let (w, h) = settings_size();
            let panel = rc(pad, pad, w - pad * 2.0, panel_h(v.page));
            r.glass(panel, corner_r, back, (w, h))?;
            r.page_head(v.page, v.hover)?;
            if v.page == Page::Network {
                r.graph(v.info)?;
            }
            let n = items_visible(v.page);
            if v.info.items.is_empty() && v.info.note.is_empty() {
                r.text("Loading...", &r.label, panel, 0xFFFFFF, 0.7)?;
            }
            for (slot, (i, item)) in
                v.info.items.iter().enumerate().skip(v.first).take(n).enumerate()
            {
                let c = item_rect(v.page, slot);
                let hover = v.hover == Some(Hit::Item(i));
                r.fill_grad(c, 6.0, &[(0.0, 0x000000, 0.24), (1.0, 0x000000, 0.15)])?;
                if hover {
                    r.hover_light(c, 0.6)?;
                } else if item.on && v.page != Page::Network {
                    r.highlight(c, 0.85)?;
                }
                let mut x = c.left + 8.0;
                let line = if item.value.is_some() { Rc { bottom: c.top + 26.0, ..c } } else { c };
                if !item.glyph.is_empty() {
                    r.text(
                        item.glyph,
                        &r.glyph,
                        Rc { left: c.left + 4.0, right: c.left + 30.0, ..line },
                        0xFFFFFF,
                        0.95,
                    )?;
                    x = c.left + 34.0;
                }
                let detail = if hover { item.verb } else { &item.detail };
                // addresses get more room than names
                let split = if v.page == Page::Network { c.left + 92.0 } else { c.right - 118.0 };
                let (name, size) =
                    if v.page == Page::Network { (&r.label_left, 0.95) } else { (&r.search, 1.0) };
                r.text(&item.title, name, Rc { left: x, right: split, ..line }, 0xFFFFFF, size)?;
                let strong = if hover || item.on { 1.0 } else { 0.65 };
                r.text(
                    detail,
                    &r.status,
                    Rc { left: split + 4.0, right: c.right - 8.0, ..line },
                    0xFFFFFF,
                    strong,
                )?;
                if let Some(value) = item.value {
                    let g = rc(c.left + 34.0, c.bottom - 13.0, c.right - c.left - 44.0, 6.0);
                    r.fill_grad(g, 3.0, &[(0.0, 0x000000, 0.62), (1.0, 0x000000, 0.34)])?;
                    let fill = Rc { right: g.left + (g.right - g.left) * value, ..g };
                    r.fill_grad(
                        fill,
                        3.0,
                        &[
                            (0.0, accent_or(0.80, 0xFFFFFF), 0.9),
                            (1.0, accent_or(0.60, 0xB8B8B8), 0.8),
                        ],
                    )?;
                }
            }
            let total = v.info.items.len();
            if total > n && n > 0 {
                let (top, bottom) = (item_rect(v.page, 0).top, item_rect(v.page, n - 1).bottom);
                let len = ((bottom - top) * n as f32 / total as f32).max(16.0);
                let y = top + (bottom - top - len) * v.first as f32 / (total - n) as f32;
                r.fill_grad(
                    rc(w - pad - 6.0, y, 3.0, len),
                    1.5,
                    &[(0.0, 0xFFFFFF, 0.6), (1.0, 0xFFFFFF, 0.4)],
                )?;
            }
            r.text(&v.info.note, &r.label, note_rect(), 0xFFFFFF, 0.75)
        })
    }

    fn graph(&self, d: &Info) -> Result<()> {
        let g = graph_rect();
        let (down, up) = d.history.last().copied().unwrap_or((0.0, 0.0));
        let half = (g.right - g.left) / 2.0;
        let top = g.top - 42.0;
        for (k, glyph, value, word) in
            [(0.0, "\u{E896}", down, "Download"), (1.0, "\u{E898}", up, "Upload")]
        {
            let x = g.left + k * half;
            self.text(glyph, &self.glyph, rc(x, top, 24.0, 22.0), 0xFFFFFF, 0.95)?;
            let text = if d.history.is_empty() { "...".to_string() } else { rate(value) };
            self.text(&text, &self.title, rc(x + 26.0, top, 66.0, 22.0), 0xFFFFFF, 1.0)?;
            self.text(word, &self.label_left, rc(x + 88.0, top, half - 88.0, 22.0), 0xFFFFFF, 0.6)?;
        }
        self.text(
            &d.adapter,
            &self.label_left,
            rc(g.left + 4.0, top + 21.0, g.right - g.left - 8.0, 18.0),
            0xFFFFFF,
            0.7,
        )?;

        self.fill_grad(g, 6.0, &[(0.0, 0x000000, 0.42), (1.0, 0x000000, 0.24)])?;
        self.stroke(g, 6.0, 0x000000, 0.4)?;
        // at least 1 Mbps tall, so idle noise doesn't look like traffic
        let peak = d.history.iter().fold(1e6f32, |m, p| m.max(p.0).max(p.1));
        let step = (g.right - g.left - 8.0) / max_points as f32;
        let floor = g.bottom - 4.0;
        let tall = g.bottom - g.top - 10.0;
        let from = max_points - d.history.len().min(max_points);
        let body = self.grad(
            g.top,
            g.bottom,
            &[(0.0, accent_or(0.82, 0xFFFFFF), 0.95), (1.0, accent_or(0.55, 0xA0A0A0), 0.75)],
        )?;
        let line = self.solid(0xFFFFFF, 0.95)?;
        let mut last: Option<Vector2> = None;
        for (i, (down, up)) in d.history.iter().enumerate() {
            let x = g.left + 4.0 + (from + i) as f32 * step;
            let y = floor - tall * (down / peak);
            let p = Vector2 { X: x + step / 2.0, Y: floor - tall * (up / peak) };
            unsafe {
                self.rt.FillRectangle(
                    &Rc { left: x, top: y.min(floor - 0.5), right: x + step - 0.8, bottom: floor },
                    &body,
                );
                if let Some(q) = last {
                    self.rt.DrawLine(q, p, &line, 1.2, None);
                }
            }
            last = Some(p);
        }
        Ok(())
    }

    fn picture(&mut self, key: &str, icon: &Icon, at: Rc, radius: f32, opacity: f32) -> Result<()> {
        if !self.icons.contains_key(key) {
            // only ever one cover at a time
            self.icons.retain(|k, _| !k.starts_with("art-"));
            let b = self.bitmap(icon.w, icon.h, &icon.px, D2D1_ALPHA_MODE_PREMULTIPLIED)?;
            self.icons.insert(key.to_string(), b);
        }
        let (w, h) = (at.right - at.left, at.bottom - at.top);
        let k = (w / icon.w as f32).max(h / icon.h as f32);
        let m = Matrix3x2 {
            M11: k,
            M12: 0.0,
            M21: 0.0,
            M22: k,
            M31: at.left + (w - icon.w as f32 * k) / 2.0,
            M32: at.top + (h - icon.h as f32 * k) / 2.0,
        };
        unsafe {
            let brush = self.rt.CreateBitmapBrush(&self.icons[key], None, None)?;
            brush.SetTransform(&m);
            brush.SetOpacity(opacity);
            brush.SetExtendModeX(D2D1_EXTEND_MODE_CLAMP);
            brush.SetExtendModeY(D2D1_EXTEND_MODE_CLAMP);
            self.rt.FillRoundedRectangle(&rr(at, radius), &brush);
        }
        Ok(())
    }

    fn cover(&mut self, m: &Media, at: Rc, radius: f32, opacity: f32) -> Result<()> {
        match &m.art {
            Some(a) => self.picture(&m.key, a, at, radius, opacity),
            None => {
                let (a, b) = (accent_or(0.62, 0x909090), accent_or(0.34, 0x404040));
                self.fill_grad(at, radius, &[(0.0, a, opacity), (1.0, b, opacity)])?;
                self.text("\u{E8D6}", &self.glyph, at, 0xFFFFFF, 0.9 * opacity)
            }
        }
    }

    fn media_pill(&mut self, l: &TopLayout, m: &Media, v: &TopView) -> Result<()> {
        let c = l.media();
        let pill = Rc { top: 2.0, bottom: l.h - 3.0, ..c };
        let round = (pill.bottom - pill.top) / 2.0;
        self.fill_grad(pill, round, &[(0.0, 0x000000, 0.48), (1.0, 0x000000, 0.28)])?;
        let shine = if v.hover == Some(Hit::Media) || v.card_open { 0.32 } else { 0.14 };
        self.fill_grad(
            Rc { bottom: pill.top + round, ..pill },
            round / 2.0,
            &[(0.0, 0xFFFFFF, shine), (1.0, 0xFFFFFF, 0.02)],
        )?;
        self.stroke(pill, round, accent_or(0.70, 0xFFFFFF), 0.45)?;
        let n = round * 2.0 - 4.0;
        self.cover(m, rc(pill.left + 2.0, pill.top + 2.0, n, n), n / 2.0, 1.0)?;
        let words = if m.artist.is_empty() {
            m.title.clone()
        } else {
            format!("{}  \u{2013}  {}", m.title, m.artist)
        };
        let text = Rc { left: pill.left + n + 10.0, right: pill.right - 38.0, ..pill };
        self.text(&words, &self.label_left, text, 0xFFFFFF, if m.playing { 1.0 } else { 0.7 })?;
        if !m.playing {
            return self.text(
                "\u{E769}",
                &self.glyph,
                Rc { left: pill.right - 32.0, right: pill.right - 8.0, ..pill },
                0xFFFFFF,
                0.7,
            );
        }
        let b = self.solid(accent_or(0.84, 0xFFFFFF), 0.95)?;
        let loud = media::peak().sqrt().clamp(0.0, 1.0);
        for i in 0..4 {
            let sway = 0.55 + 0.45 * (v.beat * (5.0 + i as f32 * 1.7) + i as f32 * 2.1).sin();
            let h = 3.0 + (round * 2.0 - 9.0) * loud * sway;
            let x = pill.right - 30.0 + i as f32 * 5.0;
            let mid = (pill.top + pill.bottom) / 2.0;
            unsafe { self.rt.FillRoundedRectangle(&rr(rc(x, mid - h / 2.0, 3.0, h), 1.5), &b) };
        }
        Ok(())
    }

    pub fn draw_card(
        &mut self,
        s: &Surface,
        scale: f32,
        back: Option<&Backdrop>,
        m: &Media,
        grow: f32,
        hover: Option<Hit>,
    ) -> Result<()> {
        self.frame(s, scale, |r| {
            let e = 1.0 - (1.0 - grow).powi(3);
            let full = card_rect();
            let mid = (full.left + full.right) / 2.0;
            let half = (full.right - full.left) / 2.0 * (0.80 + 0.20 * e);
            let now = Rc {
                left: mid - half,
                right: mid + half,
                top: full.top,
                bottom: full.top + (full.bottom - full.top) * (0.25 + 0.75 * e),
            };
            r.glass(now, 13.0, back, card_size())?;
            let a = ((e - 0.45) / 0.55).clamp(0.0, 1.0); // contents fade in last
            if a <= 0.0 {
                return Ok(());
            }
            let art = art_rect();
            r.cover(m, art, 8.0, a)?;
            r.stroke(art, 8.0, 0x000000, 0.5 * a)?;
            let x = art.right + 12.0;
            let w = full.right - 12.0 - x;
            r.text(&m.title, &r.title, rc(x, full.top + 8.0, w, 18.0), 0xFFFFFF, a)?;
            r.text(&m.artist, &r.label_left, rc(x, full.top + 25.0, w, 17.0), 0xFFFFFF, 0.7 * a)?;

            let play = if m.playing { "\u{E769}" } else { "\u{E768}" };
            for (i, (glyph, h)) in
                [("\u{E892}", Hit::Previous), (play, Hit::Play), ("\u{E893}", Hit::Next)]
                    .into_iter()
                    .enumerate()
            {
                let c = media_button(i);
                let round = (c.right - c.left) / 2.0;
                let on = hover == Some(h);
                let (top, low) = if on { (0.62, 0.46) } else { (0.46, 0.34) };
                r.fill_grad(
                    c,
                    round,
                    &[
                        (0.0, accent_or(top, 0x9A9A9A), 0.75 * a),
                        (1.0, accent_or(low, 0x5A5A5A), 0.75 * a),
                    ],
                )?;
                r.fill_grad(
                    Rc {
                        bottom: c.top + round,
                        left: c.left + 3.0,
                        right: c.right - 3.0,
                        top: c.top + 1.0,
                    },
                    round - 3.0,
                    &[(0.0, 0xFFFFFF, 0.55 * a), (1.0, 0xFFFFFF, 0.05 * a)],
                )?;
                r.stroke(c, round, 0x000000, 0.5 * a)?;
                r.text(glyph, &r.glyph, c, 0xFFFFFF, a)?;
            }

            if m.length > 0.0 {
                let t = seek_rect();
                let (at, y) = (m.now(), (t.top + t.bottom) / 2.0);
                let groove = rc(t.left, y - 2.5, t.right - t.left, 5.0);
                r.fill_grad(groove, 2.5, &[(0.0, 0x000000, 0.6 * a), (1.0, 0x000000, 0.35 * a)])?;
                let f = (at / m.length).clamp(0.0, 1.0);
                let px = t.left + (t.right - t.left) * f;
                r.fill_grad(
                    Rc { right: px, ..groove },
                    2.5,
                    &[
                        (0.0, accent_or(0.82, 0xFFFFFF), 0.95 * a),
                        (1.0, accent_or(0.62, 0xB8B8B8), 0.85 * a),
                    ],
                )?;
                let d = if hover == Some(Hit::Seek) { 5.5 } else { 4.0 };
                let dot = D2D1_ELLIPSE { point: Vector2 { X: px, Y: y }, radiusX: d, radiusY: d };
                unsafe { r.rt.FillEllipse(&dot, &r.solid(0xFFFFFF, a)?) };
                r.text(
                    &media::clock(at),
                    &r.status,
                    rc(t.left - 40.0, t.top, 34.0, 20.0),
                    0xFFFFFF,
                    0.75 * a,
                )?;
                r.text(
                    &media::clock(m.length),
                    &r.label_left,
                    rc(t.right + 7.0, t.top, 38.0, 20.0),
                    0xFFFFFF,
                    0.75 * a,
                )?;
            }
            Ok(())
        })
    }

    pub fn draw_drawer(
        &mut self,
        s: &Surface,
        scale: f32,
        back: Option<&Backdrop>,
        files: &[(String, Option<Icon>)],
        hover: Option<Hit>,
    ) -> Result<()> {
        self.frame(s, scale, |r| {
            let (w, h) = drawer_size(files.len());
            r.glass(rc(pad, pad, w - pad * 2.0, h - pad * 2.0), corner_r, back, (w, h))?;
            for (i, (path, icon)) in files.iter().enumerate() {
                let c = drawer_file(i);
                if hover == Some(Hit::Shelf(i)) {
                    r.hover_light(inset(c, 2.0), 0.8)?;
                }
                let mid = (c.left + c.right) / 2.0;
                r.draw_icon(
                    path,
                    ["", ""],
                    icon.as_ref(),
                    rc(mid - 16.0, c.top + 10.0, 32.0, 32.0),
                    1.0,
                )?;
                let name = rc(c.left + 4.0, c.top + 46.0, c.right - c.left - 8.0, 20.0);
                r.text(&shelf::name(path), &r.label, name, 0xFFFFFF, 0.9)?;
            }
            let tip = match hover {
                _ if files.is_empty() => "Drop files here to keep them handy",
                Some(Hit::Shelf(_)) => "Drag it out, or right-click to take it out of the drawer",
                _ => "Drag files in and out",
            };
            r.text(tip, &r.label, drawer_tip(files.len()), 0xFFFFFF, 0.85)
        })
    }

    pub fn draw_box(
        &mut self,
        s: &Surface,
        scale: f32,
        back: Option<&Backdrop>,
        tray: &[TrayIcon],
        hover: Option<Hit>,
    ) -> Result<()> {
        self.icons.retain(|k, _| !k.starts_with("tray-") || tray.iter().any(|t| &t.key == k));
        self.frame(s, scale, |r| {
            let (w, h) = box_size(tray.len());
            r.glass(rc(pad, pad, w - pad * 2.0, h - pad * 2.0), corner_r, back, (w, h))?;
            for (i, t) in tray.iter().enumerate() {
                let c = box_cell(i);
                if hover == Some(Hit::Tray(i)) {
                    r.hover_light(inset(c, 2.0), 0.8)?;
                }
                let at =
                    rc((c.left + c.right) / 2.0 - 8.0, (c.top + c.bottom) / 2.0 - 8.0, 16.0, 16.0);
                r.draw_icon(&t.key, ["", ""], t.icon.as_deref(), at, 1.0)?;
            }
            let named = match hover {
                Some(Hit::Tray(i)) => tray.get(i).map(|t| t.tip.as_str()),
                _ => None,
            };
            let idle = if tray.is_empty() { "No tray icons yet" } else { "" };
            r.text(named.unwrap_or(idle), &r.label, box_tip(tray.len()), 0xFFFFFF, 0.85)
        })
    }

    pub fn draw_thumbs(
        &mut self,
        s: &Surface,
        scale: f32,
        back: Option<&Backdrop>,
        t: &Thumbs,
        active: isize,
        hover: Option<Hit>,
    ) -> Result<()> {
        self.frame(s, scale, |r| {
            let (w, h) = t.size();
            r.glass(rc(pad, pad, w - pad * 2.0, h - pad * 2.0), corner_r, back, (w, h))?;
            for (i, win) in t.wins.iter().enumerate() {
                let c = thumbs::card(i, t.wide);
                let over_close = hover == Some(Hit::ThumbClose(i));
                let over = over_close || hover == Some(Hit::Thumb(i));
                if over {
                    r.hover_light(inset(c, 2.0), 0.8)?;
                } else if win.hwnd == active {
                    r.highlight(inset(c, 2.0), 0.4)?;
                }
                let icon = rc(c.left + 9.0, c.top + 6.0, 16.0, 16.0);
                r.draw_icon(&win.key, [&win.exe, ""], win.icon.as_deref(), icon, 1.0)?;
                let name = thumbs::title(i, t.wide);
                r.text(&win.title, &r.label_left, name, 0xFFFFFF, 0.95)?;
                if over {
                    let x = thumbs::close(i, t.wide);
                    if over_close {
                        r.lamp(inset(x, 3.0), 0xE0523F, 1.0)?;
                    }
                    r.text("\u{E8BB}", &r.tiny, x, 0xFFFFFF, 0.9)?;
                }
                let p = thumbs::picture(i, t.wide);
                if !t.has_picture(i) {
                    r.fill_grad(p, 5.0, &[(0.0, 0x000000, 0.30), (1.0, 0x000000, 0.18)])?;
                    let n = 40.0;
                    let at = rc((p.left + p.right - n) / 2.0, (p.top + p.bottom - n) / 2.0, n, n);
                    r.draw_icon(&win.key, [&win.exe, ""], win.icon.as_deref(), at, 0.7)?;
                }
            }
            Ok(())
        })
    }

    // how far along something is
    fn gauge(&self, g: Rc, value: f32, dim: f32) -> Result<()> {
        let round = (g.bottom - g.top) / 2.0;
        self.fill_grad(g, round, &[(0.0, 0x000000, 0.62), (1.0, 0x000000, 0.34)])?;
        self.stroke(shift(g, 0.0, 1.0), round, 0xFFFFFF, 0.14)?;
        let full = Rc { right: g.left + (g.right - g.left) * value, ..g };
        let (a, b) = (accent_or(0.80, 0xFFFFFF), accent_or(0.60, 0xB8B8B8));
        self.fill_grad(full, round, &[(0.0, a, 0.90 * dim), (1.0, b, 0.80 * dim)])
    }

    pub fn draw_popup(
        &mut self,
        s: &Surface,
        scale: f32,
        back: Option<&Backdrop>,
        l: &Level,
    ) -> Result<()> {
        self.frame(s, scale, |r| {
            let panel = rc(pad, pad, popup::wide, popup::tall);
            r.glass(panel, corner_r, back, (popup::wide + pad * 2.0, popup::tall + pad * 2.0))?;
            let icon = rc(panel.left + 8.0, panel.top, 40.0, popup::tall);
            r.text(l.glyph, &r.big_glyph, icon, 0xFFFFFF, 0.95)?;
            let x = icon.right + 8.0;
            let name = rc(x, panel.top + 9.0, panel.right - 60.0 - x, 18.0);
            r.text(&l.name, &r.label_left, name, 0xFFFFFF, 0.85)?;
            let side = rc(panel.right - 58.0, panel.top + 9.0, 46.0, 18.0);
            let Some(value) = l.value else {
                return r.text("n/a", &r.status, side, 0xFFFFFF, 0.6);
            };
            let pct = format!("{}%", (value * 100.0).round() as i32);
            r.text(&pct, &r.status, side, 0xFFFFFF, 1.0)?;
            let bar = rc(x, panel.top + 34.0, panel.right - 14.0 - x, 7.0);
            r.gauge(bar, value, if l.muted { 0.4 } else { 1.0 })
        })
    }

    fn button(&self, c: Rc, glyph: &str, font: &IDWriteTextFormat, hover: bool) -> Result<()> {
        self.fill_grad(c, 6.0, &[(0.0, 0x000000, 0.26), (1.0, 0x000000, 0.16)])?;
        if hover {
            self.highlight(c, 0.6)?;
        }
        self.text(glyph, font, c, 0xFFFFFF, 0.95)
    }

    pub fn draw_calendar(
        &mut self,
        s: &Surface,
        scale: f32,
        back: Option<&Backdrop>,
        v: &calendar::View,
    ) -> Result<()> {
        self.frame(s, scale, |r| {
            let (w, h) = (calendar::wide, calendar::tall);
            r.glass(rc(pad, pad, w, h), corner_r, back, (w + pad * 2.0, h + pad * 2.0))?;
            let on = |s: Spot| v.hover == Some(s);
            if on(Spot::Title) {
                r.highlight(calendar::title_rect(), 0.5)?;
            }
            let title = calendar::title_rect();
            r.text(&v.title, &r.title, Rc { left: title.left + 6.0, ..title }, 0xFFFFFF, 1.0)?;
            r.button(calendar::before_rect(), "\u{E76B}", &r.glyph, on(Spot::Before))?;
            r.button(calendar::after_rect(), "\u{E76C}", &r.glyph, on(Spot::After))?;
            for (i, name) in v.names.iter().enumerate() {
                r.text(name, &r.label, calendar::name_rect(i), 0xFFFFFF, 0.6)?;
            }
            for (i, &(day, here, today)) in v.days.iter().enumerate() {
                let c = calendar::day_rect(i);
                if today {
                    r.highlight(inset(c, 1.0), 1.0)?;
                }
                let a = if here { 0.95 } else { 0.3 };
                r.text(&day.to_string(), &r.label, c, 0xFFFFFF, a)?;
            }

            let line = |y: f32| rc(pad + 8.0, pad + y, w - 16.0, 1.0);
            for y in [202.0, 262.0] {
                r.fill_grad(line(y), 0.0, &[(0.0, 0xFFFFFF, 0.18), (1.0, 0xFFFFFF, 0.18)])?;
            }
            let head = |y: f32| rc(pad + 14.0, pad + y, 120.0, 18.0);
            r.text("Timer", &r.label_left, head(206.0), 0xFFFFFF, 0.7)?;
            let time = calendar::time_rect();
            r.fill_grad(time, 6.0, &[(0.0, 0x000000, 0.42), (1.0, 0x000000, 0.24)])?;
            if on(Spot::Time) {
                r.highlight(time, 0.4)?;
            }
            r.text(&v.time, &r.big, time, 0xFFFFFF, if v.running { 1.0 } else { 0.8 })?;
            for (i, &add) in calendar::adds.iter().enumerate() {
                let text = format!("{add:+}");
                r.button(calendar::button_rect(i), &text, &r.label, on(Spot::Add(add)))?;
            }
            let go = if v.running { "\u{E769}" } else { "\u{E768}" };
            r.button(calendar::button_rect(3), go, &r.glyph, on(Spot::Go))?;
            r.button(calendar::button_rect(4), "\u{E72C}", &r.glyph, on(Spot::Reset))?;

            r.text("Alarms", &r.label_left, head(266.0), 0xFFFFFF, 0.7)?;
            for (i, a) in v.alarms.iter().enumerate() {
                let (hour, minute) = (calendar::hour_rect(i), calendar::minute_rect(i));
                let two = |n: u32| format!("{n:02}");
                r.button(hour, &two(a.hour), &r.label, on(Spot::Hour(i)))?;
                r.button(minute, &two(a.minute), &r.label, on(Spot::Minute(i)))?;
                let between = Rc { left: hour.right, right: minute.left, ..hour };
                r.text(":", &r.label, between, 0xFFFFFF, 0.9)?;
                let changing = on(Spot::Hour(i)) || on(Spot::Minute(i));
                if changing {
                    let hint = rc(minute.right + 10.0, hour.top, 84.0, 26.0);
                    r.text("scroll", &r.label_left, hint, 0xFFFFFF, 0.5)?;
                }
                let c = calendar::switch_rect(i);
                r.button(c, "", &r.label, on(Spot::Switch(i)))?;
                if a.on {
                    r.highlight(c, 1.0)?;
                }
                let (text, k) = if a.on { ("On", 1.0) } else { ("Off", 0.6) };
                r.text(text, &r.label, c, 0xFFFFFF, k)?;
            }
            Ok(())
        })
    }

    pub fn draw_ring(
        &mut self,
        s: &Surface,
        scale: f32,
        back: Option<&Backdrop>,
        text: &str,
    ) -> Result<()> {
        self.frame(s, scale, |r| {
            let (w, h) = (calendar::ring_w, calendar::ring_h);
            let panel = rc(pad, pad, w, h);
            r.glass(panel, corner_r, back, (w + pad * 2.0, h + pad * 2.0))?;
            let x = panel.left + 50.0;
            r.text(
                "\u{EA8F}",
                &r.big_glyph,
                rc(panel.left + 6.0, panel.top, 40.0, h),
                0xFFFFFF,
                1.0,
            )?;
            r.text(text, &r.title, rc(x, panel.top + 8.0, w - 60.0, 17.0), 0xFFFFFF, 1.0)?;
            let hint = rc(x, panel.top + 25.0, w - 60.0, 17.0);
            r.text("Click to stop", &r.label_left, hint, 0xFFFFFF, 0.7)
        })
    }

    pub fn draw_ask(
        &mut self,
        s: &Surface,
        scale: f32,
        back: Option<&Backdrop>,
        q: &ask::Question,
        hover: Option<bool>,
    ) -> Result<()> {
        let (glyph, title, body, yes, no) = ask::words(q);
        self.frame(s, scale, |r| {
            let (w, h) = (ask::ask_w, ask::ask_h);
            r.glass(rc(pad, pad, w, h), 9.0, back, (w + pad * 2.0, h + pad * 2.0))?;
            let at = rc(pad + 12.0, pad + 10.0, 30.0, 30.0);
            r.text(glyph, &r.big_glyph, at, 0xFFFFFF, 1.0)?;
            r.text(&title, &r.title, rc(pad + 52.0, pad + 9.0, w - 64.0, 16.0), 0xFFFFFF, 1.0)?;
            r.text(&body, &r.body, rc(pad + 52.0, pad + 27.0, w - 64.0, 16.0), 0xFFFFFF, 0.85)?;
            if !yes.is_empty() {
                r.button(ask::yes_rect(), yes, &r.label, hover == Some(true))?;
            }
            r.button(ask::no_rect(), no, &r.label, hover == Some(false))
        })
    }

    // one firefly, drawn once and then only moved and faded
    pub fn draw_firefly(&mut self, s: &Surface, rgb: u32) -> Result<()> {
        let c = s.w as f32 / 2.0;
        self.frame(s, 1.0, |r| {
            let glow = r.radial(
                (c, c),
                c,
                (0.0, 0.0),
                &[(0.0, 0xFFFDE8, 1.0), (0.12, rgb, 0.95), (0.35, rgb, 0.35), (1.0, rgb, 0.0)],
            )?;
            let e = D2D1_ELLIPSE { point: Vector2 { X: c, Y: c }, radiusX: c, radiusY: c };
            unsafe { r.rt.FillEllipse(&e, &glow) };
            Ok(())
        })
    }

    pub fn draw_leave(
        &mut self,
        s: &Surface,
        scale: f32,
        back: Option<&Backdrop>,
        (w, h): (f32, f32),
        v: &leave::View,
    ) -> Result<()> {
        self.frame(s, scale, |r| {
            let all = rc(0.0, 0.0, w, h);
            if let Some(b) = back {
                let brush = r.back_brush(b, (w, h), (0.0, 0.0))?;
                unsafe { r.rt.FillRectangle(&all, &brush) };
            }
            r.fill_grad(all, 0.0, &[(0.0, 0x000000, 0.55), (1.0, 0x000000, 0.70)])?;
            let round = leave::ring / 2.0;
            for (i, (glyph, name, _)) in leave::choices.iter().enumerate() {
                let c = leave::circle(i, w, h);
                let lit = v.hover == Some(i) || v.picked == i;
                let a = if lit { 0.30 } else { 0.12 };
                r.fill_grad(c, round, &[(0.0, 0xFFFFFF, a), (1.0, 0xFFFFFF, a * 0.6)])?;
                if i == v.asked {
                    r.stroke(c, round, accent_or(0.7, 0xFFFFFF), 0.9)?;
                } else {
                    r.stroke(c, round, 0xFFFFFF, if lit { 0.5 } else { 0.22 })?;
                }
                r.text(glyph, &r.big_glyph, c, 0xFFFFFF, 1.0)?;
                r.text(name, &r.big, leave::name(i, w, h), 0xFFFFFF, if lit { 1.0 } else { 0.8 })?;
            }
            let going = leave::choices[v.asked].2;
            let s = if v.left == 1 { "" } else { "s" };
            let text = format!("{going} in {} second{s}", v.left);
            r.text(&text, &r.label, leave::countdown(w, h), 0xFFFFFF, 0.8)?;
            let n = leave::choices.len();
            r.button(leave::cancel(w, h), "Cancel", &r.label, v.hover == Some(n))
        })
    }

    pub fn draw_guide(
        &mut self,
        s: &Surface,
        scale: f32,
        back: Option<&Backdrop>,
        page: usize,
        hover: Option<bool>,
    ) -> Result<()> {
        self.frame(s, scale, |r| {
            let (w, h) = (guide::wide, guide::tall);
            r.glass(rc(pad, pad, w, h), corner_r, back, (w + pad * 2.0, h + pad * 2.0))?;
            let screen = &guide::screens[page];
            let head = rc(pad + 66.0, pad + 12.0, w - 80.0, 36.0);
            r.text(
                screen.glyph,
                &r.big_glyph,
                rc(pad + 18.0, pad + 12.0, 36.0, 36.0),
                0xFFFFFF,
                1.0,
            )?;
            r.text(screen.title, &r.heading, head, 0xFFFFFF, 1.0)?;
            for (i, (what, does)) in screen.lines.iter().enumerate() {
                let y = pad + guide::line_top(i);
                let cap = rc(pad + 18.0, y, 116.0, 26.0);
                r.fill_grad(cap, 6.0, &[(0.0, 0x000000, 0.42), (1.0, 0x000000, 0.24)])?;
                r.stroke(cap, 6.0, 0xFFFFFF, 0.14)?;
                r.text(what, &r.label, cap, 0xFFFFFF, 1.0)?;
                let text = rc(pad + 148.0, y, w - 162.0, 26.0);
                r.text(does, &r.search, text, 0xFFFFFF, 0.9)?;
            }
            let last = page + 1 == guide::screens.len();
            let next = if last { "Done" } else { "Next" };
            r.button(guide::next_rect(), next, &r.label, hover == Some(true))?;
            if page > 0 {
                r.button(guide::back_rect(), "Back", &r.label, hover == Some(false))?;
            }
            let y = (guide::next_rect().top + guide::next_rect().bottom) / 2.0;
            for i in 0..guide::screens.len() {
                let x = pad + w / 2.0 + (i as f32 - 2.0) * 12.0;
                let a = if i == page { 1.0 } else { 0.35 };
                let dot =
                    D2D1_ELLIPSE { point: Vector2 { X: x, Y: y }, radiusX: 3.0, radiusY: 3.0 };
                unsafe { r.rt.FillEllipse(&dot, &r.solid(0xFFFFFF, a)?) };
            }
            Ok(())
        })
    }

    fn clock_face(&self, t: &Time, wide: f32, back: Option<&Backdrop>) -> Result<()> {
        let r = wide / 2.0;
        let mid = Vector2 { X: pad + r, Y: pad + r };
        let disc = |size: f32, dy: f32| D2D1_ELLIPSE {
            point: Vector2 { X: mid.X, Y: mid.Y + dy },
            radiusX: size,
            radiusY: size,
        };
        // from the middle, this far out, turned this much
        let spot = |far: f32, degrees: f32| {
            let a = degrees.to_radians();
            Vector2 { X: mid.X + far * a.sin(), Y: mid.Y - far * a.cos() }
        };
        let (top, low) = (pad, pad + wide);
        let full = wide + pad * 2.0;
        unsafe {
            for i in 1..=10 {
                let d = i as f32;
                let b = self.solid(0x000000, 0.032 * (1.0 - d / 12.0))?;
                self.rt.FillEllipse(&disc(r + d, 2.0), &b);
            }
            match back {
                Some(b) => self
                    .rt
                    .FillEllipse(&disc(r, 0.0), &self.back_brush(b, (full, full), (0.0, 0.0))?),
                None => self.rt.FillEllipse(&disc(r, 0.0), &self.solid(0x6A6A6A, 1.0)?),
            }
            self.rt.FillEllipse(&disc(r, 0.0), &self.grad(top, low, &dark())?);
            if let Some(w) = wash() {
                self.rt.FillEllipse(&disc(r, 0.0), &self.grad(top, low, &w)?);
            }
            // the rim
            let rim = [(0.0, 0xFFFFFF, 0.55), (0.5, 0xFFFFFF, 0.12), (1.0, 0xFFFFFF, 0.34)];
            self.rt.DrawEllipse(&disc(r - 3.5, 0.0), &self.grad(top, low, &rim)?, 5.0, None);
            self.rt.DrawEllipse(&disc(r - 6.5, 0.0), &self.solid(0x000000, 0.40)?, 1.0, None);
            self.rt.DrawEllipse(&disc(r - 0.5, 0.0), &self.solid(0x000000, 0.60)?, 1.0, None);

            for i in 0..60 {
                let a = i as f32 * 6.0;
                let (length, thick, k) =
                    if i % 5 == 0 { (7.0, 2.0, 0.95) } else { (3.0, 1.0, 0.45) };
                let b = self.solid(0xFFFFFF, k)?;
                self.rt.DrawLine(spot(r - 10.0, a), spot(r - 10.0 - length, a), &b, thick, None);
            }
        }
        let date = rc(pad, mid.Y + r * 0.34, wide, 16.0);
        self.text(&t.date, &self.day, date, 0xFFFFFF, 0.75)?;

        let [hour, minute, second] = t.angles();
        let light = accent_or(0.72, 0xE0523F);
        let hands = [
            (hour, r * 0.50, 4.5, 0xFFFFFF),
            (minute, r * 0.74, 3.0, 0xFFFFFF),
            (second, r * 0.78, 1.3, light),
        ];
        unsafe {
            for (a, length, thick, rgb) in hands {
                let (from, to) = (spot(-r * 0.12, a), spot(length, a));
                let down = |p: Vector2| Vector2 { X: p.X, Y: p.Y + 1.5 };
                let shade = self.solid(0x000000, 0.35)?;
                self.rt.DrawLine(down(from), down(to), &shade, thick, None);
                self.rt.DrawLine(from, to, &self.solid(rgb, 1.0)?, thick, None);
            }
            self.rt.FillEllipse(&disc(4.5, 0.0), &self.solid(light, 1.0)?);
            self.rt.FillEllipse(&disc(1.8, 0.0), &self.solid(0x202020, 0.9)?);
            // light on the glass over it all
            let shine = D2D1_ELLIPSE {
                point: Vector2 { X: mid.X, Y: mid.Y - r * 0.42 },
                radiusX: r * 0.74,
                radiusY: r * 0.44,
            };
            let (y0, y1) = (mid.Y - r * 0.86, mid.Y + r * 0.02);
            let b = self.grad(y0, y1, &[(0.0, 0xFFFFFF, 0.30), (1.0, 0xFFFFFF, 0.02)])?;
            self.rt.FillEllipse(&shine, &b);
        }
        Ok(())
    }

    pub fn draw_widget(
        &mut self,
        s: &Surface,
        scale: f32,
        back: Option<&Backdrop>,
        (w, h): (f32, f32),
        look: &Look,
    ) -> Result<()> {
        self.frame(s, scale, |r| {
            if let Look::Clock(t) = look {
                return r.clock_face(t, w, back);
            }
            r.glass(rc(pad, pad, w, h), 14.0, back, (w + pad * 2.0, h + pad * 2.0))?;
            let part = |x: f32, y: f32, tall: f32| rc(pad + x, pad + y, w - x - 12.0, tall);
            match look {
                Look::Clock(_) => Ok(()),
                Look::Weather(v) => {
                    r.emoji(v.emoji, rc(pad + 8.0, pad, 52.0, h))?;
                    let now = rc(pad + 64.0, pad + 10.0, 48.0, 26.0);
                    r.text(&v.now, &r.big, now, 0xFFFFFF, 1.0)?;
                    r.text(&v.place, &r.label_left, part(116.0, 12.0, 24.0), 0xFFFFFF, 0.8)?;
                    r.text(&v.detail, &r.label_left, part(68.0, 40.0, 20.0), 0xFFFFFF, 0.9)
                }
                Look::Music(m) => {
                    let art = rc(pad + 10.0, pad + 10.0, h - 20.0, h - 20.0);
                    r.cover(m, art, 8.0, 1.0)?;
                    r.stroke(art, 8.0, 0x000000, 0.5)?;
                    if !m.playing {
                        r.fill_grad(art, 8.0, &[(0.0, 0x000000, 0.5), (1.0, 0x000000, 0.5)])?;
                        r.text("\u{E768}", &r.big_glyph, art, 0xFFFFFF, 0.95)?;
                    }
                    r.text(&m.title, &r.title, part(h, 16.0, 20.0), 0xFFFFFF, 1.0)?;
                    r.text(&m.artist, &r.label_left, part(h, 36.0, 20.0), 0xFFFFFF, 0.75)
                }
            }
        })
    }

    // outlines of where a dragged window can land
    pub fn draw_zones(
        &mut self,
        s: &Surface,
        scale: f32,
        zones: &[Rc],
        on: Option<usize>,
        layout: usize,
    ) -> Result<()> {
        self.frame(s, scale, |r| {
            let tint = accent_or(0.60, 0xB0B8C0);
            for (i, z) in zones.iter().enumerate() {
                let z = inset(*z, 6.0);
                let k = if on == Some(i) { 1.0 } else { 0.35 };
                r.fill_grad(z, 10.0, &[(0.0, tint, 0.45 * k), (1.0, tint, 0.30 * k)])?;
                let shine = Rc { bottom: z.top + (z.bottom - z.top) * 0.4, ..inset(z, 1.0) };
                r.fill_grad(shine, 9.0, &[(0.0, 0xFFFFFF, 0.30 * k), (1.0, 0xFFFFFF, 0.03 * k)])?;
                r.stroke(inset(z, 1.0), 9.0, 0xFFFFFF, 0.25 + 0.45 * k)?;
                r.stroke(z, 10.0, 0x000000, 0.45)?;
            }
            let w = s.w as f32 / scale;
            let pill = rc(w / 2.0 - 110.0, 18.0, 220.0, 24.0);
            r.fill_grad(pill, 12.0, &[(0.0, 0x000000, 0.65), (1.0, 0x000000, 0.50)])?;
            let hint = format!("Layout {} \u{2013} press 1 to 5 to change", layout + 1);
            r.text(&hint, &r.label, pill, 0xFFFFFF, 0.95)
        })
    }

    fn note(&self, n: &Note, card: Rc) -> Result<()> {
        let x = card.left + 12.0;
        let w = card.right - card.left - 24.0;
        self.text(&n.title, &self.title, rc(x, card.top + 6.0, w - 84.0, 16.0), 0xFFFFFF, 1.0)?;
        self.text(
            &n.app,
            &self.status,
            rc(x + w - 80.0, card.top + 6.0, 80.0, 16.0),
            0xFFFFFF,
            0.60,
        )?;
        self.text(&n.body, &self.body, rc(x, card.top + 23.0, w, 31.0), 0xFFFFFF, 0.85)
    }

    pub fn draw_toasts(
        &mut self,
        s: &Surface,
        scale: f32,
        back: Option<&Backdrop>,
        notes: &[&Note],
        hover: Option<Hit>,
    ) -> Result<()> {
        self.frame(s, scale, |r| {
            for (i, n) in notes.iter().enumerate().take(max_toasts) {
                let card = toast_rect(i);
                r.glass(card, 9.0, back, toast_size())?;
                if hover == Some(Hit::Toast(i)) {
                    r.hover_light(inset(card, 2.0), 0.45)?;
                }
                r.note(n, card)?;
            }
            Ok(())
        })
    }

    pub fn draw_downloads(
        &mut self,
        s: &Surface,
        scale: f32,
        back: Option<&Backdrop>,
        list: &[Download],
        hover: Option<Hit>,
    ) -> Result<()> {
        self.frame(s, scale, |r| {
            let (w, h) = panel_size();
            let panel = rc(pad, pad, w - pad * 2.0, h - pad * 2.0);
            r.glass(panel, corner_r, back, (w, h))?;
            r.text("Downloads", &r.title, rc(pad + 14.0, pad, 200.0, 32.0), 0xFFFFFF, 1.0)?;
            if list.is_empty() {
                return r.text("No Firefox downloads yet", &r.label, panel, 0xFFFFFF, 0.75);
            }
            if list.iter().any(|d| matches!(d.state, State::Done | State::Failed)) {
                if hover == Some(Hit::Clear) {
                    r.hover_light(clear_rect(), 0.6)?;
                }
                r.text("Clear", &r.label, clear_rect(), 0xFFFFFF, 0.9)?;
            }
            for (i, d) in list.iter().enumerate().take(max_rows) {
                let row = row_rect(i);
                if hover == Some(Hit::Download(i)) {
                    r.hover_light(row, 0.6)?;
                } else {
                    r.fill_grad(row, 6.0, &[(0.0, 0x000000, 0.24), (1.0, 0x000000, 0.16)])?;
                }
                let buttons = d.buttons();
                let x = row.left + 12.0;
                let wide = row.right - x - 12.0 - buttons.len() as f32 * 30.0;
                r.text(&d.name, &r.title, rc(x, row.top + 7.0, wide, 16.0), 0xFFFFFF, 1.0)?;
                let gone = if d.state == State::Failed { 0.5 } else { 0.7 };
                r.text(
                    &d.detail(),
                    &r.label_left,
                    rc(x, row.top + 24.0, wide, 15.0),
                    0xFFFFFF,
                    gone,
                )?;
                if matches!(d.state, State::Going | State::Paused) {
                    let track = rc(x, row.bottom - 12.0, wide, 3.0);
                    r.fill_grad(track, 1.5, &[(0.0, 0x000000, 0.35), (1.0, 0x000000, 0.35)])?;
                    let part = d.part().unwrap_or(0.0);
                    let full =
                        Rc { right: track.left + (track.right - track.left) * part, ..track };
                    let light =
                        if d.state == State::Paused { 0xB0B0B0 } else { accent_or(0.7, 0xFFFFFF) };
                    r.fill_grad(full, 1.5, &[(0.0, light, 1.0), (1.0, light, 1.0)])?;
                }
                for (k, &b) in buttons.iter().enumerate() {
                    let c = row_button(i, k);
                    if hover == Some(Hit::DownloadButton(i, k)) {
                        r.hover_light(c, 0.8)?;
                    }
                    r.text(downloads::button_glyphs[b], &r.glyph, c, 0xFFFFFF, 0.9)?;
                }
            }
            Ok(())
        })
    }

    pub fn draw_panel(
        &mut self,
        s: &Surface,
        scale: f32,
        back: Option<&Backdrop>,
        notes: &[Note],
        empty: &str,
        hover: Option<Hit>,
    ) -> Result<()> {
        self.frame(s, scale, |r| {
            let (w, h) = panel_size();
            let panel = rc(pad, pad, w - pad * 2.0, h - pad * 2.0);
            r.glass(panel, corner_r, back, (w, h))?;
            let extra = notes.len().saturating_sub(max_rows);
            let head = if extra > 0 {
                format!("Notifications  (+{extra} more)")
            } else {
                "Notifications".into()
            };
            r.text(&head, &r.title, rc(pad + 14.0, pad, 200.0, 32.0), 0xFFFFFF, 1.0)?;
            if notes.is_empty() {
                return r.text(empty, &r.label, panel, 0xFFFFFF, 0.75);
            }
            if hover == Some(Hit::Clear) {
                r.hover_light(clear_rect(), 0.6)?;
            }
            r.text("Clear", &r.label, clear_rect(), 0xFFFFFF, 0.9)?;
            for (i, n) in notes.iter().enumerate().take(max_rows) {
                let row = row_rect(i);
                if hover == Some(Hit::Row(i)) {
                    r.hover_light(row, 0.6)?;
                } else {
                    r.fill_grad(row, 6.0, &[(0.0, 0x000000, 0.24), (1.0, 0x000000, 0.16)])?;
                }
                r.note(n, row)?;
            }
            Ok(())
        })
    }

    fn paint(&mut self, back: Option<&Backdrop>, v: &View) -> Result<()> {
        if v.start {
            return self.paint_start(back, v);
        }
        let panel = rc(pad, pad, win_w, win_h);

        self.glass(panel, corner_r, back, (win_w + pad * 2.0, win_h + pad * 2.0))?;
        self.paint_search(v, search_rect())?;
        self.paint_cells(v)
    }

    fn paint_start(&mut self, back: Option<&Backdrop>, v: &View) -> Result<()> {
        let panel = rc(pad, pad, start_w, start_h);
        self.glass(panel, corner_r, back, (start_w + pad * 2.0, start_h + pad * 2.0))?;
        if let Some(c) = start_tint {
            self.fill_grad(panel, corner_r, &[(0.0, c, 0.30), (1.0, c, 0.20)])?;
        }
        let list = list_rect();
        self.fill_grad(list, 7.0, &[(0.0, start_list, 0.36), (1.0, start_list, 0.26)])?;
        self.stroke(shift(list, 0.0, 1.0), 7.0, 0xFFFFFF, 0.14)?;
        self.stroke(list, 7.0, 0x000000, 0.45)?;
        self.paint_search(v, start_search())?;

        if v.cells.is_empty() {
            let msg = if v.loading { "Loading your apps..." } else { "Nothing matches" };
            self.text(msg, &self.label, start_row(0), start_text, 0.8)?;
        }
        if v.selected_slot.is_some() {
            self.highlight(inset(shift(start_row(0), 0.0, v.glide * line_h), 1.0), 1.0)?;
        }
        for (slot, (what, name)) in v.cells.iter().zip(&v.names).enumerate() {
            let row = start_row(slot);
            let at = rc(row.left + 6.0, row.top + 5.0, 24.0, 24.0);
            match what {
                Cell::Icon(id, app, icon) => self.draw_icon(id, *app, *icon, at, 1.0)?,
                Cell::Glyph(glyph) => self.text(glyph, &self.big_glyph, at, start_text, 0.95)?,
                Cell::Emoji(text) => self.emoji(text, inset(at, -4.0))?,
                Cell::Text(_) => {}
            }
            let words = Rc { left: row.left + 38.0, right: row.right - 6.0, ..row };
            self.text(name, &self.clock, words, start_text, 0.95)?;
        }
        if v.query.is_empty() {
            let r = all_rect();
            self.fill_grad(
                rc(r.left + 4.0, r.top - 3.0, r.right - r.left - 8.0, 1.0),
                0.0,
                &[(0.0, 0xFFFFFF, 0.16), (1.0, 0xFFFFFF, 0.16)],
            )?;
            if v.side == Some(Side::All) {
                self.hover_light(r, 0.6)?;
            }
            let (glyph, words) =
                if v.all { ("\u{E76B}", "Back") } else { ("\u{E76C}", "All programs") };
            self.text(glyph, &self.glyph, rc(r.left + 6.0, r.top, 24.0, 32.0), start_text, 0.9)?;
            self.text(words, &self.title, Rc { left: r.left + 38.0, ..r }, start_text, 0.95)?;
        }

        for (i, (name, glyph, _)) in commands::places.iter().enumerate() {
            let r = place_rect(i);
            if v.side == Some(Side::Place(i)) {
                self.hover_light(r, 0.6)?;
            }
            self.text(glyph, &self.glyph, rc(r.left + 4.0, r.top, 24.0, 32.0), start_text, 0.9)?;
            self.text(name, &self.clock, Rc { left: r.left + 32.0, ..r }, start_text, 0.95)?;
        }
        self.button(shut_rect(), "Shut down", &self.label, v.side == Some(Side::Shut))?;
        self.button(shut_more(), "\u{E76C}", &self.glyph, v.side == Some(Side::More))
    }

    fn paint_search(&self, v: &View, r: Rc) -> Result<()> {
        self.fill_grad(
            r,
            7.0,
            &[(0.0, 0x000000, 0.50), (0.2, 0x000000, 0.34), (1.0, 0x000000, 0.28)],
        )?;
        self.stroke(shift(r, 0.0, 1.0), 7.0, 0xFFFFFF, 0.14)?;
        self.stroke(r, 7.0, 0x000000, 0.45)?;
        self.text(
            "\u{E721}",
            &self.glyph,
            rc(r.left + 3.0, r.top, 24.0, r.bottom - r.top),
            0xFFFFFF,
            0.75,
        )?;
        let t = rc(r.left + 29.0, r.top, 170.0, r.bottom - r.top);
        if v.query.is_empty() {
            let hint = if v.clips { "Search recent copies" } else { "Search" };
            self.text(hint, &self.search, t, 0xFFFFFF, 0.50)?;
        } else {
            let chars: Vec<char> = v.query.chars().collect();
            let tail: String = chars[chars.len().saturating_sub(22)..].iter().collect();
            self.text(&format!("{tail}|"), &self.search, t, 0xFFFFFF, 1.0)?;
        }
        if v.start {
            return Ok(());
        }
        let name = Rc { left: t.right + 6.0, right: r.right - 9.0, ..r };
        self.text(v.status, &self.status, name, 0xFFFFFF, 0.80)
    }

    fn paint_cells(&mut self, v: &View) -> Result<()> {
        if v.cells.is_empty() {
            let msg = match (v.clips, v.loading) {
                (true, _) => "Nothing copied yet",
                (_, true) => "Loading your apps...",
                _ => "Nothing matches",
            };
            return self.text(msg, &self.label, rc(pad, grid_y, win_w, cell_h), 0xFFFFFF, 0.8);
        }
        if v.selected_slot.is_some() {
            let step = cell_width(v.clips);
            let tile = inset(shift(cell_rect(0, v.clips), v.glide * step, 0.0), 1.5);
            if let (Some(a), Some(b)) = (accent(0.62), accent(0.46)) {
                self.fill_grad(tile, 7.0, &[(0.0, a, 0.50), (1.0, b, 0.50)])?;
            }
            self.fill_grad(
                tile,
                7.0,
                &[
                    (0.0, 0xFFFFFF, 0.42),
                    (0.49, 0xFFFFFF, 0.20),
                    (0.51, 0xFFFFFF, 0.12),
                    (1.0, 0xFFFFFF, 0.26),
                ],
            )?;
            self.stroke(inset(tile, 1.0), 6.0, 0xFFFFFF, 0.28)?;
            self.stroke(tile, 7.0, 0x000000, 0.45)?;
        }
        for (slot, what) in v.cells.iter().enumerate() {
            let cell = cell_rect(slot, v.clips);
            let (id, app, icon) = match what {
                Cell::Icon(id, app, icon) => (id, app, icon),
                Cell::Glyph(glyph) => {
                    self.text(glyph, &self.big_glyph, cell, 0xFFFFFF, 0.95)?;
                    continue;
                }
                Cell::Emoji(text) => {
                    self.emoji(text, cell)?;
                    continue;
                }
                Cell::Text(text) => {
                    let short: String = text.chars().take(160).collect();
                    let body = inset(cell, 5.0);
                    self.text(&short, &self.body, body, 0xFFFFFF, 0.95)?;
                    continue;
                }
            };
            let n = if v.selected_slot == Some(slot) { icon_size * 1.08 } else { icon_size };
            let at = rc(cell.left + (cell_w - n) / 2.0, cell.top + (cell_h - n) / 2.0, n, n);
            if let Some(icon) = icon {
                let b = self.icon_bitmap(id, *app, icon)?;
                unsafe {
                    self.rt.DrawBitmap(
                        &b,
                        Some(&at),
                        1.0,
                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        None,
                    )
                };
            } else {
                self.fill_grad(at, 8.0, &[(0.0, 0xFFFFFF, 0.5), (1.0, 0xFFFFFF, 0.15)])?;
            }
        }
        Ok(())
    }
}
