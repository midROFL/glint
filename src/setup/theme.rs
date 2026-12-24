// how the glass and icons look. Themes are small text files that can be passed around

use crate::apps::{self, Icon};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, RwLock};

const names: [&str; 4] = ["glass", "round", "blur", "tint"];
const glass: usize = 0;
const round: usize = 1;
const blur_size: usize = 2;
const tint: usize = 3;
// percent
const usual: [u32; 4] = [50, 50, 50, 0];
static LOOK: [AtomicU32; 4] = [
    AtomicU32::new(usual[0]),
    AtomicU32::new(usual[1]),
    AtomicU32::new(usual[2]),
    AtomicU32::new(usual[3]),
];
// the folder in themes the icon pictures come from, empty for none
static PACK: Mutex<String> = Mutex::new(String::new());
// the font everything is written in, empty for the usual one
static FONT: Mutex<String> = Mutex::new(String::new());

// A style is what the look is made of beyond the sliders: its colors, how shiny it
// is, and extras like a neon edge or brushed metal. Amounts are percent
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Style {
    // what white and black turn into, so text and shadows can take the style's colors
    pub ink: u32,
    pub shade: u32,
    // the panel from top to bottom
    pub panel: (u32, u32),
    // its own color instead of the wallpaper's, for lit and picked things
    pub lit: Option<u32>,
    // the glowing edge, in lit when it has no color of its own
    pub glow: Option<u32>,
    pub neon: u32,
    pub gloss: u32,
    pub streaks: u32,
    // how much the panels take on the color
    pub wash: u32,
}

pub const plain: Style = Style {
    ink: 0xFFFFFF,
    shade: 0x000000,
    panel: (0x3C3C3C, 0x202020),
    lit: None,
    glow: None,
    neon: 0,
    gloss: 100,
    streaks: 0,
    wash: 100,
};
static STYLE: RwLock<Style> = RwLock::new(plain);

const built_in: [(&str, &str); 9] = [
    ("Glint", include_str!("../../themes/Glint.txt")),
    ("Clear", include_str!("../../themes/Clear.txt")),
    ("Smoke", include_str!("../../themes/Smoke.txt")),
    ("Soft", include_str!("../../themes/Soft.txt")),
    ("Sharp", include_str!("../../themes/Sharp.txt")),
    ("Mono", include_str!("../../themes/Mono.txt")),
    ("Night club", include_str!("../../themes/Night club.txt")),
    ("Metal", include_str!("../../themes/Metal.txt")),
    ("Mech", include_str!("../../themes/Mech.txt")),
];

fn home() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Glint"))
}

pub fn folder() -> Option<PathBuf> {
    let dir = home()?.join("themes");
    let _ = std::fs::create_dir_all(&dir);
    Some(dir)
}

fn parse(text: &str) -> ([u32; 4], String, String) {
    let (mut out, mut pack, mut font) = (usual, String::new(), String::new());
    for line in text.lines() {
        let Some((name, value)) = line.split_once('=') else { continue };
        if name.trim() == "icons" {
            pack = value.trim().to_string();
        }
        if name.trim() == "font" {
            font = value.trim().to_string();
        }
        let i = names.iter().position(|n| *n == name.trim());
        if let (Some(i), Ok(v)) = (i, value.trim().parse::<u32>()) {
            out[i] = v.min(100);
        }
    }
    (out, pack, font)
}

fn hex(v: &str) -> Option<u32> {
    u32::from_str_radix(v.trim().trim_start_matches('#'), 16).ok().filter(|c| *c <= 0xFFFFFF)
}

fn parse_style(text: &str) -> Style {
    let mut s = plain;
    for line in text.lines() {
        let Some((name, v)) = line.split_once('=') else { continue };
        let amount = || v.trim().parse::<u32>().ok().map(|n| n.min(100));
        match name.trim() {
            "ink" => s.ink = hex(v).unwrap_or(s.ink),
            "shade" => s.shade = hex(v).unwrap_or(s.shade),
            "panel" => {
                let mut c = v.split([' ', ',']).filter_map(hex);
                if let Some(top) = c.next() {
                    s.panel = (top, c.next().unwrap_or(top));
                }
            }
            "lit" => s.lit = hex(v).or(s.lit),
            "glow" => s.glow = hex(v).or(s.glow),
            "neon" => s.neon = amount().unwrap_or(s.neon),
            "gloss" => s.gloss = amount().unwrap_or(s.gloss),
            "streaks" => s.streaks = amount().unwrap_or(s.streaks),
            "wash" => s.wash = amount().unwrap_or(s.wash),
            _ => {}
        }
    }
    s
}

