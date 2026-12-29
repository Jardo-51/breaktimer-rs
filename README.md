# BreakTimer RS

A Rust port of [BreakTimer](https://github.com/tom-james-watson/breaktimer-app),
an app that reminds you to take regular breaks. It lives in the system tray and
supports Windows and Linux, both with X11 and with Wayland. On Wayland it needs
XWayland, which most desktops include.

## Comparison with the original

BreakTimer RS 0.1.0 compared to BreakTimer 2.0.3 on Windows 11:

|                              | Original | BreakTimer RS | Difference |
| ---------------------------- | -------: | ------------: | ---------: |
| Download size                |  97.4 MB |       25.3 MB |   **−74%** |
| Size on disk                 | 339.4 MB |       25.3 MB |   **−93%** |
| RAM usage in the tray        |  76.9 MB |        1.9 MB |   **−98%** |
| RAM usage with settings open |   147 MB |        6.3 MB |   **−96%** |
| Startup time                 |   267 ms |         36 ms |   **−86%** |

<details>
<summary>How this was measured</summary>

- Both apps ran on the same computer (AMD Ryzen 5 PRO 4650U, 8 GB of RAM) with
  the same settings. BreakTimer RS was built by the "Windows EXE" workflow from
  commit `5b64ee2`.
- The download of the original is its installer. Its size on disk is the one of
  the unpacked app.
- The RAM usage is the private working set of all processes of the app, as the
  average of two runs. The total working set, which includes shared memory, was
  298 MB compared to 15.2 MB in the tray, and 442 MB compared to 28.8 MB with the
  settings open. It counts memory that several processes share more than once.
- The startup time is the time from launching the app until its tray icon exists,
  as the median of 12 launches. These were warm starts, so the files were already
  cached by the system.

</details>

## Features

- Breaks as a popup on all monitors, or as a simple notification
- Snoozing, skipping and ending breaks early, each of which can be turned off
- Working hours for each day of the week
- Detection of natural breaks by inactivity, and by locking the screen. On
  Wayland, inactivity is only detected on GNOME.
- Customizable texts, colors, sounds and backdrop

## Building

Building needs a stable Rust toolchain, for example from
[rustup](https://rustup.rs). On Windows it also needs the "Desktop development
with C++" workload of the
[Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/),
and on Linux a few system libraries. On Debian and Ubuntu:

```sh
sudo apt install build-essential pkg-config libasound2-dev libfontconfig-dev
```

Then build the app:

```sh
cargo build --release
```

The result is `target/release/breaktimer`, or `breaktimer.exe` on Windows. On
Linux it also loads the X11 libraries on startup, which most desktops include. In
case they are missing:

```sh
sudo apt install libx11-6 libxcb1 libxcursor1 libxi6 libxkbcommon0 \
  libxkbcommon-x11-0 libxrandr2 libxrender1
```

### AppImage

Run the "AppImage" workflow on GitHub to build an AppImage for x86_64. It uses
the selected branch or tag, unless a different one is entered. The result is
attached to the workflow run. It needs glibc 2.39 or newer.

Make the downloaded file executable before starting it. The commands below also
work with it, for example `./breaktimer-rs-<version>.AppImage settings`.

### Windows executable

Run the "Windows EXE" workflow on GitHub to build an executable for x86_64. It
uses the selected branch or tag, unless a different one is entered. The result is
attached to the workflow run. It's a single file that runs without installation.

The executable isn't signed, so Windows may show a SmartScreen warning when it's
started for the first time. Select "More info" and "Run anyway" to start it.

## Usage

```sh
breaktimer            # start the app, or show the settings if it's running
breaktimer settings   # show the settings
breaktimer enable     # enable breaks
breaktimer disable    # disable breaks
```

The settings open on the first start. Afterwards use the tray icon. GNOME only
shows tray icons with an extension such as
[AppIndicator](https://extensions.gnome.org/extension/615/appindicator-support/).
Without it, use the commands above.

Unless disabled in the settings, release builds start at login. After moving the
binary, start it once to update its path in the autostart entry. The entry stays
as it is while the binary it refers to still exists. Debug builds never change
it.

### Files

The settings are in `config.json` and the log is in `logs/main.log`, both in the
config directory:

|                  | Linux                                       | Windows                                                                               |
| ---------------- | ------------------------------------------- | ------------------------------------------------------------------------------------- |
| Config directory | `~/.config/breaktimer-rs`                   | `%APPDATA%\breaktimer-rs`                                                             |
| Autostart entry  | `~/.config/autostart/breaktimer-rs.desktop` | `BreakTimer RS` in the registry key `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` |

In case the original BreakTimer has been used before, its settings are imported
on the first start. Its own files aren't changed. Don't run both apps at once,
each would show its own breaks.

## Development

```sh
cargo test
cargo clippy --all-targets
cargo fmt
```

- `src/breaks.rs` decides when breaks happen. It has no side effects, the time
  and the state of the system are passed in.
- `src/app.rs` connects the scheduler with the windows, the tray and the sounds.
- `src/platform/` contains everything specific to an operating system. To
  support another one, add a module next to `linux` and `windows`.
- `ui/` contains the windows, written in [Slint](https://slint.dev).

## License

GPL-3.0-or-later, like the original. The icon and the sounds are taken from it.
The Inter font has [its own license](ui/fonts/LICENSE.txt).
