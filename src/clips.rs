// recent copies, kept only in memory

use std::time::Duration;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::CF_UNICODETEXT;

const most: usize = 30;
const longest: usize = 100_000;

struct Open;

impl Open {
    // another program may have it open for a moment
    fn new(owner: HWND) -> Option<Open> {
        for _ in 0..5 {
            if unsafe { OpenClipboard(Some(owner)) }.is_ok() {
                return Some(Open);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

fn has(name: PCWSTR) -> bool {
    unsafe { IsClipboardFormatAvailable(RegisterClipboardFormatW(name)).is_ok() }
}

unsafe fn number(name: PCWSTR) -> Option<u32> {
    let h = HGLOBAL(GetClipboardData(RegisterClipboardFormatW(name)).ok()?.0);
    if GlobalSize(h) < 4 {
        return None;
    }
    let p = GlobalLock(h) as *const u32;
    let v = (!p.is_null()).then(|| p.read_unaligned());
    let _ = GlobalUnlock(h);
    v
}

// None for anything but text, or what a password manager marked as private
pub fn read(owner: HWND) -> Option<String> {
    unsafe {
        let _open = Open::new(owner)?;
        if has(w!("ExcludeClipboardContentFromMonitorProcessing"))
            || has(w!("Clipboard Viewer Ignore"))
            || number(w!("CanIncludeInClipboardHistory")) == Some(0)
        {
            return None;
        }
        let h = HGLOBAL(GetClipboardData(CF_UNICODETEXT.0 as u32).ok()?.0);
        let n = GlobalSize(h) / 2;
        let p = GlobalLock(h) as *const u16;
        if p.is_null() {
            return None;
        }
        let all = std::slice::from_raw_parts(p, n.min(longest + 1));
        let end = all.iter().position(|&c| c == 0).unwrap_or(all.len());
        // too long to be worth keeping whole
        let s = (end <= longest).then(|| String::from_utf16_lossy(&all[..end]));
        let _ = GlobalUnlock(h);
        s.filter(|s| !s.trim().is_empty())
    }
}

pub fn write(owner: HWND, text: &str) -> bool {
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        let Some(_open) = Open::new(owner) else { return false };
        let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2) else { return false };
        let p = GlobalLock(h) as *mut u16;
        if p.is_null() {
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
        let _ = GlobalUnlock(h);
        // the clipboard owns the memory from here
        EmptyClipboard().is_ok()
            && SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(h.0))).is_ok()
    }
}

// newest first, each only once
pub fn add(list: &mut Vec<String>, text: String) {
    list.retain(|t| *t != text);
    list.insert(0, text);
    list.truncate(most);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copying_again_moves_it_to_the_front() {
        let mut list = Vec::new();
        for t in ["a", "b", "a"] {
            add(&mut list, t.into());
        }
        assert_eq!(list, ["a", "b"]);
        (0..50).for_each(|i| add(&mut list, i.to_string()));
        assert_eq!(list.len(), most);
    }
}
