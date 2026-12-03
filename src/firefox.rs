// colors for the add-on in the firefox folder, and its downloads the other way. Firefox
// starts another copy of Glint to talk to, so that copy only passes things along

use crate::color::{self, accent_or, tinted};
use crate::{cls, desk, downloads, tint};
use std::io::{Read, Write};
use std::time::Duration;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const addon: &str = "glint@midrofl.github.io";
const host: PCWSTR = w!("Software\\Mozilla\\NativeMessagingHosts\\glint");
pub const WM_ACCENT: u32 = WM_APP + 8;
pub const WM_ORDER: u32 = WM_APP + 9;

fn manifest(exe: &str) -> String {
    let exe = exe.replace('\\', "\\\\");
    format!(
        r#"{{"name": "glint", "description": "Colors from Glint", "path": "{exe}", "type": "stdio", "allowed_extensions": ["{addon}"]}}"#
    )
}

// tells Firefox where to find us
pub fn register() {
    let (Some(dir), Ok(exe)) = (std::env::var_os("APPDATA"), std::env::current_exe()) else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    if !dir.join("Mozilla").exists() {
        return;
    }
    let file = dir.join("Glint").join("firefox.json");
    let _ = std::fs::create_dir_all(dir.join("Glint"));
    if std::fs::write(&file, manifest(&exe.to_string_lossy())).is_err() {
        return;
    }
    let path = HSTRING::from(file.as_path());
    unsafe {
        let _ = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            host,
            None,
            REG_SZ.0,
            Some(path.as_ptr() as *const _),
            (path.len() as u32 + 1) * 2,
        );
    }
}

pub fn unregister() {
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, host);
    }
}

// named the way Firefox themes name them
fn colors() -> String {
    let bar = tint::shade();
    let toolbar = tinted(0x444444, 0.6);
    let field = tinted(0x2C2C2C, 0.6);
    let menu = tinted(0x303030, 0.5);
    let page = tinted(0x202020, 0.5);
    let light = accent_or(0.75, 0xD0D0D0);
    let line = tinted(0x686868, 0.6);
    let white = 0xFFFFFF;
    let all = [
        ("frame", bar),
        ("frame_inactive", toolbar),
        ("tab_background_text", white),
        ("tab_selected", toolbar),
        ("tab_text", white),
        ("tab_line", light),
        ("tab_loading", light),
        ("icons", white),
        ("icons_attention", light),
        ("toolbar", toolbar),
        ("toolbar_text", white),
        ("toolbar_top_separator", toolbar),
        ("toolbar_bottom_separator", field),
        ("toolbar_field", field),
        ("toolbar_field_text", white),
        ("toolbar_field_border", line),
        ("toolbar_field_focus", field),
        ("toolbar_field_border_focus", light),
        ("toolbar_field_highlight", light),
        ("toolbar_field_highlight_text", 0x000000),
        ("popup", menu),
        ("popup_text", white),
        ("popup_border", line),
        ("popup_highlight", bar),
        ("popup_highlight_text", white),
        ("sidebar", menu),
        ("sidebar_text", white),
        ("sidebar_border", line),
        ("sidebar_highlight", bar),
        ("sidebar_highlight_text", white),
        ("ntp_background", page),
        ("ntp_card_background", toolbar),
        ("ntp_text", white),
    ];
    let all: Vec<String> = all.iter().map(|(n, c)| format!(r##""{n}": "#{c:06x}""##)).collect();
    format!("{{{}}}", all.join(", "))
}

// the length goes first, then the text
fn send(text: &str) -> std::io::Result<()> {
    let mut out = std::io::stdout();
    out.write_all(&(text.len() as u32).to_ne_bytes())?;
    out.write_all(text.as_bytes())?;
    out.flush()
}

// hands what the add-on says to the top bar
fn listen() {
    let mut input = std::io::stdin();
    loop {
        let mut n = [0u8; 4];
        if input.read_exact(&mut n).is_err() {
            break;
        }
        let mut body = vec![0u8; u32::from_ne_bytes(n) as usize];
        if input.read_exact(&mut body).is_err() {
            break;
        }
        let Ok(top) = (unsafe { FindWindowW(desk::cls, w!("Glint top bar")) }) else { continue };
        let data = COPYDATASTRUCT {
            dwData: 1,
            cbData: body.len() as u32,
            lpData: body.as_mut_ptr() as *mut _,
        };
        unsafe {
            SendMessageTimeoutW(
                top,
                WM_COPYDATA,
                WPARAM(0),
                LPARAM(&data as *const _ as isize),
                SMTO_ABORTIFHUNG,
                1000,
                None,
            );
        }
    }
    // Firefox closed its end
    std::process::exit(0);
}

// stops when Firefox or Glint closes
pub fn talk() {
    std::thread::spawn(listen);
    let mut last = None;
    while let Ok(h) = unsafe { FindWindowW(cls, None) } {
        let mut rgb = 0;
        let answered = unsafe {
            SendMessageTimeoutW(
                h,
                WM_ACCENT,
                WPARAM(0),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                1000,
                Some(&mut rgb),
            )
        };
        if answered.0 != 0 && last != Some(rgb) {
            last = Some(rgb);
            color::set_accent((rgb != 0).then_some(rgb as u32));
            if send(&colors()).is_err() {
                return;
            }
        }
        loop {
            let mut order = 0;
            unsafe {
                SendMessageTimeoutW(
                    h,
                    WM_ORDER,
                    WPARAM(0),
                    LPARAM(0),
                    SMTO_ABORTIFHUNG,
                    1000,
                    Some(&mut order),
                );
            }
            let Some(text) = downloads::order_text(order as isize) else { break };
            if send(&text).is_err() {
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_escapes_the_path() {
        assert!(manifest(r"C:\My Apps\glint.exe").contains(r#""C:\\My Apps\\glint.exe""#));
    }
}