// only what differs from the plain look, so plain themes stay short
fn style_text(s: &Style) -> String {
    let mut out = String::new();
    let mut put = |name: &str, v: String| out += &format!("{name} = {v}\n");
    if s.ink != plain.ink {
        put("ink", format!("{:06X}", s.ink));
    }
    if s.shade != plain.shade {
        put("shade", format!("{:06X}", s.shade));
    }
    if s.panel != plain.panel {
        put("panel", format!("{:06X} {:06X}", s.panel.0, s.panel.1));
    }
    if let Some(c) = s.lit {
        put("lit", format!("{c:06X}"));
    }
    if let Some(c) = s.glow {
        put("glow", format!("{c:06X}"));
    }
    for (name, v, was) in [
        ("neon", s.neon, plain.neon),
        ("gloss", s.gloss, plain.gloss),
        ("streaks", s.streaks, plain.streaks),
        ("wash", s.wash, plain.wash),
    ] {
        if v != was {
            put(name, v.to_string());
        }
    }
    out
}

pub fn style() -> Style {
    STYLE.read().map(|s| *s).unwrap_or(plain)
}

// every color passes through here on its way to the screen
pub fn recolor(rgb: u32) -> u32 {
    match rgb {
        0xFFFFFF => style().ink,
        0x000000 => style().shade,
        _ => rgb,
    }
}

fn now() -> ([u32; 4], String, String) {
    let pack = PACK.lock().map(|p| p.clone()).unwrap_or_default();
    ([0, 1, 2, 3].map(|i| LOOK[i].load(Ordering::Relaxed)), pack, font())
}

fn text() -> String {
    let (now, pack, font) = now();
    let mut out: String = (0..4).map(|i| format!("{} = {}\n", names[i], now[i])).collect();
    if !pack.is_empty() {
        out += &format!("icons = {pack}\n");
    }
    if !font.is_empty() {
        out += &format!("font = {font}\n");
    }
    out + &style_text(&style())
}

// changes whenever icons need drawing again
pub fn icon_look() -> (u32, String) {
    let (now, pack, _) = now();
    (now[tint], pack)
}

// the theme's own picture for an app, by its program or its name
pub fn icon(app: [&str; 2]) -> Option<Icon> {
    let pack = icon_look().1;
    if pack.is_empty() {
        return None;
    }
    let dir = folder()?.join(pack);
    for name in app.iter().filter(|n| !n.is_empty()) {
        let name = name.rsplit('\\').next().unwrap_or(name).to_lowercase();
        let name = name.strip_suffix(".exe").or(name.strip_suffix(".lnk")).unwrap_or(&name);
        for kind in ["png", "ico"] {
            let path = dir.join(format!("{name}.{kind}"));
            if path.exists() {
                return apps::picture(&path.to_string_lossy(), 64);
            }
        }
    }
    None
}

pub fn font() -> String {
    FONT.lock().map(|f| f.clone()).unwrap_or_default()
}

// empty goes back to the usual font
pub fn set_font(name: &str) {
    if let Ok(mut f) = FONT.lock() {
        *f = name.to_string();
    }
    save();
}

// font files dropped in the themes folder, for fonts that aren't installed
pub fn font_files() -> Vec<PathBuf> {
    let files = folder().and_then(|d| std::fs::read_dir(d).ok());
    let font = |p: &PathBuf| {
        p.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("ttf") || e.eq_ignore_ascii_case("otf"))
    };
    files.into_iter().flatten().flatten().map(|f| f.path()).filter(font).collect()
}

// how far icons are turned to one color, 0 is not at all
pub fn tint_amount() -> f32 {
    get(tint)
}

pub fn get(i: usize) -> f32 {
    LOOK[i].load(Ordering::Relaxed) as f32 / 100.0
}

pub fn set(i: usize, v: f32) {
    LOOK[i].store((v * 100.0).round() as u32, Ordering::Relaxed);
}

