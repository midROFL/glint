use crate::{feed, hook, to_front};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;
use windows::core::*;
use windows::Win32::Foundation::{HWND, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, GetForegroundWindow, GetIconInfo, ASFW_ANY, HICON, ICONINFO,
    SW_SHOWNORMAL,
};

#[derive(Clone, PartialEq)]
pub struct Icon {
    pub w: u32,
    pub h: u32,
    // premultiplied BGRA, top-down
    pub px: Vec<u8>,
}

pub struct AppEntry {
    pub name: String,
    pub id: String,
    pub icon: Option<Icon>,
}

fn skip(name: &str, id: &str) -> bool {
    let (n, i) = (name.to_lowercase(), id.to_lowercase());
    n.starts_with("uninstall")
        || i.starts_with("http:")
        || i.starts_with("https:")
        || [".chm", ".txt", ".htm", ".html", ".pdf", ".url", ".rtf"].iter().any(|e| i.ends_with(e))
}

// needs COM set up on this thread
pub fn list() -> Vec<AppEntry> {
    unsafe { list_inner() }.unwrap_or_default()
}

unsafe fn list_inner() -> Result<Vec<AppEntry>> {
    let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
    let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
    let mut out = Vec::new();
    loop {
        let mut slot = [None];
        let mut got = 0u32;
        if items.Next(&mut slot, Some(&mut got)).is_err() || got == 0 {
            break;
        }
        let Some(item) = slot[0].take() else { break };
        let text = |kind| -> Option<String> {
            let p = item.GetDisplayName(kind).ok()?;
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as *const _));
            s
        };
        let (Some(name), Some(id)) = (text(SIGDN_NORMALDISPLAY), text(SIGDN_PARENTRELATIVEPARSING))
        else {
            continue;
        };
        if !skip(&name, &id) {
            out.push(AppEntry { name, id, icon: icon(&item) });
        }
    }
    Ok(out)
}

pub unsafe fn icon(item: &IShellItem) -> Option<Icon> {
    let factory: IShellItemImageFactory = item.cast().ok()?;
    let bmp = factory.GetImage(SIZE { cx: 64, cy: 64 }, SIIGBF_ICONONLY).ok()?;
    let result = read_bitmap(bmp);
    let _ = DeleteObject(bmp.into());
    result
}

unsafe fn read_bitmap(bmp: HBITMAP) -> Option<Icon> {
    let mut info = BITMAP::default();
    if GetObjectW(bmp.into(), size_of::<BITMAP>() as i32, Some(&mut info as *mut _ as *mut _)) == 0
        || info.bmWidth <= 0
        || info.bmHeight <= 0
    {
        return None;
    }
    let (w, h) = (info.bmWidth, info.bmHeight);
    let mut bi = BITMAPINFO::default();
    bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    let mut px = vec![0u8; (w * h * 4) as usize];
    let dc = GetDC(None);
    let lines =
        GetDIBits(dc, bmp, 0, h as u32, Some(px.as_mut_ptr() as *mut _), &mut bi, DIB_RGB_COLORS);
    ReleaseDC(None, dc);
    if lines == 0 {
        return None;
    }
    let opaque = px.as_chunks::<4>().0.iter().all(|p| p[3] == 0);
    for p in px.as_chunks_mut::<4>().0 {
        if opaque {
            p[3] = 255;
        }
        let a = p[3];
        for c in &mut p[..3] {
            *c = (*c).min(a);
        }
    }
    Some(unframe(Icon { w: w as u32, h: h as u32, px }))
}

pub fn icon_for(path: &str) -> Option<Icon> {
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        icon(&item)
    }
}

pub fn picture(path: &str, size: i32) -> Option<Icon> {
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        let factory: IShellItemImageFactory = item.cast().ok()?;
        let bmp = factory.GetImage(SIZE { cx: size, cy: size }, SIIGBF_THUMBNAILONLY).ok()?;
        let out = read_bitmap(bmp);
        let _ = DeleteObject(bmp.into());
        out
    }
}

pub fn from_hicon(h: HICON) -> Option<Icon> {
    unsafe {
        let mut info = ICONINFO::default();
        GetIconInfo(h, &mut info).ok()?;
        let mut out = if info.hbmColor.is_invalid() { None } else { read_bitmap(info.hbmColor) };
        if let (Some(i), Some(mask)) = (&mut out, read_bitmap(info.hbmMask)) {
            // old icons have no alpha, just a mask
            let solid = i.px.as_chunks::<4>().0.iter().all(|p| p[3] == 255);
            if solid && mask.px.len() == i.px.len() {
                for (p, m) in i.px.as_chunks_mut::<4>().0.iter_mut().zip(mask.px.as_chunks::<4>().0)
                {
                    if m[0] != 0 {
                        p.fill(0);
                    }
                }
            }
        }
        let _ = DeleteObject(info.hbmColor.into());
        let _ = DeleteObject(info.hbmMask.into());
        out
    }
}

