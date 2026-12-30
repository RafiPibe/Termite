<p align="center">
  <img src="assets/termite-icon.png" alt="Termite" width="128" />
</p>

<h1 align="center">Termite</h1>

<p align="center">
  A fast, GPU-accelerated terminal with command blocks, built in Rust.
</p>

Termite is a cross-platform terminal emulator for macOS, Windows, and Linux. It groups each command and its output into a block, gives you an editor-like prompt, and renders through [GPUI](https://crates.io/crates/gpui) (Metal on macOS, Direct3D 11 on Windows, and Vulkan via Wayland or X11 on Linux). Terminal emulation comes from [`alacritty_terminal`](https://crates.io/crates/alacritty_terminal) and the shell runs over [`portable-pty`](https://crates.io/crates/portable-pty).

## Features

### Command blocks
- Each command gets its own block showing the working directory, duration, and exit status.
- Collapse or expand output, and copy the command or its output from the block header.
- Right-click a block to copy, insert the command into the prompt, or re-run it.
- Full-screen apps such as `vim` and `htop` switch to a raw GPU terminal grid automatically. Switch to Classic mode anytime (`⌘⇧M` on macOS, `Ctrl+Shift+M` on Windows/Linux).
- Blocks are tracked through shell integration (OSC 133 / 633 / 7 / 9;9), which Termite bootstraps automatically for `zsh`, `bash`, `fish`, and PowerShell (`pwsh` / Windows PowerShell 5.1).

### Prompt editor
- Multi-line input (`Shift+Enter` for a newline), syntax highlighting, mouse selection, and clipboard support.
- Shell history navigation from `zsh`, `bash`, `fish`, and PowerShell PSReadLine.
- Inline ghost text and a popup of suggestions. Matching is case-insensitive and covers:
  - scripts from `package.json` and `Makefile`
  - `git` subcommands and branches
  - CLI flags
  - filesystem paths (POSIX `/` and Windows `\`)
  - command history
- Project metadata is read when the directory changes, so suggestions don't spawn subprocesses as you type.
- A clickable Git branch switcher sits in the prompt bar.

### Tabs and split panes
- Split right or down as many times as you like, and drag the dividers to resize.
- Drag a tab onto a pane edge to dock it there.
- Drag empty titlebar space to move the window; Windows and Linux render custom caption controls (Linux respects desktop button layout and supports CSD edge resizing).

### Sidebar
- **Tabs:** switch, create, and close sessions.
- **Drive:** a folder explorer with indent guides and file icons. Click to expand, double-click a folder (or use the hover `cd` button) to change directory, and click a file to insert its path. Drive also holds visited folders, project scripts, workflows, and notebooks.

### Session persistence
- Open tabs, split layouts and ratios, working directories, view mode, sidebar state, font size, and recent blocks are saved automatically and restored on launch:
  - **macOS:** `~/.config/termite/session.json` and `drive.json`
  - **Linux:** `$XDG_CONFIG_HOME/termite/` (default `~/.config/termite/`)
  - **Windows:** `%APPDATA%\Termite\`
- Closing the window, quitting, or closing the last tab asks for confirmation first.

### Built-in Markdown reader/editor
- Click `.md` / `.markdown` files in the Drive explorer to view, split-edit, or edit them inline with runnable shell/PowerShell code blocks and local image preview.

## Getting started

### Common requirements
- A Rust toolchain with `cargo` (the crate uses the 2024 edition)

### macOS
- macOS 12 or later
- Xcode Command Line Tools (full `Xcode.app` is optional and lets the bundle script precompile Metal shaders)

```bash
cargo run
bash scripts/bundle-macos.sh
open target/release/Termite.app
```

The script signs the bundle with a Keychain signing identity (or `TERMITE_SIGN_IDENTITY`) and falls back to an ad-hoc signature.

> [!TIP]
> If Finder launches prompt for access to Documents, Desktop, or Downloads, grant `Termite.app` Full Disk Access under **System Settings → Privacy & Security**. Signing with a trusted local certificate lets macOS remember the permission across rebuilds.

### Windows
- Windows 10 or 11 (x64 or ARM64)
- Visual Studio C++ Build Tools (MSVC toolchain)

```powershell
cargo run
.\scripts\bundle-windows.ps1           # creates target\release\termite-windows-<arch>.zip
.\scripts\bundle-windows.ps1 -Install  # also installs to %LOCALAPPDATA%\Programs\Termite + Start Menu shortcut
```

Release builds compile with `#![windows_subsystem = "windows"]` so no extra console window opens, and embed `assets/Termite.ico` and version metadata via `build.rs` + `assets/termite.rc`.

### Linux
- Vulkan-capable GPU driver (or software Vulkan such as Mesa `lavapipe`), plus Wayland or X11 development libraries:

```bash
# Ubuntu / Debian
sudo apt-get install -y build-essential pkg-config libfontconfig-dev \
  libwayland-dev libxkbcommon-dev libxcb1-dev libxkbcommon-x11-dev libvulkan1

# Fedora
sudo dnf install -y gcc gcc-c++ pkgconfig fontconfig-devel \
  wayland-devel libxkbcommon-devel libxcb-devel libxkbcommon-x11-devel vulkan-loader

# Arch Linux
sudo pacman -S base-devel pkgconf fontconfig wayland libxkbcommon libxcb libxkbcommon-x11 vulkan-icd-loader
```

```bash
cargo run
bash scripts/bundle-linux.sh           # creates target/release/termite-linux-<arch>.tar.gz
bash scripts/bundle-linux.sh --install # also installs binary, icon, and .desktop entry to ~/.local
bash scripts/bundle-linux.sh --deb     # also builds target/release/termite_<version>_<arch>.deb when dpkg-deb is available
```

## Testing & checks

```bash
cargo test
cargo check --all-targets
cargo build --release
```

Set `TERMITE_SHELL` to override the detected default shell (`zsh`, `bash`, `fish`, `pwsh.exe`, `powershell.exe`, etc.).

## Keyboard shortcuts

Press `⌘/` (macOS) or `Ctrl+Shift+/` (Windows/Linux) in Termite to see this list in-app.

### Window and panes

| Action | macOS | Windows / Linux |
| --- | --- | --- |
| New tab | `⌘T` | `Ctrl+Shift+T` |
| Close active pane | `⌘W` | `Ctrl+Shift+W` |
| Split right / down | `⌘D` / `⌘⇧D` | `Ctrl+Shift+D` / `Ctrl+Shift+E` |
| Focus next / previous pane | `⌘]` / `⌘[` | `Alt+]` / `Alt+[` |
| Next / previous tab | `⌘⇧]` / `⌘⇧[` | `Ctrl+Tab` / `Ctrl+Shift+Tab` (or `Ctrl+PgDn` / `Ctrl+PgUp`) |
| Jump to tab 1–9 | `⌘1` – `⌘9` | `Alt+1` – `Alt+9` |
| Toggle sidebar | `⌘B` or `⌘\` | `Ctrl+Shift+B` or `Ctrl+Shift+\` |
| Toggle Blocks / Classic view | `⌘⇧M` | `Ctrl+Shift+M` |
| Clear blocks | `⌘K` | `Ctrl+Shift+K` |
| Zoom in / out / reset | `⌘=` / `⌘-` / `⌘0` | `Ctrl+=` / `Ctrl+-` / `Ctrl+0` |
| Show shortcuts | `⌘/` | `Ctrl+Shift+/` |
| Quit (with confirmation) | `⌘Q` | `Ctrl+Shift+Q` |

### Prompt

| Action | macOS | Windows / Linux |
| --- | --- | --- |
| Run command | `Enter` | `Enter` |
| Insert newline | `⇧Enter` | `Shift+Enter` |
| Accept suggestion | `Tab` / `→` | `Tab` / `→` |
| Previous / next suggestion or history | `↑` / `↓`, `⌃P` / `⌃N` | `↑` / `↓`, `Ctrl+P` / `Ctrl+N` |
| Dismiss suggestions | `Esc` | `Esc` |
| Interrupt / clear | `⌃C` / `⌃L` | `Ctrl+C` / `Ctrl+L` |
| Move by word | `⌥←` / `⌥→` | `Ctrl+←` / `Ctrl+→` |
| Start / end of line | `⌘←` / `⌘→` | `Home` / `End` |
| Delete word / delete to line start | `⌥⌫` / `⌘⌫` | `Ctrl+Backspace` / `Ctrl+U` |
| Select all, copy, cut, paste | `⌘A`, `⌘C`, `⌘X`, `⌘V` | `Ctrl+A`, `Ctrl+Shift+C`, `Ctrl+Shift+X`, `Ctrl+Shift+V` / `Ctrl+V` / `Shift+Insert` |

Add `Shift` to any movement key to extend the selection. In raw Classic / full-screen mode, paste with `⌘V` (macOS) or `Ctrl+Shift+V` / `Shift+Insert` (Windows/Linux) so plain `Ctrl+V` and `Ctrl+C` reach the terminal app.

## Project layout

```text
src/
  main.rs              Window setup, GPUI bootstrap, platform key bindings
  platform.rs          Cross-platform home/config dirs, shell escaping, shortcut labels
  workspace.rs         Tabs, split layout, sidebar, explorer, window controls, modals
  pane.rs              Terminal pane: Blocks view, Classic canvas, context menu
  split_tree.rs        Binary tree for recursive splits
  input_editor.rs      Multi-line prompt editor, highlighting, multi-shell history, popups
  completions.rs       Project, git, path, and history completions
  terminal_engine.rs   PTY + alacritty_terminal + command block lifecycle
  terminal_canvas.rs   GPU terminal grid renderer
  key_encoding.rs      Keystrokes to PTY byte sequences
  osc.rs               Streaming OSC 133 / 633 / 7 / 9;9 scanner
  shell_integration.rs Shell detection and zsh/bash/fish/PowerShell bootstrap
  session.rs           Session save and restore
  drive.rs             Workflows, notebooks, project script discovery
  markdown.rs          Markdown parser
  markdown_editor.rs   Markdown reader, split preview, and editor
  theme.rs             Color palette and ANSI color resolution
  assets.rs            Embedded SVG icons
assets/                App icons (PNG, SVG, ICNS, ICO), Windows RC, Linux desktop entry
scripts/
  bundle-macos.sh      Builds and signs Termite.app
  bundle-linux.sh      Builds Linux tarball, optional ~/.local install, and .deb
  bundle-windows.ps1   Builds Windows zip and optional LocalAppData install
.github/workflows/
  ci.yml               Cross-platform check, test, and package workflow
  release.yml          Tag-triggered release build for macOS, Linux, and Windows
build.rs               Embeds Windows icon and version info resource
```

## Built with

| Crate | Purpose |
| --- | --- |
| `gpui`, `gpui_platform` | UI and GPU rendering (Metal on macOS, Direct3D 11 on Windows, Vulkan on Linux) |
| `alacritty_terminal` | Terminal emulation |
| `portable-pty` | Pseudo-terminal / ConPTY handling |
| `serde_json` | Session and Drive storage |
| `embed-resource` | Windows executable icon and version metadata |
| `image` | Linux X11 window icon decoding |
