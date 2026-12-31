//! Context-aware command autocomplete and inline ghost suggestions.
//!
//! Reads project metadata (`package.json`, `Makefile`, `.git/refs/heads`) lazily
//! when CWD changes so per-keystroke suggestions stay instant with zero subprocess spawns.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompletionKind {
    Script,
    Flag,
    Subcommand,
    Branch,
    Path,
    History,
}

impl CompletionKind {
    pub fn label(self) -> &'static str {
        match self {
            CompletionKind::Script => "script",
            CompletionKind::Flag => "flag",
            CompletionKind::Subcommand => "cmd",
            CompletionKind::Branch => "branch",
            CompletionKind::Path => "path",
            CompletionKind::History => "history",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionItem {
    pub label: String,
    pub description: String,
    pub full_command: String,
    pub cursor_back: usize,
    pub kind: CompletionKind,
}

#[derive(Clone, Debug, Default)]
pub struct DirEntriesCache {
    pub dir: PathBuf,
    pub entries: Vec<(String, bool)>,
}

#[derive(Clone, Debug, Default)]
pub struct ProjectContext {
    pub cwd: String,
    pub npm_scripts: Vec<(String, String)>,
    pub make_targets: Vec<String>,
    pub git_branches: Vec<String>,
}

impl ProjectContext {
    pub fn load(cwd: &str) -> Self {
        let mut ctx = Self {
            cwd: cwd.to_string(),
            npm_scripts: Vec::new(),
            make_targets: Vec::new(),
            git_branches: Vec::new(),
        };
        if cwd.is_empty() {
            return ctx;
        }
        let dir = Path::new(cwd);
        ctx.npm_scripts = load_package_scripts(dir);
        ctx.make_targets = load_makefile_targets(dir);
        ctx.git_branches = load_git_branches(dir);
        ctx
    }
}

fn load_package_scripts(dir: &Path) -> Vec<(String, String)> {
    let path = dir.join("package.json");
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<Value>(&raw) else {
        return Vec::new();
    };
    let Some(obj) = value.get("scripts").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut scripts: Vec<(String, String)> = obj
        .iter()
        .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
        .collect();
    scripts.sort_by(|a, b| a.0.cmp(&b.0));
    scripts
}

fn load_makefile_targets(dir: &Path) -> Vec<String> {
    let path = dir.join("Makefile");
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut targets = Vec::new();
    let mut seen = HashSet::new();
    for line in raw.lines() {
        if line.starts_with(['\t', ' ', '#']) {
            continue;
        }
        let Some((lhs, _)) = line.split_once(':') else {
            continue;
        };
        if line.contains(":=") || line.contains("::=") {
            continue;
        }
        let target = lhs.trim();
        if target.is_empty() || target.starts_with('.') || target.contains(['$', '=', ' ', '%']) {
            continue;
        }
        if target
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
            && seen.insert(target.to_string())
        {
            targets.push(target.to_string());
        }
    }
    targets
}

fn load_git_branches(start_dir: &Path) -> Vec<String> {
    let Some(git_dir) = find_git_dir(start_dir) else {
        return Vec::new();
    };
    let mut branches = HashSet::new();

    let heads_dir = git_dir.join("refs").join("heads");
    collect_ref_files(&heads_dir, "", &mut branches);

    if let Ok(packed) = fs::read_to_string(git_dir.join("packed-refs")) {
        for line in packed.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('^') {
                continue;
            }
            if let Some((_, ref_name)) = trimmed.split_once(' ')
                && let Some(branch) = ref_name.strip_prefix("refs/heads/")
            {
                branches.insert(branch.to_string());
            }
        }
    }

    let mut list: Vec<String> = branches.into_iter().collect();
    list.sort();
    list
}

fn find_git_dir(start_dir: &Path) -> Option<PathBuf> {
    let mut dir = start_dir;
    loop {
        let dot_git = dir.join(".git");
        if dot_git.is_dir() {
            return Some(dot_git);
        }
        if dot_git.is_file() {
            let content = fs::read_to_string(&dot_git).ok()?;
            let gitdir = content.trim().strip_prefix("gitdir:")?.trim();
            let resolved = if Path::new(gitdir).is_absolute() {
                PathBuf::from(gitdir)
            } else {
                dir.join(gitdir)
            };
            return Some(resolved);
        }
        dir = dir.parent()?;
    }
}

fn collect_ref_files(dir: &Path, prefix: &str, out: &mut HashSet<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let full = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        if path.is_dir() {
            collect_ref_files(&path, &full, out);
        } else if path.is_file() {
            out.insert(full);
        }
    }
}

fn starts_with_icase(haystack: &str, needle: &str) -> bool {
    strip_prefix_icase(haystack, needle).is_some()
}

fn strip_prefix_icase<'a>(haystack: &'a str, needle: &str) -> Option<&'a str> {
    let mut h_chars = haystack.char_indices();
    let mut n_chars = needle.chars();
    loop {
        match n_chars.next() {
            None => {
                let idx = h_chars.next().map(|(i, _)| i).unwrap_or(haystack.len());
                return Some(&haystack[idx..]);
            }
            Some(nc) => {
                let (_, hc) = h_chars.next()?;
                if !hc.to_lowercase().eq(nc.to_lowercase()) {
                    return None;
                }
            }
        }
    }
}

pub fn ghost_suffix<'a>(input: &str, item: &'a CompletionItem) -> Option<&'a str> {
    let suffix = strip_prefix_icase(&item.full_command, input)?;
    (!suffix.is_empty()).then_some(suffix)
}

