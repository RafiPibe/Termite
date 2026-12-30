//! Workspace session persistence (`~/.config/termite/session.json`).
//!
//! Saves and restores open tabs, split pane trees, pane working directories,
//! pane view modes, sidebar state, and recent command blocks using `serde_json::Value`.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use serde_json::{Value, json};

use crate::split_tree::{PaneId, SplitDirection, SplitNode};
use crate::terminal_engine::{BlockStatus, CommandBlock, StyledLine};

pub const MAX_SAVED_BLOCKS_PER_PANE: usize = 25;
pub const MAX_SAVED_LINES_PER_BLOCK: usize = 150;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedBlock {
    pub command: String,
    pub cwd: String,
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
    pub collapsed: bool,
    pub used_alt_screen: bool,
    pub truncated_lines: usize,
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

#[derive(Clone, Debug)]
pub struct SavedPane {
    pub id: PaneId,
    pub cwd: String,
    pub is_classic: bool,
    pub blocks: Vec<SavedBlock>,
}

#[derive(Clone, Debug)]
pub struct SavedTab {
    pub root: SplitNode,
    pub active_pane: PaneId,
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
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(path, self.to_json_string());
    }

    pub fn to_json_string(&self) -> String {
        let tabs: Vec<Value> = self
            .tabs
            .iter()
            .map(|tab| {
                let panes: Vec<Value> = tab
                    .panes
                    .iter()
                    .map(|p| {
                        let blocks: Vec<Value> = p
                            .blocks
                            .iter()
                            .map(|b| {
                                json!({
                                    "command": b.command,
                                    "cwd": b.cwd,
                                    "exit_code": b.exit_code,
                                    "duration_ms": b.duration_ms,
                                    "collapsed": b.collapsed,
                                    "used_alt_screen": b.used_alt_screen,
                                    "truncated_lines": b.truncated_lines,
                                    "lines": b.lines,
                                })
                            })
                            .collect();
                        json!({
                            "id": p.id,
                            "cwd": p.cwd,
                            "is_classic": p.is_classic,
                            "blocks": blocks,
                        })
                    })
                    .collect();
                json!({
                    "root": split_node_to_json(&tab.root),
                    "active_pane": tab.active_pane,
                    "panes": panes,
                })
            })
            .collect();

        serde_json::to_string_pretty(&json!({
            "version": 1,
            "active_tab": self.active_tab,
            "sidebar_open": self.sidebar_open,
            "sidebar_width": self.sidebar_width,
            "sidebar_is_drive": self.sidebar_is_drive,
            "font_size": self.font_size,
            "tabs": tabs,
        }))
        .unwrap_or_default()
    }

    pub fn from_json_str(raw: &str) -> Option<Self> {
        let val: Value = serde_json::from_str(raw).ok()?;
        let tabs_arr = val.get("tabs")?.as_array()?;
        if tabs_arr.is_empty() {
            return None;
        }

        let mut tabs = Vec::with_capacity(tabs_arr.len());
        for tab_val in tabs_arr {
            let root = split_node_from_json(tab_val.get("root")?)?;
            let active_pane = tab_val.get("active_pane").and_then(Value::as_u64)?;
            let panes_arr = tab_val.get("panes")?.as_array()?;

            let mut panes = Vec::with_capacity(panes_arr.len());
            for pane_val in panes_arr {
                let id = pane_val.get("id").and_then(Value::as_u64)?;
                let cwd = pane_val
                    .get("cwd")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let is_classic = pane_val
                    .get("is_classic")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let mut blocks = Vec::new();
                if let Some(blocks_arr) = pane_val.get("blocks").and_then(Value::as_array) {
                    for b in blocks_arr {
                        let command = b
                            .get("command")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        let bcwd = b
                            .get("cwd")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        let exit_code = b
                            .get("exit_code")
                            .and_then(Value::as_i64)
                            .map(|c| c as i32);
                        let duration_ms = b
                            .get("duration_ms")
                            .and_then(Value::as_u64)
                            .unwrap_or(0);
                        let collapsed = b
                            .get("collapsed")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        let used_alt_screen = b
                            .get("used_alt_screen")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        let truncated_lines = b
                            .get("truncated_lines")
                            .and_then(Value::as_u64)
                            .unwrap_or(0) as usize;
                        let lines = b
                            .get("lines")
                            .and_then(Value::as_array)
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|v| v.as_str().map(str::to_string))
                                    .collect()
                            })
                            .unwrap_or_default();
                        blocks.push(SavedBlock {
                            command,
                            cwd: bcwd,
                            exit_code,
                            duration_ms,
                            collapsed,
                            used_alt_screen,
                            truncated_lines,
                            lines,
                        });
                    }
                }
                panes.push(SavedPane {
                    id,
                    cwd,
                    is_classic,
                    blocks,
                });
            }

            let leaf_ids = root.pane_ids();
            if leaf_ids.is_empty()
                || !leaf_ids
                    .iter()
                    .all(|leaf| panes.iter().any(|p| p.id == *leaf))
            {
                continue;
            }
            let valid_active = if leaf_ids.contains(&active_pane) {
                active_pane
            } else {
                leaf_ids[0]
            };

            tabs.push(SavedTab {
                root,
                active_pane: valid_active,
                panes,
            });
        }

        if tabs.is_empty() {
            return None;
        }

        let active_tab = val
            .get("active_tab")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize;

        Some(Self {
            active_tab: active_tab.min(tabs.len() - 1),
            sidebar_open: val
                .get("sidebar_open")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            sidebar_width: val
                .get("sidebar_width")
                .and_then(Value::as_f64)
                .map(|w| w as f32)
                .unwrap_or(crate::workspace::DEFAULT_SIDEBAR_WIDTH),
            sidebar_is_drive: val
                .get("sidebar_is_drive")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            font_size: val
                .get("font_size")
                .and_then(Value::as_f64)
                .map(|f| f as f32)
                .unwrap_or(13.5),
            tabs,
        })
    }
}

