// switches kept in %APPDATA%\Glint, all on until turned off

use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};

const unknown: u8 = 2;

pub struct Flag {
    name: &'static str,
    on: AtomicU8,
}

pub static TINT: Flag = Flag::new("tint");
pub static SWITCHER: Flag = Flag::new("switcher");
pub static SNAP: Flag = Flag::new("snap");
pub static CLIPS: Flag = Flag::new("clipboard");

impl Flag {
    const fn new(name: &'static str) -> Self {
        Flag { name, on: AtomicU8::new(unknown) }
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
        let on = text.is_none_or(|s| s.trim() != "off");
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
