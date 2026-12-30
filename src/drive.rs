//! Termite Drive: saved personal workflows, runnable notebooks, and project script discovery.
//!
//! Persists user workflows/notebooks to `~/.config/termite/drive.json` using `serde_json::Value`
//! so zero extra proc-macro dependencies are needed.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::completions::ProjectContext;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkflowItem {
    pub id: u64,
    pub name: String,
    pub command: String,
    pub description: String,
    pub builtin: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotebookStep {
    pub heading: String,
    pub note: String,
    pub command: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotebookItem {
    pub id: u64,
    pub title: String,
    pub folder: String,
    pub steps: Vec<NotebookStep>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntryItem {
    pub name: String,
    pub full_path: String,
    pub is_dir: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExplorerTreeRow {
    pub name: String,
    pub full_path: String,
    pub is_dir: bool,
    pub depth: usize,
    pub is_expanded: bool,
}

#[derive(Clone, Debug)]
pub struct DriveStore {
    pub workflows: Vec<WorkflowItem>,
    pub notebooks: Vec<NotebookItem>,
    pub recent_folders: Vec<String>,
    next_id: u64,
    path: Option<PathBuf>,
}

impl DriveStore {
    pub fn load() -> Self {
        let path = default_drive_path();
        if let Some(p) = &path
            && let Ok(raw) = fs::read_to_string(p)
            && let Some(store) = Self::from_json_str(&raw, Some(p.clone()))
        {
            return store;
        }
        Self::with_defaults(path)
    }

    pub fn with_defaults(path: Option<PathBuf>) -> Self {
        Self {
            workflows: vec![
                WorkflowItem {
                    id: 1,
                    name: "Git Log Graph".to_string(),
                    command: "git log --oneline --graph --decorate -n 20".to_string(),
                    description: "Visual recent commit tree".to_string(),
                    builtin: true,
                },
                WorkflowItem {
                    id: 2,
                    name: "Interactive Rebase".to_string(),
                    command: "git rebase -i HEAD~5".to_string(),
                    description: "Reword or squash last 5 commits".to_string(),
                    builtin: true,
                },
                WorkflowItem {
                    id: 3,
                    name: "Kill Port 3000".to_string(),
                    #[cfg(windows)]
                    command: "Get-NetTCPConnection -LocalPort 3000 -ErrorAction SilentlyContinue | ForEach-Object { Stop-Process -Id $_.OwningProcess -Force }".to_string(),
                    #[cfg(not(windows))]
                    command: "lsof -ti :3000 | xargs kill -9".to_string(),
                    description: "Free local dev server port".to_string(),
                    builtin: true,
                },
                WorkflowItem {
                    id: 4,
                    name: "Disk Usage Top".to_string(),
                    #[cfg(windows)]
                    command: "Get-ChildItem | Select-Object Name, Length | Sort-Object Length -Descending | Select-Object -First 15".to_string(),
                    #[cfg(not(windows))]
                    command: "du -sh * | sort -hr | head -n 15".to_string(),
                    description: "Largest entries in current folder".to_string(),
                    builtin: true,
                },
            ],
            notebooks: vec![NotebookItem {
                id: 100,
                title: "Local Dev Runbook".to_string(),
                folder: "Personal".to_string(),
                steps: vec![
                    NotebookStep {
                        heading: "1. Check repo status & branch".to_string(),
                        note: "Verify working tree and current branch before starting.".to_string(),
                        command: "git status -sb".to_string(),
                    },
                    NotebookStep {
                        heading: "2. Inspect recent commits".to_string(),
                        note: "Review latest changes on this branch.".to_string(),
                        command: "git log --oneline -n 10".to_string(),
                    },
                    NotebookStep {
                        heading: "3. Check listening dev ports".to_string(),
                        note: "See active TCP listeners on localhost.".to_string(),
                        #[cfg(windows)]
                        command: "Get-NetTCPConnection -State Listen | Select-Object LocalAddress, LocalPort, OwningProcess".to_string(),
                        #[cfg(not(windows))]
                        command: "lsof -iTCP -sTCP:LISTEN -n -P".to_string(),
                    },
                ],
            }],
            recent_folders: Vec::new(),
            next_id: 200,
            path,
        }
    }

    pub fn from_json_str(raw: &str, path: Option<PathBuf>) -> Option<Self> {
        let val: Value = serde_json::from_str(raw).ok()?;
        let mut max_id = 100u64;

        let mut workflows = Vec::new();
        if let Some(arr) = val.get("workflows").and_then(Value::as_array) {
            for item in arr {
                let id = item.get("id").and_then(Value::as_u64).unwrap_or_else(|| {
                    max_id += 1;
                    max_id
                });
                max_id = max_id.max(id);
                let name = item.get("name").and_then(Value::as_str)?.to_string();
                let command = item.get("command").and_then(Value::as_str)?.to_string();
                let description = item
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let builtin = item
                    .get("builtin")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                workflows.push(WorkflowItem {
                    id,
                    name,
                    command,
                    description,
                    builtin,
                });
            }
        }

        let mut notebooks = Vec::new();
        if let Some(arr) = val.get("notebooks").and_then(Value::as_array) {
            for nb in arr {
                let id = nb.get("id").and_then(Value::as_u64).unwrap_or_else(|| {
                    max_id += 1;
                    max_id
                });
                max_id = max_id.max(id);
                let title = nb.get("title").and_then(Value::as_str)?.to_string();
                let folder = nb
                    .get("folder")
                    .and_then(Value::as_str)
                    .unwrap_or("Personal")
                    .to_string();
                let mut steps = Vec::new();
                if let Some(step_arr) = nb.get("steps").and_then(Value::as_array) {
                    for st in step_arr {
                        let heading = st
                            .get("heading")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let note = st
                            .get("note")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let command = st
                            .get("command")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        steps.push(NotebookStep {
                            heading,
                            note,
                            command,
                        });
                    }
                }
                notebooks.push(NotebookItem {
                    id,
                    title,
                    folder,
                    steps,
                });
            }
        }

        let mut recent_folders = Vec::new();
        if let Some(arr) = val.get("recent_folders").and_then(Value::as_array) {
            for item in arr {
                if let Some(s) = item.as_str()
                    && !s.is_empty()
                {
                    recent_folders.push(s.to_string());
                }
            }
        }

        Some(Self {
            workflows,
            notebooks,
            recent_folders,
            next_id: max_id + 1,
            path,
        })
    }

    pub fn to_json_string(&self) -> String {
        let workflows: Vec<Value> = self
            .workflows
            .iter()
            .map(|w| {
                json!({
                    "id": w.id,
                    "name": w.name,
                    "command": w.command,
                    "description": w.description,
                    "builtin": w.builtin,
                })
            })
            .collect();
        let notebooks: Vec<Value> = self
            .notebooks
            .iter()
            .map(|nb| {
                let steps: Vec<Value> = nb
                    .steps
                    .iter()
                    .map(|s| {
                        json!({
                            "heading": s.heading,
                            "note": s.note,
                            "command": s.command,
                        })
                    })
                    .collect();
                json!({
                    "id": nb.id,
                    "title": nb.title,
                    "folder": nb.folder,
                    "steps": steps,
                })
            })
            .collect();
        serde_json::to_string_pretty(&json!({
            "workflows": workflows,
            "notebooks": notebooks,
            "recent_folders": self.recent_folders,
        }))
        .unwrap_or_default()
    }

    pub fn save_to_disk(&self) {
        let Some(path) = &self.path else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(path, self.to_json_string());
    }

    pub fn add_workflow(&mut self, name: String, command: String, description: String) {
        let trimmed_cmd = command.trim();
        if trimmed_cmd.is_empty() {
            return;
        }
        let title = if name.trim().is_empty() {
            trimmed_cmd
                .split_whitespace()
                .take(2)
                .collect::<Vec<_>>()
                .join(" ")
        } else {
            name.trim().to_string()
        };
        let id = self.next_id;
        self.next_id += 1;
        self.workflows.insert(
            0,
            WorkflowItem {
                id,
                name: title,
                command: trimmed_cmd.to_string(),
                description,
                builtin: false,
            },
        );
        self.save_to_disk();
    }

    pub fn delete_workflow(&mut self, id: u64) {
        self.workflows.retain(|w| w.id != id);
        self.save_to_disk();
    }

    pub fn record_folder(&mut self, folder: &str) {
        let trimmed = folder.trim();
        if trimmed.is_empty() || !Path::new(trimmed).is_dir() {
            return;
        }
        if self.recent_folders.first().is_some_and(|f| f == trimmed) {
            return;
        }
        self.recent_folders.retain(|f| f != trimmed);
        self.recent_folders.insert(0, trimmed.to_string());
        if self.recent_folders.len() > 12 {
            self.recent_folders.truncate(12);
        }
        self.save_to_disk();
    }

    pub fn remove_folder(&mut self, folder: &str) {
        self.recent_folders.retain(|f| f != folder);
        self.save_to_disk();
    }

    pub fn list_dir_entries(cwd: &str, max_items: usize) -> Vec<DirEntryItem> {
        if cwd.is_empty() {
            return Vec::new();
        }
        let Ok(entries) = fs::read_dir(cwd) else {
            return Vec::new();
        };
        let mut dirs = Vec::new();
        let mut files = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let is_dir = entry.file_type().is_ok_and(|ft| ft.is_dir());
            let item = DirEntryItem {
                name,
                full_path: entry.path().to_string_lossy().into_owned(),
                is_dir,
            };
            if is_dir {
                dirs.push(item);
            } else {
                files.push(item);
            }
        }
        dirs.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        files.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        dirs.extend(files);
        dirs.truncate(max_items);
        dirs
    }

    /// Flattens the directory tree rooted at `root_dir`, expanding folders present in `expanded`.
    pub fn build_explorer_tree<F>(
        root_dir: &str,
        expanded: &HashSet<String>,
        max_depth: usize,
        max_rows: usize,
        read_dir: &mut F,
    ) -> Vec<ExplorerTreeRow>
    where
        F: FnMut(&str) -> Vec<DirEntryItem>,
    {
        let mut out = Vec::new();
        Self::collect_explorer_rows(root_dir, 0, expanded, max_depth, max_rows, read_dir, &mut out);
        out
    }

    fn collect_explorer_rows<F>(
        dir: &str,
        depth: usize,
        expanded: &HashSet<String>,
        max_depth: usize,
        max_rows: usize,
        read_dir: &mut F,
        out: &mut Vec<ExplorerTreeRow>,
    ) where
        F: FnMut(&str) -> Vec<DirEntryItem>,
    {
        if out.len() >= max_rows || depth > max_depth || dir.is_empty() {
            return;
        }
        for entry in read_dir(dir) {
            if out.len() >= max_rows {
                break;
            }
            let is_expanded = entry.is_dir && depth < max_depth && expanded.contains(&entry.full_path);
            let child_path = entry.full_path.clone();
            out.push(ExplorerTreeRow {
                name: entry.name,
                full_path: entry.full_path,
                is_dir: entry.is_dir,
                depth,
                is_expanded,
            });
            if is_expanded {
                Self::collect_explorer_rows(
                    &child_path,
                    depth + 1,
                    expanded,
                    max_depth,
                    max_rows,
                    read_dir,
                    out,
                );
            }
        }
    }

    pub fn project_workflows(ctx: &ProjectContext) -> Vec<WorkflowItem> {
        let mut out = Vec::new();
        let mut id = 10_000u64;
        for (name, script) in &ctx.npm_scripts {
            out.push(WorkflowItem {
                id,
                name: format!("npm run {name}"),
                command: format!("npm run {name}"),
                description: script.clone(),
                builtin: true,
            });
            id += 1;
        }
        for target in &ctx.make_targets {
            out.push(WorkflowItem {
                id,
                name: format!("make {target}"),
                command: format!("make {target}"),
                description: "Makefile target".to_string(),
                builtin: true,
            });
            id += 1;
        }
        if !ctx.cwd.is_empty() && Path::new(&ctx.cwd).join("Cargo.toml").is_file() {
            for (cmd, desc) in [
                ("cargo check", "Type-check Rust crate"),
                ("cargo test", "Run Rust tests"),
                ("cargo run", "Build & run Rust binary"),
            ] {
                out.push(WorkflowItem {
                    id,
                    name: cmd.to_string(),
                    command: cmd.to_string(),
                    description: desc.to_string(),
                    builtin: true,
                });
                id += 1;
            }
        }
        out
    }
}

fn default_drive_path() -> Option<PathBuf> {
    Some(crate::platform::config_dir()?.join("drive.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_workflows_and_notebooks_json() {
        let mut store = DriveStore::with_defaults(None);
        store.add_workflow(
            "Build Release".to_string(),
            "cargo build --release".to_string(),
            "Optimized binary".to_string(),
        );
        let json = store.to_json_string();
        let parsed = DriveStore::from_json_str(&json, None).expect("parse drive json");
        assert_eq!(parsed.workflows[0].name, "Build Release");
        assert_eq!(parsed.workflows[0].command, "cargo build --release");
        assert_eq!(parsed.notebooks.len(), 1);
    }

    #[test]
    fn derives_project_workflows_from_package_json_and_makefile() {
        let ctx = ProjectContext {
            cwd: "/tmp/app".to_string(),
            npm_scripts: vec![("dev".to_string(), "vite".to_string())],
            make_targets: vec!["test".to_string()],
            git_branches: Vec::new(),
        };
        let items = DriveStore::project_workflows(&ctx);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].command, "npm run dev");
        assert_eq!(items[1].command, "make test");
    }

    #[test]
    fn records_and_deduplicates_recent_folders() {
        let mut store = DriveStore::with_defaults(None);
        let tmp_path = std::env::temp_dir();
        let sub_path = tmp_path.join(format!("termite-drive-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&sub_path);
        fs::create_dir_all(&sub_path).unwrap();
        let tmp = tmp_path.to_string_lossy().into_owned();
        let sub = sub_path.to_string_lossy().into_owned();
        store.record_folder(&tmp);
        store.record_folder(&sub);
        store.record_folder(&tmp);
        assert_eq!(store.recent_folders[0], tmp);
        assert_eq!(store.recent_folders[1], sub);
        assert_eq!(store.recent_folders.len(), 2);
        let _ = fs::remove_dir_all(&sub_path);
    }

    #[test]
    fn flattens_expanded_explorer_tree_with_depth_and_order() {
        let mut expanded = HashSet::new();
        expanded.insert("/root/src".to_string());
        let rows = DriveStore::build_explorer_tree("/root", &expanded, 3, 50, &mut |dir| match dir {
            "/root" => vec![
                DirEntryItem {
                    name: "src".to_string(),
                    full_path: "/root/src".to_string(),
                    is_dir: true,
                },
                DirEntryItem {
                    name: "Cargo.toml".to_string(),
                    full_path: "/root/Cargo.toml".to_string(),
                    is_dir: false,
                },
            ],
            "/root/src" => vec![DirEntryItem {
                name: "main.rs".to_string(),
                full_path: "/root/src/main.rs".to_string(),
                is_dir: false,
            }],
            _ => Vec::new(),
        });
        assert_eq!(rows.len(), 3);
        assert_eq!((rows[0].name.as_str(), rows[0].depth, rows[0].is_expanded), ("src", 0, true));
        assert_eq!((rows[1].name.as_str(), rows[1].depth, rows[1].is_dir), ("main.rs", 1, false));
        assert_eq!((rows[2].name.as_str(), rows[2].depth, rows[2].is_dir), ("Cargo.toml", 0, false));
    }
}
