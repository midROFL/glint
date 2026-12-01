# glint

A glassy taskbar, top bar and app launcher for Windows, written in Rust. It replaces the Windows taskbar while it's running and takes its color from your wallpaper.

## What's in it

- **Launcher:** tap the Windows key and start typing. It finds apps, files and commands like "lock", and works out sums. Shortcuts like Win+E still work.
- **Clipboard history:** Win+Shift+V shows recent copies and Enter pastes one. They're only kept in memory.
- **Alt+Tab:** live pictures of your windows.
- **Snapping:** hold Shift while dragging a window to drop it into a zone, and press 1 to 5 to change the layout. Win+Alt+Left and Right move the window in use.
- **Taskbar:** your pinned and open apps. Drag icons to reorder them, or right-click an app in the launcher to add or remove it. Hover for window previews, scroll to switch windows, Ctrl+scroll for that app's volume, middle-click for a new window and right-click for recent files.
- **Top bar:** clock, what's playing, notifications and a box for tray icons.
- **Settings:** volume and where sound plays, brightness, Wi-Fi, Bluetooth with battery levels, network speed, TCP connections, interface size, title bar color and a few Windows toggles.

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
- It uses a global keyboard hook for the Windows key and Alt+Tab, which some anti-cheats may not like.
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
