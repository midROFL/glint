// Apps on the taskbar: the Windows pins in their order, plus or minus what the
// user added or removed in Glint. Windows' own pins are only ever read.

use crate::apps::{self, Icon};
use crate::config;
use crate::feed::{Feed, Snap, Win, WM_FEED};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::EnhancedStorage::{PKEY_AppUserModel_ID, PKEY_Link_TargetParsingPath};
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

#[derive(Clone, Default)]
pub struct Pin {
    pub name: String,
    pub target: String,
    // cache key for the picture, and the pin's identity
    pub key: String,
    pub icon: Option<Arc<Icon>>,
    pub aumid: String,
    pub exe: String,
}

impl Pin {
    // whether two pins are the same app, however each was made
    pub fn same_app(&self, o: &Pin) -> bool {
        if !self.aumid.is_empty() && !o.aumid.is_empty() {
            return self.aumid == o.aumid;
        }
        self.target == o.target || (!self.exe.is_empty() && self.exe == o.exe)
    }

    fn same_id(&self, w: &Win) -> bool {
        !self.aumid.is_empty() && self.aumid == w.aumid
    }

    fn same_program(&self, w: &Win) -> bool {
        if self.aumid == "microsoft.windows.explorer" {
            return w.exe.ends_with("\\windows\\explorer.exe");
        }
        let Some((dir, name)) = self.exe.rsplit_once('\\') else { return false };
        // some apps pin an updater or a little starter, and the real program runs from a
        // versioned folder next to it, like discord\app-1.0.9275\discord.exe
        let rest = w.exe.strip_prefix(dir).and_then(|r| r.strip_prefix('\\')).unwrap_or("");
        if (name == "update.exe" && !rest.is_empty()) || rest.ends_with(&format!("\\{name}")) {
            return true;
        }
        // different ids with the same program: a web app and its browser
        self.exe == w.exe && (self.aumid.is_empty() || w.aumid.is_empty())
    }
}

pub struct BarItem<'a> {
    pub pin: Option<&'a Pin>,
    pub wins: Vec<&'a Win>,
}

impl BarItem<'_> {
    // stays the same while the app opens and closes
    pub fn id(&self) -> &str {
        self.pin.map_or_else(|| self.wins[0].app.as_str(), |p| p.key.as_str())
    }

    // the key, the names an icon pack knows it by, and the picture
    pub fn picture(&self) -> (&str, [&str; 2], Option<&Icon>) {
        match (self.pin, self.wins.first()) {
            (Some(p), _) if p.icon.is_some() => (&p.key, [&p.exe, &p.name], p.icon.as_deref()),
            (_, Some(w)) => (&w.key, [&w.exe, ""], w.icon.as_deref()),
            (Some(p), None) => (&p.key, [&p.exe, &p.name], None),
            (None, None) => ("", ["", ""], None),
        }
    }

    pub fn title(&self) -> String {
        match (self.wins.len(), self.pin) {
            (0, Some(p)) => p.name.clone(),
            (1, _) => self.wins[0].title.clone(),
            (n, _) => format!("{n} windows"),
        }
    }
}

// pinned apps, then everything else that is open, except where order says otherwise
pub fn items<'a>(snap: &'a Snap, pins: &'a [Pin], order: &[String]) -> Vec<BarItem<'a>> {
    let mut out: Vec<BarItem> =
        pins.iter().map(|p| BarItem { pin: Some(p), wins: Vec::new() }).collect();
    for group in snap.groups() {
        let find = |same: fn(&Pin, &Win) -> bool| pins.iter().position(|p| same(p, group[0]));
        match find(Pin::same_id).or_else(|| find(Pin::same_program)) {
            Some(i) => out[i].wins.extend(group),
            None => out.push(BarItem { pin: None, wins: group }),
        }
    }
    // anything never dragged keeps its usual place, after the rest
    out.sort_by_key(|i| order.iter().position(|o| o == i.id()).unwrap_or(usize::MAX));
    out
}

// the order after moving one icon. Apps that aren't showing are remembered too
pub fn reorder(showing: Vec<String>, from: usize, to: usize, old: &[String]) -> Vec<String> {
    let mut out = showing;
    if from < out.len() && to < out.len() {
        let id = out.remove(from);
        out.insert(to, id);
    }
    for o in old {
        if !out.contains(o) {
            out.push(o.clone());
        }
    }
    out.truncate(200);
    out
}

