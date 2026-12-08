// Glint installs itself: a copy named something with "setup" asks to, and the one it
// puts in place can remove itself again with --uninstall

use crate::{autostart, cls, files, firefox, WM_EXIT};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const key: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Glint");
const no_window: u32 = 0x0800_0000;

fn home() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Programs").join("Glint"))
}

fn shortcut() -> Option<PathBuf> {
    Some(files::folder(&FOLDERID_Programs)?.join("Glint.lnk"))
}

// the copy that updates itself
pub fn installed() -> Option<PathBuf> {
    Some(home()?.join("glint.exe"))
}

pub fn list_version(v: &str) {
    set_text(w!("DisplayVersion"), v);
}

pub fn is_setup() -> bool {
    let exe = std::env::current_exe().ok();
    exe.and_then(|e| Some(is_setup_name(&e.file_stem()?.to_string_lossy()))).unwrap_or(false)
}

fn is_setup_name(name: &str) -> bool {
    name.to_lowercase().contains("setup")
}

fn ask(text: PCWSTR) -> bool {
    let style = MB_YESNO | MB_ICONQUESTION | MB_SETFOREGROUND;
    unsafe { MessageBoxW(None, text, w!("Glint"), style) == IDYES }
}

fn say(text: &str) {
    let style = MB_OK | MB_ICONWARNING | MB_SETFOREGROUND;
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Glint"), style) };
}

fn quit_running() {
    unsafe {
        let Ok(h) = FindWindowW(cls, None) else { return };
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let process = OpenProcess(PROCESS_SYNCHRONIZE, false, pid);
        let _ = PostMessageW(Some(h), WM_EXIT, WPARAM(0), LPARAM(0));
        if let Ok(p) = process {
            WaitForSingleObject(p, 5000);
            let _ = CloseHandle(p);
        }
    }
}

// its helpers take a moment to stop after it does
fn copy(to: &Path) -> std::io::Result<()> {
    let from = std::env::current_exe()?;
    let mut left = 20;
    loop {
        match std::fs::copy(&from, to) {
            Err(_) if left > 0 => left -= 1,
            done => return done.map(|_| ()),
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn add_shortcut(exe: &Path) -> Result<()> {
    let at = shortcut().ok_or(Error::from(E_FAIL))?;
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_ALL)?;
        link.SetPath(&HSTRING::from(exe))?;
        link.cast::<IPersistFile>()?.Save(&HSTRING::from(at.as_path()), true)
    }
}

fn set_text(name: PCWSTR, text: &str) {
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        let bytes = wide.len() as u32 * 2;
        let p = Some(wide.as_ptr() as *const _);
        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, key, name, REG_SZ.0, p, bytes);
    }
}

fn set_number(name: PCWSTR, v: u32) {
    unsafe {
        let p = Some(&v as *const _ as *const _);
        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, key, name, REG_DWORD.0, p, 4);
    }
}

// so it's in the list of installed apps
fn list_app(dir: &Path, exe: &Path) {
    set_text(w!("DisplayName"), "Glint");
    set_text(w!("DisplayVersion"), env!("CARGO_PKG_VERSION"));
    set_text(w!("InstallLocation"), &dir.to_string_lossy());
    set_text(w!("UninstallString"), &format!("\"{}\" --uninstall", exe.display()));
    set_number(w!("NoModify"), 1);
    set_number(w!("NoRepair"), 1);
}

pub fn install() {
    let Some(dir) = home() else { return };
    if !ask(w!("Install Glint? It replaces the Windows taskbar while it's running.")) {
        return;
    }
    let auto = ask(w!("Start Glint when you sign in?"));
    quit_running();
    let exe = dir.join("glint.exe");
    if let Err(e) = std::fs::create_dir_all(&dir).and_then(|_| copy(&exe)) {
        return say(&format!("Glint could not be installed.\n\n{e}"));
    }
    if add_shortcut(&exe).is_err() {
        say("Glint is installed, but it could not be added to the Start menu.");
    }
    list_app(&dir, &exe);
    let mut run = Command::new(&exe);
    if auto {
        // the copy that stays has to do this, so it's the one that starts
        run.arg(autostart::turn_on);
    }
    if run.spawn().is_err() {
        say("Glint is installed, but it could not be started.");
    }
}

pub fn uninstall() {
    let Some(dir) = home() else { return };
    if !ask(w!("Remove Glint from this PC?")) {
        return;
    }
    let settings = ask(w!("Remove your Glint settings too?"));
    quit_running();
    autostart::set(false);
    firefox::unregister();
    if let Some(f) = shortcut() {
        let _ = std::fs::remove_file(f);
    }
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, key);
    }
    if let (true, Some(data)) = (settings, std::env::var_os("APPDATA")) {
        let _ = std::fs::remove_dir_all(PathBuf::from(data).join("Glint"));
    }
    // it can't delete itself while it's running
    let (exe, dir) = (dir.join("glint.exe"), dir.display());
    let wait = "ping -n 4 127.0.0.1 >nul";
    let line = format!("/c {wait} & del /q \"{}\" & rmdir \"{dir}\"", exe.display());
    let _ = Command::new("cmd").raw_arg(line).creation_flags(no_window).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_setup_installs() {
        assert!(is_setup_name("glint-setup") && is_setup_name("Glint-Setup (1)"));
        assert!(!is_setup_name("glint"));
    }
}
