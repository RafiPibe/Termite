//! Workspace session persistence (`~/.config/termite/session.json`).
//!
//! Saves and restores open tabs, split pane trees, pane working directories,
//! pane view modes, sidebar state, and recent command blocks.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::split_tree::{PaneId, SplitNode};
use crate::terminal_engine::{BlockStatus, CommandBlock, StyledLine};

pub const MAX_SAVED_BLOCKS_PER_PANE: usize = 25;
pub const MAX_SAVED_LINES_PER_BLOCK: usize = 150;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedBlock {
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default)]
    pub used_alt_screen: bool,
    #[serde(default)]
    pub truncated_lines: usize,
    #[serde(default)]
    pub lines: Vec<String>,
}

impl SavedBlock {
    pub fn from_command_block(block: &CommandBlock, max_lines: usize) -> Self {
        let (exit_code, duration_ms) = match block.status {
            BlockStatus::Running => (None, block.started_at.elapsed().as_millis() as u64),
            BlockStatus::Completed {
                exit_code,
                duration_ms,
            } => (exit_code, duration_ms),
        };
        let total = block.lines.len();
        let skip = total.saturating_sub(max_lines);
        let lines = block.lines[skip..]
            .iter()
            .map(StyledLine::plain_text)
            .collect();
        Self {
            command: block.command.clone(),
            cwd: block.cwd.clone(),
            exit_code,
            duration_ms,
            collapsed: block.collapsed,
            used_alt_screen: block.used_alt_screen,
            truncated_lines: block.truncated_lines + skip,
            lines,
        }
    }