fn split_node_to_json(node: &SplitNode) -> Value {
    match node {
        SplitNode::Leaf(id) => json!({ "type": "leaf", "id": id }),
        SplitNode::Split {
            direction,
            ratio,
            first,
            second,
        } => json!({
            "type": "split",
            "direction": match direction {
                SplitDirection::Horizontal => "horizontal",
                SplitDirection::Vertical => "vertical",
            },
            "ratio": ratio,
            "first": split_node_to_json(first),
            "second": split_node_to_json(second),
        }),
    }
}

fn split_node_from_json(val: &Value) -> Option<SplitNode> {
    match val.get("type")?.as_str()? {
        "leaf" => Some(SplitNode::Leaf(val.get("id")?.as_u64()?)),
        "split" => {
            let direction = match val.get("direction")?.as_str()? {
                "horizontal" => SplitDirection::Horizontal,
                "vertical" => SplitDirection::Vertical,
                _ => return None,
            };
            let ratio = val.get("ratio")?.as_f64()? as f32;
            let first = split_node_from_json(val.get("first")?)?;
            let second = split_node_from_json(val.get("second")?)?;
            Some(SplitNode::Split {
                direction,
                ratio: ratio.clamp(0.15, 0.85),
                first: Box::new(first),
                second: Box::new(second),
            })
        }
        _ => None,
    }
}

fn default_session_path() -> Option<PathBuf> {
    Some(crate::platform::config_dir()?.join("session.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let parsed = SavedSession::from_json_str(&raw).expect("parse session json");
        assert_eq!(parsed.active_tab, 0);
        assert!(!parsed.sidebar_open);
        assert_eq!(parsed.sidebar_width, 320.0);
        assert!(parsed.sidebar_is_drive);
        assert_eq!(parsed.tabs.len(), 1);
        assert_eq!(parsed.tabs[0].active_pane, 11);
        assert_eq!(parsed.tabs[0].panes[0].blocks[0].command, "ls -la");
        assert_eq!(parsed.tabs[0].panes[0].blocks[0].lines, vec!["total 0"]);
        assert!(parsed.tabs[0].panes[1].is_classic);
    }
}
