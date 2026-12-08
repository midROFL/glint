// apps that slow things down: one that keeps the processor busy or keeps taking more
// memory (once per app each time Glint runs), one that stops responding, and
// Ctrl+Alt+End to end whatever is in front

use crate::ask::{self, Question};
use crate::config;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::ProcessStatus::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const every: Duration = Duration::from_secs(10);
// a quarter of the whole processor, for two minutes of checks in a row
const busy: f32 = 0.25;
const busy_checks: u32 = 12;
// more than its smallest since Glint started
const grown: u64 = 1 << 30;

// user32 has it, but the usual import library doesn't
windows::core::link!("user32.dll" "system" fn HungWindowFromGhostWindow(ghost: HWND) -> HWND);

struct App {
    name: String,
    cpu: u64,
    // checks in a row it was busy
    busy: u32,
    smallest: u64,
    warned: bool,
}

fn name_of(p: HANDLE) -> Option<String> {
    let mut path = [0u16; 1024];
    let mut len = path.len() as u32;
    let text = PWSTR(path.as_mut_ptr());
    unsafe { QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, text, &mut len).ok()? };
    let path = String::from_utf16_lossy(&path[..len as usize]);
    path.rsplit('\\').next().map(String::from)
}

// processor time so far, in 100 ns steps, and private memory
fn usage(p: HANDLE) -> Option<(u64, u64)> {
    let (mut made, mut ended) = (FILETIME::default(), FILETIME::default());
    let (mut kernel, mut user) = (FILETIME::default(), FILETIME::default());
    unsafe { GetProcessTimes(p, &mut made, &mut ended, &mut kernel, &mut user).ok()? };
    let mut m = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    unsafe { GetProcessMemoryInfo(p, &mut m as *mut _ as *mut _, size).ok()? };
    let time = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64;
    Some((time(kernel) + time(user), m.PrivateUsage as u64))
}

fn gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / (1u64 << 30) as f64)
}

fn check(apps: &mut HashMap<u32, App>, spent: f32) {
    let mut ids = vec![0u32; 4096];
    let mut bytes = 0;
    let size = (ids.len() * 4) as u32;
    if unsafe { EnumProcesses(ids.as_mut_ptr(), size, &mut bytes) }.is_err() {
        return;
    }
    ids.truncate(bytes as usize / 4);
    apps.retain(|id, _| ids.contains(id));
    // what you're looking at is busy on purpose, like a game
    let mut front = 0;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut front)) };
    for id in ids {
        if id == std::process::id() {
            continue;
        }
        let Ok(p) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id) }) else {
            continue;
        };
        let seen = name_of(p).zip(usage(p));
        unsafe {
            let _ = CloseHandle(p);
        }
        let Some((name, (cpu, memory))) = seen else { continue };
        let fresh = || App { name: name.clone(), cpu, busy: 0, smallest: memory, warned: false };
        let app = apps.entry(id).or_insert_with(fresh);
        // the id went to another app
        if app.name != name {
            *app = fresh();
        }
        let share = cpu.saturating_sub(app.cpu) as f32 / spent;
        app.cpu = cpu;
        app.busy = if share >= busy && id != front { app.busy + 1 } else { 0 };
        app.smallest = app.smallest.min(memory);
        if app.warned {
            continue;
        }
        let warning = if app.busy >= busy_checks {
            let body = format!("Using {:.0}% of the processor for 2 minutes", share * 100.0);
            Some(("\u{E950}", body))
        } else if memory >= app.smallest + grown {
            let body =
                format!("Its memory grew by {} to {}", gb(memory - app.smallest), gb(memory));
            Some(("\u{E964}", body))
        } else {
            None
        };
        if let Some((glyph, body)) = warning {
            app.warned = true;
            ask::ask(Question::Hog { pid: id, name, glyph, body });
        }
    }
}

pub fn end(pid: u32, name: &str) {
    let ended = unsafe {
        let access = PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION;
        let Ok(p) = OpenProcess(access, false, pid) else { return say(name) };
        // the id could belong to something else by now
        let ended = name_of(p).as_deref() == Some(name) && TerminateProcess(p, 1).is_ok();
        let _ = CloseHandle(p);
        ended
    };
    if !ended {
        say(name);
    }
}

// from the keyboard hook, so it never asks first: a frozen game in full screen would
// hide the question anyway
pub fn force_quit() {
    unsafe {
        let mut front = GetForegroundWindow();
        // Windows swaps a frozen window for a copy it draws itself
        let hung = HungWindowFromGhostWindow(front);
        if !hung.is_invalid() {
            front = hung;
        }
        let (mut pid, mut shell) = (0, 0);
        GetWindowThreadProcessId(front, Some(&mut pid));
        GetWindowThreadProcessId(GetShellWindow(), Some(&mut shell));
        // never the desktop or Glint
        if pid == 0 || pid == shell || pid == std::process::id() {
            return;
        }
        if let Ok(p) = OpenProcess(PROCESS_TERMINATE, false, pid) {
            let _ = TerminateProcess(p, 1);
            let _ = CloseHandle(p);
        }
    }
}

unsafe extern "system" fn add_hung(h: HWND, l: LPARAM) -> BOOL {
    let hung = &mut *(l.0 as *mut Vec<u32>);
    if IsWindowVisible(h).as_bool() && IsHungAppWindow(h).as_bool() {
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if !hung.contains(&pid) {
            hung.push(pid);
        }
    }
    TRUE
}

// Windows calls a window hung once it hasn't answered for 5 seconds
fn watch_frozen() {
    // asked about and still frozen, so Wait doesn't bring the question straight back
    let mut told: Vec<u32> = Vec::new();
    loop {
        std::thread::sleep(Duration::from_secs(2));
        if !config::FROZEN.get() {
            continue;
        }
        let mut hung: Vec<u32> = Vec::new();
        unsafe {
            let _ = EnumWindows(Some(add_hung), LPARAM(&mut hung as *mut _ as isize));
        }
        for pid in told.iter().filter(|p| !hung.contains(p)) {
            ask::take_back(*pid);
        }
        told.retain(|p| hung.contains(p));
        for pid in hung {
            if told.contains(&pid) || pid == std::process::id() {
                continue;
            }
            told.push(pid);
            let Ok(p) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
            else {
                continue;
            };
            let name = name_of(p);
            unsafe {
                let _ = CloseHandle(p);
            }
            if let Some(name) = name {
                ask::ask(Question::Frozen { pid, name });
            }
        }
    }
}

fn say(name: &str) {
    let text = format!("Glint couldn't end {name}. It may need administrator rights.");
    unsafe {
        MessageBoxW(None, &HSTRING::from(text), w!("Glint"), MB_OK | MB_SETFOREGROUND);
    }
}

pub fn start() {
    std::thread::spawn(watch_frozen);
    std::thread::spawn(|| {
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f32;
        let mut apps = HashMap::new();
        let mut last = Instant::now();
        loop {
            std::thread::sleep(every);
            // how much processor time there was to go around, in 100 ns steps
            let spent = last.elapsed().as_nanos() as f32 / 100.0 * cores;
            last = Instant::now();
            if config::HOGS.get() {
                check(&mut apps, spent);
            } else {
                apps.clear();
            }
        }
    });
}
