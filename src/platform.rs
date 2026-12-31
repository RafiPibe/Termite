//! Cross-platform paths, shell escaping, and keyboard shortcut display labels.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Writes `contents` to `path` via a sibling temp file and atomic rename.
pub fn atomic_write(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    if let Some(dir) = parent {
        std::fs::create_dir_all(dir)?;
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("tmp");
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!(".{file_name}.{}.{seq}.tmp", std::process::id());
    let tmp_path = match parent {
        Some(dir) => dir.join(tmp_name),
        None => PathBuf::from(tmp_name),
    };

    let write_result = (|| -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        file.write_all(contents)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_result {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = std::fs::rename(&tmp_path, path) {
        #[cfg(windows)]
        {
            if path.exists() {
                let _ = std::fs::remove_file(path);
                if std::fs::rename(&tmp_path, path).is_ok() {
                    return Ok(());
                }
            }
        }
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

/// Returns the current user's home directory across Unix and Windows.
pub fn home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        if let Some(profile) = std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(profile));
        }
        if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(home));
        }
        if let (Some(drive), Some(path)) = (
            std::env::var_os("HOMEDRIVE").filter(|v| !v.is_empty()),
            std::env::var_os("HOMEPATH").filter(|v| !v.is_empty()),
        ) {
            let mut combined = drive;
            combined.push(path);
            return Some(PathBuf::from(combined));
        }
        None
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    }
}

/// Returns the Termite configuration directory for the current OS.
///
/// - macOS: `~/.config/termite`
/// - Linux/other Unix: `$XDG_CONFIG_HOME/termite` (when absolute) or `~/.config/termite`
/// - Windows: `%APPDATA%\Termite` or `~/.config/termite`
pub fn config_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        if let Some(appdata) = std::env::var_os("APPDATA").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(appdata).join("Termite"));
        }
        return Some(home_dir()?.join(".config").join("termite"));
    }
    #[cfg(target_os = "macos")]
    {
        Some(home_dir()?.join(".config").join("termite"))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
            let p = PathBuf::from(xdg);
            if p.is_absolute() {
                return Some(p.join("termite"));
            }
        }
        Some(home_dir()?.join(".config").join("termite"))
    }
}

/// Escapes a single argument for POSIX shells (`sh`, `bash`, `zsh`, `fish`).
pub fn escape_posix_arg(s: &str) -> String {
    if !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'_' | b'-'))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// Escapes a single argument for PowerShell.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn escape_powershell_arg(s: &str) -> String {
    if !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'\\' | b':' | b'.' | b'_' | b'-'))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "''"))
    }
}

/// Escapes a single argument for the host platform's default shell.
pub fn escape_shell_arg(s: &str) -> String {
    #[cfg(windows)]
    {
        escape_powershell_arg(s)
    }
    #[cfg(not(windows))]
    {
        escape_posix_arg(s)
    }
}

/// Builds a shell command to change into `path`.
pub fn shell_cd_command(path: &str) -> String {
    #[cfg(windows)]
    {
        if path.contains('[') || path.contains(']') {
            format!("Set-Location -LiteralPath {}", escape_powershell_arg(path))
        } else {
            format!("cd {}", escape_powershell_arg(path))
        }
    }
    #[cfg(not(windows))]
    {
        format!("cd {}", escape_posix_arg(path))
    }
}

#[allow(dead_code)]
pub mod shortcuts {
    #[cfg(target_os = "macos")]
    pub const NEW_TAB: &str = "⌘T";
    #[cfg(not(target_os = "macos"))]
    pub const NEW_TAB: &str = "Ctrl+Shift+T";

    #[cfg(target_os = "macos")]
    pub const CLOSE_PANE: &str = "⌘W";
    #[cfg(not(target_os = "macos"))]
    pub const CLOSE_PANE: &str = "Ctrl+Shift+W";

    #[cfg(target_os = "macos")]
    pub const SPLIT_RIGHT: &str = "⌘D";
    #[cfg(not(target_os = "macos"))]
    pub const SPLIT_RIGHT: &str = "Ctrl+Shift+D";

