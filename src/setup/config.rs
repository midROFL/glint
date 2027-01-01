// every setting in one file, %APPDATA%\Glint\config.yaml
//
// only the plain bits of yaml: a key per line, quotes when needed and a block for
// anything longer than a line

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Mutex;

static CONFIG: Mutex<Option<Vec<(String, String)>>> = Mutex::new(None);

fn folder() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Glint"))
}

pub fn get(key: &str) -> Option<String> {
    let mut config = CONFIG.lock().ok()?;
    let all = config.get_or_insert_with(load);
    all.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
}

pub fn set(key: &str, value: &str) {
    let Ok(mut config) = CONFIG.lock() else { return };
    let all = config.get_or_insert_with(load);
    let value = value.trim_end().to_string();
    match all.iter_mut().find(|(k, _)| k == key) {
        Some(slot) => slot.1 = value,
        None => all.push((key.into(), value)),
    }
    save(all);
}

fn load() -> Vec<(String, String)> {
    let Some(dir) = folder() else { return Vec::new() };
    match std::fs::read_to_string(dir.join("config.yaml")) {
        Ok(text) => parse(&text),
        Err(_) => carry_over(&dir),
    }
}

// settings used to be a file each
fn carry_over(dir: &Path) -> Vec<(String, String)> {
    let (mut all, mut old) = (Vec::new(), Vec::new());
    for path in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
        if path.extension().is_none_or(|e| e != "txt") {
            continue;
        }
        if let (Some(name), Ok(text)) = (path.file_stem(), std::fs::read_to_string(&path)) {
            all.push((name.to_string_lossy().to_string(), text.trim_end().to_string()));
            old.push(path);
        }
    }
    all.sort();
    if !all.is_empty() && save(&all) {
        for f in old {
            let _ = std::fs::remove_file(f);
        }
    }
    all
}

fn save(all: &[(String, String)]) -> bool {
    let Some(dir) = folder() else { return false };
    let _ = std::fs::create_dir_all(&dir);
    // a half-written file would lose every setting, so the new one is swapped in whole
    let new = dir.join("config.yaml.new");
    let done = std::fs::write(&new, write(all));
    done.and_then(|_| std::fs::rename(&new, dir.join("config.yaml"))).is_ok()
}

fn plain(v: &str) -> bool {
    !v.is_empty()
        && !v.starts_with(['-', ' '])
        && !v.ends_with(' ')
        && v.chars().all(|c| c.is_alphanumeric() || " .,-_/()".contains(c))
}

fn write(all: &[(String, String)]) -> String {
    let mut out = String::from("# Glint settings\n");
    for (key, v) in all {
        if v.contains('\n') {
            out += &format!("{key}: |\n");
            for line in v.lines() {
                out += &format!("  {line}\n");
            }
        } else if plain(v) {
            out += &format!("{key}: {v}\n");
        } else {
            out += &format!("{key}: \"{}\"\n", v.replace('\\', "\\\\").replace('"', "\\\""));
        }
    }
    out
}

fn unquote(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        out.push(if c == '\\' { chars.next().unwrap_or(c) } else { c });
    }
    out
}

fn parse(text: &str) -> Vec<(String, String)> {
    let mut all: Vec<(String, String)> = Vec::new();
    let mut block = false;
    for line in text.lines() {
        if block && (line.starts_with(' ') || line.trim().is_empty()) {
            if let Some((_, v)) = all.last_mut() {
                if !v.is_empty() {
                    v.push('\n');
                }
                v.push_str(line.trim());
            }
            continue;
        }
        block = false;
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else { continue };
        let value = value.trim();
        let value = if value.starts_with('|') {
            block = true;
            String::new()
        } else if let Some(q) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
            unquote(q)
        } else {
            value.to_string()
        };
        all.push((key.trim().to_string(), value));
    }
    for (_, v) in &mut all {
        v.truncate(v.trim_end().len());
    }
    all
}

// switches, kept as on or off

const unknown: u8 = 2;

pub struct Flag {
    name: &'static str,
    // before anyone changes it
    usual: bool,
    on: AtomicU8,
}

pub static TINT: Flag = Flag::new("tint", true);
pub static SWITCHER: Flag = Flag::new("switcher", true);
pub static SNAP: Flag = Flag::new("snap", true);
pub static CLIPS: Flag = Flag::new("clipboard", true);
pub static POPUP: Flag = Flag::new("popup", true);
pub static SECOND: Flag = Flag::new("second", true);
pub static CLOCK: Flag = Flag::new("widget-clock", false);
pub static WEATHER: Flag = Flag::new("widget-weather", false);
pub static MUSIC: Flag = Flag::new("widget-music", false);
pub static SNOW: Flag = Flag::new("snow", false);
pub static FIREFLIES: Flag = Flag::new("fireflies", false);
pub static START: Flag = Flag::new("start-menu", false);
pub static TITLES: Flag = Flag::new("hide-titles", false);
pub static UPDATES: Flag = Flag::new("updates", true);
pub static METERS: Flag = Flag::new("meters", true);
pub static WALL: Flag = Flag::new("wallpaper-color", true);
pub static HOGS: Flag = Flag::new("hog-warning", true);
pub static FROZEN: Flag = Flag::new("frozen-apps", true);
pub static QUIT: Flag = Flag::new("force-quit", true);
pub static SHELF: Flag = Flag::new("file-shelf", true);
pub static DESKTOPS: Flag = Flag::new("desktops", true);
pub static NET: Flag = Flag::new("network-speed", true);

impl Flag {
    const fn new(name: &'static str, usual: bool) -> Self {
        Flag { name, usual, on: AtomicU8::new(unknown) }
    }

    pub fn get(&self) -> bool {
        let v = self.on.load(Ordering::Relaxed);
        if v != unknown {
            return v == 1;
        }
        let on = get(self.name).map_or(self.usual, |s| s != "off");
        self.on.store(on as u8, Ordering::Relaxed);
        on
    }

    pub fn set(&self, on: bool) {
        self.on.store(on as u8, Ordering::Relaxed);
        set(self.name, if on { "on" } else { "off" });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_back_what_it_writes() {
        let all: Vec<(String, String)> = [
            ("clock", "on"),
            ("weather", "52.37 4.89 Amsterdam, Noord-Holland"),
            ("odd", "say \"hi\": C:\\x # not a comment"),
            ("empty", ""),
            ("dash", "-5"),
            ("theme", "blur=0.5\nicons=Fluent"),
            ("taskbar", "+a\n-b\n=c"),
        ]
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .into();
        let text = write(&all);
        assert!(text.contains("clock: on\n") && text.contains("theme: |\n  blur=0.5\n"));
        assert_eq!(parse(&text), all);
    }

    #[test]
    fn reads_it_edited_by_hand() {
        let text = "# mine\nscale:   1.25  \n\ntheme: |\n    blur=1\n\n    tint=0\nlayout: 2\n";
        let all = parse(text);
        let get = |k: &str| all.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str());
        assert_eq!(get("scale"), Some("1.25"));
        assert_eq!(get("theme"), Some("blur=1\n\ntint=0"));
        assert_eq!(get("layout"), Some("2"));
    }
}