    pub fn into_command_block(self, id: u64) -> CommandBlock {
        CommandBlock {
            id,
            command: self.command,
            cwd: self.cwd,
            started_at: Instant::now(),
            status: BlockStatus::Completed {
                exit_code: self.exit_code,
                duration_ms: self.duration_ms,
            },
            collapsed: self.collapsed,
            lines: Arc::from(
                self.lines
                    .into_iter()
                    .map(StyledLine::from_plain)
                    .collect::<Vec<_>>(),
            ),
            truncated_lines: self.truncated_lines,
            used_alt_screen: self.used_alt_screen,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SavedPane {
    pub id: PaneId,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub is_classic: bool,
    #[serde(default)]
    pub blocks: Vec<SavedBlock>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SavedTab {
    pub root: SplitNode,
    pub active_pane: PaneId,
    #[serde(default)]
    pub custom_title: Option<String>,
    pub panes: Vec<SavedPane>,
}

#[derive(Clone, Debug)]
pub struct SavedSession {
    pub active_tab: usize,
    pub sidebar_open: bool,
    pub sidebar_width: f32,
    pub sidebar_is_drive: bool,
    pub font_size: f32,
    pub tabs: Vec<SavedTab>,
}

fn default_version() -> u32 {
    1
}

fn default_true() -> bool {
    true
}

fn default_sidebar_width() -> f32 {
    crate::workspace::DEFAULT_SIDEBAR_WIDTH
}

fn default_font_size() -> f32 {
    13.5
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SavedSessionWire {
    #[serde(default = "default_version")]
    version: u32,
    #[serde(default)]
    active_tab: usize,
    #[serde(default = "default_true")]
    sidebar_open: bool,
    #[serde(default = "default_sidebar_width")]
    sidebar_width: f32,
    #[serde(default)]
    sidebar_is_drive: bool,
    #[serde(default = "default_font_size")]
    font_size: f32,
    tabs: Vec<SavedTab>,
}

impl SavedSession {
    pub fn load() -> Option<Self> {
        let path = default_session_path()?;
        let raw = fs::read_to_string(path).ok()?;
        Self::from_json_str(&raw)
    }

    pub fn save(&self) {
        let Some(path) = default_session_path() else {
            return;
        };
        let _ = crate::platform::atomic_write(&path, self.to_json_string().as_bytes());
    }

    pub fn to_json_string(&self) -> String {
        let wire = SavedSessionWire {
            version: 1,
            active_tab: self.active_tab,
            sidebar_open: self.sidebar_open,
            sidebar_width: self.sidebar_width,
            sidebar_is_drive: self.sidebar_is_drive,
            font_size: self.font_size,
            tabs: self.tabs.clone(),
        };
        serde_json::to_string_pretty(&wire).unwrap_or_default()
    }

    pub fn from_json_str(raw: &str) -> Option<Self> {
        let wire: SavedSessionWire = serde_json::from_str(raw).ok()?;
        if wire.tabs.is_empty() {
            return None;
        }

        let mut tabs = Vec::with_capacity(wire.tabs.len());
        for mut tab in wire.tabs {
            let leaf_ids = tab.root.pane_ids();
            if leaf_ids.is_empty()
                || !leaf_ids
                    .iter()
                    .all(|leaf| tab.panes.iter().any(|p| p.id == *leaf))
            {
                continue;
            }
            if !leaf_ids.contains(&tab.active_pane) {
                tab.active_pane = leaf_ids[0];
            }
            tab.custom_title = tab
                .custom_title
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            tabs.push(tab);
        }

        if tabs.is_empty() {
            return None;
        }

        Some(Self {
            active_tab: wire.active_tab.min(tabs.len() - 1),
            sidebar_open: wire.sidebar_open,
            sidebar_width: wire.sidebar_width,
            sidebar_is_drive: wire.sidebar_is_drive,
            font_size: wire.font_size,
            tabs,
        })
    }
}

fn default_session_path() -> Option<PathBuf> {
    Some(crate::platform::config_dir()?.join("session.json"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::split_tree::SplitDirection;

    #[test]
    fn round_trips_session_with_splits_and_blocks() {
        let mut root = SplitNode::leaf(10);
        assert!(root.split(10, 11, SplitDirection::Horizontal));
        let session = SavedSession {
            active_tab: 0,
            sidebar_open: false,
            sidebar_width: 320.0,
            sidebar_is_drive: true,
            font_size: 14.0,
            tabs: vec![SavedTab {
                root,
                active_pane: 11,
                custom_title: Some("Backend".to_string()),
                panes: vec![
                    SavedPane {
                        id: 10,
                        cwd: "/tmp".to_string(),
                        is_classic: false,
                        blocks: vec![SavedBlock {
                            command: "ls -la".to_string(),
                            cwd: "/tmp".to_string(),
                            exit_code: Some(0),
                            duration_ms: 12,
                            collapsed: false,
                            used_alt_screen: false,
                            truncated_lines: 0,
                            lines: vec!["total 0".to_string()],
                        }],
                    },
                    SavedPane {
                        id: 11,
                        cwd: "/Users".to_string(),
                        is_classic: true,
                        blocks: Vec::new(),
                    },
                ],
            }],
        };

        let raw = session.to_json_string();
        assert!(raw.contains("\"type\": \"split\""));
        assert!(raw.contains("\"direction\": \"horizontal\""));
        assert!(raw.contains("\"type\": \"leaf\""));

        let parsed = SavedSession::from_json_str(&raw).expect("parse session json");
        assert_eq!(parsed.active_tab, 0);
        assert!(!parsed.sidebar_open);
        assert_eq!(parsed.sidebar_width, 320.0);
        assert!(parsed.sidebar_is_drive);
        assert_eq!(parsed.tabs.len(), 1);
        assert_eq!(parsed.tabs[0].active_pane, 11);
        assert_eq!(parsed.tabs[0].custom_title.as_deref(), Some("Backend"));
        assert_eq!(parsed.tabs[0].panes[0].blocks[0].command, "ls -la");
        assert_eq!(parsed.tabs[0].panes[0].blocks[0].lines, vec!["total 0"]);
        assert!(parsed.tabs[0].panes[1].is_classic);
    }
}
