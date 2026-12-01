// files in the usual folders, by name

use std::os::windows::fs::MetadataExt;
use std::path::PathBuf;
use windows::core::GUID;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::*;

const most: usize = 100_000;
const deepest: usize = 12;
pub const shortest: usize = 3;
const shown: usize = 21;

pub struct Entry {
    pub name: String,
    pub path: String,
    lower: String,
}

impl Entry {
    pub fn new(name: String, path: String) -> Self {
        Entry { lower: name.to_lowercase(), name, path }
    }
}

pub fn folder(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}

fn walk(dir: PathBuf, depth: usize, out: &mut Vec<Entry>) {
    let Ok(list) = std::fs::read_dir(dir) else { return };
    for e in list.flatten() {
        let Ok(meta) = e.metadata() else { continue };
        let skip = FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM | FILE_ATTRIBUTE_REPARSE_POINT;
        if out.len() >= most || meta.file_attributes() & skip.0 != 0 {
            continue;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        // thousands of files nobody looks for
        if name.starts_with('.') || matches!(name.as_str(), "node_modules" | "target") {
            continue;
        }
        let path = e.path();
        let text = path.to_string_lossy().into_owned();
        out.push(Entry::new(name, text));
        if meta.is_dir() && depth < deepest {
            walk(path, depth + 1, out);
        }
    }
}

pub fn list() -> Vec<Entry> {
    let mut out = Vec::new();
    let folders = [
        FOLDERID_Desktop,
        FOLDERID_Documents,
        FOLDERID_Downloads,
        FOLDERID_Pictures,
        FOLDERID_Music,
        FOLDERID_Videos,
    ];
    for id in folders {
        if let Some(dir) = folder(&id) {
            walk(dir, 0, &mut out);
        }
    }
    out
}

// the best few matches; a name that starts with it comes first, then shorter ones
pub fn search(query: &str, files: &[Entry]) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    if q.chars().count() < shortest {
        return Vec::new();
    }
    let mut hits: Vec<usize> = (0..files.len()).filter(|&i| files[i].lower.contains(&q)).collect();
    hits.sort_by_key(|&i| {
        let f = &files[i];
        (!f.lower.starts_with(&q), f.name.len(), f.path.len())
    });
    hits.truncate(shown);
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str) -> Entry {
        Entry { name: name.into(), path: format!("c:\\{name}"), lower: name.to_lowercase() }
    }

    #[test]
    fn closest_names_come_first() {
        let files = [file("my report.docx"), file("Report 2026 final.pdf"), file("Report.pdf")];
        assert_eq!(search("report", &files), [2, 1, 0]);
        assert!(search("re", &files).is_empty());
        assert!(search("zebra", &files).is_empty());
    }
}
