// Collects other apps' tray icons.
//
// Apps send icon updates to the first window of class `Shell_TrayWnd`. We put a
// hidden one in front of Explorer's, note the icons, and pass every message on
// to Explorer, so its own tray keeps working. If Glint exits, the window goes
// away and apps talk to Explorer directly again.
//
// Progress bars on taskbar icons arrive the same way, through another window that
// apps find by a property on the first one.

use crate::apps::{self, Icon};
use crate::feed::{Feed, Step, WM_FEED};
use crate::taskbar;
use std::cell::RefCell;
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::Duration;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{SHAllocShared, SHFreeShared, SHLockShared, SHUnlockShared};
use windows::Win32::UI::WindowsAndMessaging::*;

const cls: PCWSTR = w!("Shell_TrayWnd");
const list_cls: PCWSTR = w!("GlintTaskList");
const list_prop: PCWSTR = w!("TaskbandHWND");
const WM_PROGRESS_VALUE: u32 = WM_USER + 64;
const WM_PROGRESS_STATE: u32 = WM_USER + 65;
const magic: u32 = 0x3475_3423;

#[derive(Clone, PartialEq)]
pub struct TrayIcon {
    pub hwnd: u32,
    pub uid: u32,
    guid: Option<[u8; 16]>,
    callback: u32,
    version: u32,
    hidden: bool,
    pub tip: String,
    pub icon: Option<Arc<Icon>>,
    // changes whenever the picture does
    pub key: String,
}

#[derive(Debug, Default, PartialEq)]
struct Update {
    action: u32, // NIM_*
    hwnd: u32,
    uid: u32,
    callback: Option<u32>,
    hicon: Option<u32>,
    tip: Option<String>,
    hidden: Option<bool>,
    version: u32,
    guid: Option<[u8; 16]>,
}

const ADD: u32 = 0;
const MODIFY: u32 = 1;
const DELETE: u32 = 2;
const SET_VERSION: u32 = 4;

// layout: signature, action, then NOTIFYICONDATAW with 32-bit handles
fn parse(b: &[u8]) -> Option<Update> {
    let u32_at = |o: usize| Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?));
    if u32_at(0)? != magic {
        return None;
    }
    let flags = u32_at(20)?;
    let on = |bit: u32| flags & bit != 0;
    let tip = || -> Option<String> {
        let w: Vec<u16> = b
            .get(32..288)?
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let end = w.iter().position(|&c| c == 0).unwrap_or(w.len());
        Some(String::from_utf16_lossy(&w[..end]))
    };
    Some(Update {
        action: u32_at(4)?,
        hwnd: u32_at(12)?,
        uid: u32_at(16)?,
        callback: if on(1) { u32_at(24) } else { None },
        hicon: if on(2) { u32_at(28) } else { None },
        tip: if on(4) { tip() } else { None },
        hidden: if on(8) && u32_at(292)? & 1 != 0 { Some(u32_at(288)? & 1 != 0) } else { None },
        version: u32_at(808).unwrap_or(0),
        guid: if on(0x20) { b.get(944..960).and_then(|g| g.try_into().ok()) } else { None },
    })
}

struct Tray {
    icons: Vec<TrayIcon>,
    revision: u32,
    tx: Sender<Feed>,
    target: isize,
    me: HWND,
    // the last progress passed on, so repeats aren't
    percent: (isize, usize),
}

thread_local! {
    static TRAY: RefCell<Option<Tray>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Tray) -> R) -> Option<R> {
    TRAY.with(|t| t.try_borrow_mut().ok().and_then(|mut t| t.as_mut().map(f)))
}

impl Tray {
    fn apply(&mut self, u: Update, picture: Option<Arc<Icon>>) -> bool {
        let found = self.icons.iter().position(|i| match (&u.guid, &i.guid) {
            (Some(a), Some(b)) => a == b,
            _ => i.hwnd == u.hwnd && i.uid == u.uid,
        });
        match (u.action, found) {
            (DELETE, Some(i)) => {
                self.icons.remove(i);
                return true;
            }
            (SET_VERSION, Some(i)) => {
                self.icons[i].version = u.version;
                return false;
            }
            (ADD | MODIFY, _) => {}
            _ => return false,
        }
        let i = found.unwrap_or_else(|| {
            self.icons.push(TrayIcon {
                hwnd: u.hwnd,
                uid: u.uid,
                guid: u.guid,
                callback: 0,
                version: 0,
                hidden: false,
                tip: String::new(),
                icon: None,
                key: String::new(),
            });
            self.icons.len() - 1
        });
        let before = self.icons[i].clone();
        let t = &mut self.icons[i];
        t.hwnd = u.hwnd;
        t.uid = u.uid;
        if let Some(c) = u.callback {
            t.callback = c;
        }
        if let Some(s) = u.tip {
            t.tip = s.lines().next().unwrap_or_default().to_string();
        }
        if let Some(h) = u.hidden {
            t.hidden = h;
        }
        if picture.is_some() && picture != t.icon {
            self.revision += 1;
            t.icon = picture;
            t.key = format!("tray-{}", self.revision);
        }
        *t != before
    }

