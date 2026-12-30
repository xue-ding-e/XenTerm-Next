//! Resolve one visible tree path independently of checked rows and the list filter.
use super::*;

pub(super) struct Origin {
    pub(super) id: String,
    pub(super) branch: BrowseScope,
}

/// Exactly one tree path owns the navigation colour. A table row can have
/// several aliases, but it is never itself a set of tree selections.
pub(super) struct Highlight<'a> {
    pub(super) branch: BrowseScope,
    pub(super) item: Option<&'a str>,
}

type Shortcut = (BrowseScope, &'static str, Vec<SessionItem>);

impl<'a> Highlight<'a> {
    pub(super) fn resolve(state: &'a State, shortcuts: &[Shortcut]) -> Self {
        let manager = &state.manager;
        let terminal = state.workspace == Workspace::Terminal;
        let (id, origin) = if terminal {
            (state.selected.as_deref(), &manager.terminal_origin)
        } else {
            let table = &state.connection_table;
            let selected = if manager.checked.is_empty() && table.selected_len() == 1 {
                table.selected().next()
            } else {
                None
            };
            let id = if state.protocol_page == ProtocolPage::Forward {
                selected.and_then(|key| key.rsplit_once(":forward:").map(|(owner, _)| owner))
            } else {
                selected
            };
            (id, &manager.tree_origin)
        };
        let mut branch = state.browse_scope.clone();
        let mut item = None;
        if let Some(id) = id {
            let contains = |scope: &BrowseScope| {
                shortcuts.iter().any(|(kind, _, entries)| {
                    kind == scope && entries.iter().any(|entry| entry.id == id)
                })
            };
            let home = state
                .groups
                .iter()
                .find(|g| {
                    g.sessions
                        .iter()
                        .any(|entry| entry.id == id && state.matches_filter(entry, ""))
                })
                .map(|g| {
                    if g.name == "default" {
                        BrowseScope::All
                    } else {
                        BrowseScope::Group(g.name.clone())
                    }
                });
            if let Some(home) = home {
                let clicked = origin
                    .as_ref()
                    .filter(|o| o.id == id && (o.branch == home || contains(&o.branch)));
                // With no explicit tree click, follow a single table row in
                // its current view. A terminal tab defaults to its saved home.
                if let Some(origin) = clicked {
                    branch = origin.branch.clone();
                    item = Some(id);
                } else if terminal || matches!(branch, BrowseScope::All | BrowseScope::Group(_)) {
                    branch = home;
                    item = Some(id);
                } else if contains(&branch) {
                    item = Some(id);
                }
            }
        }
        // A collapsed ancestor is the only visible indication of a hidden
        // selection. Expanding it restores the original item automatically.
        let mut ancestor = branch.clone();
        for _ in 0..=state.groups.len() {
            if manager.collapsed_groups.contains(&ancestor) {
                branch = ancestor.clone();
                item = None;
            }
            let BrowseScope::Group(name) = &ancestor else {
                break;
            };
            let parent = groups::display(state, name).parent;
            if parent.is_empty() {
                break;
            }
            ancestor = BrowseScope::Group(parent);
        }
        Self { branch, item }
    }

    pub(super) fn folder(&self, scope: &BrowseScope) -> bool {
        self.item.is_none() && &self.branch == scope
    }
}

impl State {
    /// Rune calls on_select before on_open for the second pointer press.
    /// Capture the cursor from the preceding render so that an intervening
    /// Escape, filter change or clear cannot be mistaken for a double click.
    /// Enter and accessibility activation have no pointer click count.
    pub(super) fn table_activation(&self) -> impl Fn(&str, &Tx) -> bool + 'static {
        let cursor = self
            .connection_table
            .cursor()
            .filter(|id| self.connection_table.is_selected(id))
            .map(str::to_owned);
        move |id, tx| tx.press_clicks() == 0 || cursor.as_deref() == Some(id)
    }

    pub(super) fn has_row_selection(&self) -> bool {
        !self.manager.checked.is_empty()
            || self.connection_table.selected_len() != 0
            || self.connection_table.cursor().is_some()
    }

    pub(super) fn clear_checks(&mut self) {
        self.manager.tree_origin = None;
        self.manager.checked.clear();
        self.connection_table.reset_selection();
        self.manager.popup = None;
    }

    pub(super) fn sync_selection(&mut self) {
        self.manager.tree_origin = None;
        if self.connection_table.selected_len() > 1 {
            self.manager.checked = self
                .connection_table
                .selected()
                .map(str::to_owned)
                .collect();
        } else {
            self.manager.checked.clear();
        }
    }
}
