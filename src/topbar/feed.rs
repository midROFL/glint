use crate::apps::{self, Icon};
use std::collections::HashMap;
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::Duration;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::UI::Notifications::Management::*;
use windows::UI::Notifications::*;

pub const WM_FEED: u32 = WM_APP + 20;

#[derive(Clone, PartialEq)]
pub struct Win {
    pub hwnd: isize,
    pub title: String,
    pub key: String,
    // Windows with the same value belong to one app.
    pub app: String,
    // Windows app id, if it has one, and the program's path. Lower case.
    pub aumid: String,
    pub exe: String,
    pub minimized: bool,
    pub icon: Option<Arc<Icon>>,
}

#[derive(Clone, Default, PartialEq)]
pub struct Snap {
    pub wins: Vec<Win>,
    pub active: isize,
    pub fullscreen: bool,
}

impl Snap {
    pub fn groups(&self) -> Vec<Vec<&Win>> {
        let mut out: Vec<Vec<&Win>> = Vec::new();
        for w in &self.wins {
            match out.iter_mut().find(|g| g[0].app == w.app) {
                Some(g) => g.push(w),
                None => out.push(vec![w]),
            }
        }
        out
    }
}

#[derive(Clone, PartialEq)]
pub struct Note {
    pub id: u32,
    pub app: String,
    pub aumid: String,
    pub title: String,
    pub body: String,
}

pub enum Feed {
    Snap(Snap),
    // newest first. `None` means Windows denied access
    Notes(Option<Vec<Note>>),
    Tray(Vec<crate::tray::TrayIcon>),
    Settings(crate::settings::State),
    // the wallpaper picture, if there is one, and the color to use
    Wall(Option<Icon>, Option<u32>),
    // the same for the other monitors
    Walls(Vec<(RECT, Option<Icon>)>),
    Page(crate::links::Page, crate::links::Info),
    Media(Option<crate::media::Media>),
    Pins(Vec<crate::pins::Pin>, Vec<String>),
    Sounds(Vec<crate::mixer::Sound>),
    Progress(isize, Step),
}

// what an app says about its progress bar on the taskbar
pub enum Step {
    State(u32),
    Value(f32),
}

pub fn class_of(h: HWND) -> String {
    let mut b = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut b) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

unsafe extern "system" fn collect(h: HWND, lp: LPARAM) -> BOOL {
    (*(lp.0 as *mut Vec<HWND>)).push(h);
    true.into()
}

pub fn all_windows() -> Vec<HWND> {
    let mut v: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut v as *mut _ as isize));
    }
    v
}

pub fn is_ours(h: HWND) -> bool {
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut pid));
        pid == GetCurrentProcessId()
    }
}

pub fn is_app(h: HWND) -> bool {
    belongs_on_bar(h).is_some()
}

// the same rules Alt+Tab uses, roughly
fn belongs_on_bar(h: HWND) -> Option<(u32, String)> {
    unsafe {
        if !IsWindowVisible(h).as_bool() {
            return None;
        }
        let ex = WINDOW_EX_STYLE(GetWindowLongPtrW(h, GWL_EXSTYLE) as u32);
        let forced = ex.contains(WS_EX_APPWINDOW);
        let owned = GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid());
        if !forced && (owned || ex.contains(WS_EX_TOOLWINDOW) || ex.contains(WS_EX_NOACTIVATE)) {
            return None;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
        if cloaked != 0 {
            return None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid == GetCurrentProcessId() || is_desktop(h) {
            return None;
        }
        let mut b = [0u16; 256];
        let n = GetWindowTextW(h, &mut b);
        (n > 0).then(|| (pid, String::from_utf16_lossy(&b[..n as usize])))
    }
}

fn aumid(h: HWND) -> Option<String> {
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(h).ok()?;
        let v = store.GetValue(&PKEY_AppUserModel_ID).ok()?;
        let p = PropVariantToStringAlloc(&v).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.filter(|s| !s.is_empty())
    }
}

