//! In-memory split trees. Leaf IDs identify sessions, group keys identify saved profiles.

use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Axis {
    Right,
    Down,
}

pub(super) enum Node {
    Leaf(String),
    Branch {
        id: u64,
        axis: Axis,
        /// Fraction of the available extent allocated to the first child.
        ratio: f32,
        first: Box<Node>,
        second: Box<Node>,
    },
}

struct Group {
    root: Node,
    active: String,
}

#[derive(Default)]
pub(super) struct Panes {
    groups: HashMap<String, Group>,
    // Includes the original tab only while it is a live leaf.
    live: HashMap<String, String>,
    // Originals can reopen as sources. Runtime IDs are single-use for this model's lifetime.
    originals: HashSet<String>,
    clones: HashSet<String>,
    last_branch: u64,
}

impl Panes {
    pub(super) fn source<'a>(&'a self, tab: &'a str) -> &'a str {
        self.live.get(tab).map_or(tab, String::as_str)
    }

    pub(super) fn representative(&self, source: &str) -> Option<&str> {
        Some(&self.groups.get(source)?.active)
    }

    pub(super) fn focus(&mut self, tab: &str) {
        if let Some(source) = self.live.get(tab) {
            if let Some(group) = self.groups.get_mut(source) {
                tab.clone_into(&mut group.active);
            }
        } else if !self.clones.contains(tab) && !self.originals.contains(tab) {
            self.originals.insert(tab.to_owned());
        }
    }

    pub(super) fn split(&mut self, tab: &str, new_tab: String, axis: Axis) -> bool {
        self.split_at(tab, new_tab, axis, 0.5)
    }

    pub(super) fn split_at(&mut self, tab: &str, new_tab: String, axis: Axis, ratio: f32) -> bool {
        if !ratio.is_finite() || !(0.1..=0.9).contains(&ratio) {
            return false;
        }
        if tab == new_tab || self.originals.contains(&new_tab) || self.clones.contains(&new_tab) {
            return false;
        }
        let Some(id) = self.last_branch.checked_add(1) else {
            return false;
        };
        let source = self.source(tab).to_owned();
        if let Some(group) = self.groups.get_mut(&source) {
            // A closed original still names the group, but cannot be split.
            let Some(leaf) = group.root.leaf_mut(tab) else {
                return false;
            };
            *leaf = Node::pair(id, axis, tab, &new_tab);
            group.active = new_tab.clone();
        } else {
            if self.clones.contains(tab) {
                return false;
            }
            self.originals.insert(source.clone());
            self.live.insert(tab.to_owned(), source.clone());
            self.groups.insert(
                source.clone(),
                Group {
                    root: Node::pair(id, axis, tab, &new_tab),
                    active: new_tab.clone(),
                },
            );
        }
        self.last_branch = id;
        self.clones.insert(new_tab.clone());
        self.live.insert(new_tab, source);
        self.set_ratio(id, ratio)
    }

    /// A saved forward explicitly started after closing its original PTY
    /// needs an owner again. Existing clones never inherit its listeners.
    pub(super) fn restore_primary(&mut self, source: &str) -> bool {
        if self.live.contains_key(source) {
            return false;
        }
        let Some(group) = self.groups.get_mut(source) else {
            return false;
        };
        let Some(id) = self.last_branch.checked_add(1) else {
            return false;
        };
        let Some(leaf) = group.root.leaf_mut(&group.active) else {
            return false;
        };
        *leaf = Node::pair(id, Axis::Right, &group.active, source);
        self.last_branch = id;
        group.active = source.into();
        self.live.insert(source.into(), source.into());
        true
    }

    pub(super) fn layout(&self, tab: &str) -> Option<&Node> {
        let root = &self.groups.get(self.live.get(tab)?)?.root;
        matches!(root, Node::Branch { .. }).then_some(root)
    }

