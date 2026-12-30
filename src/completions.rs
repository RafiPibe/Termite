//! Context-aware command autocomplete and inline ghost suggestions.
//!
//! Reads project metadata (`package.json`, `Makefile`, `.git/refs/heads`) lazily
//! when CWD changes so per-keystroke suggestions stay instant with zero subprocess spawns.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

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

pub fn suggest(
    input: &str,
    ctx: &ProjectContext,
    history: &[String],
    max_items: usize,
) -> Vec<CompletionItem> {
    if input.is_empty() || input.contains('\n') || max_items == 0 {
        return Vec::new();
    }

    let trimmed_start = input.trim_start();
    if trimmed_start.is_empty() {
        return Vec::new();
    }
    let leading_ws = &input[..input.len() - trimmed_start.len()];
    let ends_with_space = trimmed_start.ends_with(' ');
    let tokens: Vec<&str> = trimmed_start.split_whitespace().collect();
    if tokens.is_empty() {
        return Vec::new();
    }

    let (base_prefix, partial) = if ends_with_space {
        (input.to_string(), "")
    } else {
        let last = tokens.last().copied().unwrap_or("");
        let cut = input.len() - last.len();
        (input[..cut].to_string(), last)
    };

    let mut contextual: Vec<CompletionItem> = Vec::new();
    let cmd = tokens[0];
    let arg_pos = if ends_with_space {
        tokens.len()
    } else {
        tokens.len() - 1
    };

    if arg_pos == 0 {
        // Still typing the command name itself; history matches are best here.
        push_history_matches(input, history, max_items, &mut contextual);
        return contextual;
    }

    let sub = if tokens.len() >= 2 { tokens[1] } else { "" };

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
    let wants_path = matches!(
        cmd,
        "cd" | "ls" | "cat" | "rm" | "mv" | "cp" | "open" | "vim" | "nvim" | "code"
    ) || (cmd == "git" && sub == "add" && arg_pos >= 2)
        || partial.starts_with("./")
        || partial.starts_with("../")
        || partial.starts_with('/')
        || partial.starts_with("~/")
        || partial.contains('/');

    if wants_path {
        let dirs_only = cmd == "cd";
        suggest_paths(&base_prefix, partial, &ctx.cwd, dirs_only, &mut contextual);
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
                    out.push(CompletionItem {
                        label: branch.clone(),
                        description: "local branch".to_string(),
                        full_command: format!("{base_prefix}{branch}"),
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
                    out.push(CompletionItem {
                        label: branch.clone(),
                        description: "local branch".to_string(),
                        full_command: format!("{base_prefix}{branch}"),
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
    out: &mut Vec<CompletionItem>,
) {
    if cwd.is_empty() {
        return;
    }

    let (dir_prefix, name_prefix) = match partial.rfind(['/', '\\']) {
        Some(idx) => (&partial[..=idx], &partial[idx + 1..]),
        None => ("", partial),
    };

    let sep = if dir_prefix.contains('\\') { '\\' } else { '/' };

    let target_dir = if dir_prefix.is_empty() {
        PathBuf::from(cwd)
    } else if let Some(rest) = dir_prefix
        .strip_prefix("~/")
        .or_else(|| dir_prefix.strip_prefix("~\\"))
    {
        let Some(home) = crate::platform::home_dir() else {
            return;
        };
        if rest.is_empty() {
            home
        } else {
            home.join(rest)
        }
    } else if Path::new(dir_prefix).is_absolute() {
        PathBuf::from(dir_prefix)
    } else {
        PathBuf::from(cwd).join(dir_prefix)
    };

    let Ok(entries) = fs::read_dir(&target_dir) else {
        return;
    };

    let show_hidden = name_prefix.starts_with('.');
    let mut dirs = Vec::new();
    let mut files = Vec::new();

    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !show_hidden && name.starts_with('.') {
            continue;
        }
        if !starts_with_icase(&name, name_prefix) {
            continue;
        }
        let is_dir = entry.file_type().is_ok_and(|ft| ft.is_dir());
        if dirs_only && !is_dir {
            continue;
        }
        let escaped = escape_path_spaces(&format!("{dir_prefix}{name}"));
        let display = if is_dir {
            format!("{name}{sep}")
        } else {
            name
        };
        let full = if is_dir {
            format!("{base_prefix}{escaped}{sep}")
        } else {
            format!("{base_prefix}{escaped}")
        };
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

    dirs.sort_by(|a, b| a.label.to_lowercase().cmp(&b.label.to_lowercase()));
    files.sort_by(|a, b| a.label.to_lowercase().cmp(&b.label.to_lowercase()));
    out.extend(dirs.into_iter().take(6));
    out.extend(files.into_iter().take(4));
}

fn escape_path_spaces(path: &str) -> String {
    if path.contains(' ') {
        #[cfg(windows)]
        {
            format!("\"{path}\"")
        }
        #[cfg(not(windows))]
        {
            path.replace(' ', "\\ ")
        }
    } else {
        path.to_string()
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
}