pub fn exe_path(pid: u32) -> Option<String> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut b = [0u16; 1024];
        let mut n = b.len() as u32;
        let r = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n);
        let _ = CloseHandle(p);
        r.ok()?;
        Some(String::from_utf16_lossy(&b[..n as usize]))
    }
}

fn window_icon(h: HWND, pid: u32) -> Option<Icon> {
    // store apps all share one host window, so ask the apps folder
    if class_of(h) == "ApplicationFrameWindow" {
        if let Some(i) = aumid(h).and_then(|id| apps::icon_for(&format!("shell:AppsFolder\\{id}")))
        {
            return Some(i);
        }
    }
    unsafe {
        let mut r = 0usize;
        SendMessageTimeoutW(
            h,
            WM_GETICON,
            WPARAM(ICON_BIG as usize),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            60,
            Some(&mut r),
        );
        if r == 0 {
            r = GetClassLongPtrW(h, GCLP_HICON);
        }
        if r != 0 {
            if let Some(i) = apps::from_hicon(HICON(r as *mut _)) {
                return Some(i);
            }
        }
    }
    exe_path(pid).and_then(|p| apps::icon_for(&p))
}

pub fn process_aumid(pid: u32) -> Option<String> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut b = [0u16; 256];
        let mut n = b.len() as u32;
        let r = GetApplicationUserModelId(p, &mut n, Some(PWSTR(b.as_mut_ptr())));
        let _ = CloseHandle(p);
        (r == ERROR_SUCCESS && n > 1).then(|| String::from_utf16_lossy(&b[..n as usize - 1]))
    }
}

// (what identifies the app, its id, its program), all lower case.
fn identity(h: HWND, pid: u32) -> (String, String, String) {
    let exe = exe_path(pid).unwrap_or_default().to_lowercase();
    let id = aumid(h).or_else(|| process_aumid(pid)).unwrap_or_default().to_lowercase();
    let app = [&id, &exe].into_iter().find(|s| !s.is_empty()).cloned();
    (app.unwrap_or_else(|| format!("pid-{pid}")), id, exe)
}
pub fn is_desktop(h: HWND) -> bool {
    matches!(class_of(h).as_str(), "Progman" | "WorkerW")
}

pub fn is_fullscreen(h: HWND) -> bool {
    if h.is_invalid() || is_desktop(h) || class_of(h) == "XamlExplorerHostIslandWindow" {
        return false;
    }
    unsafe {
        let mon = MonitorFromWindow(h, MONITOR_DEFAULTTONULL);
        if mon != MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) {
            return false;
        }
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        GetMonitorInfoW(mon, &mut mi).as_bool() && covers(h, &mi.rcMonitor)
    }
}

pub fn covers(h: HWND, m: &RECT) -> bool {
    let mut r = RECT::default();
    let known = unsafe { GetWindowRect(h, &mut r).is_ok() };
    known && r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
}

type Cache = HashMap<String, ((String, String, String), Option<Arc<Icon>>)>;

pub fn snapshot(prev: &Snap, cache: &mut Cache) -> Snap {
    let mut found: Vec<Win> = all_windows()
        .into_iter()
        .filter_map(|h| {
            let (pid, title) = belongs_on_bar(h)?;
            let key = format!("win-{:x}-{pid}", h.0 as usize);
            let ((app, aumid, exe), icon) = cache
                .entry(key.clone())
                .or_insert_with(|| (identity(h, pid), window_icon(h, pid).map(Arc::new)))
                .clone();
            let minimized = unsafe { IsIconic(h).as_bool() };
            Some(Win { hwnd: h.0 as isize, title, key, app, aumid, exe, minimized, icon })
        })
        .collect();
    cache.retain(|k, _| found.iter().any(|w| &w.key == k));
    // The front window on the main screen still counts while another monitor has focus,
    // so a fullscreen video stays on top when you click something next to it
    let main = unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) };
    let on_main = |h: HWND| unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) } == main;
    let front =
        found.iter().filter(|w| !w.minimized).map(|w| HWND(w.hwnd as *mut _)).find(|&h| on_main(h));
    let place = |w: &Win| prev.wins.iter().position(|p| p.key == w.key).unwrap_or(usize::MAX);
    found.sort_by_key(place);
    let fg = unsafe { GetForegroundWindow() };
    // with the launcher open over a game you probably want the bars too
    let fullscreen = is_fullscreen(fg) || !is_ours(fg) && front.is_some_and(is_fullscreen);
    Snap { wins: found, active: fg.0 as isize, fullscreen }
}

