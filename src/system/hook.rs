// detects a lone Windows-key tap. Every shortcut that uses Win passes through.
// It also takes Alt+Tab, the volume keys, and the number keys while a window is
// dragged with Shift

use crate::popup::{self, Key};
use crate::{config, desk, hogs, snap, switcher};
use std::cell::{Cell, RefCell};
use windows::Win32::Foundation::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_TOGGLE: u32 = WM_APP + 1;
pub const WM_CLIPS: u32 = WM_APP + 7;
pub const magic: usize = 0x474C_4E54;
const lwin: u32 = 0x5B;
const rwin: u32 = 0x5C;
// an unused key, pressing it while Win is down keeps Start closed
const mask_key: u16 = 0xE8;

#[derive(Default)]
pub struct WinTap {
    down: bool,
    alone: bool,
}

impl WinTap {
    // `held` is the key's state before this event; `mods` is whether Ctrl/Alt/Shift is held.
    pub fn event(&mut self, vk: u32, is_down: bool, held: bool, mods: bool) -> bool {
        let is_win = vk == lwin || vk == rwin;
        if is_win && is_down {
            // `held == false` means a fresh press, even if we missed the last
            // release (for example Win+L, where it happens on the lock screen).
            if !self.down || !held {
                self.down = true;
                self.alone = !mods;
            }
            false
        } else if is_win {
            let tap = self.down && self.alone;
            *self = Self::default();
            tap
        } else {
            if is_down {
                self.alone = false;
            }
            false
        }
    }
}

thread_local! {
    static HOOK: Cell<HHOOK> = const { Cell::new(HHOOK(std::ptr::null_mut())) };
    static TARGET: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static STATE: RefCell<WinTap> = RefCell::new(WinTap::default());
    static SWITCHING: Cell<bool> = const { Cell::new(false) };
}

pub fn stop_switching() {
    SWITCHING.set(false);
}

// without this, letting go of Alt would open the menu of the window in use
pub fn mask() {
    let seq = [key(mask_key, false), key(mask_key, true)];
    unsafe { SendInput(&seq, size_of::<INPUT>() as i32) };
}

fn volume_key(vk: VIRTUAL_KEY) -> Option<Key> {
    let bright = held(VK_CONTROL);
    Some(match vk {
        VK_VOLUME_MUTE => Key::Mute,
        VK_VOLUME_UP if bright => Key::Brightness(0.05),
        VK_VOLUME_DOWN if bright => Key::Brightness(-0.05),
        VK_VOLUME_UP => Key::Volume(0.02),
        VK_VOLUME_DOWN => Key::Volume(-0.02),
        _ => return None,
    })
}

// true when the key is ours and nobody else should see it
fn take(vk: VIRTUAL_KEY, is_down: bool, alt: bool) -> bool {
    if let Some(key) = volume_key(vk).filter(|_| config::POPUP.get()) {
        if is_down {
            popup::press(key);
        }
        return true;
    }
    if SWITCHING.get() {
        if !is_down {
            if [VK_LMENU, VK_RMENU, VK_MENU].contains(&vk) {
                SWITCHING.set(false);
                switcher::tell(switcher::WM_DONE, false);
            }
            return vk == VK_TAB;
        }
        match vk {
            VK_TAB => switcher::tell(switcher::WM_STEP, held(VK_SHIFT)),
            VK_LEFT => switcher::tell(switcher::WM_STEP, true),
            VK_RIGHT => switcher::tell(switcher::WM_STEP, false),
            VK_ESCAPE => {
                SWITCHING.set(false);
                switcher::tell(switcher::WM_CANCEL, false);
            }
            _ => return false,
        }
        return true;
    }
    let digit = vk.0.wrapping_sub(VK_1.0) as usize;
    if is_down && snap::dragging() && held(VK_SHIFT) && digit < snap::layouts.len() {
        snap::tell(snap::WM_LAYOUT, digit);
        return true;
    }
    // Windows keeps these for itself, so they can't be registered the usual way
    if is_down && (held(VK_LWIN) || held(VK_RWIN)) && !held(VK_CONTROL) {
        match vk {
            VK_V if held(VK_SHIFT) && !alt && config::CLIPS.get() => unsafe {
                let _ = PostMessageW(Some(TARGET.get()), WM_CLIPS, WPARAM(0), LPARAM(0));
            },
            VK_LEFT | VK_RIGHT if alt && !held(VK_SHIFT) && config::SNAP.get() => {
                snap::tell(snap::WM_STEP, (vk == VK_RIGHT) as usize);
            }
            _ => return false,
        }
        mask();
        return true;
    }
    // Windows leaves the Alt flag off when Ctrl is down too, since together they can be AltGr
    if is_down && vk == VK_END && held(VK_MENU) && held(VK_CONTROL) && config::QUIT.get() {
        std::thread::spawn(hogs::force_quit);
        return true;
    }
    let alone = !held(VK_CONTROL) && !held(VK_LWIN) && !held(VK_RWIN);
    // games get the one from Windows
    if is_down && vk == VK_TAB && alt && alone && config::SWITCHER.get() && !desk::fullscreen() {
        SWITCHING.set(true);
        mask();
        switcher::tell(switcher::WM_STEP, held(VK_SHIFT));
        return true;
    }
    false
}