struct ShellToken {
    start: usize,
    unescaped: String,
}

fn split_shell_tokens(input: &str) -> (Vec<ShellToken>, bool) {
    let mut tokens = Vec::new();
    let bytes = input.as_bytes();
    let mut i = 0usize;
    let mut ended_with_ws = false;

    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
            ended_with_ws = true;
        }
        if i >= bytes.len() {
            break;
        }
        ended_with_ws = false;
        let start = i;
        let mut unescaped = String::new();
        let mut quote: Option<u8> = None;

        while i < bytes.len() {
            let b = bytes[i];
            match quote {
                Some(b'\'') => {
                    if b == b'\'' {
                        quote = None;
                        i += 1;
                    } else {
                        let ch = input[i..].chars().next().unwrap();
                        unescaped.push(ch);
                        i += ch.len_utf8();
                    }
                }
                Some(b'"') => {
                    if b == b'"' {
                        quote = None;
                        i += 1;
                    } else if b == b'\\' && i + 1 < bytes.len() {
                        let next = input[i + 1..].chars().next().unwrap();
                        unescaped.push(next);
                        i += 1 + next.len_utf8();
                    } else {
                        let ch = input[i..].chars().next().unwrap();
                        unescaped.push(ch);
                        i += ch.len_utf8();
                    }
                }
                _ => {
                    if b.is_ascii_whitespace() {
                        break;
                    }
                    if b == b'\'' || b == b'"' {
                        quote = Some(b);
                        i += 1;
                    } else if b == b'\\' && i + 1 < bytes.len() && !cfg!(windows) {
                        let next = input[i + 1..].chars().next().unwrap();
                        unescaped.push(next);
                        i += 1 + next.len_utf8();
                    } else {
                        let ch = input[i..].chars().next().unwrap();
                        unescaped.push(ch);
                        i += ch.len_utf8();
                    }
                }
            }
        }
        tokens.push(ShellToken { start, unescaped });
    }

    (tokens, ended_with_ws)
}

fn cached_path_commands() -> &'static [String] {
    static CACHE: OnceLock<Vec<String>> = OnceLock::new();
    CACHE.get_or_init(|| {
        let mut seen = HashSet::new();
        for builtin in [
            "cd", "echo", "export", "unset", "alias", "source", "history", "clear", "exit", "pwd",
            "which", "type", "set", "jobs", "fg", "bg", "kill", "pushd", "popd", "env",
        ] {
            seen.insert(builtin.to_string());
        }
        if let Some(path_var) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path_var) {
                if seen.len() >= 4_000 {
                    break;
                }
                let Ok(entries) = fs::read_dir(dir) else {
                    continue;
                };
                for entry in entries.flatten() {
                    if seen.len() >= 4_000 {
                        break;
                    }
                    let path = entry.path();
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let Ok(meta) = fs::metadata(&path) else {
                            continue;
                        };
                        if !meta.is_file() || (meta.permissions().mode() & 0o111 == 0) {
                            continue;
                        }
                        if let Some(name) = entry.file_name().to_str() {
                            seen.insert(name.to_string());
                        }
                    }
                    #[cfg(windows)]
                    {
                        let Ok(meta) = fs::metadata(&path) else {
                            continue;
                        };
                        if !meta.is_file() {
                            continue;
                        }
                        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                            continue;
                        };
                        if matches!(
                            ext.to_ascii_lowercase().as_str(),
                            "exe" | "cmd" | "bat" | "ps1" | "com"
                        ) && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                        {
                            seen.insert(stem.to_string());
                        }
                    }
                }
            }
        }
        let mut list: Vec<String> = seen.into_iter().collect();
        list.sort_by_key(|a| a.to_lowercase());
        list
    })
}

fn is_explicit_path_token(partial: &str) -> bool {
    partial.starts_with("./")
        || partial.starts_with(".\\")
        || partial.starts_with("../")
        || partial.starts_with("..\\")
        || partial.starts_with('/')
        || partial.starts_with("~/")
        || partial.starts_with("~\\")
        || partial.contains('/')
        || partial.contains('\\')
}

fn should_complete_path(cmd: &str, sub: &str, arg_pos: usize, partial: &str) -> bool {
    if arg_pos == 0 {
        return is_explicit_path_token(partial);
    }
    matches!(
        cmd,
        "cd" | "ls" | "cat" | "rm" | "mv" | "cp" | "open" | "vim" | "nvim" | "code"
    ) || (cmd == "git" && sub == "add" && arg_pos >= 2)
        || is_explicit_path_token(partial)
}

fn split_dir_and_name_prefix(partial: &str) -> (&str, &str) {
    match partial.rfind(['/', '\\']) {
        Some(idx) => (&partial[..=idx], &partial[idx + 1..]),
        None => ("", partial),
    }
}

fn resolve_target_dir(dir_prefix: &str, cwd: &str) -> Option<PathBuf> {
    if cwd.is_empty() {
        return None;
    }
    if dir_prefix.is_empty() {
        Some(PathBuf::from(cwd))
    } else if let Some(rest) = dir_prefix
        .strip_prefix("~/")
        .or_else(|| dir_prefix.strip_prefix("~\\"))
    {
        let home = crate::platform::home_dir()?;
        if rest.is_empty() {
            Some(home)
        } else {
            Some(home.join(rest))
        }
    } else if Path::new(dir_prefix).is_absolute() {
        Some(PathBuf::from(dir_prefix))
    } else {
        Some(PathBuf::from(cwd).join(dir_prefix))
    }
}

