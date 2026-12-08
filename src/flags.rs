// switches kept in %APPDATA%\Glint

use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};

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
pub static START: Flag = Flag::new("start-menu", false);
pub static UPDATES: Flag = Flag::new("updates", true);
pub static WALL: Flag = Flag::new("wallpaper-color", true);

impl Flag {
    const fn new(name: &'static str, usual: bool) -> Self {
        Flag { name, usual, on: AtomicU8::new(unknown) }
    }

    fn file(&self) -> Option<PathBuf> {
        let dir = PathBuf::from(std::env::var_os("APPDATA")?).join("Glint");
        Some(dir.join(format!("{}.txt", self.name)))
    }

    pub fn get(&self) -> bool {
        let v = self.on.load(Ordering::Relaxed);
        if v != unknown {
            return v == 1;
        }
        let text = self.file().and_then(|f| std::fs::read_to_string(f).ok());
        let on = text.map_or(self.usual, |s| s.trim() != "off");
        self.on.store(on as u8, Ordering::Relaxed);
        on
    }

    pub fn set(&self, on: bool) {
        self.on.store(on as u8, Ordering::Relaxed);
        if let Some(f) = self.file() {
            if let Some(d) = f.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(f, if on { "on" } else { "off" });
        }
    }
}