// Lets Explorer start it, same as opening it from the desktop. Otherwise every app would sit
// under Glint in Task Manager
fn ask_explorer(file: &str, args: &str, verb: &str) -> Result<()> {
    unsafe {
        let all: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
        let (none, mut h) = (VARIANT::default(), 0);
        let place = VARIANT::from(CSIDL_DESKTOP as i32);
        let desktop = all.FindWindowSW(&place, &none, SWC_DESKTOP, &mut h, SWFO_NEEDDISPATCH)?;
        let browser: IShellBrowser =
            desktop.cast::<IServiceProvider>()?.QueryService(&SID_STopLevelBrowser)?;
        let view: IDispatch = browser.QueryActiveShellView()?.GetItemObject(SVGIO_BACKGROUND)?;
        let shell: IShellDispatch2 = view.cast::<IShellFolderViewDual>()?.Application()?.cast()?;
        // without this the new window can open behind the others, and Windows only listens to
        // whoever got the last key press, so press one
        hook::mask();
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        shell.ShellExecute(
            &BSTR::from(file),
            &VARIANT::from(args),
            &none,
            &VARIANT::from(verb),
            &VARIANT::from(SW_SHOWNORMAL.0),
        )
    }
}

// Console windows love to open behind everything else anyway. So wait for the new window and
// pull it up, unless you've gone to another one by then
fn bring_up(before: &[HWND], mut front: HWND) {
    for _ in 0..80 {
        std::thread::sleep(Duration::from_millis(50));
        let now = unsafe { GetForegroundWindow() };
        // the launcher just closed, so the window under it getting the keyboard back isn't you
        if front.is_invalid() || feed::is_ours(front) {
            front = now;
        } else if now != front && !now.is_invalid() {
            return;
        }
        let new = |h: &HWND| !before.contains(h) && feed::is_app(*h);
        if let Some(h) = feed::all_windows().into_iter().find(new) {
            // can take a few tries. Once it works, the check above ends this
            to_front(h);
        }
    }
}

// On its own thread, since if it can't be opened this sits there until you close the error
pub fn run(file: &str, args: &str, verb: &str) {
    let (file, args, verb) = (file.to_string(), args.to_string(), verb.to_string());
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let (before, front) = (feed::all_windows(), GetForegroundWindow());
        if ask_explorer(&file, &args, &verb).is_err() {
            // Explorer isn't running
            let (file, args, verb) =
                (HSTRING::from(file), HSTRING::from(args), HSTRING::from(verb));
            ShellExecuteW(None, &verb, &file, &args, None, SW_SHOWNORMAL);
        }
        bring_up(&before, front);
        CoUninitialize();
    });
}

pub fn open(target: &str) {
    run(target, "", "open");
}

pub fn open_with(exe: &str, path: &str) {
    run(exe, &format!("\"{path}\""), "open");
}

pub fn open_as_admin(target: &str) {
    run(target, "", "runas");
}

pub fn launch(id: &str) {
    open(&format!("shell:AppsFolder\\{id}"));
}

// ---- launch counts ----

fn usage_path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Glint").join("usage.tsv"))
}

pub fn load_usage() -> HashMap<String, u32> {
    usage_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let (n, id) = l.split_once('\t')?;
            Some((id.to_string(), n.parse().ok()?))
        })
        .collect()
}

pub fn save_usage(usage: &HashMap<String, u32>) {
    let Some(path) = usage_path() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let body: String = usage.iter().map(|(id, n)| format!("{n}\t{id}\n")).collect();
    let _ = std::fs::write(path, body);
}

// the shell draws a thin frame around small icons, so crop it off
fn unframe(icon: Icon) -> Icon {
    let (w, h) = (icon.w as usize, icon.h as usize);
    if w < 48 || w != h {
        return icon;
    }
    let alpha = |x: usize, y: usize| icon.px[(y * w + x) * 4 + 3];
    let ring = |d: usize, f: &dyn Fn(u8) -> bool| {
        (d..w - d).all(|i| {
            f(alpha(i, d)) && f(alpha(i, h - 1 - d)) && f(alpha(d, i)) && f(alpha(w - 1 - d, i))
        })
    };
    // a frame near the edge with an empty ring inside it
    let Some(d) = (0..3).find(|&d| ring(d, &|a| a > 0) && ring(d + 1, &|a| a == 0)) else {
        return icon;
    };
    // same margin on every side so the icon stays centred
    let Some(m) = (d + 1..w / 2).find(|&m| !ring(m, &|a| a == 0)) else {
        return icon;
    };
    let n = w - 2 * m;
    let mut px = Vec::with_capacity(n * n * 4);
    for y in m..h - m {
        px.extend_from_slice(&icon.px[(y * w + m) * 4..(y * w + m + n) * 4]);
    }
    Icon { w: n as u32, h: n as u32, px }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(n: usize, opaque: impl Fn(usize, usize) -> bool) -> Icon {
        let px =
            (0..n * n).flat_map(|i| [if opaque(i % n, i / n) { 255u8 } else { 0 }; 4]).collect();
        Icon { w: n as u32, h: n as u32, px }
    }

    #[test]
    fn crops_framed_icon() {
        let edge = |x: usize, y: usize| x == 0 || y == 0 || x == 63 || y == 63;
        let mid = |v: usize| (16..48).contains(&v);
        assert_eq!(unframe(square(64, |x, y| edge(x, y) || (mid(x) && mid(y)))).w, 32);
    }

    #[test]
    fn leaves_normal_icons() {
        assert_eq!(unframe(square(64, |_, _| true)).w, 64);
        assert_eq!(unframe(square(64, |x, y| x > 10 && y > 10)).w, 64);
    }
}
