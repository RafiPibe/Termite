//! Binary tree layout for recursive horizontal/vertical split panes.

use serde::{Deserialize, Serialize};

pub type PaneId = u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SplitDirection {
    /// Side-by-side (left | right).
    Horizontal,
    /// Stacked (top / bottom).
    Vertical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseResult {
    ClosedRoot,
    Removed { next_focus: PaneId },
    NotFound,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(from = "SplitNodeWire", into = "SplitNodeWire")]
pub enum SplitNode {
    Leaf(PaneId),
    Split {
        direction: SplitDirection,
        ratio: f32,
        first: Box<SplitNode>,
        second: Box<SplitNode>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum SplitNodeWire {
    Leaf {
        id: PaneId,
    },
    Split {
        direction: SplitDirection,
        ratio: f32,
        first: Box<SplitNodeWire>,
        second: Box<SplitNodeWire>,
    },
}

impl From<SplitNode> for SplitNodeWire {
    fn from(node: SplitNode) -> Self {
        match node {
            SplitNode::Leaf(id) => Self::Leaf { id },
            SplitNode::Split {
                direction,
                ratio,
                first,
                second,
            } => Self::Split {
                direction,
                ratio,
                first: Box::new((*first).into()),
                second: Box::new((*second).into()),
            },
        }
    }
}

impl From<SplitNodeWire> for SplitNode {
    fn from(wire: SplitNodeWire) -> Self {
        match wire {
            SplitNodeWire::Leaf { id } => Self::Leaf(id),
            SplitNodeWire::Split {
                direction,
                ratio,
                first,
                second,
            } => Self::Split {
                direction,
                ratio: ratio.clamp(MIN_RATIO, MAX_RATIO),
                first: Box::new((*first).into()),
                second: Box::new((*second).into()),
            },
        }
    }
}

const MIN_RATIO: f32 = 0.15;
const MAX_RATIO: f32 = 0.85;

impl SplitNode {
    pub fn leaf(id: PaneId) -> Self {
        Self::Leaf(id)
    }

    pub fn split(&mut self, target: PaneId, new_id: PaneId, direction: SplitDirection) -> bool {
        match self {
            SplitNode::Leaf(id) if *id == target => {
                let existing = *id;
                *self = SplitNode::Split {
                    direction,
                    ratio: 0.5,
                    first: Box::new(SplitNode::Leaf(existing)),
                    second: Box::new(SplitNode::Leaf(new_id)),
                };
                true
            }
            SplitNode::Leaf(_) => false,
            SplitNode::Split { first, second, .. } => {
                first.split(target, new_id, direction) || second.split(target, new_id, direction)
            }
        }
    }

    pub fn close(&mut self, target: PaneId) -> CloseResult {
        match self {
            SplitNode::Leaf(id) => {
                if *id == target {
                    CloseResult::ClosedRoot
                } else {
                    CloseResult::NotFound
                }
            }
            SplitNode::Split { first, second, .. } => {
                if matches!(first.as_ref(), SplitNode::Leaf(id) if *id == target) {
                    let survivor = std::mem::replace(second.as_mut(), SplitNode::Leaf(0));
                    let next_focus = survivor.first_leaf();
                    *self = survivor;
                    return CloseResult::Removed { next_focus };
                }
                if matches!(second.as_ref(), SplitNode::Leaf(id) if *id == target) {
                    let survivor = std::mem::replace(first.as_mut(), SplitNode::Leaf(0));
                    let next_focus = survivor.last_leaf();
                    *self = survivor;
                    return CloseResult::Removed { next_focus };
                }
                match first.close(target) {
                    CloseResult::Removed { next_focus } => CloseResult::Removed { next_focus },
                    CloseResult::NotFound => second.close(target),
                    CloseResult::ClosedRoot => unreachable!("checked direct leaf above"),
                }
            }
        }
    }

    pub fn pane_ids(&self) -> Vec<PaneId> {
        let mut ids = Vec::new();
        self.collect_ids(&mut ids);
        ids
    }

    pub fn pane_count(&self) -> usize {
        match self {
            SplitNode::Leaf(_) => 1,
            SplitNode::Split { first, second, .. } => first.pane_count() + second.pane_count(),
        }
    }

    pub fn first_leaf(&self) -> PaneId {
        match self {
            SplitNode::Leaf(id) => *id,
            SplitNode::Split { first, .. } => first.first_leaf(),
        }
    }

    pub fn last_leaf(&self) -> PaneId {
        match self {
            SplitNode::Leaf(id) => *id,
            SplitNode::Split { second, .. } => second.last_leaf(),
        }
    }

    pub fn next_pane(&self, current: PaneId) -> Option<PaneId> {
        let ids = self.pane_ids();
        let idx = ids.iter().position(|&id| id == current)?;
        Some(ids[(idx + 1) % ids.len()])
    }

    pub fn prev_pane(&self, current: PaneId) -> Option<PaneId> {
        let ids = self.pane_ids();
        let idx = ids.iter().position(|&id| id == current)?;
        Some(ids[(idx + ids.len() - 1) % ids.len()])
    }

    pub fn set_ratio_at_path(&mut self, path: &[bool], ratio: f32) -> bool {
        let clamped = ratio.clamp(MIN_RATIO, MAX_RATIO);
        let mut cursor = self;
        for &go_second in path {
            match cursor {
                SplitNode::Split { first, second, .. } => {
                    cursor = if go_second { second } else { first };
                }
                SplitNode::Leaf(_) => return false,
            }
        }
        if let SplitNode::Split { ratio: r, .. } = cursor {
            *r = clamped;
            true
        } else {
            false
        }
    }

    #[cfg(test)]
    pub fn ratio_at_path(&self, path: &[bool]) -> Option<f32> {
        let mut cursor = self;
        for &go_second in path {
            match cursor {
                SplitNode::Split { first, second, .. } => {
                    cursor = if go_second { second } else { first };
                }
                SplitNode::Leaf(_) => return None,
            }
        }
        match cursor {
            SplitNode::Split { ratio, .. } => Some(*ratio),
            SplitNode::Leaf(_) => None,
        }
    }

    fn collect_ids(&self, out: &mut Vec<PaneId>) {
        match self {
            SplitNode::Leaf(id) => out.push(*id),
            SplitNode::Split { first, second, .. } => {
                first.collect_ids(out);
                second.collect_ids(out);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_splits_and_cycling() {
        let mut root = SplitNode::leaf(1);
        assert!(root.split(1, 2, SplitDirection::Horizontal));
        assert!(root.split(2, 3, SplitDirection::Vertical));
        assert_eq!(root.pane_ids(), vec![1, 2, 3]);
        assert_eq!(root.pane_count(), 3);
        assert_eq!(root.next_pane(1), Some(2));
        assert_eq!(root.next_pane(3), Some(1));
        assert_eq!(root.prev_pane(1), Some(3));
        assert_eq!(root.prev_pane(2), Some(1));
    }

    #[test]
    fn close_deep_and_root_leaves() {
        let mut root = SplitNode::leaf(1);
        root.split(1, 2, SplitDirection::Horizontal);
        root.split(2, 3, SplitDirection::Vertical);

        assert_eq!(root.close(99), CloseResult::NotFound);
        assert_eq!(root.close(2), CloseResult::Removed { next_focus: 3 });
        assert_eq!(root.pane_ids(), vec![1, 3]);

        assert_eq!(root.close(3), CloseResult::Removed { next_focus: 1 });
        assert_eq!(root.pane_ids(), vec![1]);

        assert_eq!(root.close(1), CloseResult::ClosedRoot);
    }

    #[test]
    fn close_left_branch_promotes_right_subtree() {
        let mut root = SplitNode::leaf(1);
        root.split(1, 2, SplitDirection::Horizontal);
        root.split(2, 3, SplitDirection::Vertical);

        assert_eq!(root.close(1), CloseResult::Removed { next_focus: 2 });
        assert_eq!(root.pane_ids(), vec![2, 3]);
    }

    #[test]
    fn clamps_ratios_at_path() {
        let mut root = SplitNode::leaf(1);
        root.split(1, 2, SplitDirection::Horizontal);
        root.split(2, 3, SplitDirection::Vertical);

        assert!(root.set_ratio_at_path(&[], 0.01));
        assert_eq!(root.ratio_at_path(&[]), Some(MIN_RATIO));

        assert!(root.set_ratio_at_path(&[true], 0.99));
        assert_eq!(root.ratio_at_path(&[true]), Some(MAX_RATIO));

        assert!(root.set_ratio_at_path(&[true], 0.4));
        assert_eq!(root.ratio_at_path(&[true]), Some(0.4));

        assert!(!root.set_ratio_at_path(&[false], 0.5));
    }
}