pub fn path_completion_target_dir(input: &str, cwd: &str) -> Option<PathBuf> {
    if input.is_empty() || input.contains('\n') || cwd.is_empty() {
        return None;
    }
    let (tokens, ends_with_space) = split_shell_tokens(input);
    if tokens.is_empty() {
        return None;
    }
    let partial = if ends_with_space {
        ""
    } else {
        tokens.last().unwrap().unescaped.as_str()
    };
    let cmd = tokens[0].unescaped.as_str();
    let arg_pos = if ends_with_space {
        tokens.len()
    } else {
        tokens.len() - 1
    };
    let sub = if tokens.len() >= 2 {
        tokens[1].unescaped.as_str()
    } else {
        ""
    };
    if !should_complete_path(cmd, sub, arg_pos, partial) {
        return None;
    }
    let (dir_prefix, _) = split_dir_and_name_prefix(partial);
    resolve_target_dir(dir_prefix, cwd)
}

pub fn read_dir_entries_for_completion(dir: &Path) -> Vec<(String, bool)> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten().take(1_000) {
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_dir = entry.path().is_dir();
        out.push((name, is_dir));
    }
    out
}

#[cfg(test)]
pub fn suggest(
    input: &str,
    ctx: &ProjectContext,
    history: &[String],
    max_items: usize,
) -> Vec<CompletionItem> {
    suggest_with_dir_cache(input, ctx, history, max_items, None)
}