fn blob() -> Option<Vec<u8>> {
    let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Taskband");
    let mut n = 0u32;
    unsafe {
        let r = RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            w!("Favorites"),
            RRF_RT_REG_BINARY,
            None,
            None,
            Some(&mut n),
        );
        if r != ERROR_SUCCESS {
            return None;
        }
        let mut b = vec![0u8; n as usize];
        let r = RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            w!("Favorites"),
            RRF_RT_REG_BINARY,
            None,
            Some(b.as_mut_ptr() as *mut _),
            Some(&mut n),
        );
        b.truncate(n as usize);
        (r == ERROR_SUCCESS).then_some(b)
    }
}

// each entry is a zero byte, a length, then an item list; 0xFF ends them
fn entries(b: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut at = 0;
    while b.get(at) == Some(&0) {
        let Some(len) = b.get(at + 1..at + 5) else {
            break;
        };
        let len = u32::from_le_bytes(len.try_into().unwrap()) as usize;
        let Some(item) = at.checked_add(5 + len).and_then(|end| b.get(at + 5..end)) else {
            break;
        };
        if well_formed(item) {
            out.push(item);
        }
        at += 5 + len;
    }
    out
}

// the shell trusts these sizes, so check them first
fn well_formed(item: &[u8]) -> bool {
    let mut at = 0;
    while let Some(size) = item.get(at..at + 2) {
        let size = u16::from_le_bytes([size[0], size[1]]) as usize;
        if size == 0 {
            return at > 0;
        }
        if size < 2 {
            return false;
        }
        at += size;
    }
    false
}

fn read_pin(list: &[u8]) -> Result<Pin> {
    unsafe { make_pin(SHCreateItemFromIDList(list.as_ptr() as *const ITEMIDLIST)?, true) }
}

fn from_id(id: &str, icon: bool) -> Result<Pin> {
    let path = HSTRING::from(format!("shell:AppsFolder\\{id}"));
    let mut p = unsafe { make_pin(SHCreateItemFromParsingName(&path, None)?, icon)? };
    // always open and remember it the way the launcher does
    p.target = path.to_string();
    p.key = format!("pin-{}", p.target);
    Ok(p)
}

// enough to recognise an app; no picture, so it is quick
pub fn identify(id: &str) -> Option<Pin> {
    from_id(id, false).ok()
}

unsafe fn make_pin(item: IShellItem2, icon: bool) -> Result<Pin> {
    let text = |p: Result<PWSTR>| -> String {
        let Ok(p) = p else { return String::new() };
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    };
    let path = text(item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING));
    let id = text(item.GetString(&PKEY_AppUserModel_ID));
    let exe = text(item.GetString(&PKEY_Link_TargetParsingPath)).to_lowercase();
    let mut source: IShellItem = item.cast()?;
    let target = if std::path::Path::new(&path).exists() {
        path
    } else if id.is_empty() {
        return Err(E_FAIL.into()); // the shortcut is gone
    } else {
        // A Store app, or a missing shortcut whose app may still be installed.
        let app = format!("shell:AppsFolder\\{id}");
        source = SHCreateItemFromParsingName(&HSTRING::from(app.as_str()), None)?;
        app
    };
    Ok(Pin {
        name: text(item.GetDisplayName(SIGDN_NORMALDISPLAY)).trim_end_matches(".lnk").to_string(),
        key: format!("pin-{target}"),
        target,
        icon: if icon { apps::icon(&source).map(Arc::new) } else { None },
        aumid: id.to_lowercase(),
        exe,
    })
}

// ---- what the user changed in Glint ----

#[derive(Default, Debug, PartialEq, Clone)]
struct Prefs {
    added: Vec<String>,
    hidden: Vec<String>,
    // icons from left to right, once any has been dragged
    order: Vec<String>,
}

impl Prefs {
    fn parse(text: &str) -> Self {
        let mut p = Prefs::default();
        for line in text.lines() {
            match line.split_at_checked(1) {
                Some(("+", id)) if !id.is_empty() => p.added.push(id.into()),
                Some(("-", key)) if !key.is_empty() => p.hidden.push(key.into()),
                Some(("=", id)) if !id.is_empty() => p.order.push(id.into()),
                _ => {}
            }
        }
        p
    }

    fn text(&self) -> String {
        let added = self.added.iter().map(|a| format!("+{a}\n"));
        let hidden = self.hidden.iter().map(|h| format!("-{h}\n"));
        added.chain(hidden).chain(self.order.iter().map(|o| format!("={o}\n"))).collect()
    }

    fn load() -> Self {
        config::get("taskbar").map(|t| Self::parse(&t)).unwrap_or_default()
    }

    fn save(&self) {
        config::set("taskbar", &self.text());
    }

    // `app` is what `id` refers to; `windows` is every Windows pin.
    fn add(&mut self, id: &str, app: &Pin, windows: &[Pin]) {
        match windows.iter().find(|w| w.same_app(app)) {
            Some(w) => self.hidden.retain(|h| *h != w.key),
            None if !self.added.iter().any(|a| a == id) => self.added.push(id.into()),
            None => {}
        }
    }

