//! Cross-platform shell detection and OSC 133/633/7/9;9 integration bootstrap
//! for zsh, bash, fish, and PowerShell.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::Result;
use portable_pty::CommandBuilder;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellKind {
    Zsh,
    Bash,
    Fish,
    PowerShell,
    Cmd,
    Other,
}

pub fn detect_shell_kind(shell: &str) -> ShellKind {
    let base = shell
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(shell)
        .to_ascii_lowercase();
    let stem = base.strip_suffix(".exe").unwrap_or(&base);
    match stem {
        "zsh" => ShellKind::Zsh,
        "bash" => ShellKind::Bash,
        "fish" => ShellKind::Fish,
        "pwsh" | "powershell" => ShellKind::PowerShell,
        "cmd" => ShellKind::Cmd,
        _ => ShellKind::Other,
    }
}

const ZSHENV_SCRIPT: &str = r#"
export TERMITE_INTEGRATION_ZDOTDIR="$ZDOTDIR"
if [[ -n "$TERMITE_ORIG_ZDOTDIR" && -f "$TERMITE_ORIG_ZDOTDIR/.zshenv" ]]; then
  source "$TERMITE_ORIG_ZDOTDIR/.zshenv"
fi
if [[ -n "$TERMITE_INTEGRATION_ZDOTDIR" && "$ZDOTDIR" != "$TERMITE_INTEGRATION_ZDOTDIR" ]]; then
  export TERMITE_ORIG_ZDOTDIR="$ZDOTDIR"
  export TERMITE_ZDOTDIR_WAS_SET="1"
  export ZDOTDIR="$TERMITE_INTEGRATION_ZDOTDIR"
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

unset TERMITE_INTEGRATION_ZDOTDIR TERMITE_ORIG_ZDOTDIR TERMITE_ZDOTDIR_WAS_SET

# Termite shell integration (OSC 133 / 633 / 7)
autoload -Uz add-zsh-hook 2>/dev/null || true

__termite_in_cmd=0

