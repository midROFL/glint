// The file drawer, opened from its button on the taskbar. Files dropped in it wait there
// until they're dragged out into another folder or app, so neither window has to be open
// at the same time as the other

use crate::config;
use std::path::Path;
use windows::core::*;
use windows::Win32::System::Com::IDataObject;
use windows::Win32::System::Ole::*;
use windows::Win32::UI::Shell::*;

pub const max_files: usize = 12;

pub fn load() -> Vec<String> {
    let all = config::get("shelf").unwrap_or_default();
    all.lines().filter(|p| Path::new(p).exists()).map(String::from).collect()
}

pub fn save(files: &[String]) {
    config::set("shelf", &files.join("\n"));
}

pub fn name(path: &str) -> String {
    let p = Path::new(path);
    p.file_name().map_or(path.into(), |n| n.to_string_lossy().into())
}

// Starts dragging a file out and returns once it's dropped somewhere. Windows does the
// rest, like the picture under the pointer and asking before replacing a file
pub fn drag_out(path: &str) {
    unsafe {
        let item: Result<IShellItem> = SHCreateItemFromParsingName(&HSTRING::from(path), None);
        let Ok(item) = item else { return };
        let data: Result<IDataObject> = item.BindToHandler(None, &BHID_DataObject);
        let Ok(data) = data else { return };
        let _ =
            SHDoDragDrop(None, &data, None, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK);
    }
}