    #[cfg(target_os = "macos")]
    pub const SPLIT_DOWN: &str = "⌘⇧D";
    #[cfg(not(target_os = "macos"))]
    pub const SPLIT_DOWN: &str = "Ctrl+Shift+E";

    #[cfg(target_os = "macos")]
    pub const PANE_CYCLE: &str = "⌘]  /  ⌘[";
    #[cfg(not(target_os = "macos"))]
    pub const PANE_CYCLE: &str = "Alt+]  /  Alt+[";

    #[cfg(target_os = "macos")]
    pub const TAB_CYCLE: &str = "⌘⇧] / ⌘⇧[";
    #[cfg(not(target_os = "macos"))]
    pub const TAB_CYCLE: &str = "Ctrl+Tab / Ctrl+Shift+Tab";

    #[cfg(target_os = "macos")]
    pub const TOGGLE_SIDEBAR: &str = "⌘B";
    #[cfg(not(target_os = "macos"))]
    pub const TOGGLE_SIDEBAR: &str = "Ctrl+Shift+B";

    #[cfg(target_os = "macos")]
    pub const TOGGLE_SIDEBAR_PAIR: &str = "⌘B  /  ⌘\\";
    #[cfg(not(target_os = "macos"))]
    pub const TOGGLE_SIDEBAR_PAIR: &str = "Ctrl+Shift+B  /  Ctrl+Shift+\\";

    #[cfg(target_os = "macos")]
    pub const TOGGLE_MODE: &str = "⌘⇧M";
    #[cfg(not(target_os = "macos"))]
    pub const TOGGLE_MODE: &str = "Ctrl+Shift+M";

    #[cfg(target_os = "macos")]
    pub const CLEAR_BLOCKS: &str = "⌘K";
    #[cfg(not(target_os = "macos"))]
    pub const CLEAR_BLOCKS: &str = "Ctrl+Shift+K";

    #[cfg(target_os = "macos")]
    pub const ZOOM_TRIPLE: &str = "⌘= / ⌘- / ⌘0";
    #[cfg(not(target_os = "macos"))]
    pub const ZOOM_TRIPLE: &str = "Ctrl+= / Ctrl+- / Ctrl+0";

    #[cfg(target_os = "macos")]
    pub const SHORTCUTS: &str = "⌘/";
    #[cfg(not(target_os = "macos"))]
    pub const SHORTCUTS: &str = "Ctrl+Shift+/";

    #[cfg(target_os = "macos")]
    pub const FIND: &str = "⌘F";
    #[cfg(not(target_os = "macos"))]
    pub const FIND: &str = "Ctrl+Shift+F";

    #[cfg(target_os = "macos")]
    pub const NEW_WINDOW: &str = "⌘N";
    #[cfg(not(target_os = "macos"))]
    pub const NEW_WINDOW: &str = "Ctrl+Shift+N";

    #[cfg(target_os = "macos")]
    pub const SETTINGS: &str = "⌘,";
    #[cfg(not(target_os = "macos"))]
    pub const SETTINGS: &str = "Ctrl+,";

    #[cfg(target_os = "macos")]
    pub const ZOOM_PANE: &str = "⌘⇧Enter";
    #[cfg(not(target_os = "macos"))]
    pub const ZOOM_PANE: &str = "Ctrl+Shift+Enter";

    #[cfg(target_os = "macos")]
    pub const UNDO_REDO: &str = "⌘Z / ⌘⇧Z";
    #[cfg(not(target_os = "macos"))]
    pub const UNDO_REDO: &str = "Ctrl+Z / Ctrl+Y";

    #[cfg(target_os = "macos")]
    pub const SHORTCUTS_PILL: &str = "⌘/";
    #[cfg(not(target_os = "macos"))]
    pub const SHORTCUTS_PILL: &str = "?";

    #[cfg(target_os = "macos")]
    pub const NEWLINE: &str = "⇧Enter";
    #[cfg(not(target_os = "macos"))]
    pub const NEWLINE: &str = "Shift+Enter";

