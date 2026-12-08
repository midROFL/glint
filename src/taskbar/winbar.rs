//
// This only hides the window; no Windows setting is changed, so restarting
// Explorer also brings it back. A helper process restores it if Glint is killed.

use crate::{color, config};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::{SHAppBarMessage, ABM_GETSTATE, ABS_AUTOHIDE, APPBARDATA};
use windows::Win32::UI::WindowsAndMessaging::*;

fn owned_by_explorer(h: HWND) -> bool {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    crate::feed::exe_path(pid).is_some_and(|p| p.to_lowercase().ends_with("\\explorer.exe"))
}

// Explorer's own taskbar. Other shells such as RetroBar create a decoy window
// with the same class, which must never be touched.
pub fn tray() -> Option<HWND> {
    let mut last = None;
    loop {
        let h = unsafe { FindWindowExW(None, last, w!("Shell_TrayWnd"), None).ok()? };
        if owned_by_explorer(h) {
            return Some(h);
        }
        last = Some(h);
    }
}

pub fn other_shell() -> bool {
    let mut last = None;
    while let Ok(h) = unsafe { FindWindowExW(None, last, w!("Shell_TrayWnd"), None) } {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        if pid != std::process::id() && !owned_by_explorer(h) {
            return true;
        }
        last = Some(h);
    }
    false
}

// false when another program has already hidden Explorer's taskbar
pub fn available() -> bool {
    tray().is_some_and(|t| unsafe { IsWindowVisible(t).as_bool() })
}

pub fn rect() -> Option<RECT> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(tray()?, &mut r).ok()? };
    Some(r)
}

// Explorer's taskbars on the other monitors
fn others() -> Vec<HWND> {
    let (mut out, mut last) = (Vec::new(), None);
    while let Ok(h) = unsafe { FindWindowExW(None, last, w!("Shell_SecondaryTrayWnd"), None) } {
        if owned_by_explorer(h) {
            out.push(h);
        }
        last = Some(h);
    }
    out
}

// the one along the bottom of this monitor
pub fn other_rect(mon: &RECT) -> Option<RECT> {
    others().into_iter().find_map(|h| {
        let mut r = RECT::default();
        unsafe { GetWindowRect(h, &mut r).ok()? };
        let fits = r.bottom == mon.bottom && r.left <= mon.left && r.right >= mon.right;
        fits.then_some(r)
    })
}

pub fn hide_others() {
    for h in others() {
        unsafe {
            if IsWindowVisible(h).as_bool() {
                let _ = ShowWindowAsync(h, SW_HIDE);
            }
        }
    }
}

pub fn restore_others() {
    for h in others() {
        unsafe {
            let _ = ShowWindowAsync(h, SW_SHOWNA);
        }
    }
}

// whether Windows is set to auto-hide its taskbar, so it keeps no space of its own
pub fn auto_hides() -> bool {
    let mut d = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, ..Default::default() };
    unsafe { SHAppBarMessage(ABM_GETSTATE, &mut d) as u32 & ABS_AUTOHIDE != 0 }
}

pub fn hide() {
    if let Some(t) = tray() {
        unsafe {
            if IsWindowVisible(t).as_bool() {
                let _ = ShowWindowAsync(t, SW_HIDE);
            }
        }
    }
}

pub fn restore() {
    if let Some(t) = tray() {
        unsafe {
            let _ = ShowWindowAsync(t, SW_SHOWNA);
        }
    }
}

// starts a helper that outlives us and restores the taskbar when we exit
pub fn guard() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    std::process::Command::new(exe)
        .args(["--restore", &std::process::id().to_string()])
        .spawn()
        .is_ok()
}

pub fn wait_and_restore(pid: u32) {
    unsafe {
        if let Ok(p) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            WaitForSingleObject(p, INFINITE);
            let _ = CloseHandle(p);
        }
    }
    if config::TINT.get() {
        color::clear_bars();
    }
    restore_others();
    restore();
}