    /// Return the adjacent sibling even on background close, preserving unrelated focus.
    pub(super) fn close(&mut self, tab: &str) -> Option<String> {
        let Some(source) = self.live.remove(tab) else {
            if !self.clones.contains(tab) {
                self.originals.insert(tab.to_owned());
            }
            return None;
        };
        let group = self.groups.get_mut(&source)?;
        if matches!(group.root, Node::Leaf(_)) {
            self.groups.remove(&source);
            return None;
        }
        let next = group.root.remove_leaf(tab)?;
        if matches!(&group.root, Node::Leaf(only) if only == &source) {
            // The original alone behaves like an ordinary unsplit connection.
            self.live.remove(&source);
            self.groups.remove(&source);
        } else if group.active == tab {
            group.active = next.clone();
        }
        Some(next)
    }

    pub(super) fn set_ratio(&mut self, branch: u64, ratio: f32) -> bool {
        if !ratio.is_finite() {
            return false;
        }
        self.groups
            .values_mut()
            .any(|group| group.root.set_ratio(branch, ratio.clamp(0.1, 0.9)))
    }

    /// Reorder leaves without moving a PTY between saved connections or
    /// changing any branch ratios. The titlebar has already moved the tab.
    pub(super) fn reorder(&mut self, tab: &str, order: &[String]) -> bool {
        let Some(source) = self.live.get(tab) else {
            return false;
        };
        let Some(group) = self.groups.get_mut(source) else {
            return false;
        };
        let members: Vec<_> = order
            .iter()
            .filter(|id| self.live.get(id.as_str()) == Some(source))
            .collect();
        let count = self.live.values().filter(|s| *s == source).count();
        if members.len() != count || members.iter().collect::<HashSet<_>>().len() != count {
            return false;
        }
        fn assign(node: &mut Node, tabs: &mut impl Iterator<Item = String>) {
            match node {
                Node::Leaf(id) => *id = tabs.next().expect("one tab per leaf"),
                Node::Branch { first, second, .. } => {
                    assign(first, tabs);
                    assign(second, tabs);
                }
            }
        }
        assign(&mut group.root, &mut members.into_iter().cloned());
        true
    }

    pub(super) fn number(&self, tab: &str) -> Option<usize> {
        let mut index = 0;
        self.layout(tab)?.position(tab, &mut index)
    }
}

impl Node {
    pub(super) fn preferred_width(&self) -> f32 {
        match self {
            Node::Leaf(_) => 260.,
            Node::Branch {
                axis: Axis::Right,
                first,
                second,
                ..
            } => first.preferred_width() + second.preferred_width() + 5.,
            Node::Branch { first, second, .. } => {
                first.preferred_width().max(second.preferred_width())
            }
        }
    }

    fn pair(id: u64, axis: Axis, tab: &str, new_tab: &str) -> Self {
        Self::Branch {
            id,
            axis,
            ratio: 0.5,
            first: Box::new(Self::Leaf(tab.to_owned())),
            second: Box::new(Self::Leaf(new_tab.to_owned())),
        }
    }

    fn leaf_mut(&mut self, tab: &str) -> Option<&mut Self> {
        match self {
            Self::Leaf(name) => (name == tab).then_some(self),
            Self::Branch { first, second, .. } => {
                first.leaf_mut(tab).or_else(|| second.leaf_mut(tab))
            }
        }
    }

    fn position(&self, tab: &str, index: &mut usize) -> Option<usize> {
        match self {
            Self::Leaf(name) => {
                *index += 1;
                (name == tab).then_some(*index)
            }
            Self::Branch { first, second, .. } => first
                .position(tab, index)
                .or_else(|| second.position(tab, index)),
        }
    }

    fn remove_leaf(&mut self, tab: &str) -> Option<String> {
        let Self::Branch { first, second, .. } = self else {
            return None;
        };
        // Promote the entire sibling subtree, keeping all its IDs and proportions.
        let (sibling, take_first) = if matches!(first.as_ref(), Self::Leaf(name) if name == tab) {
            (second, true)
        } else if matches!(second.as_ref(), Self::Leaf(name) if name == tab) {
            (first, false)
        } else {
            return first.remove_leaf(tab).or_else(|| second.remove_leaf(tab));
        };
        *self = std::mem::replace(sibling.as_mut(), Self::Leaf(String::new()));
        let mut edge = &*self;
        loop {
            match edge {
                Self::Leaf(name) => return Some(name.clone()),
                Self::Branch { first, second, .. } => {
                    edge = if take_first { first } else { second };
                }
            }
        }
    }

