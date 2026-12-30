//! Per-profile tiling presets. Loading a profile never starts extra sessions.
//! Only the explicit restore action can turn a validated preset into PTYs.
use super::*;
use crate::config::{PaneDivision, TerminalLayout};
use rune_kit::{Menu, MenuItem};

// Bound the number of simultaneous logins that a single restore can request,
// including when reading layout data imported from a different installation.
const MAX_RESTORE_PANES: usize = 16;

fn capture(tree: &Node, selected: &str) -> Option<TerminalLayout> {
    fn visit(node: &Node, selected: &str, index: u16, layout: &mut TerminalLayout) -> Option<u16> {
        match node {
            Node::Leaf(tab) => {
                if tab == selected {
                    layout.focus = index;
                }
                index.checked_add(1)
            }
            Node::Branch {
                axis,
                ratio,
                first,
                second,
                ..
            } => {
                if layout.splits.len() + 1 >= MAX_RESTORE_PANES {
                    return None;
                }
                layout.splits.push(PaneDivision {
                    leaf: index,
                    below: *axis == Axis::Down,
                    first_per_mille: (*ratio * 1000.).round() as u16,
                });
                let next = visit(first, selected, index, layout)?;
                visit(second, selected, next, layout)
            }
        }
    }
    let mut result = TerminalLayout {
        focus: u16::MAX,
        splits: Vec::new(),
    };
    visit(tree, selected, 0, &mut result)?;
    valid(&result).then_some(result)
}

fn valid(layout: &TerminalLayout) -> bool {
    !layout.splits.is_empty()
        && layout.splits.len() < MAX_RESTORE_PANES
        && usize::from(layout.focus) <= layout.splits.len()
        && layout.splits.iter().enumerate().all(|(i, step)| {
            usize::from(step.leaf) <= i && (100..=900).contains(&step.first_per_mille)
        })
}

impl State {
    fn change_layout(&mut self, preset: Option<TerminalLayout>, tx: &mut Tx) {
        let Some(tab) = self.selected.as_deref() else {
            return;
        };
        let source = self.panes.source(tab).to_owned();
        let saved = self.save_display(|display| {
            if let Some(value) = preset {
                display.terminal_layouts.insert(source, value);
            } else {
                display.terminal_layouts.remove(&source);
            }
        });
        if !saved {
            self.manager
                .show_notice(t("分屏布局保存失败。", "Could not save the pane layout."));
        }
        self.reveal_terminal(tx);
    }

    fn restore_layout(&mut self, preset: &TerminalLayout, tx: &mut Tx) {
        let Some(original) = self.selected.clone() else {
            return;
        };
        if !valid(preset)
            || self.panes.layout(&original).is_some()
            || !self.active_aux().is_some_and(|a| a.connected)
            || !self.handles.contains_key(&original)
            || !self.confirm_endpoint(&original)
        {
            return;
        }
        let mut tabs = vec![original.clone()];
        for step in &preset.splits {
            let at = usize::from(step.leaf);
            let axis = if step.below { Axis::Down } else { Axis::Right };
            let ratio = f32::from(step.first_per_mille) / 1000.;
            let Some(new) = self.open_extra(&tabs[at], axis, ratio) else {
                // Roll back only tabs created by this request. An asynchronous
                // connection failure is instead shown in the affected pane.
                for tab in tabs.into_iter().skip(1).rev() {
                    self.close_tab(tab);
                }
                self.select(original);
                self.reveal_terminal(tx);
                return;
            };
            tabs.insert(at + 1, new);
        }
        self.select(tabs[usize::from(preset.focus)].clone());
        self.reveal_terminal(tx);
    }
}

enum LayoutAction {
    Save,
    Restore(TerminalLayout),
    Forget,
}

