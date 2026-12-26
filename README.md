![ShareY — Select. Paste. The two capture buttons and shortcut editor on Windows and Linux](docs/sharey.png)

[![Build and test](https://github.com/Roadmvn/Share-Y/actions/workflows/capture.yml/badge.svg?branch=main)](https://github.com/Roadmvn/Share-Y/actions/workflows/capture.yml)
[![Release](https://img.shields.io/github/v/release/Roadmvn/Share-Y?label=download&color=2457e6)](https://github.com/Roadmvn/Share-Y/releases/latest)
[![MIT license](https://img.shields.io/badge/license-MIT-17418e)](LICENSE)
&nbsp; · &nbsp; [Français](docs/fr.md)

**ShareY copies screenshots straight to your clipboard on Windows and Linux.** Press **Ctrl + Alt + R**, drag to select a region, then paste with **Ctrl + V**. ShareY never saves an image file or uploads your capture.

## Download

| Platform | Get ShareY | Start |
| --- | --- | --- |
| Windows 10 / 11 · x64 | [**Download ShareY.exe**](https://github.com/Roadmvn/Share-Y/releases/latest/download/ShareY.exe) | Double-click the portable executable. |
| Linux · x86-64 | [**Download Linux archive**](https://github.com/Roadmvn/Share-Y/releases/latest/download/ShareY-linux-x86_64.tar.gz) | Extract it and run `./sharey`. |

[All releases](https://github.com/Roadmvn/Share-Y/releases) · [SHA-256 checksums](https://github.com/Roadmvn/Share-Y/releases/latest/download/SHA256SUMS.txt)

### Choose your language

ShareY opens in French on French-language desktops and in English everywhere else. Click the gear and select **Automatic**, **English** or **Français** under **Settings → Language**. The change takes effect immediately and survives a restart. Choose **Automatic** to follow your computer’s language again.

## Keyboard shortcuts

| Action | Default | What happens |
| --- | --- | --- |
| Select a region | <kbd>Ctrl</kbd> + <kbd>Alt</kbd> + <kbd>R</kbd> | Drag in any direction and release to copy. |
| Capture a screen | <kbd>Ctrl</kbd> + <kbd>Alt</kbd> + <kbd>P</kbd> | Copy the monitor under the pointer on Windows and X11. |
| Cancel | <kbd>Esc</kbd> or right-click | Leave the clipboard unchanged. |
| Paste | <kbd>Ctrl</kbd> + <kbd>V</kbd> | Paste into a message, document or image editor. |

**Change a shortcut** by clicking the pencil next to it and pressing the new keys. If a combination is taken, your previous shortcut stays in place. Press **Esc** to cancel the edit.

Closing the panel keeps ShareY running. Open it again from the tray or launch the executable a second time. To quit, press **Shift + Esc** in the panel or choose **Quit** in the tray menu. Use `--tray` to start in the background.

## Platform notes

- **Windows** supports selections across displays with different scaling factors. The standalone executable is unsigned.
- **Linux X11** supports global shortcuts and multi-monitor selection. The prebuilt binary targets Ubuntu 24.04 or compatible x86-64 systems with fontconfig, X11 and libxkbcommon.
- **Wayland** requires `grim`, `slurp`, `timeout` and a compositor that supports screencopy and the wlr data-control protocol. Shortcuts work while the ShareY panel is focused. Full screen captures all outputs. Tray visibility depends on your desktop.

## What stays on your device

ShareY keeps no screenshot library and uses no temporary image files. Only your preferences are saved in the `ShareY` folder under your user configuration directory. Shortcuts go in `shortcuts.txt` and your language choice goes in `language.txt`.

The image remains available to apps that can read the clipboard. ShareY requests exclusion from Windows clipboard history and cloud sync, and sets a privacy hint on Linux. Third-party clipboard managers may keep their own copies.

## Build and test

Install stable Rust with Cargo. On Windows, use the MSVC toolchain with the Windows SDK. On Ubuntu, install the build dependencies listed in the [workflow](.github/workflows/capture.yml).

```sh
cargo build --release --locked
cargo test --locked
```

The executable is in `target/release`. Run `bash tests/x11.sh target/release/sharey` on Linux to test language changes, shortcuts and pasting on a private Xvfb display. Windows desktop tests only run on disposable GitHub-hosted machines. The workflow builds and tests both platforms on pushes and pull requests. Pushing a tag that matches the Cargo version, such as `v2.1.0`, publishes the tested binaries and checksums.

ShareY is an [MIT-licensed](LICENSE) project by [Roadmvn](https://github.com/Roadmvn).

<a href="https://slint.dev"><img alt="Made with Slint" src="https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-whitebg.png" width="140"></a>
