//! Nested splits can contain multiple columns on either side of a divider.
//! Resolve their minimum widths before building any pane or its toolbar.
use super::{PaneSlotId, WindowDock};
use rune_kit::{DockAxis, DockLayout, DockNode};

type Node = DockNode<PaneSlotId>;
pub(crate) const MIN_COLUMN: f32 = 240.;
pub(crate) const DIVIDER: f32 = 1.;

pub(crate) fn minimum_width(columns: usize) -> f32 {
    columns as f32 * MIN_COLUMN + columns.saturating_sub(1) as f32 * DIVIDER
}

// A hypothetical second leaf lets every entry point test a split without
// moving focus, closing previews or touching document attachments.
fn columns(node: &Node, splitting: Option<PaneSlotId>) -> usize {
    match node {
        DockNode::Leaf(slot) => 1 + usize::from(Some(*slot) == splitting),
        DockNode::Split {
            axis,
            first,
            second,
            ..
        } => {
            let (a, b) = (columns(first, splitting), columns(second, splitting));
            match axis {
                DockAxis::Horizontal => a + b,
                DockAxis::Vertical => a.max(b),
            }
        }
    }
}

// Redistribute previously even columns along the branch that gained a pane.
// Preserve ratios the user changed and leave other branches alone.
fn balance(node: &mut Node, added: PaneSlotId) -> (usize, usize) {
    match node {
        DockNode::Leaf(slot) => (usize::from(*slot != added), 1),
        DockNode::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let (before_a, a) = balance(first, added);
            let (before_b, b) = balance(second, added);
            if *axis == DockAxis::Vertical {
                return (before_a.max(before_b), a.max(b));
            }
            let before = before_a + before_b;
            if before > 1
                && before != a + b
                && (*ratio - before_a as f32 / before as f32).abs() < 0.001
            {
                *ratio = a as f32 / (a + b) as f32;
            }
            (before, a + b)
        }
    }
}

fn widths(axis: DockAxis, width: f32, ratio: f32, first: &Node, second: &Node) -> (f32, f32) {
    if axis == DockAxis::Vertical {
        return (width, width);
    }
    let space = width - DIVIDER;
    let left = minimum_width(columns(first, None));
    let right = minimum_width(columns(second, None));
    let a = (space * ratio).max(left).min(space - right);
    (a, space - a)
}

fn fit(node: &mut Node, width: f32) {
    if let DockNode::Split {
        axis,
        ratio,
        first,
        second,
    } = node
    {
        let (a, b) = widths(*axis, width, *ratio, first, second);
        if *axis == DockAxis::Horizontal {
            *ratio = a / (a + b);
        }
        fit(first, a);
        fit(second, b);
    }
}

fn slot_width(node: &Node, slot: PaneSlotId, width: f32) -> Option<f32> {
    match node {
        DockNode::Leaf(id) => (*id == slot).then_some(width),
        DockNode::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let (a, b) = widths(*axis, width, *ratio, first, second);
            slot_width(first, slot, a).or_else(|| slot_width(second, slot, b))
        }
    }
}

impl WindowDock {
    pub(crate) fn columns(&self) -> usize {
        self.layout.root().map_or(1, |n| columns(n, None))
    }

    pub(crate) fn width_after_split(&self, slot: PaneSlotId) -> f32 {
        minimum_width(self.layout.root().map_or(2, |n| columns(n, Some(slot))))
    }

    pub(super) fn balance_new_split(&mut self, added: PaneSlotId) {
        if let Some(mut root) = self.layout.root().cloned() {
            balance(&mut root, added);
            self.layout = DockLayout::from_root(Some(root));
        }
    }

    /// Keep the user's ratios intact across temporary resizes and panel changes.
    pub(crate) fn fitted_layout(&self, width: f32) -> DockLayout<PaneSlotId> {
        let mut root = self.layout.root().cloned();
        if let Some(n) = root.as_mut() {
            fit(n, width.max(minimum_width(self.columns())));
        }
        DockLayout::from_root(root)
    }

    pub(crate) fn slot_width(&self, slot: Option<PaneSlotId>, width: f32) -> f32 {
        let w = width.max(minimum_width(self.columns()));
        self.layout
            .root()
            .and_then(|node| slot_width(node, slot.unwrap_or(self.active_pane), w))
            .unwrap_or(w)
    }
}
