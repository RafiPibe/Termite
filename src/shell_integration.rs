//! Cross-platform shell detection and zsh OSC 133/633/7 integration bootstrap.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;
use portable_pty::CommandBuilder;

const ZSHENV_SCRIPT: &str = r#"
if [[ -n "$TERMITE_ORIG_ZDOTDIR" && -f "$TERMITE_ORIG_ZDOTDIR/.zshenv" ]]; then
  source "$TERMITE_ORIG_ZDOTDIR/.zshenv"
fi
"#;

const ZPROFILE_SCRIPT: &str = r#"
if [[ -n "$TERMITE_ORIG_ZDOTDIR" && -f "$TERMITE_ORIG_ZDOTDIR/.zprofile" ]]; then
  source "$TERMITE_ORIG_ZDOTDIR/.zprofile"
fi
"#;

const ZLOGIN_SCRIPT: &str = r#"
if [[ -n "$TERMITE_ORIG_ZDOTDIR" && -f "$TERMITE_ORIG_ZDOTDIR/.zlogin" ]]; then
  source "$TERMITE_ORIG_ZDOTDIR/.zlogin"
fi
"#;

const ZSHRC_SCRIPT: &str = r#"
if [[ "$TERMITE_ZDOTDIR_WAS_SET" == "1" ]]; then
  export ZDOTDIR="$TERMITE_ORIG_ZDOTDIR"
else
  unset ZDOTDIR
fi

if [[ -n "$TERMITE_ORIG_ZDOTDIR" && -f "$TERMITE_ORIG_ZDOTDIR/.zshrc" ]]; then
  source "$TERMITE_ORIG_ZDOTDIR/.zshrc"
fi

# Termite shell integration (OSC 133 / 633 / 7)
autoload -Uz add-zsh-hook 2>/dev/null || true

__termite_in_cmd=0

__termite_urlencode() {
  emulate -L zsh
  setopt extended_glob
  local input="$1"
  local output=""
  local i ch hex
  LC_ALL=C
  for (( i = 1; i <= ${#input}; i++ )); do
    ch="${input[i]}"
    if [[ "$ch" == [a-zA-Z0-9._~/-] ]]; then
      output+="$ch"
    else
      printf -v hex '%%%02X' "'$ch"
      output+="$hex"
    fi
  done
  printf '%s' "$output"
}

__termite_precmd() {
  local exit_code=$?
  if (( __termite_in_cmd )); then
    builtin printf '\033]133;D;%d\007' "$exit_code"
    __termite_in_cmd=0
  fi
  local encoded_pwd="$(__termite_urlencode "$PWD")"
  builtin printf '\033]7;file://%s%s\007' "${HOST:-localhost}" "$encoded_pwd"
  builtin printf '\033]133;A\007'
}

__termite_preexec() {
  local cmd="$1"
  cmd="${cmd//\\/\\\\}"
  cmd="${cmd//$'\n'/\\n}"
  cmd="${cmd//$'\r'/\\r}"
  cmd="${cmd//$'\x07'/}"
  builtin printf '\033]633;E;%s\007' "$cmd"
  builtin printf '\033]133;C\007'
  __termite_in_cmd=1
}

if typeset -f add-zsh-hook >/dev/null 2>&1; then
  add-zsh-hook precmd __termite_precmd
  add-zsh-hook preexec __termite_preexec
fi
"#;

pub fn default_shell() -> String {
    if let Ok(shell) = std::env::var("SHELL") {
        let trimmed = shell.trim();
        if !trimmed.is_empty() && Path::new(trimmed).exists() {
            return trimmed.to_string();
        }
    }
    #[cfg(target_os = "macos")]
    {
        "/bin/zsh".to_string()
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        "/bin/sh".to_string()
    }
    #[cfg(windows)]
    {
        "powershell.exe".to_string()
    }
}

pub fn default_cwd() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("/"))
}

fn ensure_zsh_integration_dir() -> Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!("termite-zsh-{}", std::process::id()));
    fs::create_dir_all(&dir)?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    }

    fs::write(dir.join(".zshenv"), ZSHENV_SCRIPT)?;
    fs::write(dir.join(".zprofile"), ZPROFILE_SCRIPT)?;
    fs::write(dir.join(".zshrc"), ZSHRC_SCRIPT)?;
    fs::write(dir.join(".zlogin"), ZLOGIN_SCRIPT)?;
    Ok(dir)
}

pub fn configure_command(cwd: Option<&Path>) -> (CommandBuilder, String) {
    let shell = default_shell();
    let is_zsh = Path::new(&shell)
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n == "zsh");

    let is_login_posix = Path::new(&shell)
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| matches!(n, "zsh" | "bash" | "fish"));

    let mut cmd = CommandBuilder::new(&shell);
    if is_login_posix {
        cmd.arg("-l");
    }

    let start_dir = cwd
        .filter(|p| p.is_dir())
        .map(Path::to_path_buf)
        .unwrap_or_else(default_cwd);
    cmd.cwd(&start_dir);

    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    cmd.env("TERM_PROGRAM", "Termite");
    cmd.env("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION"));

    // Finder-launched macOS .app bundles start without LANG/LC_CTYPE; ensure UTF-8.
    let has_locale = ["LANG", "LC_ALL", "LC_CTYPE"]
        .iter()
        .any(|k| std::env::var(k).is_ok_and(|v| !v.is_empty()));
    if !has_locale {
        cmd.env("LANG", "en_US.UTF-8");
    }

    if is_zsh {
        if let Ok(zdotdir) = ensure_zsh_integration_dir() {
            let (orig_zdotdir, was_set) = match std::env::var("ZDOTDIR") {
                Ok(val) if !val.is_empty() => (val, "1"),
                _ => (
                    std::env::var("HOME").unwrap_or_else(|_| "/".to_string()),
                    "0",
                ),
            };
            cmd.env("TERMITE_ORIG_ZDOTDIR", orig_zdotdir);
            cmd.env("TERMITE_ZDOTDIR_WAS_SET", was_set);
            cmd.env("ZDOTDIR", zdotdir);
        }
    }

    (cmd, shell)
}
