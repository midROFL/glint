// web search, and bookmarks from Firefox

use crate::files::Entry;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::Path;
use std::ptr::null_mut;

// comes with Windows
#[link(name = "winsqlite3", kind = "raw-dylib")]
extern "system" {
    fn sqlite3_open_v2(
        name: *const c_char,
        db: *mut *mut c_void,
        flags: c_int,
        vfs: *const c_char,
    ) -> c_int;
    fn sqlite3_prepare_v2(
        db: *mut c_void,
        sql: *const c_char,
        n: c_int,
        st: *mut *mut c_void,
        tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_step(st: *mut c_void) -> c_int;
    fn sqlite3_column_text(st: *mut c_void, i: c_int) -> *const c_char;
    fn sqlite3_finalize(st: *mut c_void) -> c_int;
    fn sqlite3_close(db: *mut c_void) -> c_int;
}

const read_only: c_int = 0x1;
const is_uri: c_int = 0x40;
const row: c_int = 100;

fn encode(text: &str, keep: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        let c = b as char;
        if c.is_ascii_alphanumeric() || keep.contains(c) {
            out.push(c);
        } else {
            out += &format!("%{b:02X}");
        }
    }
    out
}

pub fn encoded(text: &str) -> String {
    encode(text.trim(), "-_.~")
}

pub fn search_url(query: &str) -> String {
    format!("https://www.google.com/search?q={}", encoded(query))
}

unsafe fn text(st: *mut c_void, i: c_int) -> Option<String> {
    let p = sqlite3_column_text(st, i);
    (!p.is_null()).then(|| CStr::from_ptr(p).to_string_lossy().into_owned())
}

// Firefox keeps this locked, so ignore the lock. A bookmark added just now can be
// missing until Firefox finishes saving it
fn read(file: &Path) -> Vec<Entry> {
    let path = file.to_string_lossy().replace('\\', "/");
    let uri = format!("file:///{}?immutable=1", encode(&path, "/:-_.~"));
    let sql = c"select b.title, p.url from moz_bookmarks b join moz_places p on p.id = b.fk
        where b.type = 1 and b.title <> '' and p.url like 'http%'";
    let mut out = Vec::new();
    let Ok(uri) = CString::new(uri) else { return out };
    unsafe {
        let (mut db, mut st) = (null_mut(), null_mut());
        let flags = read_only | is_uri;
        if sqlite3_open_v2(uri.as_ptr(), &mut db, flags, null_mut()) == 0
            && sqlite3_prepare_v2(db, sql.as_ptr(), -1, &mut st, null_mut()) == 0
        {
            while sqlite3_step(st) == row {
                if let (Some(name), Some(url)) = (text(st, 0), text(st, 1)) {
                    out.push(Entry::new(name, url));
                }
            }
        }
        sqlite3_finalize(st);
        sqlite3_close(db);
    }
    out
}

pub fn bookmarks() -> Vec<Entry> {
    let Some(dir) = std::env::var_os("APPDATA") else { return Vec::new() };
    let profiles = Path::new(&dir).join("Mozilla\\Firefox\\Profiles");
    let Ok(list) = std::fs::read_dir(profiles) else { return Vec::new() };
    list.flatten()
        .map(|p| p.path().join("places.sqlite"))
        .filter(|f| f.exists())
        .flat_map(|f| read(&f))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn searches_are_encoded() {
        assert_eq!(
            search_url(" cats & dogs? "),
            "https://www.google.com/search?q=cats%20%26%20dogs%3F"
        );
        assert_eq!(encoded("São"), "S%C3%A3o");
    }
}
