// Firefox downloads. The add-on sends the list through the copy of Glint Firefox starts,
// and that copy picks up what to pause or cancel from here

use std::path::Path;
use std::sync::Mutex;
use windows::core::*;
use windows::Data::Json::JsonObject;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State {
    Going,
    Paused,
    Done,
    Failed,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Download {
    pub id: u32,
    pub name: String,
    pub path: String,
    pub got: f64,
    // 0 when Firefox doesn't know yet
    pub total: f64,
    // bytes a second
    pub speed: f64,
    pub state: State,
}

impl Download {
    pub fn part(&self) -> Option<f32> {
        (self.total > 0.0).then(|| (self.got / self.total).min(1.0) as f32)
    }

    // the buttons at the end of its row, from the right, as what they do
    pub fn buttons(&self) -> &'static [usize] {
        match self.state {
            State::Going => &[cancel, pause],
            State::Paused => &[cancel, resume],
            State::Done => &[folder],
            State::Failed => &[],
        }
    }

    pub fn detail(&self) -> String {
        let of = if self.total > 0.0 {
            format!("{} of {}", size(self.got), size(self.total))
        } else {
            size(self.got)
        };
        match self.state {
            State::Going => format!("{of}, {}/s", size(self.speed)),
            State::Paused => format!("Paused, {of}"),
            State::Done => size(self.total.max(self.got)),
            State::Failed => "Failed".into(),
        }
    }
}

pub fn size(bytes: f64) -> String {
    let units = ["B", "KB", "MB", "GB"];
    let mut v = bytes;
    let mut i = 0;
    while v >= 1000.0 && i < units.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 || v >= 100.0 {
        format!("{v:.0} {}", units[i])
    } else {
        format!("{v:.1} {}", units[i])
    }
}

pub fn parse(text: &str) -> Option<Vec<Download>> {
    let all =
        JsonObject::Parse(&HSTRING::from(text)).ok()?.GetNamedArray(&"downloads".into()).ok()?;
    let mut out = Vec::new();
    for i in 0..all.Size().ok()? {
        let Ok(d) = all.GetObjectAt(i) else { continue };
        let text = |k: &str| d.GetNamedString(&k.into()).map(|s| s.to_string()).unwrap_or_default();
        let number = |k: &str| d.GetNamedNumber(&k.into()).unwrap_or(0.0).max(0.0);
        let state = match text("state").as_str() {
            "complete" => State::Done,
            "interrupted" => State::Failed,
            "paused" => State::Paused,
            _ => State::Going,
        };
        let path = text("path");
        let name = Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned());
        out.push(Download {
            id: number("id") as u32,
            name: name.unwrap_or_default(),
            path,
            got: number("got"),
            total: number("total"),
            speed: number("speed"),
            state,
        });
    }
    Some(out)
}

// what the add-on is asked to do, as the word it knows it by. Showing the file in its
// folder comes last, since Glint does that itself
pub const orders: [&str; 3] = ["pause", "resume", "cancel"];
const pause: usize = 0;
const resume: usize = 1;
const cancel: usize = 2;
pub const folder: usize = 3;
pub const button_glyphs: [&str; 4] = ["\u{E769}", "\u{E768}", "\u{E711}", "\u{ED25}"];
static WAITING: Mutex<Vec<isize>> = Mutex::new(Vec::new());

pub fn order(id: u32, what: usize) {
    if let Ok(mut w) = WAITING.lock() {
        w.push((id as isize) << 4 | (what as isize + 1));
    }
}

// 0 when there's nothing to do
pub fn next_order() -> isize {
    WAITING.lock().ok().filter(|w| !w.is_empty()).map_or(0, |mut w| w.remove(0))
}

// the add-on's message for an order from next_order
pub fn order_text(v: isize) -> Option<String> {
    let what = orders.get(((v & 15) as usize).checked_sub(1)?)?;
    Some(format!(r#"{{"do": "{what}", "id": {}}}"#, v >> 4))
}

pub fn show_in_folder(path: &str) {
    let args = HSTRING::from(format!("/select,\"{path}\""));
    unsafe {
        ShellExecuteW(None, w!("open"), w!("explorer.exe"), &args, None, SW_SHOWNORMAL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_list() {
        let text = r#"{"downloads": [
            {"id": 7, "path": "C:\\Users\\a\\Downloads\\game.zip", "got": 1048576, "total": 4194304, "speed": 524288, "state": "in_progress"},
            {"id": 8, "path": "C:\\x\\b.pdf", "got": 2000, "total": 2000, "speed": 0, "state": "complete"},
            {"id": 9, "path": "", "state": "interrupted"}
        ]}"#;
        let all = parse(text).unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!((all[0].id, all[0].name.as_str()), (7, "game.zip"));
        assert_eq!(all[0].part(), Some(0.25));
        assert_eq!(all[0].detail(), "1.0 MB of 4.0 MB, 512 KB/s");
        assert_eq!(all[1].detail(), "2.0 KB");
        assert_eq!((all[2].state, all[2].part()), (State::Failed, None));
        assert!(parse("not json").is_none());
    }

    #[test]
    fn orders_go_out_in_turn() {
        order(42, 0);
        order(5, 2);
        assert_eq!(order_text(next_order()).unwrap(), r#"{"do": "pause", "id": 42}"#);
        assert_eq!(order_text(next_order()).unwrap(), r#"{"do": "cancel", "id": 5}"#);
        assert_eq!(next_order(), 0);
        assert_eq!(order_text(0), None);
    }
}