    #[cfg(target_os = "macos")]
    pub const SAVE: &str = "⌘S";
    #[cfg(not(target_os = "macos"))]
    pub const SAVE: &str = "Ctrl+S";

    #[cfg(target_os = "macos")]
    pub const CLASSIC_BADGE: &str = "Classic · ⌘⇧M";
    #[cfg(not(target_os = "macos"))]
    pub const CLASSIC_BADGE: &str = "Classic · Ctrl+Shift+M";

    #[cfg(target_os = "macos")]
    pub const BLOCKS_BADGE: &str = "Blocks · ⌘⇧M";
    #[cfg(not(target_os = "macos"))]
    pub const BLOCKS_BADGE: &str = "Blocks · Ctrl+Shift+M";

    #[cfg(target_os = "macos")]
    pub const EMPTY_HINTS: &str =
        "⌘D split right · ⌘⇧D split down · ⌘T new tab · ⌘B sidebar · ⌘/ shortcuts";
    #[cfg(not(target_os = "macos"))]
    pub const EMPTY_HINTS: &str =
        "Ctrl+Shift+D split right · Ctrl+Shift+E split down · Ctrl+Shift+T new tab · Ctrl+Shift+B sidebar · Ctrl+Shift+/ shortcuts";

    #[cfg(target_os = "macos")]
    pub const EXITED_HINT: &str = "Shell process exited. Press ⌘W to close this pane.";
    #[cfg(not(target_os = "macos"))]
    pub const EXITED_HINT: &str = "Shell process exited. Press Ctrl+Shift+W to close this pane.";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_posix_arguments() {
        assert_eq!(escape_posix_arg("/Users/me/app"), "/Users/me/app");
        assert_eq!(escape_posix_arg("/tmp/my app"), "'/tmp/my app'");
        assert_eq!(escape_posix_arg("it's"), "'it'\\''s'");
        assert_eq!(escape_posix_arg("feat;touch$(id)"), "'feat;touch$(id)'");
        assert_eq!(escape_posix_arg("a`id`|b"), "'a`id`|b'");
    }

    #[test]
    fn escapes_powershell_arguments() {
        assert_eq!(
            escape_powershell_arg(r"C:\Users\me\app"),
            r"C:\Users\me\app"
        );
        assert_eq!(
            escape_powershell_arg(r"C:\Users\me\My Docs"),
            r"'C:\Users\me\My Docs'"
        );
        assert_eq!(escape_powershell_arg("it's"), "'it''s'");
        assert_eq!(escape_powershell_arg("feat;whoami"), "'feat;whoami'");
    }

    #[test]
    fn builds_cd_command() {
        #[cfg(not(windows))]
        {
            assert_eq!(shell_cd_command("/tmp/my dir"), "cd '/tmp/my dir'");
        }
        #[cfg(windows)]
        {
            assert_eq!(
                shell_cd_command(r"C:\Users\me\My Docs"),
                r"cd 'C:\Users\me\My Docs'"
            );
            assert_eq!(
                shell_cd_command(r"C:\src\[app]"),
                r"Set-Location -LiteralPath 'C:\src\[app]'"
            );
        }
    }

    #[test]
    fn resolves_home_and_config_dirs() {
        let home = home_dir();
        assert!(home.as_ref().is_some_and(|p| !p.as_os_str().is_empty()));
        let cfg = config_dir();
        assert!(cfg.as_ref().is_some_and(|p| !p.as_os_str().is_empty()));
    }

    #[test]
    fn atomic_write_creates_and_overwrites_without_leaving_temp_files() {
        let dir =
            std::env::temp_dir().join(format!("termite-atomic-write-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let target = dir.join("nested").join("session.json");

        atomic_write(&target, b"{\"v\":1}").expect("initial atomic write");
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "{\"v\":1}");

        atomic_write(&target, b"{\"v\":2,\"ok\":true}").expect("overwrite atomic write");
        assert_eq!(
            std::fs::read_to_string(&target).unwrap(),
            "{\"v\":2,\"ok\":true}"
        );

        let entries: Vec<String> = std::fs::read_dir(target.parent().unwrap())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["session.json".to_string()]);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