    fn publish(&self) {
        let list = self.icons.iter().filter(|i| !i.hidden && i.icon.is_some()).cloned().collect();
        self.send(Feed::Tray(list));
    }

    fn progress(&mut self, hwnd: isize, msg: u32, v: usize) {
        if msg == WM_PROGRESS_STATE {
            self.percent = (0, 0);
            return self.send(Feed::Progress(hwnd, Step::State(v as u32)));
        }
        // it goes up to 0xFFFE
        let percent = (hwnd, (v.min(0xFFFE) * 100) / 0xFFFE);
        if percent != self.percent {
            self.percent = percent;
            self.send(Feed::Progress(hwnd, Step::Value(percent.1 as f32 / 100.0)));
        }
    }

    fn send(&self, f: Feed) {
        let _ = self.tx.send(f);
        unsafe {
            let _ = PostMessageW(Some(HWND(self.target as *mut _)), WM_FEED, WPARAM(0), LPARAM(0));
        }
    }

    fn prune(&mut self) {
        let n = self.icons.len();
        self.icons.retain(|i| unsafe { IsWindow(Some(handle(i.hwnd))).as_bool() });
        if self.icons.len() != n {
            self.publish();
        }
    }
}

fn handle(h: u32) -> HWND {
    HWND(h as i32 as isize as *mut _)
}

fn forward(msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    taskbar::tray().map_or(LRESULT(0), |t| pass_on(t, msg, wp, lp))
}

fn pass_on(to: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let mut r = 0usize;
    unsafe {
        SendMessageTimeoutW(to, msg, wp, lp, SMTO_ABORTIFHUNG, 2000, Some(&mut r));
    }
    LRESULT(r as isize)
}

unsafe extern "system" fn list_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if !(WM_USER..0xC000).contains(&msg) {
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    if matches!(msg, WM_PROGRESS_VALUE | WM_PROGRESS_STATE) {
        with(|t| t.progress(wp.0 as isize, msg, lp.0 as usize));
    }
    let theirs = taskbar::tray().map(|t| GetPropW(t, list_prop)).filter(|h| !h.is_invalid());
    theirs.map_or(LRESULT(0), |h| pass_on(HWND(h.0), msg, wp, lp))
}

