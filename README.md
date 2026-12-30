<p align="center">
  <img src="assets/termite-icon.png" alt="Termite" width="128" />
</p>

<h1 align="center">Termite</h1>

<p align="center">
  A fast, GPU-accelerated terminal with command blocks, built in Rust.
</p>

Termite is a terminal emulator for macOS. It groups each command and its output into a block, gives you an editor-like prompt, and renders through [GPUI](https://crates.io/crates/gpui) on Metal. Terminal emulation comes from [`alacritty_terminal`](https://crates.io/crates/alacritty_terminal) and the shell runs over [`portable-pty`](https://crates.io/crates/portable-pty).

## Features

### Command blocks
- Each command gets its own block showing the working directory, duration, and exit status.
- Collapse or expand output, and copy the command or its output from the block header.
- Right-click a block to copy, insert the command into the prompt, or re-run it.
- Full-screen apps such as `vim` and `htop` switch to a raw GPU terminal grid automatically. Press `⌘⇧M` to switch to Classic mode yourself.
- Blocks are tracked through shell integration (OSC 133 / 633 / 7), which Termite bootstraps for zsh.

### Prompt editor
- Multi-line input (`⇧Enter` for a newline), syntax highlighting, mouse selection, and clipboard support.
- Shell history navigation.
- Inline ghost text and a popup of suggestions. Matching is case-insensitive and covers:
  - scripts from `package.json` and `Makefile`
  - `git` subcommands and branches
  - CLI flags
  - filesystem paths
  - command history
- Project metadata is read when the directory changes, so suggestions don't spawn subprocesses as you type.
- A clickable Git branch switcher sits in the prompt bar.

### Tabs and split panes
- Split right (`⌘D`) or down (`⌘⇧D`) as many times as you like, and drag the dividers to resize.
- Drag a tab onto a pane edge to dock it there.
- Drag empty titlebar space to move the window.

### Sidebar (`⌘B` or `⌘\`)
- **Tabs:** switch, create, and close sessions.
- **Drive:** a folder explorer with indent guides and file icons. Click to expand, double-click a folder (or use the hover `cd` button) to change directory, and click a file to insert its path. Drive also holds visited folders, project scripts, workflows, and notebooks.

### Session persistence
- Open tabs, split layouts and ratios, working directories, view mode, sidebar state, font size, and recent blocks are saved to `~/.config/termite/session.json` and restored on launch.
- Workflows and notebooks are stored in `~/.config/termite/drive.json`.
- Closing the window, quitting (`⌘Q`), or closing the last tab asks for confirmation first.

## Getting started

### Requirements
- macOS 12 or later
- A Rust toolchain with `cargo` (the crate uses the 2024 edition)
- Xcode Command Line Tools. Full Xcode.app is optional and lets the bundle script precompile Metal shaders.

### Run from source

```bash
cargo run              # run in development
cargo run --release    # run an optimized build
cargo test             # unit tests
cargo check --all-targets
```

### Build a macOS app bundle

```bash
bash scripts/bundle-macos.sh
open target/release/Termite.app
```

The script:
- builds a release binary, precompiling Metal shaders (`--no-default-features`) when `/Applications/Xcode.app` exists
- assembles `Termite.app` with `Info.plist` and the icon from `assets/Termite.icns`
- signs the app with a code-signing identity from your Keychain, or `TERMITE_SIGN_IDENTITY` if set, and falls back to an ad-hoc signature

> [!TIP]
> If Finder launches prompt for access to Documents, Desktop, or Downloads, grant `Termite.app` Full Disk Access under **System Settings → Privacy & Security**. Signing with a trusted local certificate lets macOS remember the permission across rebuilds.

## Keyboard shortcuts

Press `⌘/` in Termite to see this list in-app.

### Window and panes

| Shortcut | Action |
| --- | --- |
| `⌘T` | New tab |
| `⌘W` | Close active pane (confirms on the last tab) |
| `⌘D` / `⌘⇧D` | Split right / split down |
| `⌘]` / `⌘[` | Focus next / previous pane |
| `⌘⇧]` / `⌘⇧[` | Next / previous tab |
| `⌘1` – `⌘9` | Jump to tab 1–9 |
| `⌘B` or `⌘\` | Toggle sidebar |
| `⌘⇧M` | Toggle Blocks / Classic view |
| `⌘K` | Clear blocks |
| `⌘=` / `⌘-` / `⌘0` | Zoom in / out / reset |
| `⌘/` | Show shortcuts |
| `⌘Q` | Quit (with confirmation) |

### Prompt

| Shortcut | Action |
| --- | --- |
| `Enter` | Run command |
| `⇧Enter` | Insert newline |
| `Tab` / `→` | Accept suggestion |
| `↑` / `↓`, `⌃P` / `⌃N` | Previous / next suggestion or history entry |
| `Esc` | Dismiss suggestions |
| `⌃C` | Interrupt |
| `⌃L` | Clear |
| `⌥←` / `⌥→` | Move by word |
| `⌘←` / `⌘→` | Start / end of line |
| `⌥⌫` / `⌘⌫` | Delete word / delete to line start |
| `⌘A`, `⌘C`, `⌘X`, `⌘V` | Select all, copy, cut, paste |

Add `⇧` to any movement key to extend the selection.

## Project layout

```text
src/
  main.rs              Window setup, GPUI bootstrap, key bindings
  workspace.rs         Tabs, split layout, sidebar, explorer, modals
  pane.rs              Terminal pane: Blocks view, Classic canvas, context menu
  split_tree.rs        Binary tree for recursive splits
  input_editor.rs      Multi-line prompt editor, highlighting, history, popups
  completions.rs       Project, git, path, and history completions
  terminal_engine.rs   PTY + alacritty_terminal + command block lifecycle
  terminal_canvas.rs   GPU terminal grid renderer
  key_encoding.rs      Keystrokes to PTY byte sequences
  osc.rs               Streaming OSC 133 / 633 scanner
  shell_integration.rs Shell detection and zsh integration bootstrap
  session.rs           Session save and restore
  drive.rs             Workflows, notebooks, project script discovery
  theme.rs             Color palette and ANSI color resolution
  assets.rs            Embedded SVG icons
assets/                App icon (PNG, SVG, ICNS)
scripts/bundle-macos.sh  Builds and signs Termite.app
```

## Built with

| Crate | Purpose |
| --- | --- |
| `gpui`, `gpui_platform` | UI and GPU rendering (CoreText and Metal on macOS) |
| `alacritty_terminal` | Terminal emulation |
| `portable-pty` | Pseudo-terminal handling |
| `serde_json` | Session and Drive storage |
