// the interface color on other windows' title bars. Windows 11 only, older ones ignore it

use crate::color;
use crate::feed;
use std::path::PathBuf;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const white: u32 = 0xFFFFFF;

fn file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Glint").join("tint.txt"))
}

pub fn enabled() -> bool {
    file().and_then(|f| std::fs::read_to_string(f).ok()).is_none_or(|s| s.trim() != "off")
}

pub fn set_enabled(on: bool) {
    if let Some(f) = file() {
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(f, if on { "on" } else { "off" });
    }
}

// dark enough for white text
pub fn shade() -> u32 {
    color::tinted(0x585858, 0.6)
}

fn has_title_bar(h: HWND) -> bool {
    let style = unsafe { GetWindowLongPtrW(h, GWL_STYLE) } as u32;
    style & WS_CAPTION.0 == WS_CAPTION.0
}

fn paint(h: HWND, bar: u32, text: u32) {
    for (what, v) in
        [(DWMWA_CAPTION_COLOR, bar), (DWMWA_BORDER_COLOR, bar), (DWMWA_TEXT_COLOR, text)]
    {
        unsafe {
            let _ = DwmSetWindowAttribute(h, what, &v as *const _ as *const _, 4);
        }
    }
}

pub fn apply(h: isize, rgb: u32) {
    let h = HWND(h as *mut _);
    if has_title_bar(h) {
        // these colors are stored blue first
        paint(h, rgb.swap_bytes() >> 8, white);
    }
}

pub fn clear(h: isize) {
    let h = HWND(h as *mut _);
    if has_title_bar(h) {
        paint(h, DWMWA_COLOR_DEFAULT, DWMWA_COLOR_DEFAULT);
    }
}

// for when Glint is gone and nobody knows which windows it painted
pub fn clear_all() {
    for h in feed::all_windows() {
        if unsafe { IsWindowVisible(h).as_bool() } {
            clear(h.0 as isize);
        }
    }
}