    fn remove(&mut self, key: &str, windows: &[Pin]) {
        self.added.retain(|a| format!("pin-shell:AppsFolder\\{a}") != key);
        if windows.iter().any(|w| w.key == key) && !self.hidden.iter().any(|h| h == key) {
            self.hidden.push(key.into());
        }
    }

    // `windows` without the hidden ones, then the added ones not already there.
    fn apply(&self, windows: Vec<Pin>, added: Vec<Pin>) -> Vec<Pin> {
        let mut out: Vec<Pin> =
            windows.into_iter().filter(|w| !self.hidden.contains(&w.key)).collect();
        for a in added {
            if !out.iter().any(|p| p.same_app(&a)) {
                out.push(a);
            }
        }
        out
    }
}

pub enum Change {
    Add(String),
    Remove(String),
    Order(Vec<String>),
}

static CHANGES: OnceLock<Sender<Change>> = OnceLock::new();

pub fn change(c: Change) {
    if let Some(tx) = CHANGES.get() {
        let _ = tx.send(c);
    }
}

fn windows_pins() -> Vec<Pin> {
    let Some(b) = blob() else { return Vec::new() };
    let mut pins: Vec<Pin> = Vec::new();
    for e in entries(&b) {
        match read_pin(e) {
            Ok(p) if pins.iter().all(|q| q.key != p.key) => pins.push(p),
            _ => {}
        }
    }
    pins
}