pub fn suggest_with_dir_cache(
    input: &str,
    ctx: &ProjectContext,
    history: &[String],
    max_items: usize,
    dir_cache: Option<&DirEntriesCache>,
) -> Vec<CompletionItem> {
    if input.is_empty() || input.contains('\n') || max_items == 0 {
        return Vec::new();
    }

    let trimmed_start = input.trim_start();
    if trimmed_start.is_empty() {
        return Vec::new();
    }
    let leading_ws = &input[..input.len() - trimmed_start.len()];
    let (tokens, ends_with_space) = split_shell_tokens(input);
    if tokens.is_empty() {
        return Vec::new();
    }

    let (base_prefix, partial) = if ends_with_space {
        (input.to_string(), "")
    } else {
        let last = tokens.last().unwrap();
        (input[..last.start].to_string(), last.unescaped.as_str())
    };

    let mut contextual: Vec<CompletionItem> = Vec::new();
    let cmd = tokens[0].unescaped.as_str();
    let arg_pos = if ends_with_space {
        tokens.len()
    } else {
        tokens.len() - 1
    };

    if arg_pos == 0 {
        // Offer history matches first, then ./script paths and $PATH executables.
        push_history_matches(input, history, max_items, &mut contextual);
        if is_explicit_path_token(partial) {
            suggest_paths(&base_prefix, partial, &ctx.cwd, false, dir_cache, &mut contextual);
        }
        if !partial.is_empty() {
            for name in cached_path_commands() {
                if starts_with_icase(name, partial) {
                    contextual.push(CompletionItem {
                        label: name.clone(),
                        description: "command".to_string(),
                        full_command: format!("{base_prefix}{name}"),
                        cursor_back: 0,
                        kind: CompletionKind::Subcommand,
                    });
                    if contextual.len() >= max_items * 2 {
                        break;
                    }
                }
            }
        }
        let mut seen = HashSet::new();
        let mut out = Vec::with_capacity(max_items);
        for item in contextual {
            if item.full_command == input {
                continue;
            }
            if seen.insert(item.full_command.clone()) {
                out.push(item);
                if out.len() >= max_items {
                    break;
                }
            }
        }
        return out;
    }

    let sub = if tokens.len() >= 2 {
        tokens[1].unescaped.as_str()
    } else {
        ""
    };

    match cmd {
        "npm" => suggest_npm(
            &base_prefix,
            arg_pos,
            sub,
            partial,
            ctx,
            &mut contextual,
        ),
        "pnpm" | "yarn" | "bun" => suggest_js_pm(
            cmd,
            &base_prefix,
            arg_pos,
            sub,
            partial,
            ctx,
            &mut contextual,
        ),
        "git" => suggest_git(
            &base_prefix,
            arg_pos,
            sub,
            partial,
            ctx,
            &mut contextual,
        ),
        "cargo" if arg_pos == 1 => {
            push_specs(
                &base_prefix,
                partial,
                &[
                    ("run", "Compile and run binary", 0, CompletionKind::Subcommand),
                    ("run --release", "Run optimized release build", 0, CompletionKind::Subcommand),
                    ("build", "Compile package", 0, CompletionKind::Subcommand),
                    ("build --release", "Compile optimized release", 0, CompletionKind::Subcommand),
                    ("test", "Run unit & integration tests", 0, CompletionKind::Subcommand),
                    ("check", "Type-check without linking", 0, CompletionKind::Subcommand),
                    ("clippy", "Run lint checks", 0, CompletionKind::Subcommand),
                    ("fmt", "Format Rust source files", 0, CompletionKind::Subcommand),
                    ("add", "Add a crate dependency", 0, CompletionKind::Subcommand),
                    ("clean", "Remove target directory", 0, CompletionKind::Subcommand),
                    ("doc --open", "Build and open docs", 0, CompletionKind::Subcommand),
                    ("update", "Update dependencies in lockfile", 0, CompletionKind::Subcommand),
                ],
                &mut contextual,
            );
        }
        "make" if arg_pos == 1 => {
            for target in &ctx.make_targets {
                if starts_with_icase(target, partial) {
                    contextual.push(CompletionItem {
                        label: target.clone(),
                        description: "Makefile target".to_string(),
                        full_command: format!("{base_prefix}{target}"),
                        cursor_back: 0,
                        kind: CompletionKind::Script,
                    });
                }
            }
        }
        "docker" if arg_pos == 1 => {
            push_specs(
                &base_prefix,
                partial,
                &[
                    ("ps", "List running containers", 0, CompletionKind::Subcommand),
                    ("ps -a", "List all containers", 0, CompletionKind::Subcommand),
                    ("compose up -d", "Start services detached", 0, CompletionKind::Subcommand),
                    ("compose down", "Stop and remove services", 0, CompletionKind::Subcommand),
                    ("compose logs -f", "Follow compose logs", 0, CompletionKind::Subcommand),
                    ("build -t", "Build image with tag", 0, CompletionKind::Subcommand),
                    ("run --rm -it", "Run ephemeral interactive container", 0, CompletionKind::Subcommand),
                    ("exec -it", "Exec shell in container", 0, CompletionKind::Subcommand),
                    ("logs -f", "Follow container logs", 0, CompletionKind::Subcommand),
                    ("images", "List local images", 0, CompletionKind::Subcommand),
                    ("system prune", "Clean unused Docker data", 0, CompletionKind::Subcommand),
                ],
                &mut contextual,
            );
        }
        "brew" if arg_pos == 1 => {
            push_specs(
                &base_prefix,
                partial,
                &[
                    ("install", "Install formula or cask", 0, CompletionKind::Subcommand),
                    ("uninstall", "Remove formula or cask", 0, CompletionKind::Subcommand),
                    ("update", "Fetch newest Homebrew", 0, CompletionKind::Subcommand),
                    ("upgrade", "Upgrade outdated packages", 0, CompletionKind::Subcommand),
                    ("search", "Search formulae & casks", 0, CompletionKind::Subcommand),
                    ("info", "Show package details", 0, CompletionKind::Subcommand),
                    ("list", "List installed packages", 0, CompletionKind::Subcommand),
                    ("services list", "List background services", 0, CompletionKind::Subcommand),
                    ("doctor", "Check system health", 0, CompletionKind::Subcommand),
                ],
                &mut contextual,
            );
        }
        "gh" if arg_pos == 1 => {
            push_specs(
                &base_prefix,
                partial,
                &[
                    ("pr list", "List pull requests", 0, CompletionKind::Subcommand),
                    ("pr create", "Create pull request", 0, CompletionKind::Subcommand),
                    ("pr checkout", "Check out pull request", 0, CompletionKind::Subcommand),
                    ("pr view", "View pull request details", 0, CompletionKind::Subcommand),
                    ("pr status", "Show PR status", 0, CompletionKind::Subcommand),
                    ("issue list", "List issues", 0, CompletionKind::Subcommand),
                    ("repo view", "View repository info", 0, CompletionKind::Subcommand),
                ],
                &mut contextual,
            );
        }
        "uv" if arg_pos == 1 => {
            push_specs(
                &base_prefix,
                partial,
                &[
                    ("run", "Run command in venv", 0, CompletionKind::Subcommand),
                    ("sync", "Sync project environment", 0, CompletionKind::Subcommand),
                    ("add", "Add dependency", 0, CompletionKind::Subcommand),
                    ("venv", "Create virtual environment", 0, CompletionKind::Subcommand),
                    ("pip install", "Install Python packages", 0, CompletionKind::Subcommand),
                ],
                &mut contextual,
            );
        }
        "python3" if arg_pos == 1 => {
            push_specs(
                &base_prefix,
                partial,
                &[
                    ("-m venv .venv", "Create virtual env", 0, CompletionKind::Flag),
                    ("-m http.server", "Start local HTTP server", 0, CompletionKind::Flag),
                    ("-c \"\"", "Run inline Python", 1, CompletionKind::Flag),
                ],
                &mut contextual,
            );
        }
        _ => {}
    }

    // Path completions for common file/dir commands or explicit path tokens.
    let wants_path = should_complete_path(cmd, sub, arg_pos, partial);

    if wants_path {
        let dirs_only = cmd == "cd";
        suggest_paths(&base_prefix, partial, &ctx.cwd, dirs_only, dir_cache, &mut contextual);
    }

    // History prefix matches (up to 3).
    let mut hist_items = Vec::new();
    push_history_matches(trimmed_start, history, 3, &mut hist_items);
    for mut item in hist_items {
        if !leading_ws.is_empty() {
            item.full_command = format!("{leading_ws}{}", item.full_command);
        }
        contextual.push(item);
    }

    // Deduplicate while preserving order, then cap to max_items.
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(max_items);
    for item in contextual {
        if item.full_command == input {
            continue;
        }
        if seen.insert(item.full_command.clone()) {
            out.push(item);
            if out.len() >= max_items {
                break;
            }
        }
    }
    out
}

