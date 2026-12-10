// keeps Glint up to date from its GitHub releases. Any copy can check, but it's always
// the installed one that gets replaced, and then that's the one that starts

use crate::ask::{self, Question};
use crate::{config, install, weather, WM_EXIT};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use windows::core::*;
use windows::Data::Json::JsonArray;
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::WindowsAndMessaging::*;

static RESTART: AtomicBool = AtomicBool::new(false);
// what was said no to, so the hourly check doesn't keep asking
static DECLINED: Mutex<String> = Mutex::new(String::new());

// release tags are versions like 1.6, and 1.6.0 is the same
fn version(text: &str) -> Option<Vec<u32>> {
    let mut v: Vec<u32> = text.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    while v.len() > 1 && v.last() == Some(&0) {
        v.pop();
    }
    Some(v)
}

// the newest release with a glint.exe, as its tag and download link. Other releases,
// like the Firefox add-on's, have tags that aren't versions
fn newest(text: &str) -> Option<(String, String)> {
    let all = JsonArray::Parse(&HSTRING::from(text)).ok()?;
    let mut best: Option<(Vec<u32>, String, String)> = None;
    for i in 0..all.Size().ok()? {
        let Ok(r) = all.GetObjectAt(i) else { continue };
        let flag = |k: &str| r.GetNamedBoolean(&k.into()).unwrap_or(false);
        if flag("draft") || flag("prerelease") {
            continue;
        }
        let tag = r.GetNamedString(&"tag_name".into()).map(|s| s.to_string()).unwrap_or_default();
        let Some(v) = version(&tag) else { continue };
        let Ok(assets) = r.GetNamedArray(&"assets".into()) else { continue };
        let link = (0..assets.Size().unwrap_or(0)).find_map(|j| {
            let a = assets.GetObjectAt(j).ok()?;
            (a.GetNamedString(&"name".into()).ok()? == "glint.exe")
                .then(|| a.GetNamedString(&"browser_download_url".into()).ok())?
        });
        if let Some(link) = link {
            if best.as_ref().is_none_or(|b| v > b.0) {
                best = Some((v, tag, link.to_string()));
            }
        }
    }
    best.map(|b| (b.1, b.2))
}

// Windows lets a running program be renamed, so the old one moves aside. With no
// installed copy yet, this puts the first one there
fn swap(exe: &Path, link: &str) -> std::io::Result<()> {
    let bad = || std::io::Error::other("the download wasn't a program");
    let (host, path) =
        link.strip_prefix("https://").and_then(|l| l.split_once('/')).ok_or_else(bad)?;
    let body = weather::download(host, &format!("/{path}")).map_err(std::io::Error::other)?;
    if !body.starts_with(b"MZ") {
        return Err(bad());
    }
    let (new, old) = (exe.with_file_name("glint-new.exe"), exe.with_file_name("glint-old.exe"));
    if let Some(dir) = exe.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&new, &body)?;
    let _ = std::fs::remove_file(&old);
    let had = exe.exists();
    if had {
        std::fs::rename(exe, &old)?;
    }
    if let Err(e) = std::fs::rename(&new, exe) {
        if had {
            let _ = std::fs::rename(&old, exe);
        }
        return Err(e);
    }
    Ok(())
}

// on the same card that asks about updates
fn say(title: &str, body: &str) {
    ask::ask(Question::Told { title: title.into(), body: body.into() });
}

// by hand, it says what it found; on its own, it only speaks up to ask
fn check(by_hand: bool) {
    let text = weather::download("api.github.com", "/repos/midROFL/glint/releases")
        .map(|b| String::from_utf8_lossy(&b).into_owned());
    let Some((tag, link)) = text.ok().and_then(|t| newest(&t)) else {
        if by_hand {
            say("Couldn't check for updates", "Is the internet on?");
        }
        return;
    };
    let mine = env!("CARGO_PKG_VERSION");
    if version(&tag) <= version(mine) {
        if by_hand {
            say("Glint is up to date", &format!("You have the newest version, {mine}."));
        }
        return;
    }
    if !by_hand && DECLINED.lock().is_ok_and(|d| *d == tag) {
        return;
    }
    ask::ask(Question::Update { tag, link });
}

fn update(tag: String, link: String) {
    let Some(exe) = install::installed() else { return };
    let fresh = !exe.exists();
    if let Err(e) = swap(&exe, &link) {
        return say(&format!("Couldn't update to {tag}"), &e.to_string());
    }
    if fresh {
        install::register(&exe);
    }
    install::list_version(&tag);
    RESTART.store(true, Ordering::Relaxed);
    if let Ok(h) = unsafe { FindWindowW(crate::cls, None) } {
        unsafe {
            let _ = PostMessageW(Some(h), WM_EXIT, WPARAM(0), LPARAM(0));
        }
    }
}

fn in_background(f: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        f();
    });
}

pub fn check_now() {
    in_background(|| check(true));
}

pub fn answer(tag: String, link: String, yes: bool) {
    if yes {
        in_background(move || update(tag, link));
    } else if let Ok(mut d) = DECLINED.lock() {
        *d = tag;
    }
}

// asks shortly after it starts, then every hour
pub fn start() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(exe.with_file_name("glint-old.exe"));
    }
    in_background(|| {
        std::thread::sleep(Duration::from_secs(2 * 60));
        loop {
            if config::UPDATES.get() {
                check(false);
            }
            std::thread::sleep(Duration::from_secs(60 * 60));
        }
    });
}

// after Glint closes for an update, the new one takes its place
pub fn restarting() -> bool {
    RESTART.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare() {
        assert_eq!(version("1.6.0"), version("1.6"));
        assert!(version("1.10") > version("1.9"));
        assert!(version("1.5") < version("1.6.0"));
        assert_eq!(version("1.1ff"), None);
    }

    #[test]
    fn picks_the_newest_program() {
        let text = r#"[
            {"tag_name": "1.1ff", "draft": false, "prerelease": false,
             "assets": [{"name": "glint.xpi", "browser_download_url": "x"}]},
            {"tag_name": "1.5", "draft": false, "prerelease": false,
             "assets": [{"name": "glint.exe", "browser_download_url": "https://a/1.5"}]},
            {"tag_name": "1.9", "draft": false, "prerelease": true,
             "assets": [{"name": "glint.exe", "browser_download_url": "https://a/1.9"}]},
            {"tag_name": "1.10", "draft": false, "prerelease": false,
             "assets": [{"name": "glint.exe", "browser_download_url": "https://a/1.10"}]}
        ]"#;
        assert_eq!(newest(text), Some(("1.10".into(), "https://a/1.10".into())));
        assert_eq!(newest("nope"), None);
    }
}