pub fn install(target: HWND) -> bool {
    remove();
    TARGET.set(target);
    STATE.with(|s| *s.borrow_mut() = WinTap::default());
    match unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(proc), None, 0) } {
        Ok(h) => {
            HOOK.set(h);
            true
        }
        Err(_) => false,
    }
}

pub fn remove() {
    let h = HOOK.replace(HHOOK(std::ptr::null_mut()));
    if !h.is_invalid() {
        unsafe {
            let _ = UnhookWindowsHookEx(h);
        }
    }
}

fn held(vk: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(vk.0 as i32) < 0 }
}

fn key(vk: u16, up: bool) -> INPUT {
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    if vk as u32 == lwin || vk as u32 == rwin {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: magic,
            },
        },
    }
}

pub fn paste() {
    let (ctrl, v) = (VK_CONTROL.0, VK_V.0);
    let seq = [key(ctrl, false), key(v, false), key(v, true), key(ctrl, true)];
    unsafe { SendInput(&seq, size_of::<INPUT>() as i32) };
}

unsafe extern "system" fn proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let k = &*(lp.0 as *const KBDLLHOOKSTRUCT);
        if k.dwExtraInfo != magic {
            let is_down = matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            let vk = VIRTUAL_KEY(k.vkCode as u16);
            if take(vk, is_down, k.flags.contains(LLKHF_ALTDOWN)) {
                return LRESULT(1);
            }
            let mods = held(VK_CONTROL) || held(VK_MENU) || held(VK_SHIFT);
            let was = held(VIRTUAL_KEY(k.vkCode as u16));
            let tap = STATE.with(|s| match s.try_borrow_mut() {
                Ok(mut s) => s.event(k.vkCode, is_down, was, mods),
                Err(_) => false,
            });
            if tap {
                // replace the release with: mask key, then the same release
                let seq = [key(mask_key, false), key(mask_key, true), key(k.vkCode as u16, true)];
                let sent = SendInput(&seq, size_of::<INPUT>() as i32);
                let _ = PostMessageW(Some(TARGET.get()), WM_TOGGLE, WPARAM(0), LPARAM(0));
                // only eat the real release if ours was sent, or Win gets stuck
                if sent == seq.len() as u32 {
                    return LRESULT(1);
                }
            }
        }
    }
    CallNextHookEx(None, code, wp, lp)
}

#[cfg(test)]
mod tests {
    use super::*;
    const E: u32 = 0x45;

    #[test]
    fn lone_tap_with_autorepeat() {
        let mut t = WinTap::default();
        assert!(!t.event(lwin, true, false, false));
        assert!(!t.event(lwin, true, true, false));
        assert!(t.event(lwin, false, true, false));
    }

    #[test]
    fn shortcuts_pass_through() {
        let mut t = WinTap::default();
        t.event(lwin, true, false, false);
        t.event(E, true, false, false);
        t.event(E, false, true, false);
        // auto-repeat after the shortcut must not re-arm it
        t.event(lwin, true, true, false);
        assert!(!t.event(lwin, false, true, false));
    }

    #[test]
    fn modifier_first_is_not_a_tap() {
        let mut t = WinTap::default();
        t.event(lwin, true, false, true);
        assert!(!t.event(lwin, false, true, true));
    }

    #[test]
    fn recovers_after_missed_release() {
        let mut t = WinTap::default();
        t.event(lwin, true, false, false);
        t.event(0x4C, true, false, false); // Win+L, release never seen
        t.event(lwin, true, false, false);
        assert!(t.event(lwin, false, true, false));
    }
}