__termite_urlencode() {
  emulate -L zsh
  setopt extended_glob
  local LC_ALL=C
  local input="$1"
  local output=""
  local i ch hex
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

// Compatible with both Bash 3.2 (macOS) and Bash 5.x (Linux).
const BASHRC_SCRIPT: &str = r#"
if [ "${TERMITE_BASH_LOGIN:-}" = "1" ]; then
  unset TERMITE_BASH_LOGIN
  if [ -f /etc/profile ]; then
    . /etc/profile
  fi
  if [ -f "$HOME/.bash_profile" ]; then
    . "$HOME/.bash_profile"
  elif [ -f "$HOME/.bash_login" ]; then
    . "$HOME/.bash_login"
  elif [ -f "$HOME/.profile" ]; then
    . "$HOME/.profile"
  fi
fi

if [ -f "$HOME/.bashrc" ]; then
  . "$HOME/.bashrc"
fi

if [ -z "${__TERMITE_SHELL_INTEGRATION:-}" ]; then
  __TERMITE_SHELL_INTEGRATION=1
  __termite_in_cmd=0
  __termite_at_prompt=0
  __termite_last_hist_num="$(HISTTIMEFORMAT="" builtin history 1 2>/dev/null | sed 's/^[[:space:]]*\([0-9]*\).*/\1/')"
  __termite_orig_debug_trap="$(trap -p DEBUG 2>/dev/null | sed -e "s/^trap -- '\\(.*\\)' DEBUG$/\\1/" -e "s/'\\\\''/'/g")"

  __termite_urlencode() {
    local LC_ALL=C
    local input="$1"
    local output=""
    local i ch hex
    for (( i = 0; i < ${#input}; i++ )); do
      ch="${input:i:1}"
      case "$ch" in
        [a-zA-Z0-9._~/-]) output+="$ch" ;;
        *)
          printf -v hex '%%%02X' "'$ch"
          output+="$hex"
          ;;
      esac
    done
    printf '%s' "$output"
  }

  __termite_preexec() {
    if [ "${__termite_at_prompt:-0}" != "1" ]; then
      if [ -n "${__termite_orig_debug_trap:-}" ]; then
        eval "$__termite_orig_debug_trap"
      fi
      return
    fi
    case "${BASH_COMMAND:-}" in
      __termite_precmd_start*|__termite_precmd_end*) return ;;
    esac
    __termite_at_prompt=0
    local hist_line=""
    local hist_num=""
    local cmd=""
    hist_line="$(HISTTIMEFORMAT="" builtin history 1 2>/dev/null)"
    hist_num="$(printf '%s' "$hist_line" | sed 's/^[[:space:]]*\([0-9]*\).*/\1/')"
    if [ -n "$hist_num" ] && [ "$hist_num" != "${__termite_last_hist_num:-}" ]; then
      __termite_last_hist_num="$hist_num"
      cmd="$(printf '%s' "$hist_line" | sed 's/^[[:space:]]*[0-9]*[[:space:]]*//')"
    else
      cmd="${BASH_COMMAND:-}"
    fi
    cmd="${cmd//\\/\\\\}"
    cmd="${cmd//$'\n'/\\n}"
    cmd="${cmd//$'\r'/\\r}"
    cmd="${cmd//$'\007'/}"
    builtin printf '\033]633;E;%s\007' "$cmd"
    builtin printf '\033]133;C\007'
    __termite_in_cmd=1
    if [ -n "${__termite_orig_debug_trap:-}" ]; then
      eval "$__termite_orig_debug_trap"
    fi
  }

  __termite_precmd_start() {
    local exit_code=$?
    __termite_at_prompt=0
    if [ "${__termite_in_cmd:-0}" = "1" ]; then
      builtin printf '\033]133;D;%d\007' "$exit_code"
      __termite_in_cmd=0
    fi
    return "$exit_code"
  }

  __termite_precmd_end() {
    local exit_code=$?
    local encoded_pwd
    encoded_pwd="$(__termite_urlencode "$PWD")"
    builtin printf '\033]7;file://%s%s\007' "${HOSTNAME:-localhost}" "$encoded_pwd"
    builtin printf '\033]133;A\007'
    __termite_at_prompt=1
    return "$exit_code"
  }

  trap '__termite_preexec' DEBUG

  if declare -p PROMPT_COMMAND 2>/dev/null | grep -q '^declare -a'; then
    PROMPT_COMMAND=(__termite_precmd_start "${PROMPT_COMMAND[@]}" __termite_precmd_end)
  elif [ -n "${PROMPT_COMMAND:-}" ]; then
    PROMPT_COMMAND="__termite_precmd_start; ${PROMPT_COMMAND%;}; __termite_precmd_end"
  else
    PROMPT_COMMAND="__termite_precmd_start; __termite_precmd_end"
  fi
fi
"#;

const FISH_SCRIPT: &str = r#"
if set -q __termite_shell_integration
    exit 0
end
set -g __termite_shell_integration 1

function __termite_urlencode --argument-names input
    set -l encoded (string escape --style=url -- "$input" 2>/dev/null)
    if test $status -eq 0
        string replace -a '%2F' '/' -- "$encoded" | string replace -a '%2f' '/'
        return
    end
    string replace -a '%' '%25' -- "$input" | string replace -a ' ' '%20'
end

function __termite_emit_cwd
    set -l encoded (__termite_urlencode "$PWD")
    set -l host (hostname 2>/dev/null; or echo localhost)
    printf '\033]7;file://%s%s\007' "$host" "$encoded"
end

function __termite_prompt --on-event fish_prompt
    __termite_emit_cwd
    printf '\033]133;A\007'
end

function __termite_preexec --on-event fish_preexec
    set -l lines (string replace -a '\\' '\\\\' -- $argv)
    set lines (string replace -a \r '\r' -- $lines)
    set lines (string replace -a \x07 '' -- $lines)
    set -l cmd (string join -- '\n' $lines)
    printf '\033]633;E;%s\007' "$cmd"
    printf '\033]133;C\007'
end

function __termite_postexec --on-event fish_postexec
    printf '\033]133;D;%d\007' $status
end
"#;

// Uses [char]0x1b and [char]0x07 (not `e/`a) for Windows PowerShell 5.1 compatibility.
const POWERSHELL_SCRIPT: &str = r#"
try {
    $utf8 = New-Object System.Text.UTF8Encoding $false
    [Console]::InputEncoding = $utf8
    [Console]::OutputEncoding = $utf8
} catch {}

if (-not $Global:__TermiteShellIntegration) {
    $Global:__TermiteShellIntegration = $true
    $Global:__TermiteInCmd = $false
    $Global:__TermiteEsc = [char]0x1b
    $Global:__TermiteBel = [char]0x07
    $Global:__TermiteOrigReadLine = $null

    function Global:__Termite-EncodePath([string]$Path) {
        $normalized = $Path -replace '\\', '/'
        if (-not $normalized.StartsWith('/')) {
            $normalized = '/' + $normalized
        }
        $segments = $normalized.Split('/')
        $encoded = for ($i = 0; $i -lt $segments.Length; $i++) {
            $seg = $segments[$i]
            if ($seg -match '^[A-Za-z]:$') {
                $seg
            } else {
                [Uri]::EscapeDataString($seg)
            }
        }
        return ($encoded -join '/')
    }

    function Global:__Termite-EscapeCmd([string]$Cmd) {
        $Cmd = $Cmd -replace '\\', '\\'
        $Cmd = $Cmd -replace "`r", '\r'
        $Cmd = $Cmd -replace "`n", '\n'
        $Cmd = $Cmd -replace $Global:__TermiteBel, ''
        return $Cmd
    }

    function Global:__Termite-InstallReadLineHook {
        if ($Global:__TermiteReadLineHooked) { return }
        if (Get-Command PSConsoleHostReadLine -ErrorAction SilentlyContinue) {
            $Global:__TermiteOrigReadLine = (Get-Command PSConsoleHostReadLine).ScriptBlock
            $Global:__TermiteReadLineHooked = $true
            function Global:PSConsoleHostReadLine {
                $line = & $Global:__TermiteOrigReadLine
                if ($null -ne $line -and $line.Length -gt 0) {
                    $esc = $Global:__TermiteEsc
                    $bel = $Global:__TermiteBel
                    $escaped = __Termite-EscapeCmd $line
                    [Console]::Write("${esc}]633;E;${escaped}${bel}${esc}]133;C${bel}")
                    $Global:__TermiteInCmd = $true
                }
                return $line
            }
        }
    }

    Import-Module PSReadLine -ErrorAction SilentlyContinue
    __Termite-InstallReadLineHook

    if (Test-Path Function:\Global:prompt) {
        $Global:__TermiteOrigPrompt = (Get-Command Function:\Global:prompt).ScriptBlock
    } else {
        $Global:__TermiteOrigPrompt = { "PS $($executionContext.SessionState.Path.CurrentLocation)$('>' * ($nestedPromptLevel + 1)) " }
    }

    function Global:prompt {
        $lastSuccess = $?
        $origExit = $global:LASTEXITCODE
        $esc = $Global:__TermiteEsc
        $bel = $Global:__TermiteBel

        if ($Global:__TermiteInCmd) {
            $exitCode = if ($lastSuccess) {
                0
            } elseif ($null -ne $origExit -and $origExit -ne 0) {
                $origExit
            } else {
                1
            }
            [Console]::Write("${esc}]133;D;${exitCode}${bel}")
            $Global:__TermiteInCmd = $false
        }

        __Termite-InstallReadLineHook

        $loc = $executionContext.SessionState.Path.CurrentLocation
        if ($loc.Provider.Name -eq 'FileSystem') {
            $providerPath = $loc.ProviderPath
            $encoded = __Termite-EncodePath $providerPath
            $hostName = if ($env:COMPUTERNAME) { $env:COMPUTERNAME } elseif ($env:HOSTNAME) { $env:HOSTNAME } else { 'localhost' }
            [Console]::Write("${esc}]7;file://${hostName}${encoded}${bel}")
            [Console]::Write("${esc}]9;9;${providerPath}${bel}")
        }

        [Console]::Write("${esc}]133;A${bel}")
        $result = & $Global:__TermiteOrigPrompt
        $global:LASTEXITCODE = $origExit
        return "${result}${esc}]133;B${bel}"
    }
}
"#;

fn find_in_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

pub fn default_shell() -> String {
    if let Ok(override_shell) = std::env::var("TERMITE_SHELL") {
        let trimmed = override_shell.trim();
        if !trimmed.is_empty() {
            if Path::new(trimmed).exists() {
                return trimmed.to_string();
            }
            if let Some(found) = find_in_path(trimmed) {
                return found.to_string_lossy().into_owned();
            }
        }
    }

    #[cfg(unix)]
    {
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
        #[cfg(not(target_os = "macos"))]
        {
            for candidate in [
                "/bin/bash",
                "/usr/bin/bash",
                "/bin/zsh",
                "/usr/bin/zsh",
                "/bin/sh",
            ] {
                if Path::new(candidate).exists() {
                    return candidate.to_string();
                }
            }
            "/bin/sh".to_string()
        }
    }

    #[cfg(windows)]
    {
        if let Some(pwsh) = find_in_path("pwsh.exe") {
            return pwsh.to_string_lossy().into_owned();
        }
        if let Some(program_files) = std::env::var_os("ProgramFiles") {
            let candidate = PathBuf::from(program_files)
                .join("PowerShell")
                .join("7")
                .join("pwsh.exe");
            if candidate.is_file() {
                return candidate.to_string_lossy().into_owned();
            }
        }
        if let Some(ps) = find_in_path("powershell.exe") {
            return ps.to_string_lossy().into_owned();
        }
        if let Some(sys_root) = std::env::var_os("SystemRoot") {
            let candidate = PathBuf::from(sys_root)
                .join("System32")
                .join("WindowsPowerShell")
                .join("v1.0")
                .join("powershell.exe");
            if candidate.is_file() {
                return candidate.to_string_lossy().into_owned();
            }
        }
        if let Ok(comspec) = std::env::var("COMSPEC") {
            let trimmed = comspec.trim();
            if !trimmed.is_empty() && Path::new(trimmed).exists() {
                return trimmed.to_string();
            }
        }
        "powershell.exe".to_string()
    }
}

pub fn default_cwd() -> PathBuf {
    crate::platform::home_dir()
        .filter(|p| p.is_dir())
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| {
            if cfg!(windows) {
                PathBuf::from(r"C:\")
            } else {
                PathBuf::from("/")
            }
        })
}

static TMP_WRITE_SEQ: AtomicU64 = AtomicU64::new(0);

fn ensure_integration_dir(shell_dir: &str) -> Result<PathBuf> {
    let root = if let Some(cfg) = crate::platform::config_dir() {
        cfg.join("shell-integration")
    } else {
        std::env::temp_dir().join(format!("termite-shell-integration-{}", std::process::id()))
    };
    let dir = root.join(shell_dir);
    fs::create_dir_all(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&root, fs::Permissions::from_mode(0o700));
        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    }
    Ok(dir)
}