fn suggest_npm(
    base_prefix: &str,
    arg_pos: usize,
    sub: &str,
    partial: &str,
    ctx: &ProjectContext,
    out: &mut Vec<CompletionItem>,
) {
    if arg_pos == 1 {
        for (name, script_cmd) in &ctx.npm_scripts {
            let candidate = format!("run {name}");
            if starts_with_icase(&candidate, partial) || starts_with_icase(name, partial) {
                out.push(CompletionItem {
                    label: candidate.clone(),
                    description: script_cmd.clone(),
                    full_command: format!("{base_prefix}{candidate}"),
                    cursor_back: 0,
                    kind: CompletionKind::Script,
                });
            }
        }
        push_specs(
            base_prefix,
            partial,
            &[
                ("run", "Run package.json script", 0, CompletionKind::Subcommand),
                ("install", "Install dependencies", 0, CompletionKind::Subcommand),
                ("install -D", "Install dev dependency", 0, CompletionKind::Subcommand),
                ("test", "Run test suite", 0, CompletionKind::Subcommand),
                ("ci", "Clean install from lockfile", 0, CompletionKind::Subcommand),
                ("exec", "Run package binary", 0, CompletionKind::Subcommand),
                ("update", "Update packages", 0, CompletionKind::Subcommand),
                ("audit", "Check security advisories", 0, CompletionKind::Subcommand),
                ("outdated", "List outdated packages", 0, CompletionKind::Subcommand),
                ("init -y", "Initialize package.json", 0, CompletionKind::Subcommand),
            ],
            out,
        );
    } else if arg_pos == 2 && sub == "run" {
        for (name, script_cmd) in &ctx.npm_scripts {
            if starts_with_icase(name, partial) {
                out.push(CompletionItem {
                    label: name.clone(),
                    description: script_cmd.clone(),
                    full_command: format!("{base_prefix}{name}"),
                    cursor_back: 0,
                    kind: CompletionKind::Script,
                });
            }
        }
    }
}

fn suggest_js_pm(
    cmd: &str,
    base_prefix: &str,
    arg_pos: usize,
    sub: &str,
    partial: &str,
    ctx: &ProjectContext,
    out: &mut Vec<CompletionItem>,
) {
    if arg_pos == 1 {
        for (name, script_cmd) in &ctx.npm_scripts {
            if starts_with_icase(name, partial) {
                out.push(CompletionItem {
                    label: name.clone(),
                    description: script_cmd.clone(),
                    full_command: format!("{base_prefix}{name}"),
                    cursor_back: 0,
                    kind: CompletionKind::Script,
                });
            }
        }
        if matches!(cmd, "bun" | "pnpm") {
            for (name, script_cmd) in &ctx.npm_scripts {
                let candidate = format!("run {name}");
                if starts_with_icase(&candidate, partial) {
                    out.push(CompletionItem {
                        label: candidate.clone(),
                        description: script_cmd.clone(),
                        full_command: format!("{base_prefix}{candidate}"),
                        cursor_back: 0,
                        kind: CompletionKind::Script,
                    });
                }
            }
        }
        push_specs(
            base_prefix,
            partial,
            &[
                ("install", "Install dependencies", 0, CompletionKind::Subcommand),
                ("add", "Add dependency", 0, CompletionKind::Subcommand),
                ("add -D", "Add dev dependency", 0, CompletionKind::Subcommand),
                ("remove", "Remove dependency", 0, CompletionKind::Subcommand),
                ("dev", "Start dev server", 0, CompletionKind::Subcommand),
                ("build", "Build project", 0, CompletionKind::Subcommand),
                ("test", "Run tests", 0, CompletionKind::Subcommand),
            ],
            out,
        );
    } else if arg_pos == 2 && sub == "run" {
        for (name, script_cmd) in &ctx.npm_scripts {
            if starts_with_icase(name, partial) {
                out.push(CompletionItem {
                    label: name.clone(),
                    description: script_cmd.clone(),
                    full_command: format!("{base_prefix}{name}"),
                    cursor_back: 0,
                    kind: CompletionKind::Script,
                });
            }
        }
    }
}