// Screen-edge requests (SHAppBarMessage) answer through memory shared with the
// window that receives them, which is now ours. Share a copy with Explorer
// instead, then copy its answer back for the caller.
unsafe fn forward_appbar(wp: WPARAM, c: &COPYDATASTRUCT) -> Option<LRESULT> {
    let size = 40; // APPBARDATA with a 32-bit window handle
    if c.cbData < 60 || c.lpData.is_null() {
        return None;
    }
    let mut msg = std::slice::from_raw_parts(c.lpData as *const u8, c.cbData as usize).to_vec();
    let shared = u64::from_le_bytes(msg[48..56].try_into().ok()?);
    let source = u32::from_le_bytes(msg[56..60].try_into().ok()?);
    if shared == 0 {
        return None; // nothing to answer through: plain forwarding is enough
    }
    let theirs = HANDLE(shared as *mut _);
    let me = std::process::id();
    let mut owner = source;
    let mut view = SHLockShared(theirs, owner);
    if view.is_null() {
        owner = me;
        view = SHLockShared(theirs, owner);
    }
    if view.is_null() {
        return None;
    }
    let mut explorer = 0;
    GetWindowThreadProcessId(taskbar::tray()?, Some(&mut explorer));
    let copy = SHAllocShared(Some(view), size as u32, explorer);
    let mut result = None;
    if !copy.is_invalid() {
        msg[48..56].copy_from_slice(&(copy.0 as u64).to_le_bytes());
        msg[56..60].copy_from_slice(&me.to_le_bytes());
        let data = COPYDATASTRUCT {
            dwData: c.dwData,
            cbData: c.cbData,
            lpData: msg.as_mut_ptr() as *mut _,
        };
        let r = forward(WM_COPYDATA, wp, LPARAM(&data as *const _ as isize));
        let answer = SHLockShared(copy, explorer);
        if !answer.is_null() {
            std::ptr::copy_nonoverlapping(answer as *const u8, view as *mut u8, size);
            let _ = SHUnlockShared(answer);
            result = Some(r);
        }
        let _ = SHFreeShared(copy, explorer);
    }
    let _ = SHUnlockShared(view);
    result
}
unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_COPYDATA => {
            let c = &*(lp.0 as *const COPYDATASTRUCT);
            if c.dwData == 0 {
                if let Some(r) = forward_appbar(wp, c) {
                    return r;
                }
            }
            let mut handled = false;
            if c.dwData == 1 && !c.lpData.is_null() {
                let bytes = std::slice::from_raw_parts(c.lpData as *const u8, c.cbData as usize);
                if let Some(u) = parse(bytes) {
                    handled = matches!(u.action, ADD | MODIFY | DELETE | SET_VERSION);
                    // read it now, the sender may destroy it right after
                    let picture = u
                        .hicon
                        .filter(|&h| h != 0)
                        .and_then(|h| apps::from_hicon(HICON(h as i32 as isize as *mut _)))
                        .map(Arc::new);
                    with(|t| {
                        if t.apply(u, picture) {
                            t.publish();
                        }
                    });
                }
            }
            let r = forward(msg, wp, lp);
            if handled {
                LRESULT(1)
            } else {
                r
            }
        }
        WM_TIMER => {
            with(|t| {
                t.prune();
                // stay the window apps find first
                if FindWindowW(cls, None).ok() != Some(t.me) {
                    let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
                    let _ = SetWindowPos(t.me, Some(HWND_TOPMOST), 0, 0, 0, 0, keep);
                }
            });
            LRESULT(0)
        }
        WM_COMMAND | WM_USER..=0xBFFF => forward(msg, wp, lp),
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

// runs on its own thread so apps never wait on drawing
pub fn watch(tx: Sender<Feed>, target: isize) {
    std::thread::spawn(move || unsafe {
        // another shell (RetroBar, for example) already does this: wait for it to go
        while taskbar::other_shell() || taskbar::tray().is_none() {
            std::thread::sleep(Duration::from_secs(3));
        }
        let _ = host(tx, target);
    });
}

unsafe fn host(tx: Sender<Feed>, target: isize) -> Result<()> {
    let instance: HINSTANCE = GetModuleHandleW(None)?.into();
    let class = WNDCLASSW {
        lpfnWndProc: Some(wndproc),
        hInstance: instance,
        lpszClassName: cls,
        ..Default::default()
    };
    RegisterClassW(&class);
    let r = taskbar::rect().unwrap_or_default();
    let me = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        cls,
        w!(""),
        WS_POPUP,
        r.left,
        r.top,
        r.right - r.left,
        r.bottom - r.top,
        None,
        None,
        Some(instance),
        None,
    )?;
    let class = WNDCLASSW { lpfnWndProc: Some(list_proc), lpszClassName: list_cls, ..class };
    RegisterClassW(&class);
    let list = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        list_cls,
        w!(""),
        WS_POPUP,
        0,
        0,
        0,
        0,
        None,
        None,
        Some(instance),
        None,
    )?;
    SetPropW(me, list_prop, Some(HANDLE(list.0)))?;
    let tray = Tray { icons: Vec::new(), revision: 0, tx, target, me, percent: (0, 0) };
    TRAY.with(|t| *t.borrow_mut() = Some(tray));
    let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    let _ = SetWindowPos(me, Some(HWND_TOPMOST), 0, 0, 0, 0, keep);
    SetTimer(Some(me), 1, 500, None);
    // ask running apps to register their icons again, now that we can hear them
    let _ = SendNotifyMessageW(
        HWND_BROADCAST,
        RegisterWindowMessageW(w!("TaskbarCreated")),
        WPARAM(0),
        LPARAM(0),
    );
    let mut m = MSG::default();
    while GetMessageW(&mut m, None, 0, 0).as_bool() {
        let _ = TranslateMessage(&m);
        DispatchMessageW(&m);
    }
    Ok(())
}

