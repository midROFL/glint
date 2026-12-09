// Virtual desktops and the show desktop corner. Windows has no public way to list or
// switch desktops, so the list is read from where Explorer keeps it, and switching
// presses the same keys a person would

use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const key: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\VirtualDesktops");

fn read_bytes(name: PCWSTR) -> Vec<u8> {
    let mut n = 0u32;
    unsafe {
        let ask = |buf: Option<*mut std::ffi::c_void>, n: &mut u32| {
            RegGetValueW(HKEY_CURRENT_USER, key, name, RRF_RT_REG_BINARY, None, buf, Some(n))
        };
        if ask(None, &mut n) != ERROR_SUCCESS {
            return Vec::new();
        }
        let mut out = vec![0u8; n as usize];
        if ask(Some(out.as_mut_ptr() as *mut _), &mut n) != ERROR_SUCCESS {
            return Vec::new();
        }
        out.truncate(n as usize);
        out
    }
}

// how many desktops there are, and which one is showing. Explorer only writes the list
// once there's more than one
pub fn read() -> (usize, usize) {
    let ids = read_bytes(w!("VirtualDesktopIDs"));
    let now = read_bytes(w!("CurrentVirtualDesktop"));
    let n = ids.len() / 16;
    if n < 2 {
        return (1, 0);
    }
    (n, ids.chunks(16).position(|id| id == now.as_slice()).unwrap_or(0))
}

fn press(keys: &[VIRTUAL_KEY]) {
    let one = |vk: VIRTUAL_KEY, up: bool| {
        let mut flags = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
        // arrows are extended keys, without it they'd be the number pad's
        if [VK_LEFT, VK_RIGHT, VK_LWIN].contains(&vk) {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: flags, ..Default::default() } },
        }
    };
    let mut all: Vec<INPUT> = keys.iter().map(|&k| one(k, false)).collect();
    all.extend(keys.iter().rev().map(|&k| one(k, true)));
    unsafe { SendInput(&all, size_of::<INPUT>() as i32) };
}

pub fn switch(to: usize) {
    let (n, now) = read();
    if to >= n {
        return;
    }
    let arrow = if to > now { VK_RIGHT } else { VK_LEFT };
    for _ in 0..to.abs_diff(now) {
        press(&[VK_LCONTROL, VK_LWIN, arrow]);
    }
}

// past five the dots get hard to tell apart
pub const max_desktops: usize = 5;

pub fn add() {
    if read().0 >= max_desktops {
        return;
    }
    press(&[VK_LCONTROL, VK_LWIN, VK_D]);
}

// Windows only closes the desktop that's showing, so go there first. Its windows move
// over to the desktop next to it
pub fn close(i: usize) {
    switch(i);
    press(&[VK_LCONTROL, VK_LWIN, VK_F4]);
}

// the same as Win+D, sent to the hidden Windows taskbar, which still listens
pub fn show_desktop() {
    unsafe {
        if let Ok(tray) = FindWindowW(w!("Shell_TrayWnd"), None) {
            let _ = PostMessageW(Some(tray), WM_COMMAND, WPARAM(407), LPARAM(0));
        }
    }
}