fn suggest_git(
    base_prefix: &str,
    arg_pos: usize,
    sub: &str,
    partial: &str,
    ctx: &ProjectContext,
    out: &mut Vec<CompletionItem>,
) {
    if arg_pos == 1 {
        push_specs(
            base_prefix,
            partial,
            &[
                ("status", "Show working tree status", 0, CompletionKind::Subcommand),
                ("add", "Stage file changes", 0, CompletionKind::Subcommand),
                ("commit", "Record staged changes", 0, CompletionKind::Subcommand),
                ("push", "Push commits to remote", 0, CompletionKind::Subcommand),
                ("pull", "Fetch and integrate changes", 0, CompletionKind::Subcommand),
                ("switch", "Switch branches", 0, CompletionKind::Subcommand),
                ("checkout", "Switch branches or restore", 0, CompletionKind::Subcommand),
                ("branch", "List or manage branches", 0, CompletionKind::Subcommand),
                ("diff", "Show changes", 0, CompletionKind::Subcommand),
                ("log", "Show commit history", 0, CompletionKind::Subcommand),
                ("stash", "Stash uncommitted changes", 0, CompletionKind::Subcommand),
                ("merge", "Merge branch into current", 0, CompletionKind::Subcommand),
                ("rebase", "Rebase commits", 0, CompletionKind::Subcommand),
                ("fetch", "Download remote refs", 0, CompletionKind::Subcommand),
                ("reset", "Reset HEAD state", 0, CompletionKind::Subcommand),
                ("clone", "Clone a repository", 0, CompletionKind::Subcommand),
                ("show", "Show commit details", 0, CompletionKind::Subcommand),
                ("cherry-pick", "Apply existing commit", 0, CompletionKind::Subcommand),
                ("init", "Initialize repository", 0, CompletionKind::Subcommand),
            ],
            out,
        );
        return;
    }

    match sub {
        "commit" => {
            push_specs_labeled(
                base_prefix,
                partial,
                &[
                    ("-m \"<msg>\"", "-m \"\"", "Commit message", 1, CompletionKind::Flag),
                    ("-am \"<msg>\"", "-am \"\"", "Stage tracked & commit", 1, CompletionKind::Flag),
                    ("--amend", "--amend", "Amend last commit", 0, CompletionKind::Flag),
                    ("--amend --no-edit", "--amend --no-edit", "Amend keeping message", 0, CompletionKind::Flag),
                    ("--no-verify", "--no-verify", "Skip git hooks", 0, CompletionKind::Flag),
                ],
                out,
            );
        }
        "switch" | "checkout" | "merge" | "rebase" => {
            if sub == "switch" {
                push_specs(
                    base_prefix,
                    partial,
                    &[
                        ("-c", "Create and switch branch", 0, CompletionKind::Flag),
                        ("-", "Previous branch", 0, CompletionKind::Flag),
                    ],
                    out,
                );
            } else if sub == "checkout" {
                push_specs(
                    base_prefix,
                    partial,
                    &[
                        ("-b", "Create and checkout branch", 0, CompletionKind::Flag),
                        ("-", "Previous branch", 0, CompletionKind::Flag),
                    ],
                    out,
                );
            }
            for branch in &ctx.git_branches {
                if starts_with_icase(branch, partial) {
                    let escaped = crate::platform::escape_shell_arg(branch);
                    out.push(CompletionItem {
                        label: branch.clone(),
                        description: "local branch".to_string(),
                        full_command: format!("{base_prefix}{escaped}"),
                        cursor_back: 0,
                        kind: CompletionKind::Branch,
                    });
                }
            }
        }
        "add" => {
            push_specs(
                base_prefix,
                partial,
                &[
                    (".", "Stage current directory", 0, CompletionKind::Flag),
                    ("-A", "Stage all changes", 0, CompletionKind::Flag),
                    ("-p", "Interactively stage hunks", 0, CompletionKind::Flag),
                ],
                out,
            );
        }
        "push" => {
            push_specs(
                base_prefix,
                partial,
                &[
                    ("-u origin", "Push and set upstream", 0, CompletionKind::Flag),
                    ("--force-with-lease", "Safer force push", 0, CompletionKind::Flag),
                    ("--tags", "Push all tags", 0, CompletionKind::Flag),
                    ("origin", "Push to origin remote", 0, CompletionKind::Subcommand),
                ],
                out,
            );
        }
        "pull" => {
            push_specs(
                base_prefix,
                partial,
                &[
                    ("--rebase", "Pull with rebase", 0, CompletionKind::Flag),
                    ("origin", "Pull from origin remote", 0, CompletionKind::Subcommand),
                ],
                out,
            );
        }
        "log" => {
            push_specs(
                base_prefix,
                partial,
                &[
                    ("--oneline -n 20", "Compact recent log", 0, CompletionKind::Flag),
                    ("--graph --oneline --all", "Branch graph view", 0, CompletionKind::Flag),
                    ("--stat", "Show changed file stats", 0, CompletionKind::Flag),
                ],
                out,
            );
        }
        "diff" => {
            push_specs(
                base_prefix,
                partial,
                &[
                    ("--staged", "Show staged diff", 0, CompletionKind::Flag),
                    ("--stat", "Show diff summary", 0, CompletionKind::Flag),
                    ("HEAD~1", "Diff vs previous commit", 0, CompletionKind::Subcommand),
                ],
                out,
            );
        }
        "stash" => {
            push_specs_labeled(
                base_prefix,
                partial,
                &[
                    ("push -m \"<msg>\"", "push -m \"\"", "Stash with message", 1, CompletionKind::Subcommand),
                    ("pop", "pop", "Apply and drop latest stash", 0, CompletionKind::Subcommand),
                    ("list", "list", "List stashes", 0, CompletionKind::Subcommand),
                    ("apply", "apply", "Apply stash keeping it", 0, CompletionKind::Subcommand),
                    ("drop", "drop", "Delete stash entry", 0, CompletionKind::Subcommand),
                ],
                out,
            );
        }
        "branch" => {
            push_specs(
                base_prefix,
                partial,
                &[
                    ("-a", "List local & remote branches", 0, CompletionKind::Flag),
                    ("-d", "Delete merged branch", 0, CompletionKind::Flag),
                    ("-D", "Force delete branch", 0, CompletionKind::Flag),
                    ("-m", "Rename branch", 0, CompletionKind::Flag),
                ],
                out,
            );
            for branch in &ctx.git_branches {
                if starts_with_icase(branch, partial) {
                    let escaped = crate::platform::escape_shell_arg(branch);
                    out.push(CompletionItem {
                        label: branch.clone(),
                        description: "local branch".to_string(),
                        full_command: format!("{base_prefix}{escaped}"),
                        cursor_back: 0,
                        kind: CompletionKind::Branch,
                    });
                }
            }
        }
        _ => {}
    }
}

