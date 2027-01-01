# glint

A glassy taskbar, top bar and app launcher for Windows, written in Rust. It replaces the Windows taskbar while it's running and takes its color from your wallpaper.

## What's in it

- **Launcher:** tap the Windows key and start typing. It finds apps, files, Firefox bookmarks and commands like "lock", works out sums and searches the web. Type `:heart` to paste an emoji. Shortcuts like Win+E still work. Under Settings, Look, Menu you can swap the panel for a Windows 7 style start menu with your most used apps, folders and a shut down button.
- **In fullscreen games:** the bars stay out of the way. Tap the Windows key to bring them back along with the launcher, and they leave again when you go back to the game.
- **Clipboard history:** Win+Shift+V shows recent copies and Enter pastes one. They're only kept in memory.
- **Alt+Tab:** live pictures of your windows.
- **Snapping:** hold Shift while dragging a window to drop it into a zone, and press 1 to 5 to change the layout. Win+Alt+Left and Right move the window in use.
- **Hidden title bars:** turn on Hide title bars in Settings, Options to drop the ones Windows draws. Hold Alt and drag to move a window from anywhere, or drag with the right button to resize it. Apps that draw their own, like browsers, keep theirs.
- **Taskbar:** your pinned and open apps. Drag icons to reorder them, or right-click an app in the launcher to add or remove it. Hover for window previews, scroll to switch windows, Ctrl+scroll for that app's volume, middle-click for a new window and right-click for recent files, running it as administrator, its file location, pinning it and ending it if it stops responding. Drop a file on an app to open it there.
- **Top bar:** clock, calendar with a timer and alarms, what's playing, notifications, Firefox downloads, processor, memory and battery use, and a box for tray icons.
- **End of the taskbar:** a file drawer, dots for your virtual desktops, network speed and a corner that shows the desktop. The drawer opens above its button and stays open while you drag files in and out of it, so files can wait there until you need them. Dropping files anywhere else on the taskbar puts them in it too, and right-click one to take it out. Finished Firefox downloads can be dragged out the same way. Click a dot to switch desktops, or right-click it to close that desktop. The drawer, the dots and network speed can each be turned off in Settings, Look.
- **Other monitors:** a taskbar with just the windows there, and a plain top bar with the time and date. Turn them off in Settings, Look.
- **Volume popup:** replaces the one from Windows. Ctrl and the volume keys change brightness.
- **Shutting down:** restarting or shutting down dims the screen and shows every way out in a row: lock, sleep, restart, shut down and sign out. It counts down 30 seconds to the one you picked, so walking away still gets it done. Esc or a click on the empty part backs out.
- **Desktop widgets:** a clock, what's playing and the weather. Turn on the ones you want in Settings, Look, Desktop. Type "weather Paris" in the launcher to pick a place, and drag them where you like.
- **Snow and fireflies:** turn them on in Settings, Look, Desktop. Snow falls behind your windows, never in front of them, and piles up along their top edges and the taskbar. Sweep the mouse through a pile to brush it off, and moving a window shakes its snow loose. Fireflies drift about on the desktop behind your windows. Both pause for full screen games and videos, and when Windows animations are off.
- **Themes:** small text files. Make one with the sliders in Settings, Look, or put one you got from someone in `%APPDATA%\Glint\themes`. Icon tint turns app icons toward one color.
- **Styles:** Night club, Metal and Mech change the whole look, not just the glass: their own colors, neon edges, brushed metal. Pick them under Themes, then play with Shine, Brushed metal, Neon glow and Color wash under Look, Effects, on any theme. A theme file can make its own with lines like `panel = 1E1E2E 181825`, `ink` for text, `lit` for its color, `glow` and `neon` for a glowing edge, `gloss`, `streaks` for brushed metal and `wash` for how much the panels take the color.
- **Icon packs:** put a folder of `.png` or `.ico` files in the themes folder and add `icons = <folder name>` to a theme. Name each picture after the program (`firefox.png`) or the app (`Calculator.png`). Apps without a picture keep their usual icon.
- **Fonts:** pick one in Settings, Look, and Reset goes back to the usual font. Use the arrow keys and Enter in the list, or type a name to jump to it. A `.ttf` or `.otf` file dropped in the themes folder shows up there too, and themes can carry one with `font = <name>`.
- **Settings:** volume and where sound plays, brightness, Wi-Fi, Bluetooth with battery levels, keep awake, a warning when an app hogs the processor or memory or stops responding, Ctrl+Alt+End to end the app in front, network speed, TCP connections, interface size, title bar color and a few Windows toggles.

## Install

Download `glint.exe` from [Releases](https://github.com/midROFL/glint/releases) and run it. It moves itself out of your downloads into your user folder and installs for you only, so it doesn't need administrator rights. Remove it again in Windows Settings, under installed apps. If Glint ever closes or crashes, press Win+R and type `glint` to start it again.

Windows may warn that it doesn't know the app, since it isn't signed.

It checks for a new release every hour and asks before updating. Turn that off with Auto-update in Settings, Options, and use Check now there (or type "check for updates" in the launcher) to look right away. Updating always replaces the installed copy and restarts into it, even from a copy you built yourself, and a copy that matches the installed one just starts that one instead.

## Build

You need Rust and the Visual Studio C++ build tools.

```
cargo build --release
```

Then run `target\release\glint.exe`. To quit, right-click an empty part of the taskbar and pick **Quit Glint**. The Windows taskbar comes back when it closes. If it ever doesn't, restart Windows Explorer from Task Manager.

A build run from the `target` folder stays where it is. To try installing one, copy `glint.exe` to `glint-setup.exe` and run that.

To release, change the version in `Cargo.toml` and push to `main`. GitHub runs the tests, builds `glint.exe` and publishes it as a release named after the version (`1.7.0` becomes `1.7`).

## Firefox add-on

An add-on gives Firefox the same colors and follows your wallpaper. It also shows your Firefox downloads behind the download button in the top bar, where you can pause, cancel and open them. It only talks to Glint and can't see your pages or history, just your downloads.

1. Start Glint once so Firefox can find it.
2. Download `glint@midrofl.github.io.xpi` from [Releases](https://github.com/midROFL/glint/releases/tag/FirefoxExtension).
3. Proceed with the installation like any other add-on.

To try changes to it, open `about:debugging`, pick **This Firefox**, **Load Temporary Add-on** and choose `firefox\manifest.json`. That one goes away when Firefox closes.

## Good to know

- I've only used it on Windows 11.
- Quit other taskbar replacements like RetroBar first.
- It uses a global keyboard hook for the Windows key, Alt+Tab and volume keys, which some anti-cheats may not like.
- Windows still shows its own notification popups unless you turn on Do Not Disturb.
- The Wi-Fi list needs location access, and notifications need notification access. You can turn both on in Windows Settings.
- If you turn on auto-start, keep `glint.exe` where it is.
- Weather comes from [Open-Meteo](https://open-meteo.com). Nothing is sent until you pick a place.
- Alarms only ring while Glint is running and the PC is awake.

Settings are saved in `%APPDATA%\Glint\config.yaml`. Edit it by hand only while Glint isn't running, or it writes over your changes.

## Development

```
cargo test
```

A debug build can draw the interface to image files. The folder has to exist already:

```
cargo run -- --preview-desk <folder>
```

## License

GPL-3.0. You can use, change and share Glint, as long as anything you share based on it stays open under the same license. See [LICENSE](LICENSE).
