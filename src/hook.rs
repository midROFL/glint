// detects a lone Windows-key tap. Every shortcut that uses Win passes through

use std::cell::{Cell, RefCell};
use windows::Win32::Foundation::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_TOGGLE: u32 = WM_APP + 1;
const magic: usize = 0x474C_4E54;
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

unsafe extern "system" fn proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let k = &*(lp.0 as *const KBDLLHOOKSTRUCT);
        if k.dwExtraInfo != magic {
            let is_down = matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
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