// the messages to deliver for one mouse event, as (wParam, lParam)
fn clicks(uid: u32, version: u32, mouse: u32, x: i32, y: i32) -> Vec<(usize, isize)> {
    let mut events = vec![mouse];
    match mouse {
        WM_LBUTTONUP if version >= 3 => events.push(WM_USER), // NIN_SELECT
        WM_RBUTTONUP if version >= 3 => events.push(WM_CONTEXTMENU),
        _ => {}
    }
    events
        .into_iter()
        .map(|e| {
            if version >= 4 {
                let at = (x as u16 as u32) | ((y as u16 as u32) << 16);
                (at as usize, (e | (uid << 16)) as i32 as isize)
            } else {
                (uid as usize, e as isize)
            }
        })
        .collect()
}

pub fn send(icon: &TrayIcon, mouse: u32) {
    if icon.callback == 0 {
        return;
    }
    unsafe {
        let h = handle(icon.hwnd);
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid); // so its menu can open and close properly
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        for (w, l) in clicks(icon.uid, icon.version, mouse, p.x, p.y) {
            let _ = SendNotifyMessageW(h, icon.callback, WPARAM(w), LPARAM(l));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(action: u32, flags: u32, tip: &str) -> Vec<u8> {
        let mut b = vec![0u8; 964];
        let mut put = |o: usize, v: u32| b[o..o + 4].copy_from_slice(&v.to_le_bytes());
        put(0, magic);
        put(4, action);
        put(12, 0x1234);
        put(16, 7);
        put(20, flags);
        put(24, 0x8001);
        put(28, 0x55);
        put(808, 4);
        for (i, c) in tip.encode_utf16().enumerate() {
            b[32 + i * 2..34 + i * 2].copy_from_slice(&c.to_le_bytes());
        }
        b
    }

    fn tray() -> Tray {
        let (tx, _) = std::sync::mpsc::channel();
        let me = HWND::default();
        Tray { icons: Vec::new(), revision: 0, tx, target: 0, me, percent: (0, 0) }
    }

    #[test]
    fn progress_is_passed_on_once_per_percent() {
        let mut t = tray();
        let (tx, rx) = std::sync::mpsc::channel();
        t.tx = tx;
        for v in [0x4000, 0x4001, 0xFFFE] {
            t.progress(5, WM_PROGRESS_VALUE, v);
        }
        t.progress(5, WM_PROGRESS_STATE, 4);
        let got: Vec<_> = rx
            .try_iter()
            .map(|f| match f {
                Feed::Progress(5, Step::Value(v)) => v,
                Feed::Progress(5, Step::State(s)) => s as f32,
                _ => -1.0,
            })
            .collect();
        assert_eq!(got, [0.25, 1.0, 4.0]);
    }

    #[test]
    fn reads_only_flagged_fields() {
        let u = parse(&message(ADD, 1 | 4, "Hello")).unwrap();
        assert_eq!((u.hwnd, u.uid, u.callback, u.hicon), (0x1234, 7, Some(0x8001), None));
        assert_eq!(u.tip.as_deref(), Some("Hello"));
    }

    #[test]
    fn bad_messages_are_ignored() {
        assert_eq!(parse(&[]), None);
        assert_eq!(parse(&[0; 964]), None);
        assert_eq!(
            parse(&message(ADD, 7, "x")[..40]),
            Some(Update { tip: None, ..parse(&message(ADD, 3, "")).unwrap() }).map(|mut u| {
                u.version = 0;
                u
            })
        );
    }

    #[test]
    fn add_version_delete() {
        let mut t = tray();
        assert!(t.apply(parse(&message(ADD, 5, "a")).unwrap(), None));
        assert!(!t.apply(parse(&message(MODIFY, 5, "a")).unwrap(), None));
        t.apply(parse(&message(SET_VERSION, 0, "")).unwrap(), None);
        assert_eq!((t.icons.len(), t.icons[0].version), (1, 4));
        assert!(t.apply(parse(&message(DELETE, 0, "")).unwrap(), None));
        assert!(t.icons.is_empty());
    }

    #[test]
    fn click_formats() {
        assert_eq!(clicks(7, 0, WM_RBUTTONUP, 1, 2), vec![(7, WM_RBUTTONUP as isize)]);
        let v4 = clicks(7, 4, WM_RBUTTONUP, 1, 2);
        assert_eq!(v4[1], (0x0002_0001, (WM_CONTEXTMENU | 7 << 16) as isize));
    }
}
