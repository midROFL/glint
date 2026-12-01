# glint

A glassy taskbar, top bar and app launcher for Windows, written in Rust. It replaces the Windows taskbar while it's running and takes its color from your wallpaper.

## What's in it

- **Launcher:** tap the Windows key and start typing. Shortcuts like Win+E still work.
- **Taskbar:** your pinned and open apps. Drag icons to reorder them, or right-click an app in the launcher to add or remove it. Hover for window previews, scroll to switch windows, Ctrl+scroll for that app's volume, middle-click for a new window and right-click for recent files.
- **Top bar:** clock, what's playing, notifications and a box for tray icons.
- **Settings:** volume, brightness, Wi-Fi, Bluetooth, network speed, TCP connections, interface size, title bar color and a few Windows toggles.

## Build

You need Rust and the Visual Studio C++ build tools.

```
cargo build --release
```

Then run `target\release\glint.exe`. To quit, right-click an empty part of the taskbar and pick **Quit Glint**. The Windows taskbar comes back when it closes. If it ever doesn't, restart Windows Explorer from Task Manager.

## Good to know

- I've only used it on Windows 11.
- Only the main monitor's taskbar is replaced.
- Quit other taskbar replacements like RetroBar first.
- It uses a global keyboard hook for the Windows key, which some anti-cheats may not like.
- Windows still shows its own notification popups unless you turn on Do Not Disturb.
- The Wi-Fi list needs location access, and notifications need notification access. You can turn both on in Windows Settings.
- If you turn on auto-start, keep `glint.exe` where it is.

Settings are saved in `%APPDATA%\Glint`.

## Development

```
cargo test
```

A debug build can draw the interface to image files. The folder has to exist already:

```
cargo run -- --preview-desk <folder>
```