// needs COM set up on this thread
pub fn read() -> Vec<Pin> {
    let prefs = Prefs::load();
    let added = prefs.added.iter().filter_map(|id| from_id(id, true).ok()).collect();
    prefs.apply(windows_pins(), added)
}
pub fn watch(tx: Sender<Feed>, target: isize) {
    let (changes, rx) = channel();
    let _ = CHANGES.set(changes);
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let mut last = None;
        loop {
            let now = blob();
            if last.as_ref() != Some(&now) {
                last = Some(now);
                if tx.send(Feed::Pins(read(), Prefs::load().order)).is_err() {
                    return;
                }
                unsafe {
                    let _ =
                        PostMessageW(Some(HWND(target as *mut _)), WM_FEED, WPARAM(0), LPARAM(0));
                }
            }
            match rx.recv_timeout(Duration::from_secs(3)) {
                Ok(Change::Order(order)) => {
                    // already on screen; only needs saving
                    Prefs { order, ..Prefs::load() }.save();
                }
                Ok(c) => {
                    let mut prefs = Prefs::load();
                    let windows = windows_pins();
                    match c {
                        Change::Add(id) => {
                            if let Some(app) = identify(&id) {
                                prefs.add(&id, &app, &windows);
                            }
                        }
                        Change::Remove(key) => prefs.remove(&key, &windows),
                        Change::Order(_) => {}
                    }
                    prefs.save();
                    last = None; // show the result now
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(hwnd: isize, aumid: &str, exe: &str) -> Win {
        Win {
            hwnd,
            title: String::new(),
            key: hwnd.to_string(),
            app: if aumid.is_empty() { exe.into() } else { aumid.into() },
            aumid: aumid.into(),
            exe: exe.into(),
            minimized: false,
            icon: None,
        }
    }

    fn pin(key: &str, aumid: &str, exe: &str) -> Pin {
        Pin { key: key.into(), aumid: aumid.into(), exe: exe.into(), ..Default::default() }
    }

    fn layout(wins: Vec<Win>, pins: &[Pin]) -> Vec<(String, Vec<isize>)> {
        let snap = Snap { wins, ..Default::default() };
        items(&snap, pins, &[])
            .iter()
            .map(|i| (i.id().to_string(), i.wins.iter().map(|w| w.hwnd).collect()))
            .collect()
    }

    #[test]
    fn pins_come_first_and_keep_their_order() {
        let pins =
            [pin("files", "microsoft.windows.explorer", ""), pin("web", "hash", r"c:\web.exe")];
        let wins = vec![
            win(1, "", r"c:\other.exe"),
            win(2, "", r"c:\web.exe"),
            win(3, "", r"c:\windows\explorer.exe"),
        ];
        let got = layout(wins, &pins);
        assert_eq!(got[0], ("files".into(), vec![3]));
        assert_eq!(got[1], ("web".into(), vec![2]));
        assert_eq!(got[2], (r"c:\other.exe".into(), vec![1]));
    }

    #[test]
    fn web_apps_stay_apart_from_their_browser() {
        let pins = [pin("browser", "browser", r"c:\b.exe"), pin("mail", "mail", r"c:\b.exe")];
        let got = layout(vec![win(1, "mail", r"c:\b.exe"), win(2, "", r"c:\b.exe")], &pins);
        assert_eq!(got, vec![("browser".into(), vec![2]), ("mail".into(), vec![1])]);
    }

    #[test]
    fn updaters_match_the_program_they_start() {
        let pins = [pin("chat", "", r"c:\chat\update.exe")];
        assert_eq!(layout(vec![win(1, "", r"c:\chat\app-1\chat.exe")], &pins).len(), 1);
        assert_eq!(layout(vec![win(1, "", r"c:\chatter\chat.exe")], &pins).len(), 2);
        let pins = [pin("talk", "talk", r"c:\talk\talk.exe")];
        assert_eq!(layout(vec![win(1, "", r"c:\talk\app-1.0\talk.exe")], &pins).len(), 1);
        assert_eq!(layout(vec![win(1, "", r"c:\talk\app-1.0\helper.exe")], &pins).len(), 2);
    }

    #[test]
    fn prefs_survive_saving() {
        let p = Prefs {
            added: vec!["App!One".into(), r"{G}\x.exe".into()],
            hidden: vec![r"pin-C:\a.lnk".into()],
            order: vec![r"c:\b.exe".into(), "pin-x".into()],
        };
        assert_eq!(Prefs::parse(&p.text()), p);
        assert_eq!(Prefs::parse("\n+\n-\njunk\né\n"), Prefs::default());
    }

    #[test]
    fn adding_and_removing() {
        let target = |id: &str| format!("shell:AppsFolder\\{id}");
        let app = |id: &str| Pin {
            key: format!("pin-{}", target(id)),
            target: target(id),
            aumid: id.into(),
            ..Default::default()
        };
        let web = Pin {
            key: "pin-web.lnk".into(),
            target: "web.lnk".into(),
            aumid: "web".into(),
            ..Default::default()
        };
        let windows = [web.clone()];
        let keys = |p: &Prefs| -> Vec<String> {
            let added = p.added.iter().map(|a| app(a)).collect();
            p.apply(windows.to_vec(), added).into_iter().map(|p| p.key).collect()
        };
        let mut p = Prefs::default();
        p.add("game", &app("game"), &windows);
        p.add("game", &app("game"), &windows);
        assert_eq!(keys(&p), ["pin-web.lnk", &app("game").key]);
        p.remove("pin-web.lnk", &windows);
        assert_eq!(keys(&p), [app("game").key]);
        // adding a removed Windows pin restores it to its own place
        p.add("web", &app("web"), &windows);
        assert_eq!(keys(&p), ["pin-web.lnk", &app("game").key]);
        p.remove(&app("game").key, &windows);
        assert_eq!(p, Prefs::default());
    }

    #[test]
    fn dragging_changes_the_order() {
        let ids = |s: &str| s.chars().map(String::from).collect::<Vec<_>>();
        assert_eq!(reorder(ids("abcd"), 0, 2, &[]), ids("bcad"));
        assert_eq!(reorder(ids("abcd"), 3, 0, &[]), ids("dabc"));
        assert_eq!(reorder(ids("ab"), 5, 0, &[]), ids("ab"));
        // z is closed right now, but keeps a place.
        assert_eq!(reorder(ids("ab"), 0, 1, &ids("za")), ids("baz"));
    }

    #[test]
    fn items_follow_the_dragged_order() {
        let pins = [pin("one", "1", ""), pin("two", "2", "")];
        let snap = Snap { wins: vec![win(1, "", r"c:\x.exe")], ..Default::default() };
        let got = |order: &[String]| -> Vec<String> {
            items(&snap, &pins, order).iter().map(|i| i.id().to_string()).collect()
        };
        assert_eq!(got(&[]), ["one", "two", r"c:\x.exe"]);
        assert_eq!(got(&[r"c:\x.exe".into(), "two".into()]), [r"c:\x.exe", "two", "one"]);
    }

    #[test]
    fn damaged_lists_are_skipped() {
        let good = [4u8, 0, 1, 2, 0, 0];
        let mut b = vec![0u8];
        b.extend(6u32.to_le_bytes());
        b.extend(good);
        b.push(0);
        b.extend(u32::MAX.to_le_bytes()); // claims far more than there is
        b.extend([9, 9]);
        assert_eq!(entries(&b), vec![&good[..]]);
        assert!(entries(&[0xFF]).is_empty() && entries(&[]).is_empty());
        assert!(!well_formed(&[200, 0, 1]) && !well_formed(&[1, 0, 0, 0]) && !well_formed(&[0, 0]));
    }
}