fn post(target: isize) -> bool {
    unsafe { PostMessageW(Some(HWND(target as *mut _)), WM_FEED, WPARAM(0), LPARAM(0)).is_ok() }
}

pub fn watch_windows(tx: Sender<Feed>, target: isize) {
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let (mut last, mut cache) = (Snap::default(), HashMap::new());
        loop {
            let s = snapshot(&last, &mut cache);
            if s != last {
                if tx.send(Feed::Snap(s.clone())).is_err() || !post(target) {
                    return;
                }
                last = s;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    });
}

fn notes() -> Result<Vec<Note>> {
    let l = UserNotificationListener::Current()?;
    if l.GetAccessStatus()? != UserNotificationListenerAccessStatus::Allowed {
        return Err(E_ACCESSDENIED.into());
    }
    let mut out: Vec<(i64, Note)> = Vec::new();
    for n in &l.GetNotificationsAsync(NotificationKinds::Toast)?.join()? {
        // one bad notification shouldn't hide the rest
        if let Ok(note) = read_note(&n) {
            out.push((n.CreationTime().map(|t| t.UniversalTime).unwrap_or(0), note));
        }
    }
    out.sort_by_key(|n| std::cmp::Reverse(n.0));
    Ok(out.into_iter().map(|n| n.1).collect())
}

fn read_note(n: &UserNotification) -> Result<Note> {
    let binding =
        n.Notification()?.Visual()?.GetBinding(&KnownNotificationBindings::ToastGeneric()?)?;
    let mut lines = Vec::new();
    for t in &binding.GetTextElements()? {
        lines.push(t.Text()?.to_string());
    }
    let info = n.AppInfo();
    Ok(Note {
        id: n.Id()?,
        app: info
            .as_ref()
            .ok()
            .and_then(|i| i.DisplayInfo().ok()?.DisplayName().ok())
            .map(|s| s.to_string())
            .unwrap_or_default(),
        aumid: info
            .ok()
            .and_then(|i| i.AppUserModelId().ok())
            .map(|s| s.to_string())
            .unwrap_or_default(),
        title: lines.first().cloned().unwrap_or_default(),
        body: lines.get(1..).unwrap_or_default().join(" ").replace(['\r', '\n'], " "),
    })
}

pub fn watch_notes(tx: Sender<Feed>, target: isize) {
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        // Windows decides; a refusal shows up below as "no access".
        if let Ok(l) = UserNotificationListener::Current() {
            if l.GetAccessStatus() == Ok(UserNotificationListenerAccessStatus::Unspecified) {
                let _ = l.RequestAccessAsync().and_then(|a| a.join());
            }
        }
        let mut last: Option<Option<Vec<Note>>> = None;
        loop {
            let now = notes().ok();
            if last.as_ref() != Some(&now) {
                if tx.send(Feed::Notes(now.clone())).is_err() || !post(target) {
                    return;
                }
                last = Some(now);
            }
            std::thread::sleep(Duration::from_millis(1000));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_group_by_app_in_first_seen_order() {
        let win = |hwnd, app: &str| Win {
            hwnd,
            title: String::new(),
            key: hwnd.to_string(),
            app: app.into(),
            aumid: String::new(),
            exe: String::new(),
            minimized: false,
            icon: None,
        };
        let snap = Snap {
            wins: vec![win(1, "files"), win(2, "web"), win(3, "files")],
            ..Default::default()
        };
        let got: Vec<Vec<isize>> =
            snap.groups().iter().map(|g| g.iter().map(|w| w.hwnd).collect()).collect();
        assert_eq!(got, vec![vec![1, 3], vec![2]]);
    }
}