pub(super) fn commands(s: &State, mut menu: Menu) -> Menu {
    let Some(tab) = s.selected.as_deref() else {
        return menu;
    };
    if !s.selected_session().is_some_and(|item| supports(item.kind)) {
        return menu;
    }
    let source = s.panes.source(tab);
    let saved = s
        .store
        .borrow()
        .cache
        .connection_center
        .as_ref()
        .and_then(|display| display.terminal_layouts.get(source))
        .filter(|value| valid(value))
        .cloned();
    let generation = s.active_aux().map(|a| a.generation);
    let action = |label: String, choice: LayoutAction| {
        let tab = tab.to_owned();
        let id = match &choice {
            LayoutAction::Save => "save-pane-layout",
            LayoutAction::Restore(_) => "restore-pane-layout",
            LayoutAction::Forget => "forget-pane-layout",
        };
        MenuItem::new(label)
            .key(id)
            .on_select_tx(move |state: &mut State, tx| {
                state.manager.popup = None;
                if state.workspace != Workspace::Terminal
                    || state.selected.as_ref() != Some(&tab)
                    || state.active_aux().map(|a| a.generation) != generation
                {
                    return;
                }
                match &choice {
                    LayoutAction::Save => {
                        if let Some(current) = state
                            .panes
                            .layout(&tab)
                            .and_then(|tree| capture(tree, &tab))
                        {
                            state.change_layout(Some(current), tx);
                        }
                    }
                    LayoutAction::Restore(preset) => state.restore_layout(preset, tx),
                    LayoutAction::Forget => state.change_layout(None, tx),
                }
            })
    };
    if let Some(tree) = s.panes.layout(tab) {
        let shape = capture(tree, tab);
        let label = if shape.is_none() {
            t("可保存最多 16 个窗格", "Save up to 16 panes")
        } else {
            t("保存当前分屏布局", "Save pane layout")
        };
        menu = menu.item(
            action(label.into(), LayoutAction::Save)
                .aria_disabled(shape.is_none())
                .checked(shape.is_some() && shape == saved),
        );
    } else if let Some(preset) = saved.clone() {
        let count = preset.splits.len() + 1;
        let label = if crate::i18n::is_en() {
            format!("Restore {count} panes")
        } else {
            format!("恢复分屏布局（{count} 个窗格）")
        };
        menu = menu.item(
            action(label, LayoutAction::Restore(preset))
                .aria_disabled(!s.active_aux().is_some_and(|a| a.connected)),
        );
    }
    if saved.is_some() {
        menu = menu.item(action(
            t("移除保存的布局", "Forget pane layout").into(),
            LayoutAction::Forget,
        ));
    }
    menu
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_round_trip_has_no_shell_or_profile_identity() {
        let mut panes = panes::Panes::default();
        assert!(panes.split_at("hidden-session", "other-view".into(), Axis::Right, 0.34));
        assert!(panes.split_at("hidden-session", "below-left".into(), Axis::Down, 0.62));
        assert!(panes.split_at("other-view", "below-right".into(), Axis::Down, 0.75));
        let saved = capture(panes.layout("other-view").unwrap(), "below-right").unwrap();
        assert_eq!(saved.focus, 3);
        assert_eq!(
            saved
                .splits
                .iter()
                .map(|s| (s.leaf, s.below, s.first_per_mille))
                .collect::<Vec<_>>(),
            [(0, false, 340), (0, true, 620), (2, true, 750)]
        );
        let wire = serde_json::to_string(&saved).unwrap();
        for label in ["hidden-session", "other-view", "below-left", "below-right"] {
            assert!(!wire.contains(label));
        }
        assert_eq!(
            serde_json::from_str::<TerminalLayout>(&wire).unwrap(),
            saved
        );
    }

    #[test]
    fn invalid_presets_reject_before_a_single_session_is_opened() {
        let mut p = TerminalLayout {
            focus: 0,
            splits: vec![PaneDivision {
                leaf: 0,
                below: true,
                first_per_mille: 500,
            }],
        };
        assert!(valid(&p));
        p.splits[0].leaf = 1;
        assert!(!valid(&p));
        p.splits[0].leaf = 0;
        p.focus = 2;
        assert!(!valid(&p));
        p.focus = 0;
        p.splits[0].first_per_mille = 1000;
        assert!(!valid(&p));
        p.splits[0].first_per_mille = 500;
        p.splits.resize(MAX_RESTORE_PANES, p.splits[0].clone());
        assert!(!valid(&p));
    }
}