fn suggest_paths(
    base_prefix: &str,
    partial: &str,
    cwd: &str,
    dirs_only: bool,
    dir_cache: Option<&DirEntriesCache>,
    out: &mut Vec<CompletionItem>,
) {
    let (dir_prefix, name_prefix) = split_dir_and_name_prefix(partial);
    let sep = if dir_prefix.contains('\\') { '\\' } else { '/' };
    let Some(target_dir) = resolve_target_dir(dir_prefix, cwd) else {
        return;
    };

    let owned_entries;
    let entries: &[(String, bool)] = match dir_cache {
        Some(cache) if cache.dir == target_dir => &cache.entries,
        Some(_) => return,
        None => {
            owned_entries = read_dir_entries_for_completion(&target_dir);
            &owned_entries
        }
    };

    let show_hidden = name_prefix.starts_with('.');
    let mut dirs = Vec::new();
    let mut files = Vec::new();

    for (name, is_dir) in entries {
        let is_dir = *is_dir;
        if !show_hidden && name.starts_with('.') {
            continue;
        }
        if !starts_with_icase(name, name_prefix) {
            continue;
        }
        if dirs_only && !is_dir {
            continue;
        }
        let raw_path = if is_dir {
            format!("{dir_prefix}{name}{sep}")
        } else {
            format!("{dir_prefix}{name}")
        };
        let escaped = escape_completion_path(&raw_path);
        let display = if is_dir {
            format!("{name}{sep}")
        } else {
            name.clone()
        };
        let full = format!("{base_prefix}{escaped}");
        let item = CompletionItem {
            label: display,
            description: if is_dir { "directory" } else { "file" }.to_string(),
            full_command: full,
            cursor_back: 0,
            kind: CompletionKind::Path,
        };
        if is_dir {
            dirs.push(item);
        } else {
            files.push(item);
        }
    }

    dirs.sort_by_key(|a| a.label.to_lowercase());
    files.sort_by_key(|a| a.label.to_lowercase());
    out.extend(dirs.into_iter().take(6));
    out.extend(files.into_iter().take(4));
}

pub(crate) fn escape_completion_path(path: &str) -> String {
    if let Some(rest) = path.strip_prefix("~/") {
        return format!("~/{}", escape_completion_path_inner(rest));
    }
    if let Some(rest) = path.strip_prefix("~\\") {
        return format!("~\\{}", escape_completion_path_inner(rest));
    }
    escape_completion_path_inner(path)
}

fn escape_completion_path_inner(path: &str) -> String {
    #[cfg(windows)]
    {
        crate::platform::escape_powershell_arg(path)
    }
    #[cfg(not(windows))]
    {
        let is_safe = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'_' | b'-');
        if path.bytes().all(is_safe) {
            return path.to_string();
        }
        if path.bytes().all(|b| is_safe(b) || b == b' ') {
            return path.replace(' ', "\\ ");
        }
        crate::platform::escape_posix_arg(path)
    }
}

fn push_specs(
    base_prefix: &str,
    partial: &str,
    specs: &[(&str, &str, usize, CompletionKind)],
    out: &mut Vec<CompletionItem>,
) {
    for &(text, desc, cursor_back, kind) in specs {
        if starts_with_icase(text, partial) {
            out.push(CompletionItem {
                label: text.to_string(),
                description: desc.to_string(),
                full_command: format!("{base_prefix}{text}"),
                cursor_back,
                kind,
            });
        }
    }
}

fn push_specs_labeled(
    base_prefix: &str,
    partial: &str,
    specs: &[(&str, &str, &str, usize, CompletionKind)],
    out: &mut Vec<CompletionItem>,
) {
    for &(label, insert, desc, cursor_back, kind) in specs {
        if starts_with_icase(insert, partial) {
            out.push(CompletionItem {
                label: label.to_string(),
                description: desc.to_string(),
                full_command: format!("{base_prefix}{insert}"),
                cursor_back,
                kind,
            });
        }
    }
}

