// how the glass looks. Themes are small text files that can be passed around

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

pub const names: [&str; 3] = ["glass", "round", "blur"];
const glass: usize = 0;
const round: usize = 1;
const blur_size: usize = 2;
// percent
const usual: u32 = 50;
static LOOK: [AtomicU32; 3] = [const { AtomicU32::new(usual) }; 3];

const built_in: [(&str, &str); 5] = [
    ("Glint", include_str!("../themes/Glint.txt")),
    ("Clear", include_str!("../themes/Clear.txt")),
    ("Smoke", include_str!("../themes/Smoke.txt")),
    ("Soft", include_str!("../themes/Soft.txt")),
    ("Sharp", include_str!("../themes/Sharp.txt")),
];

fn home() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Glint"))
}

pub fn folder() -> Option<PathBuf> {
    let dir = home()?.join("themes");
    let _ = std::fs::create_dir_all(&dir);
    Some(dir)
}

fn parse(text: &str) -> [u32; 3] {
    let mut out = [usual; 3];
    for line in text.lines() {
        let Some((name, value)) = line.split_once('=') else { continue };
        let i = names.iter().position(|n| *n == name.trim());
        if let (Some(i), Ok(v)) = (i, value.trim().parse::<u32>()) {
            out[i] = v.min(100);
        }
    }
    out
}

fn now() -> [u32; 3] {
    [0, 1, 2].map(|i| LOOK[i].load(Ordering::Relaxed))
}

fn text() -> String {
    let now = now();
    (0..3).map(|i| format!("{} = {}\n", names[i], now[i])).collect()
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

pub fn load() {
    if let Some(t) = home().and_then(|d| std::fs::read_to_string(d.join("theme.txt")).ok()) {
        use_text(&t);
    }
}

pub fn save() {
    if let Some(dir) = home() {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("theme.txt"), text());
    }
}

fn use_text(text: &str) {
    for (slot, v) in LOOK.iter().zip(parse(text)) {
        slot.store(v, Ordering::Relaxed);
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
        assert_eq!(parse("glass = 80\n round=10 \nblur = 999\nother = 3"), [80, 10, 100]);
        assert_eq!(parse("nonsense\nglass = lots"), [usual; 3]);
        assert_eq!(parse(built_in[0].1), [usual; 3]);
    }

    #[test]
    fn the_usual_theme_changes_nothing() {
        assert_eq!((strength(), roundness(), blur()), (1.0, 1.0, 5));
    }
}
