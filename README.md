# Termite

A fast, GPU-accelerated Warp-style terminal emulator built with **Rust**, **GPUI**, **`alacritty_terminal`**, and **`portable-pty`**.

## Features

- **Command Blocks & Classic Mode (`⌘⇧M`)**
  - Groups each command and its output into individual blocks with working directory, duration, exit status, collapsible output, and header icon actions (`Copy Command`, `Copy Output`, `Collapse / Expand`).
  - Right-click any block for a context menu (**Copy Command**, **Copy Output**, **Insert into Prompt**, **Re-run Command**, **Collapse / Expand Output**).
  - Automatically switches to a raw GPU terminal grid for full-screen interactive TUI apps (`vim`, `htop`, etc.), or toggle Classic mode manually anytime.
- **IDE-Style Command Input Editor**
  - Multi-line input (`⇧Enter` for newline) with syntax highlighting, text selection, clipboard copy/cut/paste, and shell history navigation.
  - Inline ghost-text + floating autocomplete popup (case-insensitive) for project scripts (`package.json`, `Makefile`), `git` subcommands/branches, CLI flags, filesystem paths, and command history.
- **Tabs & Recursive Split Panes**
  - Split panes horizontally (`⌘D`) or vertically (`⌘⇧D`) with draggable split dividers.
  - Drag any tab onto a pane edge (left, right, top, bottom) to dock/split it into that pane, or drag the empty titlebar space to move the window.
- **Collapsible Sidebar (`⌘B` / `⌘\`)**
  - **Tabs:** Switch between open sessions, create tabs, or close tabs.
  - **Drive:** VS Code-style expandable folder Explorer (with indent guides, extension-colored file icons, parent/refresh toolbar buttons, single-click expand, double-click or hover `cd` to change directory, click file to insert path), plus **Visited Folders**, **Project Scripts**, **Workflows**, and **Notebooks**.
  - Clickable Git branch switcher in the prompt bar.
- **Session Persistence & Safe Close Prompt**
  - Automatically saves open tabs, split layouts/ratios, working directories, view mode, sidebar state, font size, and recent command blocks to `~/.config/termite/session.json` and restores them on relaunch.
  - Prompts for confirmation (`←` / `→` / `Tab`, `Enter`, `Esc`) before closing the window or quitting (`⌘Q`, red close button, or closing the last tab).

## Tech Stack

- **Language:** Rust (2024 edition)
- **UI & GPU Rendering:** `gpui` `0.3.0` + `gpui_platform` `0.3.0` (`font-kit` / CoreText + Metal on macOS)
- **Terminal Emulation:** `alacritty_terminal` `0.26.0`
- **PTY:** `portable-pty` `0.9.0`
- **Config / Session Storage:** `serde_json` `1.0`

## Building & Running

### Prerequisites

- Rust toolchain (`cargo`)
- macOS with Xcode Command Line Tools (and full **Xcode.app** if precompiling Metal shaders via `--no-default-features`)

### Development

```bash
# Run in development
cargo run

# Run unit tests
cargo test

# Type-check all targets
cargo check --all-targets
```

### macOS `.app` Bundle

Build a release `.app` bundle at `target/release/Termite.app`:

```bash
bash scripts/bundle-macos.sh
open target/release/Termite.app
```

`scripts/bundle-macos.sh`:
- Precompiles Metal shaders (`--no-default-features`) when `/Applications/Xcode.app` is installed.
- Signs `Termite.app` using a valid code-signing certificate in your Keychain if available (or `TERMITE_SIGN_IDENTITY`), falling back to an ad-hoc signature (`-`).

> **Tip (macOS permissions):** If launching `Termite.app` from Finder prompts for access to `Documents`, `Desktop`, or `Downloads`, grant `Termite.app` **Full Disk Access** in **System Settings → Privacy & Security → Full Disk Access**, and sign with a trusted local **Code Signing** certificate so macOS remembers permissions across rebuilds.

## Keyboard Shortcuts

Press **`⌘/`** inside Termite anytime to open the shortcuts overlay.

| Shortcut | Action |
| --- | --- |
| `⌘T` | New tab |
| `⌘W` | Close active pane (or prompt on last tab) |
| `⌘D` / `⌘⇧D` | Split right / split down |
| `⌘]` / `⌘[` | Focus next / previous pane |
| `⌘⇧]` / `⌘⇧[` | Next / previous tab |
| `⌘1` – `⌘9` | Jump to tab 1–9 |
| `⌘B` or `⌘\` | Toggle sidebar |
| `⌘⇧M` | Toggle Blocks / Classic view |
| `⌘K` | Clear blocks |
| `⌘=` / `⌘-` / `⌘0` | Zoom in / zoom out / reset font size |
| `⌘/` | Toggle shortcuts modal |
| `⌘Q` | Quit Termite (with confirmation) |
| `↑` / `↓` | Pick autocomplete suggestion or history |
| `Tab` / `→` / `Enter` | Accept picked suggestion (`Tab` / `→`) or run command |
| `⇧Enter` | Insert newline in prompt |
| `Esc` | Dismiss suggestions or close modal |

## Project Structure

```text
src/
  main.rs              # Window configuration, Metal/GPUI bootstrap, keybindings
  workspace.rs         # Tabs, split tree UI, sidebar, Explorer view, modals
  pane.rs              # TerminalPane combining Blocks view, Classic canvas, context menu
  input_editor.rs      # Multi-line prompt editor, syntax highlighting, history, popups
  completions.rs       # Case-insensitive project/git/path/command completions
  terminal_engine.rs   # PTY + alacritty_terminal + OSC command block lifecycle
  terminal_canvas.rs   # Direct GPU grid canvas for Classic & alt-screen modes
  osc.rs               # OSC 133 / 633 / 7 shell integration parser
  shell_integration.rs # ZDOTDIR zsh integration & Finder UTF-8 locale setup
  key_encoding.rs      # Terminal keystroke encoding for raw PTY mode
  split_tree.rs        # Recursive horizontal/vertical split layout tree
  drive.rs             # Termite Drive workflows, notebooks, recent folders, tree builder
  session.rs           # Workspace & block history persistence (session.json)
  theme.rs             # Dark frosted theme & tooltip helpers
  assets.rs            # Embedded SVG icons
scripts/
  bundle-macos.sh      # Release build, Info.plist generation, and codesign script
```

## Config & Data Files

- `~/.config/termite/drive.json` — Saved workflows, notebooks, and visited folders
- `~/.config/termite/session.json` — Saved tabs, split layouts, working directories, and recent command blocks
