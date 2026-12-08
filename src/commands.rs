// things the launcher can do besides opening apps

use crate::{apps, desk, guide, settings, updates};

#[derive(Clone, Copy, PartialEq)]
pub enum Command {
    Power(usize),
    Mute,
    Clips,
    Guide,
    Update,
    Quit,
    Open(&'static str),
}

use Command::*;

// name, picture, what it does
pub const all: [(&str, &str, Command); 24] = [
    ("Lock", "\u{E72E}", Power(0)),
    ("Sleep", "\u{E708}", Power(1)),
    ("Restart", "\u{E777}", Power(2)),
    ("Shut down", "\u{E7E8}", Power(3)),
    ("Mute or unmute", "\u{E74F}", Mute),
    ("Clipboard history", "\u{E77F}", Clips),
    ("Task Manager", "\u{E9D9}", Open("taskmgr.exe")),
    ("Recycle Bin", "\u{E74D}", Open("shell:RecycleBinFolder")),
    ("Display settings", "\u{E7F4}", Open("ms-settings:display")),
    ("Sound settings", "\u{E767}", Open("ms-settings:sound")),
    ("Wi-Fi settings", "\u{E701}", Open("ms-settings:network-wifi")),
    ("Bluetooth settings", "\u{E702}", Open("ms-settings:bluetooth")),
    ("Network settings", "\u{E968}", Open("ms-settings:network-status")),
    ("Apps settings", "\u{E71D}", Open("ms-settings:appsfeatures")),
    ("Default apps settings", "\u{E7AC}", Open("ms-settings:defaultapps")),
    ("Startup apps settings", "\u{E768}", Open("ms-settings:startupapps")),
    ("Wallpaper settings", "\u{E771}", Open("ms-settings:personalization-background")),
    ("Theme settings", "\u{E790}", Open("ms-settings:themes")),
    ("Mouse settings", "\u{E962}", Open("ms-settings:mousetouchpad")),
    ("Storage settings", "\u{EDA2}", Open("ms-settings:storagesense")),
    ("Windows Update", "\u{E895}", Open("ms-settings:windowsupdate")),
    ("Welcome guide", "\u{E897}", Guide),
    ("Check for updates", "\u{E895}", Update),
    ("Quit Glint", "\u{E711}", Quit),
];

// down the right side of the start menu
pub const places: [(&str, &str, Command); 7] = [
    ("Documents", "\u{E8A5}", Open("shell:Personal")),
    ("Pictures", "\u{EB9F}", Open("shell:My Pictures")),
    ("Music", "\u{E8D6}", Open("shell:My Music")),
    ("Downloads", "\u{E896}", Open("shell:Downloads")),
    ("This PC", "\u{E977}", Open("shell:MyComputerFolder")),
    ("Control Panel", "\u{E770}", Open("control")),
    ("Settings", "\u{E713}", Open("ms-settings:")),
];

// Clips and Quit belong to the launcher itself
pub fn run(c: Command) {
    match c {
        Power(i) => desk::power(i),
        Mute => settings::flip_mute(),
        Guide => guide::show(),
        Update => updates::check_now(),
        Open(what) => {
            apps::open(what);
        }
        Clips | Quit => {}
    }
}
