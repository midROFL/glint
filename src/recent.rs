// files last opened in an app, from the lists Windows keeps

use std::sync::mpsc::channel;
use std::time::Duration;
use windows::core::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::Common::IObjectArray;
use windows::Win32::UI::Shell::*;

const most: u32 = 8;

pub struct File {
    pub name: String,
    pub path: String,
}

// An app without an id of its own is listed under its program's path, with the
// folder replaced by the folder's id.
pub fn id_of(exe: &str) -> Option<String> {
    let folders = [
        ("ProgramFiles", "{6D809377-6AF0-444B-8957-A3773F02200E}"),
        ("ProgramFiles(x86)", "{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}"),
    ];
    folders.iter().find_map(|(var, id)| {
        let dir = std::env::var(var).ok()?.to_lowercase();
        let rest = exe.strip_prefix(&dir)?.strip_prefix('\\')?;
        Some(format!("{id}\\{rest}"))
    })
}

fn text(p: Result<PWSTR>) -> Option<String> {
    let p = p.ok()?;
    unsafe {
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

unsafe fn read(id: &str) -> Result<Vec<File>> {
    let lists: IApplicationDocumentLists =
        CoCreateInstance(&ApplicationDocumentLists, None, CLSCTX_ALL)?;
    lists.SetAppID(&HSTRING::from(id))?;
    let list: IObjectArray = lists.GetList(ADLT_RECENT, most)?;
    let mut out = Vec::new();
    for i in 0..list.GetCount()? {
        // the rest aren't files
        let Ok(item) = list.GetAt::<IShellItem>(i) else { continue };
        let name = text(item.GetDisplayName(SIGDN_NORMALDISPLAY));
        let path = text(item.GetDisplayName(SIGDN_FILESYSPATH));
        if let (Some(name), Some(path)) = (name, path) {
            if std::path::Path::new(&path).exists() {
                out.push(File { name, path });
            }
        }
    }
    Ok(out)
}

// a file on a sleeping drive can take seconds to check, so don't wait for it
pub fn list(ids: Vec<String>) -> Vec<File> {
    let (tx, rx) = channel();
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let found = ids.iter().filter_map(|id| read(id).ok()).find(|f| !f.is_empty());
        let _ = tx.send(found.unwrap_or_default());
        CoUninitialize();
    });
    rx.recv_timeout(Duration::from_millis(400)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_are_listed_by_folder() {
        let dir = std::env::var("ProgramFiles").unwrap().to_lowercase();
        assert_eq!(
            id_of(&format!("{dir}\\app\\app.exe")).unwrap(),
            "{6D809377-6AF0-444B-8957-A3773F02200E}\\app\\app.exe"
        );
        assert_eq!(id_of(r"d:\games\game.exe"), None);
    }
}