fn write_script_if_changed(path: &Path, content: &str) -> Result<()> {
    if let Ok(existing) = fs::read_to_string(path)
        && existing == content
    {
        return Ok(());
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("script");
    let seq = TMP_WRITE_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".{name}.{}.{seq}.tmp", std::process::id()));
    fs::write(&tmp_path, content)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600));
    }
    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err.into());
    }
    Ok(())
}

fn ensure_zsh_integration_dir() -> Result<PathBuf> {
    let dir = ensure_integration_dir("zsh")?;
    write_script_if_changed(&dir.join(".zshenv"), ZSHENV_SCRIPT)?;
    write_script_if_changed(&dir.join(".zprofile"), ZPROFILE_SCRIPT)?;
    write_script_if_changed(&dir.join(".zshrc"), ZSHRC_SCRIPT)?;
    write_script_if_changed(&dir.join(".zlogin"), ZLOGIN_SCRIPT)?;
    Ok(dir)
}

fn ensure_bash_integration_file() -> Result<PathBuf> {
    let dir = ensure_integration_dir("bash")?;
    let path = dir.join("termite.bashrc");
    write_script_if_changed(&path, BASHRC_SCRIPT)?;
    Ok(path)
}

fn ensure_fish_integration_file() -> Result<PathBuf> {
    let dir = ensure_integration_dir("fish")?;
    let path = dir.join("termite.fish");
    write_script_if_changed(&path, FISH_SCRIPT)?;
    Ok(path)
}