    fn set_ratio(&mut self, branch: u64, value: f32) -> bool {
        let Self::Branch {
            id,
            ratio,
            first,
            second,
            ..
        } = self
        else {
            return false;
        };
        if *id == branch {
            *ratio = value;
            true
        } else {
            first.set_ratio(branch, value) || second.set_ratio(branch, value)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Axis::{self, Down, Right},
        Node, Panes,
    };

    fn branch(node: &Node) -> (u64, Axis, f32) {
        let Node::Branch {
            id, axis, ratio, ..
        } = node
        else {
            panic!("expected branch")
        };
        (*id, *axis, *ratio)
    }

    #[test]
    fn ordinary_and_restored_original() {
        let mut p = Panes::default();
        p.focus("a");
        assert_eq!(p.source("a"), "a");
        assert_eq!(p.representative("a"), None);
        assert!(p.layout("a").is_none());
        assert_eq!(p.number("a"), None);
        assert!(!p.split("a", "a".into(), Right));
        assert!(p.split("a", "x".into(), Down));
        assert_eq!(p.representative("a"), Some("x"));
        assert_eq!(p.close("x").as_deref(), Some("a"));
        assert_eq!(p.representative("a"), None);
        assert_eq!(p.number("a"), None);
        assert!(p.layout("a").is_none());
        assert_eq!(p.close("a"), None);
        assert!(p.split("a", "y".into(), Right));
    }

    #[test]
    fn orphan_clone_can_split_and_final_close_destroys_group() {
        let mut p = Panes::default();
        assert!(p.split("a", "x".into(), Right));
        p.focus("a");
        assert_eq!(p.close("a").as_deref(), Some("x"));
        assert_eq!(p.source("x"), "a");
        assert_eq!(p.representative("a"), Some("x"));
        assert_eq!(p.representative("x"), None);
        assert!(p.layout("x").is_none());
        assert_eq!(p.number("x"), None);
        assert!(!p.split("a", "y".into(), Down));
        assert!(p.split("x", "y".into(), Down));
        assert!(p.layout("a").is_none());
        assert_eq!(p.number("a"), None);
        assert_eq!(p.source("y"), "a");
        p.focus("a");
        assert_eq!(p.close("a"), None);
        assert_eq!(p.representative("a"), Some("y"));
        assert_eq!(p.close("x").as_deref(), Some("y"));
        assert_eq!(p.source("y"), "a");
        assert_eq!(p.close("y"), None);
        assert_eq!(p.representative("a"), None);
        assert_eq!(p.source("y"), "y");
        assert!(p.live.is_empty() && p.groups.is_empty());
        assert!(!p.split("y", "z".into(), Right));
        assert!(p.split("a", "z".into(), Right));
    }

    #[test]
    fn history_and_cross_source_collisions_are_atomic() {
        let mut p = Panes::default();
        p.focus("ordinary");
        p.close("closed");
        assert!(p.split("a", "x".into(), Right));
        assert!(p.split("b", "y".into(), Down));
        let a = branch(p.layout("a").unwrap()).0;
        let b = branch(p.layout("b").unwrap()).0;
        assert_ne!(a, b);
        assert!(p.set_ratio(a, 0.7));
        assert_eq!(branch(p.layout("y").unwrap()), (b, Down, 0.5));
        for name in ["a", "x", "b", "y", "ordinary", "closed"] {
            assert!(!p.split("x", name.into(), Right));
        }
        assert!(!p.split("c", "x".into(), Right));
        assert_eq!(p.representative("c"), None);
        assert_eq!(branch(p.layout("x").unwrap()), (a, Right, 0.7));
        p.focus("a");
        assert_eq!(p.representative("b"), Some("y"));
        p.close("b");
        p.close("y");
        for name in ["b", "y"] {
            assert!(!p.split("a", name.into(), Right));
        }
        assert_eq!(p.representative("a"), Some("a"));
        assert_eq!(p.source("x"), "a");
    }

    #[test]
    fn layout_order_background_close_and_adjacent_focus() {
        let mut p = Panes::default();
        assert!(p.split("a", "b".into(), Right));
        assert!(p.split("a", "c".into(), Down));
        assert!(p.split("c", "d".into(), Right));
        for (i, tab) in ["a", "c", "d", "b"].iter().enumerate() {
            assert_eq!(p.number(tab), Some(i + 1));
        }
        p.focus("c");
        assert_eq!(p.close("b").as_deref(), Some("d"));
        assert_eq!(p.representative("a"), Some("c"));
        p.focus("a");
        assert_eq!(p.close("a").as_deref(), Some("c"));
        assert_eq!(p.representative("a"), Some("c"));
        assert_eq!(p.number("c"), Some(1));
        assert_eq!(p.number("d"), Some(2));
        assert_eq!(p.number("b"), None);
    }

    #[test]
    fn promotion_and_resplit_preserve_surviving_branch() {
        let mut p = Panes::default();
        assert!(p.split("a", "b".into(), Right));
        assert!(p.split("b", "c".into(), Down));
        let root = p.layout("a").unwrap();
        let old = branch(root).0;
        let Node::Branch { second, .. } = root else {
            unreachable!()
        };
        let kept = branch(second).0;
        assert!(p.set_ratio(kept, 0.35));
        p.close("a");
        assert!(!p.set_ratio(old, 0.6));
        assert!(p.split("b", "d".into(), Right));
        let root = p.layout("b").unwrap();
        assert_eq!(branch(root), (kept, Down, 0.35));
        let Node::Branch { first, .. } = root else {
            unreachable!()
        };
        let fresh = branch(first).0;
        assert_ne!(fresh, old);
        assert_ne!(fresh, kept);
        p.close("d");
        assert!(!p.set_ratio(fresh, 0.6));
        assert_eq!(branch(p.layout("c").unwrap()), (kept, Down, 0.35));
    }

    #[test]
    fn restore_and_drag_only_change_the_requested_profile() {
        let mut p = Panes::default();
        assert!(p.split("a", "ax".into(), Axis::Right));
        assert!(p.split("b", "bx".into(), Axis::Down));
        assert!(!p.restore_primary("a"));
        assert_eq!(p.close("a").as_deref(), Some("ax"));
        assert!(p.restore_primary("a"));
        assert_eq!(p.number("a"), Some(2));
        assert_eq!(p.representative("a"), Some("a"));
        assert!(!p.reorder("ax", &["ax".into(), "ax".into()]));
        assert!(p.reorder("ax", &["a".into(), "b".into(), "ax".into(), "bx".into()]));
        assert_eq!(p.number("a"), Some(1));
        assert_eq!(p.number("ax"), Some(2));
        assert_eq!(p.number("b"), Some(1));
        assert_eq!(p.number("bx"), Some(2));
        assert_eq!(p.representative("b"), Some("bx"));
    }

    #[test]
    fn ratios_reject_nonfinite_and_clamp_extremes() {
        let mut p = Panes::default();
        assert!(p.split("a", "x".into(), Right));
        let id = branch(p.layout("x").unwrap()).0;
        assert!(!p.set_ratio(id + 1, 0.4));
        for r in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(!p.set_ratio(id, r));
        }
        assert_eq!(branch(p.layout("x").unwrap()).2, 0.5);
        for (r, expected) in [(f32::MIN, 0.1), (f32::MAX, 0.9), (0.42, 0.42)] {
            assert!(p.set_ratio(id, r));
            assert_eq!(branch(p.layout("x").unwrap()).2, expected);
        }
    }
}
