// how the glass and icons look. Themes are small text files that can be passed around

use crate::apps::{self, Icon};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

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

const built_in: [(&str, &str); 6] = [
    ("Glint", include_str!("../../themes/Glint.txt")),
    ("Clear", include_str!("../../themes/Clear.txt")),
    ("Smoke", include_str!("../../themes/Smoke.txt")),
    ("Soft", include_str!("../../themes/Soft.txt")),
    ("Sharp", include_str!("../../themes/Sharp.txt")),
    ("Mono", include_str!("../../themes/Mono.txt")),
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
    out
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

pub fn sliders() -> [Option<f32>; 3] {
    [0, 1, 2].map(|i| Some(get(i)))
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
    if let Ok(mut f) = FONT.lock() {
        *f = font;
    }
}

pub fn apply(text: &str) {
    use_text(text);
    save();
}

pub fn in_use(text: &str) -> bool {
    parse(text) == now()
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
    fn the_usual_theme_changes_nothing() {
        assert_eq!((strength(), roundness(), blur()), (1.0, 1.0, 5));
    }
}