fn ensure_powershell_integration_file() -> Result<PathBuf> {
    let dir = ensure_integration_dir("pwsh")?;
    let path = dir.join("termite.ps1");
    write_script_if_changed(&path, POWERSHELL_SCRIPT)?;
    Ok(path)
}

#[allow(dead_code)]
pub fn configure_command(cwd: Option<&Path>) -> (CommandBuilder, String) {
    configure_command_for_shell(cwd, None)
}

pub fn configure_command_for_shell(
    cwd: Option<&Path>,
    shell_override: Option<&str>,
) -> (CommandBuilder, String) {
    let shell = shell_override
        .map(str::to_string)
        .unwrap_or_else(default_shell);
    let kind = detect_shell_kind(&shell);

    let mut cmd = CommandBuilder::new(&shell);
    let start_dir = cwd
        .filter(|p| p.is_dir())
        .map(Path::to_path_buf)
        .unwrap_or_else(default_cwd);
    cmd.cwd(&start_dir);

    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    cmd.env("TERM_PROGRAM", "Termite");
    cmd.env("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION"));

    // Finder-launched macOS .app bundles and some desktop launchers start without LANG/LC_CTYPE.
    #[cfg(unix)]
    {
        let has_locale = ["LANG", "LC_ALL", "LC_CTYPE"]
            .iter()
            .any(|k| std::env::var(k).is_ok_and(|v| !v.is_empty()));
        if !has_locale {
            cmd.env("LANG", "en_US.UTF-8");
        }
    }

    match kind {
        ShellKind::Zsh => {
            cmd.arg("-l");
            if let Ok(zdotdir) = ensure_zsh_integration_dir() {
                let (orig_zdotdir, was_set) = match std::env::var("ZDOTDIR") {
                    Ok(val) if !val.is_empty() => (val, "1"),
                    _ => (
                        crate::platform::home_dir()
                            .map(|p| p.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "/".to_string()),
                        "0",
                    ),
                };
                cmd.env("TERMITE_ORIG_ZDOTDIR", orig_zdotdir);
                cmd.env("TERMITE_ZDOTDIR_WAS_SET", was_set);
                cmd.env("ZDOTDIR", zdotdir);
            }
        }
        ShellKind::Bash => {
            if let Ok(rcfile) = ensure_bash_integration_file() {
                cmd.arg("--rcfile");
                cmd.arg(rcfile);
                cmd.arg("-i");
                cmd.env("TERMITE_BASH_LOGIN", "1");
            } else {
                cmd.arg("-l");
            }
        }
        ShellKind::Fish => {
            cmd.arg("-l");
            if let Ok(script) = ensure_fish_integration_file() {
                let escaped = crate::platform::escape_posix_arg(&script.to_string_lossy());
                cmd.arg("-C");
                cmd.arg(format!("source {escaped}"));
            }
        }
        ShellKind::PowerShell => {
            cmd.arg("-NoLogo");
            cmd.arg("-NoExit");
            #[cfg(windows)]
            {
                cmd.arg("-ExecutionPolicy");
                cmd.arg("Bypass");
            }
            if let Ok(script) = ensure_powershell_integration_file() {
                cmd.arg("-File");
                cmd.arg(script);
            }
        }
        ShellKind::Cmd | ShellKind::Other => {}
    }

    (cmd, shell)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_shell_kinds_across_platforms() {
        assert_eq!(detect_shell_kind("/bin/zsh"), ShellKind::Zsh);
        assert_eq!(detect_shell_kind("/usr/bin/bash"), ShellKind::Bash);
        assert_eq!(detect_shell_kind("/opt/homebrew/bin/fish"), ShellKind::Fish);
        assert_eq!(
            detect_shell_kind(r"C:\Program Files\PowerShell\7\pwsh.exe"),
            ShellKind::PowerShell
        );
        assert_eq!(
            detect_shell_kind(r"C:\Windows\System32\WindowsPowerShell\v1.0\PowerShell.EXE"),
            ShellKind::PowerShell
        );
        assert_eq!(detect_shell_kind("pwsh"), ShellKind::PowerShell);
        assert_eq!(
            detect_shell_kind(r"C:\Windows\System32\cmd.exe"),
            ShellKind::Cmd
        );
        assert_eq!(detect_shell_kind("/bin/sh"), ShellKind::Other);
    }
}