// the look's three, then the style's amounts
pub fn sliders() -> [Option<f32>; 7] {
    let s = style();
    let amount = |n: u32| Some(n as f32 / 100.0);
    [
        Some(get(0)),
        Some(get(1)),
        Some(get(2)),
        amount(s.gloss),
        amount(s.streaks),
        amount(s.neon),
        amount(s.wash),
    ]
}

// in the same order as sliders
pub fn set_slider(i: usize, v: f32) {
    if i < 3 {
        return set(i, v);
    }
    let n = (v * 100.0).round() as u32;
    if let Ok(mut s) = STYLE.write() {
        match i {
            3 => s.gloss = n,
            4 => s.streaks = n,
            5 => s.neon = n,
            _ => s.wash = n,
        }
    }
}

pub fn set_tint(on: bool) {
    set(tint, if on { 1.0 } else { 0.0 });
}

pub fn load() {
    if let Some(t) = crate::config::get("theme") {
        use_text(&t);
    }
}

pub fn save() {
    crate::config::set("theme", &text());
}

fn use_text(text: &str) {
    let (look, pack, font) = parse(text);
    for (slot, v) in LOOK.iter().zip(look) {
        slot.store(v, Ordering::Relaxed);
    }
    if let Ok(mut p) = PACK.lock() {
        *p = pack;
    }
    // a theme without a font keeps the one that was picked
    if let (false, Ok(mut f)) = (font.is_empty(), FONT.lock()) {
        *f = font;
    }
    if let Ok(mut s) = STYLE.write() {
        *s = parse_style(text);
    }
}

pub fn apply(text: &str) {
    use_text(text);
    save();
}

pub fn in_use(text: &str) -> bool {
    let ((look, pack, font), (now, now_pack, now_font)) = (parse(text), now());
    let same_font = font.is_empty() || font == now_font;
    look == now && pack == now_pack && same_font && parse_style(text) == style()
}

// name and text
pub fn list() -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> =
        built_in.iter().map(|t| (t.0.to_string(), t.1.to_string())).collect();
    let files = folder().and_then(|d| std::fs::read_dir(d).ok());
    for f in files.into_iter().flatten().flatten() {
        let path = f.path();
        if path.extension().is_some_and(|e| e == "txt") {
            if let (Some(name), Ok(text)) = (path.file_stem(), std::fs::read_to_string(&path)) {
                out.push((name.to_string_lossy().into_owned(), text));
            }
        }
    }
    out
}

// saves the current look as a theme of its own
pub fn keep() {
    let Some(dir) = folder() else { return };
    let mut n = 1;
    while dir.join(format!("My look {n}.txt")).exists() {
        n += 1;
    }
    let _ = std::fs::write(dir.join(format!("My look {n}.txt")), text());
}

// how dark the glass is, 1 is the usual
pub fn strength() -> f32 {
    0.3 + 1.4 * get(glass)
}

// for every corner, 1 is the usual
pub fn roundness() -> f32 {
    2.0 * get(round)
}

pub fn blur() -> usize {
    (get(blur_size) * 10.0).round() as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_themes() {
        let (look, pack, font) =
            parse("glass = 80\n round=10 \nblur = 999\nother = 3\nicons = Neon \nfont = Inter");
        assert_eq!((look, pack.as_str(), font.as_str()), ([80, 10, 100, 0], "Neon", "Inter"));
        let none = (usual, String::new(), String::new());
        assert_eq!(parse("nonsense\nglass = lots"), none);
        assert_eq!(parse(built_in[0].1), none);
    }

    #[test]
    fn styles_survive_saving() {
        for (_, text) in built_in {
            let s = parse_style(text);
            assert_eq!(parse_style(&style_text(&s)), s);
        }
        let s = parse_style("panel = #102030\nlit = nope\nneon = 400\nink = 1234567");
        assert_eq!((s.panel, s.lit, s.neon, s.ink), ((0x102030, 0x102030), None, 100, plain.ink));
        assert_eq!(parse_style(built_in[0].1), plain);
    }

    #[test]
    fn the_usual_theme_changes_nothing() {
        assert_eq!((strength(), roundness(), blur()), (1.0, 1.0, 5));
    }
}