fn push_history_matches(
    input: &str,
    history: &[String],
    limit: usize,
    out: &mut Vec<CompletionItem>,
) {
    let mut seen = HashSet::new();
    for entry in history.iter().rev() {
        if entry.len() > input.len()
            && starts_with_icase(entry, input)
            && seen.insert(entry.as_str())
        {
            out.push(CompletionItem {
                label: entry.clone(),
                description: "history".to_string(),
                full_command: entry.clone(),
                cursor_back: 0,
                kind: CompletionKind::History,
            });
            if out.len() >= limit {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mock_ctx() -> ProjectContext {
        ProjectContext {
            cwd: "/tmp/nonexistent-termite-test".to_string(),
            npm_scripts: vec![
                ("build".to_string(), "vite build".to_string()),
                ("dev".to_string(), "vite".to_string()),
            ],
            make_targets: vec!["all".to_string(), "test".to_string()],
            git_branches: vec!["feat/tabs".to_string(), "main".to_string()],
        }
    }

    #[test]
    fn suggests_npm_scripts_for_npm_and_npm_run() {
        let ctx = mock_ctx();
        let items = suggest("npm ", &ctx, &[], 6);
        assert!(items.iter().any(|i| i.full_command == "npm run dev" && i.description == "vite"));
        assert!(items.iter().any(|i| i.full_command == "npm run build"));

        let run_items = suggest("npm run d", &ctx, &[], 6);
        assert_eq!(run_items[0].full_command, "npm run dev");
        assert_eq!(ghost_suffix("npm run d", &run_items[0]), Some("ev"));
    }

    #[test]
    fn suggests_git_commit_message_with_cursor_inside_quotes() {
        let ctx = mock_ctx();
        let items = suggest("git commit ", &ctx, &[], 6);
        let msg = items.iter().find(|i| i.full_command == "git commit -m \"\"").unwrap();
        assert_eq!(msg.cursor_back, 1);
        assert_eq!(msg.label, "-m \"<msg>\"");
    }

    #[test]
    fn suggests_git_branches_for_switch() {
        let ctx = mock_ctx();
        let items = suggest("git switch f", &ctx, &[], 6);
        assert!(items.iter().any(|i| i.full_command == "git switch feat/tabs"));
    }

    #[test]
    fn includes_history_prefix_and_deduplicates() {
        let ctx = mock_ctx();
        let history = vec![
            "npm run dev".to_string(),
            "npm run preview --port 4000".to_string(),
            "git status -sb".to_string(),
        ];
        let items = suggest("npm run ", &ctx, &history, 6);
        let dev_count = items.iter().filter(|i| i.full_command == "npm run dev").count();
        assert_eq!(dev_count, 1);
        assert!(items.iter().any(|i| i.full_command == "npm run preview --port 4000"));
    }

    #[test]
    fn loads_package_json_and_makefile_from_disk() {
        let dir = std::env::temp_dir().join(format!("termite-ctx-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("package.json"),
            r#"{"scripts":{"dev":"next dev","build":"next build"}}"#,
        )
        .unwrap();
        fs::write(
            dir.join("Makefile"),
            ".PHONY: test\nall: build\n\techo hi\ntest:\n\tcargo test\n",
        )
        .unwrap();

        let ctx = ProjectContext::load(dir.to_str().unwrap());
        assert_eq!(
            ctx.npm_scripts,
            vec![
                ("build".to_string(), "next build".to_string()),
                ("dev".to_string(), "next dev".to_string()),
            ]
        );
        assert_eq!(ctx.make_targets, vec!["all".to_string(), "test".to_string()]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn matches_paths_and_branches_case_insensitively() {
        let dir = std::env::temp_dir().join(format!("termite-icase-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("Documents")).unwrap();

        let mut ctx = mock_ctx();
        ctx.cwd = dir.to_string_lossy().into_owned();

        let items = suggest("cd doc", &ctx, &[], 6);
        assert_eq!(items[0].label, "Documents/");
        assert_eq!(items[0].full_command, "cd Documents/");
        assert_eq!(ghost_suffix("cd doc", &items[0]), Some("uments/"));

        let branch_items = suggest("git switch FEAT", &ctx, &[], 6);
        assert_eq!(branch_items[0].full_command, "git switch feat/tabs");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn escapes_adversarial_completion_paths_and_follows_symlinks() {
        #[cfg(not(windows))]
        {
            assert_eq!(escape_completion_path("My Docs/"), "My\\ Docs/");
            assert_eq!(escape_completion_path("~/My Docs/"), "~/My\\ Docs/");
            assert_eq!(escape_completion_path("a;touch pwn"), "'a;touch pwn'");
            assert_eq!(escape_completion_path("$(id)/file"), "'$(id)/file'");
        }
        #[cfg(windows)]
        {
            assert_eq!(escape_completion_path(r"My Docs\"), r"'My Docs\'");
            assert_eq!(escape_completion_path(r"~\My Docs\"), r"~\'My Docs\'");
            assert_eq!(escape_completion_path("a;whoami"), "'a;whoami'");
        }

        let mut ctx = mock_ctx();
        ctx.git_branches = vec!["feat;touch$(id)".to_string()];
        let branch_items = suggest("git switch feat", &ctx, &[], 6);
        assert_eq!(branch_items[0].full_command, "git switch 'feat;touch$(id)'");

        #[cfg(unix)]
        {
            let dir =
                std::env::temp_dir().join(format!("termite-symlink-test-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            let target = dir.join("real_dir");
            fs::create_dir_all(&target).unwrap();
            std::os::unix::fs::symlink(&target, dir.join("link_dir")).unwrap();

            let mut sym_ctx = mock_ctx();
            sym_ctx.cwd = dir.to_string_lossy().into_owned();
            let items = suggest("cd link", &sym_ctx, &[], 6);
            assert!(items.iter().any(|i| i.label == "link_dir/"));

            let _ = fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn completes_spaced_paths_quoted_paths_and_command_names() {
        let dir = std::env::temp_dir().join(format!("termite-spaced-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("My Docs").join("sub_folder")).unwrap();
        fs::write(dir.join("run.sh"), "#!/bin/sh\necho hi\n").unwrap();

        let mut ctx = mock_ctx();
        ctx.cwd = dir.to_string_lossy().into_owned();

        #[cfg(not(windows))]
        {
            let escaped = suggest("cd My\\ Docs/su", &ctx, &[], 6);
            assert_eq!(escaped[0].full_command, "cd My\\ Docs/sub_folder/");
            assert_eq!(ghost_suffix("cd My\\ Docs/su", &escaped[0]), Some("b_folder/"));
        }

        let quoted = suggest("cd \"My Docs/su", &ctx, &[], 6);
        assert!(quoted.iter().any(|i| i.label == "sub_folder/"));

        let script = suggest("./ru", &ctx, &[], 6);
        assert!(script.iter().any(|i| i.label == "run.sh"));

        let cmds = suggest("ech", &ctx, &[], 6);
        assert!(cmds.iter().any(|i| i.full_command == "echo"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn suggest_with_dir_cache_uses_prefetched_entries_without_disk_access() {
        let mut ctx = mock_ctx();
        ctx.cwd = "/nonexistent-termite-virtual-cwd".to_string();
        let target = path_completion_target_dir("cd src/", &ctx.cwd).expect("target dir");
        assert_eq!(target, PathBuf::from("/nonexistent-termite-virtual-cwd/src/"));

        let cache = DirEntriesCache {
            dir: target,
            entries: vec![
                ("alpha".to_string(), true),
                ("readme.md".to_string(), false),
            ],
        };
        let items = suggest_with_dir_cache("cd src/a", &ctx, &[], 6, Some(&cache));
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].full_command, "cd src/alpha/");

        // Mismatched cache must skip synchronous disk reads and return no path items.
        let wrong_cache = DirEntriesCache {
            dir: PathBuf::from("/other"),
            entries: vec![("alpha".to_string(), true)],
        };
        let miss = suggest_with_dir_cache("cd src/a", &ctx, &[], 6, Some(&wrong_cache));
        assert!(miss.is_empty());
    }
}
