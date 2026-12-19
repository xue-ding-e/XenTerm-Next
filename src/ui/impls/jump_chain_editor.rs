//! Ordered bastion routes. The view uses stable session IDs and never copies
//! credentials; each hop continues using its saved authentication settings.
use super::session_editor::SessionEditor;
use crate::{
    config::{AuthMethod, ConfigStore, SessionKind},
    core::SessionDraft,
};
use gpui_kit::component::Disableable;
use gpui_kit::{
    assets::IconName,
    component::{
        button::{Button, ButtonVariants},
        h_flex,
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        setting::{SettingField, SettingGroup, SettingItem, SettingPage},
        tooltip::Tooltip,
        v_flex, ActiveTheme, Sizable as _,
    },
    div,
    prelude::*,
    px, AnyElement, AnyView, App, Axis, IntoElement, Pixels, SharedString, WeakEntity, Window,
};
use std::{cell::RefCell, rc::Rc};

fn menu_width(window: &Window) -> Pixels {
    (window.viewport_size().width - px(32.))
        .min(px(560.))
        .max(px(0.))
}

fn bounded_menu(menu: PopupMenu, window: &Window) -> PopupMenu {
    let width = menu_width(window);
    menu.min_w(width)
        .max_w(width)
        .max_h((window.viewport_size().height * 0.5).min(px(320.)))
        // PopupMenu only applies max_h when scrolling is enabled.
        .scrollable(true)
}

/// Keep the complete value available without letting the tooltip itself grow
/// wider than the window. Long unbroken hostnames wrap at character boundaries.
fn full_label_tooltip(label: String, window: &mut Window, cx: &mut App) -> AnyView {
    let width = (window.viewport_size().width - px(64.))
        .min(px(520.))
        .max(px(0.));
    Tooltip::element(move |_, _| {
        div()
            .debug_selector(|| "jump-full-label-tooltip".into())
            .w(width)
            .whitespace_normal()
            .child(label.clone())
    })
    .build(window, cx)
}

fn candidate_item(candidate: &Candidate, window: &Window) -> PopupMenuItem {
    let width = (menu_width(window) - px(32.)).max(px(0.));
    let selector = format!("jump-menu-label-{}", candidate.id);
    let group_selector = format!("jump-menu-group-{}", candidate.id);
    let group = candidate.group.clone();
    let label = candidate.label.clone();
    let full_label = format!("{group} / {label}");
    // A plain PopupMenuItem label is not clipped by the menu's max_w. Bound
    // the text itself; keep the menu's own click and keyboard dispatch intact.
    PopupMenuItem::element(move |_, cx| {
        let tooltip = full_label.clone();
        let selector = selector.clone();
        let group_selector = group_selector.clone();
        h_flex()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .w(width)
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .gap_2()
            .aria_label(full_label.clone())
            // This is read-only overflow text, not an interactive popup. Native
            // tooltips keep the normal show delay but dismiss on leave/scroll.
            .tooltip(move |window, cx| full_label_tooltip(tooltip.clone(), window, cx))
            .child(
                h_flex()
                    .debug_selector(move || group_selector.clone())
                    .w((width * 0.28).min(px(144.)))
                    .flex_shrink_0()
                    .gap_1()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(gpui_kit::component::Icon::new(IconName::Folder).size_3())
                    .child(div().flex_1().min_w_0().truncate().child(group.clone())),
            )
            .child(div().flex_1().min_w_0().truncate().child(label.clone()))
    })
}

struct Candidate {
    id: String,
    group: String,
    label: String,
}

/// Mirror sidebar heading and row order, regardless of which folders happen
/// to be collapsed. Neither a target nor a non-SSH row is a valid bastion.
fn jump_candidates(store: &ConfigStore, target: &str) -> Vec<Candidate> {
    let mut groups = std::collections::HashMap::<&str, Vec<Candidate>>::new();
    for session in store.sessions() {
        if session.kind != SessionKind::Ssh || session.id.is_empty() || session.id == target {
            continue;
        }
        let group = if session.group.is_empty()
            || crate::config::is_reserved_session_group(session.group.trim())
        {
            "default"
        } else {
            &session.group
        };
        let auth = match session.auth {
            AuthMethod::Password => crate::i18n::t("密码", "Password"),
            AuthMethod::Key => crate::i18n::t("私钥", "Private key"),
            AuthMethod::KeyboardInteractive => crate::i18n::t("键盘交互", "Keyboard interactive"),
        };
        let address = if session.user.trim().is_empty() {
            session.host.clone()
        } else {
            format!("{}@{}", session.user, session.host)
        };
        groups.entry(group).or_default().push(Candidate {
            id: session.id.clone(),
            group: group.to_owned(),
            label: format!("{} · {}:{} · {}", session.name, address, session.port, auth),
        });
    }
    store
        .ordered_session_groups()
        .into_iter()
        .filter_map(|name| groups.remove(name.as_str()))
        .flatten()
        .collect()
}

fn candidate_menu(
    menu: PopupMenu,
    window: &Window,
    candidates: &[Candidate],
    selected: &[String],
    replacing: Option<usize>,
    choose: impl Fn(&str, &mut App) + Clone + 'static,
) -> PopupMenu {
    let mut menu = bounded_menu(menu, window);
    let mut heading = None;
    for candidate in candidates {
        if selected
            .iter()
            .enumerate()
            .any(|(i, id)| Some(i) != replacing && id == &candidate.id)
        {
            continue;
        }
        // Keep a folder column visible even when scrolled halfway through a
        // group. GPUI selects row zero on Down/wrap, so start with a real hop.
        if heading.is_some() && heading != Some(&candidate.group) {
            menu = menu.separator();
        }
        heading = Some(&candidate.group);
        let id = candidate.id.clone();
        let choose = choose.clone();
        menu =
            menu.item(candidate_item(candidate, window).on_click(move |_, _, cx| choose(&id, cx)));
    }
    menu
}

/// This is only a view filter. Choosing a folder never edits a route or
/// changes the expansion state of the main session list.
fn group_filter(
    candidates: &[Candidate],
    window: &mut Window,
    cx: &mut App,
) -> (Option<AnyElement>, Option<String>) {
    let mut groups: Vec<_> = candidates.iter().map(|c| c.group.clone()).collect();
    groups.dedup();
    if groups.len() < 2 {
        return (None, None);
    }
    let selection = window.use_keyed_state("jump-filter", cx, |_, _| None::<String>);
    let selected = selection
        .read(cx)
        .clone()
        .filter(|name| groups.contains(name));
    let all = crate::i18n::t("全部分组", "All groups");
    let label = selected.as_deref().unwrap_or(all).to_owned();
    let filter = Button::new("jump-group-filter")
        .debug_selector(|| "jump-group-filter".into())
        .icon(IconName::Folder)
        .accessibility_label(label.clone())
        .tooltip(label.clone())
        .child(div().max_w(px(170.)).truncate().child(label))
        .small()
        .outline()
        .dropdown_caret(true)
        .dropdown_menu_with_anchor(gpui_kit::Anchor::TopRight, move |menu, window, cx| {
            let width = menu_width(window).min(px(260.));
            let mut menu = menu
                .min_w(width)
                .max_w(width)
                .max_h((window.viewport_size().height * 0.5).min(px(320.)))
                .scrollable(true);
            let current = selection
                .read(cx)
                .as_ref()
                .filter(|name| groups.contains(name));
            for group in std::iter::once(None).chain(groups.iter().cloned().map(Some)) {
                let label = group.as_deref().unwrap_or(all).to_owned();
                let checked = current == group.as_ref();
                let selection = selection.clone();
                menu = menu.item(
                    PopupMenuItem::element(move |_, _| {
                        let full = label.clone();
                        div()
                            .id(SharedString::from(format!("jump-filter-label-{full}")))
                            .w((width - px(52.)).max(px(0.)))
                            .truncate()
                            .aria_label(label.clone())
                            .tooltip(move |window, cx| full_label_tooltip(full.clone(), window, cx))
                            .child(label.clone())
                    })
                    .checked(checked)
                    .on_click(move |_, _, cx| {
                        selection.update(cx, |selected, cx| {
                            *selected = group.clone();
                            cx.notify();
                        });
                    }),
                );
            }
            menu
        });
    (Some(filter.into_any_element()), selected)
}

fn route(draft: &SessionDraft, store: &ConfigStore) -> anyhow::Result<Vec<String>> {
    store
        .resolve_jump_chain(&draft.to_session(None))
        .map(|hops| hops.into_iter().rev().map(|hop| hop.id).collect())
}

/// Every explicit edit replaces only the target's route. Other sessions and
/// their nested routes remain untouched. Empty deliberately means direct.
fn set_route(draft: &mut SessionDraft, ids: Vec<String>) {
    draft.jump_session_id.clear();
    draft.jump_session_ids = ids;
}

fn edit_route(
    draft: &Rc<RefCell<SessionDraft>>,
    store: &Rc<RefCell<ConfigStore>>,
    editor: &WeakEntity<SessionEditor>,
    cx: &mut App,
    edit: impl FnOnce(&mut Vec<String>),
) {
    let resolved = route(&draft.borrow(), &store.borrow());
    if let Ok(mut ids) = resolved {
        edit(&mut ids);
        // A popup can outlive a profile refresh. Never install a missing or
        // non-SSH hop from the old menu or duplicate another hop.
        let store = store.borrow();
        if ids.iter().enumerate().all(|(index, id)| {
            !ids[..index].contains(id)
                && store
                    .get(id)
                    .is_some_and(|session| session.kind == SessionKind::Ssh)
        }) {
            set_route(&mut draft.borrow_mut(), ids);
        }
    }
    if let Some(editor) = editor.upgrade() {
        editor.update(cx, |editor, cx| editor.route_changed(cx));
    }
}

pub(super) fn page(
    draft: Rc<RefCell<SessionDraft>>,
    store: Rc<RefCell<ConfigStore>>,
    editor: WeakEntity<SessionEditor>,
) -> SettingPage {
    let field = SettingField::element(
        move |_: &gpui_kit::component::setting::RenderOptions,
              window: &mut gpui_kit::Window,
              cx: &mut App| {
            let current = route(&draft.borrow(), &store.borrow());
            let valid = current.is_ok();
            let ids = current.as_ref().cloned().unwrap_or_default();
            let target_id = draft.borrow().id.clone();
            let mut candidates = jump_candidates(&store.borrow(), &target_id);
            let (filter, selected_group) = group_filter(&candidates, window, cx);
            let theme = cx.theme();
            // Keep selected labels intact when filtering replacement choices.
            let labels: Vec<_> = ids
                .iter()
                .map(|id| {
                    candidates
                        .iter()
                        .find(|candidate| &candidate.id == id)
                        .map(|candidate| format!("{} / {}", candidate.group, candidate.label))
                        .unwrap_or_else(|| id.clone())
                })
                .collect();
            if let Some(group) = selected_group {
                candidates.retain(|candidate| candidate.group == group);
            }
            let candidates = Rc::new(candidates);
            let mut rows: Vec<AnyElement> = Vec::new();
            for (index, label) in labels.into_iter().enumerate() {
                let can_replace = candidates
                    .iter()
                    .any(|c| c.id == ids[index] || !ids.contains(&c.id));
                let choices = candidates.clone();
                let selected = ids.clone();
                let d = draft.clone();
                let s = store.clone();
                let e = editor.clone();
                // This is a menu-only trigger, not DropdownButton's separate
                // action half plus caret. The entire displayed hop opens it.
                let choose =
                    Button::new(SharedString::from(format!("jump-select-trigger-{index}")))
                        .debug_selector(move || format!("jump-select-trigger-{index}"))
                        .w_full()
                        .min_w_0()
                        .disabled(!can_replace)
                        .accessibility_label(label.clone())
                        .child({
                            let tooltip = label.clone();
                            div()
                                .id("label-value")
                                .debug_selector(move || format!("jump-selected-label-{index}"))
                                .w_full()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                // Do not retain the native hoverable tooltip's
                                // 500 ms hide grace over adjacent jump rows.
                                .tooltip(move |window, cx| {
                                    full_label_tooltip(tooltip.clone(), window, cx)
                                })
                                .child(label)
                        })
                        .outline()
                        .dropdown_caret(true)
                        .dropdown_menu_with_anchor(
                            gpui_kit::Anchor::TopLeft,
                            move |menu, window, _| {
                                let (d, s, e) = (d.clone(), s.clone(), e.clone());
                                candidate_menu(
                                    menu,
                                    window,
                                    &choices,
                                    &selected,
                                    Some(index),
                                    move |id, cx| {
                                        edit_route(&d, &s, &e, cx, |ids| {
                                            if let Some(slot) = ids.get_mut(index) {
                                                *slot = id.to_owned();
                                            }
                                        });
                                    },
                                )
                            },
                        );
                let mut row = h_flex()
                    .debug_selector(move || format!("jump-row-{index}"))
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_sm()
                            .child(format!("{}", index + 1)),
                    )
                    .child(div().flex_1().min_w_0().child(choose));
                for (suffix, icon, label, offset, disabled) in [
                    (
                        "up",
                        IconName::ArrowUp,
                        crate::i18n::t("向前移动", "Move earlier"),
                        -1_i32,
                        index == 0,
                    ),
                    (
                        "down",
                        IconName::ArrowDown,
                        crate::i18n::t("向后移动", "Move later"),
                        1,
                        index + 1 == ids.len(),
                    ),
                ] {
                    let d = draft.clone();
                    let s = store.clone();
                    let e = editor.clone();
                    row = row.child(
                        Button::new(SharedString::from(format!("jump-{suffix}-{index}")))
                            .debug_selector(move || format!("jump-{suffix}-{index}"))
                            .icon(icon)
                            .ghost()
                            .small()
                            .flex_shrink_0()
                            .disabled(disabled)
                            .tooltip(label)
                            .accessibility_label(label)
                            .on_click(move |_, _, cx| {
                                edit_route(&d, &s, &e, cx, |ids| {
                                    let next = index as i32 + offset;
                                    if next >= 0 && (next as usize) < ids.len() && index < ids.len()
                                    {
                                        ids.swap(index, next as usize);
                                    }
                                })
                            }),
                    );
                }
                let d = draft.clone();
                let s = store.clone();
                let e = editor.clone();
                row = row.child(
                    Button::new(SharedString::from(format!("jump-remove-{index}")))
                        .debug_selector(move || format!("jump-remove-{index}"))
                        .icon(IconName::Trash)
                        .ghost()
                        .small()
                        .flex_shrink_0()
                        .tooltip(crate::i18n::t("移除此跳板", "Remove this hop"))
                        .accessibility_label(crate::i18n::t("移除此跳板", "Remove this hop"))
                        .on_click(move |_, _, cx| {
                            edit_route(&d, &s, &e, cx, |ids| {
                                if index < ids.len() {
                                    ids.remove(index);
                                }
                            })
                        }),
                );
                rows.push(row.into_any_element());
            }
            let can_add =
                valid && ids.len() < 16 && candidates.iter().any(|c| !ids.contains(&c.id));
            let selected = ids.clone();
            let d = draft.clone();
            let s = store.clone();
            let e = editor.clone();
            let add = Button::new("jump-add-trigger")
                .debug_selector(|| "jump-add-trigger".into())
                .icon(IconName::Plus)
                .label(crate::i18n::t("添加跳板", "Add bastion"))
                .outline()
                .dropdown_caret(true)
                .disabled(!can_add)
                .dropdown_menu_with_anchor(gpui_kit::Anchor::TopLeft, move |menu, window, _| {
                    let (d, s, e) = (d.clone(), s.clone(), e.clone());
                    candidate_menu(menu, window, &candidates, &selected, None, move |id, cx| {
                        edit_route(&d, &s, &e, cx, |ids| {
                            if ids.len() < 16 && !ids.iter().any(|chosen| chosen == id) {
                                ids.push(id.to_owned());
                            }
                        });
                    })
                });
            let d = draft.clone();
            let e = editor.clone();
            let clear = Button::new("jump-clear")
                .label(crate::i18n::t(
                    "清空并直连",
                    "Clear route / connect directly",
                ))
                .ghost()
                .disabled(valid && ids.is_empty())
                .on_click(move |_, _, cx| {
                    set_route(&mut d.borrow_mut(), Vec::new());
                    if let Some(e) = e.upgrade() {
                        e.update(cx, |editor, cx| editor.route_changed(cx));
                    }
                });
            let path = if ids.is_empty() {
                crate::i18n::t("本机 → 目标", "This computer → target").to_owned()
            } else {
                format!(
                    "{} → {} → {}",
                    crate::i18n::t("本机", "This computer"),
                    (1..=ids.len())
                        .map(|n| n.to_string())
                        .collect::<Vec<_>>()
                        .join(" → "),
                    crate::i18n::t("目标", "target")
                )
            };
            v_flex().w_full().min_w_0().gap_3()
            .child(h_flex().w_full().gap_2()
                .child(div().flex_1().min_w_0().text_sm().child(path))
                .children(filter))
            .child(div().text_xs().text_color(theme.muted_foreground).child(crate::i18n::t(
                "按连接顺序排列：最外层在前，目标前的跳板在后。每级使用自己的密码或私钥；上下按钮可任意调整顺序。",
                "Connection order: outermost first, target's nearest bastion last. Each hop uses its own password or key. Move rows up or down to reorder.")))
            .when_some(current.err(), |list, error| list.child(div().text_sm().child(format!("{}: {error}", crate::i18n::t("链路无效，请清空重建或修复引用的会话", "Invalid route: repair the referenced session or clear and rebuild")))))
            .children(rows)
            .child(h_flex().flex_wrap().gap_2().child(div().debug_selector(|| "jump-add-control".into()).child(add)).child(clear))
            .into_any_element()
        },
    );
    SettingPage::new(crate::i18n::t("多级跳板", "SSH bastions")).group(
        SettingGroup::new().item(
            // A route is a full-width table. The horizontal settings layout leaves
            // its field intrinsically sized, so a long label can push controls out.
            SettingItem::new(crate::i18n::t("连接链路", "Connection route"), field)
                .layout(Axis::Vertical),
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_route_edit_clears_legacy_link_and_supports_reorder_remove() {
        let mut draft = SessionDraft::new_ssh();
        draft.jump_session_id = "legacy".into();
        set_route(&mut draft, vec!["outer".into(), "inner".into()]);
        assert!(draft.jump_session_id.is_empty());
        let mut ids = draft.jump_session_ids.clone();
        ids.swap(0, 1);
        set_route(&mut draft, ids);
        assert_eq!(draft.jump_session_ids, ["inner", "outer"]);
        set_route(&mut draft, Vec::new());
        assert!(draft.to_session(None).jump_session_id.is_empty());
        assert!(draft.to_session(None).jump_session_ids.is_empty());
    }
}

#[cfg(test)]
mod ui_tests {
    use super::*;
    use crate::config::{ConfigFile, SavedState, Session};
    use gpui_kit::{
        component::{setting::Settings, Root},
        gpui::{TestAppContext, VisualTestContext},
        point, px,
        test::TestWindowExt as _,
        Context, Entity, Render, Window,
    };
    use std::time::Duration;

    struct Probe {
        draft: Rc<RefCell<SessionDraft>>,
        store: Rc<RefCell<ConfigStore>>,
        editor: Entity<SessionEditor>,
        width: Option<f32>,
    }
    impl Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .debug_selector(|| "jump-editor-bounds".into())
                .size_full()
                .when_some(self.width, |this, width| this.w(px(width)).h(px(580.)))
                .child(Settings::new("jump-route-probe").page(page(
                    self.draft.clone(),
                    self.store.clone(),
                    self.editor.downgrade(),
                )))
        }
    }
    fn session(id: &str, legacy: &str) -> Session {
        let mut value = Session::new_empty();
        value.id = id.into();
        value.name = id.into();
        value.host = format!("{id}.example");
        value.jump_session_id = legacy.into();
        value
    }

    fn long_route_fixture(
        cx: &mut TestAppContext,
        count: usize,
        width: f32,
    ) -> (Entity<Probe>, &mut VisualTestContext) {
        let mut sessions: Vec<_> = (0..16)
            .map(|index| {
                let mut hop = session(&format!("hop-{index:02}"), "");
                hop.name = format!(
                    "跳板{index:02}｜合成测试-外层入口-Bastion-Gateway-{}",
                    "LongName".repeat(10)
                );
                hop.host = format!(
                    "hop-{index:02}.{}.documentation-only.invalid",
                    "long-region-name.".repeat(8)
                );
                hop.user = "qa_fixture".into();
                hop
            })
            .collect();
        let mut target = session("target", "");
        target.jump_session_ids = sessions
            .iter()
            .take(count)
            .map(|hop| hop.id.clone())
            .collect();
        sessions.push(target.clone());
        let draft = Rc::new(RefCell::new(SessionDraft::from_session(&target)));
        let store = Rc::new(RefCell::new(ConfigStore {
            path: std::env::temp_dir()
                .join(format!("xenterm-jump-layout-{}.db", uuid::Uuid::new_v4())),
            backup_dir: None,
            cache: ConfigFile {
                sessions,
                ..Default::default()
            },
            key: [0; 32],
            keyring_enabled: false,
            saved_state: std::sync::Mutex::new(SavedState::default()).into(),
        }));
        let mut probe = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                let editor = cx.new(|_| SessionEditor::edit(store.clone(), target));
                Probe {
                    draft,
                    store,
                    editor,
                    width: Some(width),
                }
            });
            probe = Some(view.clone());
            Root::new(view, window, cx)
        });
        draw(cx);
        (probe.unwrap(), cx)
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
    }

    fn hover_fixture(
        cx: &mut TestAppContext,
        count: usize,
    ) -> (Entity<Probe>, &mut VisualTestContext) {
        let (view, cx) = long_route_fixture(cx, count, 640.);
        view.update(cx, |probe, cx| {
            // All labels and endpoints are synthetic. No transport is opened.
            for (index, session) in probe
                .store
                .borrow_mut()
                .cache
                .sessions
                .iter_mut()
                .enumerate()
            {
                session.name = format!(
                    "Synthetic jump host {index:02} {}",
                    "overflow-label-".repeat(8)
                );
                session.host = format!("192.0.2.{}", index + 1);
            }
            cx.notify();
        });
        settle_hover_frames(cx);
        (view, cx)
    }

    fn settle_hover_frames(cx: &mut VisualTestContext) {
        // Retire the buffered frame and let native prepaint reevaluate visibility.
        // No time advances here: dismissal must not wait for a hide timer.
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update(|window, cx| {
                window.refresh();
                window.simulate_next_frame(cx);
                window.draw(cx).clear(cx);
            });
        }
        cx.run_until_parked();
    }

    fn advance_hover_clock(cx: &mut VisualTestContext, millis: u64) {
        cx.executor().advance_clock(Duration::from_millis(millis));
        settle_hover_frames(cx);
    }

    fn assert_no_label_tooltip(cx: &mut VisualTestContext) {
        assert!(
            cx.debug_bounds("jump-full-label-tooltip").is_none(),
            "read-only jump label tooltip must disappear without advancing the hide clock"
        );
    }

    fn hover_label(cx: &mut VisualTestContext, selector: &'static str) -> gpui_kit::Point<Pixels> {
        let bounds = cx.debug_bounds(selector).expect("visible jump label");
        // Stay left of the popup so switching rows tests the actual next label,
        // not an old tooltip visually covering the middle of the next row.
        let position = point(bounds.left() + px(4.), bounds.center().y);
        cx.simulate_mouse_move(position, None, Default::default());
        settle_hover_frames(cx);
        position
    }

    fn show_label_tooltip(
        cx: &mut VisualTestContext,
        selector: &'static str,
    ) -> gpui_kit::Point<Pixels> {
        let position = hover_label(cx, selector);
        assert_no_label_tooltip(cx);
        advance_hover_clock(cx, 499);
        assert_no_label_tooltip(cx);
        advance_hover_clock(cx, 1);
        assert!(cx.debug_bounds("jump-full-label-tooltip").is_some());
        position
    }

    #[gpui_kit::gpui::test]
    fn jump_hover_selected_label_dismisses_without_hide_grace(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_, cx) = hover_fixture(cx, 2);
        for enter_tooltip in [false, true] {
            let position = show_label_tooltip(cx, "jump-selected-label-0");
            let tooltip = cx.debug_bounds("jump-full-label-tooltip").unwrap();
            let leave = if enter_tooltip {
                // Merely entering this read-only tooltip must not keep it alive.
                point(tooltip.right() - px(1.), tooltip.bottom() - px(1.))
            } else {
                point(px(2.), px(2.))
            };
            let label = cx.debug_bounds("jump-selected-label-0").unwrap();
            assert!(!label.contains(&leave));
            assert!(!cx
                .debug_bounds("jump-selected-label-1")
                .unwrap()
                .contains(&leave));
            cx.simulate_mouse_move(leave, None, Default::default());
            settle_hover_frames(cx);
            assert_no_label_tooltip(cx);
            advance_hover_clock(cx, 500);
            assert_no_label_tooltip(cx);
            assert!(position != leave);
        }
    }

    #[gpui_kit::gpui::test]
    fn jump_hover_switching_rows_cancels_pending_show_and_restarts_delay(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_, cx) = hover_fixture(cx, 2);
        hover_label(cx, "jump-selected-label-0");
        advance_hover_clock(cx, 200);
        hover_label(cx, "jump-selected-label-1");
        advance_hover_clock(cx, 300);
        assert_no_label_tooltip(cx); // The first row's original deadline passed.
        advance_hover_clock(cx, 199);
        assert_no_label_tooltip(cx);
        advance_hover_clock(cx, 1);
        assert!(cx.debug_bounds("jump-full-label-tooltip").is_some());
        // A visible old row must vanish immediately, not survive over the new one.
        hover_label(cx, "jump-selected-label-0");
        assert_no_label_tooltip(cx);
        advance_hover_clock(cx, 499);
        assert_no_label_tooltip(cx);
        advance_hover_clock(cx, 1);
        assert!(cx.debug_bounds("jump-full-label-tooltip").is_some());
    }

    #[gpui_kit::gpui::test]
    fn jump_hover_selected_label_closes_before_menu_opens(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_, cx) = hover_fixture(cx, 2);
        let position = show_label_tooltip(cx, "jump-selected-label-0");
        cx.simulate_click(position, Default::default());
        settle_hover_frames(cx);
        assert_no_label_tooltip(cx);
        assert!(cx.update(|window, _| window.try_find("popup-menu").is_some()));
        cx.simulate_keystrokes("escape");
        settle_hover_frames(cx);
        assert!(cx.update(|window, _| window.try_find("popup-menu").is_none()));
        advance_hover_clock(cx, 500);
        assert_no_label_tooltip(cx);
    }

    #[gpui_kit::gpui::test]
    fn jump_hover_candidate_label_dismisses_on_leave_scroll_and_menu_close(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        for action in [
            "leave",
            "scroll",
            "escape",
            "select",
            "outside",
            "close-pending",
        ] {
            let (_, cx) = hover_fixture(cx, 0);
            let add = cx.debug_bounds("jump-add-trigger").unwrap();
            cx.simulate_click(add.center(), Default::default());
            settle_hover_frames(cx);
            let position = if action == "close-pending" {
                let position = hover_label(cx, "jump-menu-label-hop-00");
                advance_hover_clock(cx, 250);
                assert_no_label_tooltip(cx);
                position
            } else {
                show_label_tooltip(cx, "jump-menu-label-hop-00")
            };
            match action {
                "leave" => cx.simulate_mouse_move(point(px(2.), px(2.)), None, Default::default()),
                "scroll" => cx.simulate_event(gpui_kit::ScrollWheelEvent {
                    position,
                    delta: gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-120.))),
                    modifiers: Default::default(),
                    touch_phase: gpui_kit::TouchPhase::Moved,
                }),
                "escape" | "close-pending" => cx.simulate_keystrokes("escape"),
                "select" => cx.simulate_click(position, Default::default()),
                "outside" => cx.simulate_click(point(px(2.), px(2.)), Default::default()),
                _ => unreachable!(),
            }
            settle_hover_frames(cx);
            assert_no_label_tooltip(cx);
            // Closing the popup must not let a canceled tooltip appear later.
            cx.simulate_keystrokes("escape");
            advance_hover_clock(cx, 500);
            assert_no_label_tooltip(cx);
            assert!(cx.update(|window, _| window.try_find("popup-menu").is_none()));
        }
    }

    #[gpui_kit::gpui::test]
    fn jump_hover_owner_removal_cancels_pending_and_visible_tooltips(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        for visible in [false, true] {
            let (_, cx) = hover_fixture(cx, 2);
            hover_label(cx, "jump-selected-label-0");
            advance_hover_clock(cx, if visible { 500 } else { 250 });
            assert_eq!(
                cx.debug_bounds("jump-full-label-tooltip").is_some(),
                visible
            );
            // Dialog dismissal removes the editor subtree. Exercise that teardown
            // with a stationary pointer, not a mouse leave hiding it incidentally.
            cx.update(|window, cx| {
                window.replace_root(cx, |_, _| gpui_kit::EmptyView);
            });
            settle_hover_frames(cx);
            assert_no_label_tooltip(cx);
            advance_hover_clock(cx, 1000);
            assert_no_label_tooltip(cx);
        }
    }

    #[gpui_kit::gpui::test]
    fn jump_hover_invalid_route_removal_does_not_leave_a_tooltip_on_disabled_add(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        for visible in [false, true] {
            let (view, cx) = hover_fixture(cx, 2);
            hover_label(cx, "jump-selected-label-0");
            advance_hover_clock(cx, if visible { 500 } else { 250 });
            assert_eq!(
                cx.debug_bounds("jump-full-label-tooltip").is_some(),
                visible
            );
            view.update(cx, |probe, cx| {
                probe.draft.borrow_mut().jump_session_ids = vec!["missing-synthetic-hop".into()];
                cx.notify();
            });
            settle_hover_frames(cx);
            assert!(cx.debug_bounds("jump-selected-label-0").is_none());
            assert_no_label_tooltip(cx);
            advance_hover_clock(cx, 1000);
            assert_no_label_tooltip(cx);
            // Invalid routes remove selected-row tooltip owners and disable Add;
            // selected rows themselves have no independent disabled state.
            let add = cx.debug_bounds("jump-add-trigger").unwrap();
            cx.simulate_click(add.center(), Default::default());
            settle_hover_frames(cx);
            assert!(cx.update(|window, _| window.try_find("popup-menu").is_none()));
            assert_no_label_tooltip(cx);
        }
    }

    #[gpui_kit::gpui::test]
    fn long_jump_routes_keep_all_controls_inside_the_editor(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        const CONTROLS: [[&str; 3]; 5] = [
            ["jump-up-0", "jump-down-0", "jump-remove-0"],
            ["jump-up-1", "jump-down-1", "jump-remove-1"],
            ["jump-up-2", "jump-down-2", "jump-remove-2"],
            ["jump-up-3", "jump-down-3", "jump-remove-3"],
            ["jump-up-4", "jump-down-4", "jump-remove-4"],
        ];
        for width in [900., 640.] {
            for count in [1, 2, 5] {
                let (_, cx) = long_route_fixture(cx, count, width);
                let editor = cx.debug_bounds("jump-editor-bounds").unwrap();
                for controls in CONTROLS.iter().take(count) {
                    for control in controls {
                        let bounds = cx.debug_bounds(control).unwrap();
                        assert!(bounds.size.width >= px(20.) && bounds.size.height >= px(20.));
                        assert!(bounds.left() >= editor.left() && bounds.right() <= editor.right(),
                            "{count} hops at {width}px: {control} is outside editor: {bounds:?} vs {editor:?}");
                        assert!(bounds.top() >= editor.top() && bounds.bottom() <= editor.bottom());
                    }
                }
            }
        }
    }

    #[gpui_kit::gpui::test]
    fn both_jump_menus_follow_manual_group_order_and_skip_non_ssh(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (view, cx) = long_route_fixture(cx, 0, 640.);
        view.update(cx, |probe, cx| {
            let mut store = probe.store.borrow_mut();
            store.cache.session_group_order = Some(vec!["Z".into(), "default".into(), "A".into()]);
            store.cache.collapsed_session_groups = Some(vec!["Z".into()]);
            for session in &mut store.cache.sessions {
                session.group = match session.id.as_str() {
                    "hop-00" => "A",
                    "hop-01" | "hop-03" => "Z",
                    "hop-02" => "",
                    "target" => "target-only",
                    _ => {
                        session.kind = SessionKind::Telnet;
                        "other"
                    }
                }
                .into();
            }
            cx.notify();
        });
        draw(cx);
        for trigger in ["jump-add-trigger", "jump-select-trigger-0"] {
            let button = cx.debug_bounds(trigger).unwrap();
            cx.simulate_click(button.center(), Default::default());
            draw(cx);
            let mut previous = px(0.);
            for id in [
                "jump-menu-label-hop-01",
                "jump-menu-label-hop-03",
                "jump-menu-label-hop-02",
                "jump-menu-label-hop-00",
            ] {
                let bounds = cx.debug_bounds(id).unwrap();
                assert!(bounds.top() > previous, "{trigger} misplaced {id}");
                previous = bounds.top();
            }
            assert!(cx.debug_bounds("jump-menu-label-target").is_none());
            assert!(cx.debug_bounds("jump-menu-label-hop-04").is_none());
            assert!(cx.debug_bounds("jump-menu-group-hop-01").is_some());
            // The first Down must land on a candidate, not a folder label.
            cx.simulate_keystrokes("down enter");
            draw(cx);
            view.read_with(cx, |probe, _| {
                assert_eq!(probe.draft.borrow().jump_session_ids, ["hop-01"]);
            });
        }
        // All groups, Z, default, A. The filter narrows both popups without
        // dropping the currently selected Z hop or unfolding the sidebar.
        let filter = cx.debug_bounds("jump-group-filter").unwrap();
        cx.simulate_click(filter.center(), Default::default());
        draw(cx);
        cx.simulate_keystrokes("down down down down enter");
        draw(cx);
        for trigger in ["jump-add-trigger", "jump-select-trigger-0"] {
            let bounds = cx.debug_bounds(trigger).unwrap();
            cx.simulate_click(bounds.center(), Default::default());
            draw(cx);
            assert!(cx.debug_bounds("jump-menu-label-hop-00").is_some());
            assert!(cx.debug_bounds("jump-menu-label-hop-02").is_none());
            assert!(cx.debug_bounds("jump-menu-label-hop-03").is_none());
            cx.simulate_keystrokes("escape");
            draw(cx);
        }
        view.read_with(cx, |probe, _| {
            assert_eq!(probe.draft.borrow().jump_session_ids, ["hop-01"]);
            assert_eq!(
                probe.store.borrow().collapsed_session_groups().unwrap(),
                ["Z"]
            );
        });
    }

    #[gpui_kit::gpui::test]
    fn long_jump_menu_is_bounded_and_keyboard_can_select_the_last_candidate(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let (view, cx) = long_route_fixture(cx, 0, 640.);
        let add = cx.debug_bounds("jump-add-trigger").unwrap();
        cx.simulate_click(add.center(), gpui_kit::Modifiers::default());
        draw(cx);
        assert!(
            view.read_with(cx, |probe, _| probe
                .draft
                .borrow()
                .jump_session_ids
                .is_empty()),
            "opening the add menu must not add a hop"
        );
        let menu = cx.update(|window, _| window.find("popup-menu").bounds());
        let viewport = cx.update(|window, _| window.viewport_size());
        assert!(
            menu.size.width <= px(562.) && menu.size.height <= px(322.),
            "{menu:?}"
        );
        assert!(menu.left() >= px(0.) && menu.right() <= viewport.width);
        assert!(menu.top() >= px(0.) && menu.bottom() <= viewport.height);
        let label = cx.debug_bounds("jump-menu-label-hop-00").unwrap();
        assert!(label.size.width <= px(528.) && label.right() <= menu.right());
        // The popup retains native keyboard navigation and scroll-to-selection.
        for _ in 0..16 {
            cx.simulate_keystrokes("down");
        }
        draw(cx);
        cx.simulate_keystrokes("enter");
        view.update(cx, |probe, cx| {
            assert_eq!(probe.draft.borrow().jump_session_ids, ["hop-15"]);
            assert!(probe
                .store
                .borrow()
                .get("target")
                .unwrap()
                .jump_session_ids
                .is_empty());
            cx.notify();
        });
        draw(cx);
        assert!(cx.update(|window, _| window.try_find("popup-menu").is_none()));
        let add = cx.debug_bounds("jump-add-trigger").unwrap();
        cx.simulate_click(add.center(), gpui_kit::Modifiers::default());
        draw(cx);
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(cx.update(|window, _| window.try_find("popup-menu").is_none()));
        view.read_with(cx, |probe, _| {
            assert_eq!(probe.draft.borrow().jump_session_ids, ["hop-15"])
        });
    }

    #[gpui_kit::gpui::test]
    fn long_jump_rows_keep_reorder_replace_and_remove_clicks_working(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (view, cx) = long_route_fixture(cx, 5, 640.);
        let down = cx.debug_bounds("jump-down-0").unwrap();
        cx.simulate_click(down.center(), gpui_kit::Modifiers::default());
        view.update(cx, |probe, cx| {
            assert_eq!(
                probe.draft.borrow().jump_session_ids,
                ["hop-01", "hop-00", "hop-02", "hop-03", "hop-04"]
            );
            cx.notify();
        });
        draw(cx);
        let trigger = cx.debug_bounds("jump-select-trigger-0").unwrap();
        cx.simulate_click(trigger.center(), gpui_kit::Modifiers::default());
        draw(cx);
        let candidate = cx.debug_bounds("jump-menu-label-hop-05").unwrap();
        cx.simulate_click(candidate.center(), gpui_kit::Modifiers::default());
        view.update(cx, |probe, cx| {
            assert_eq!(probe.draft.borrow().jump_session_ids[0], "hop-05");
            cx.notify();
        });
        draw(cx);
        let remove = cx.debug_bounds("jump-remove-4").unwrap();
        cx.simulate_click(remove.center(), gpui_kit::Modifiers::default());
        view.update(cx, |probe, cx| {
            assert_eq!(
                probe.draft.borrow().jump_session_ids,
                ["hop-05", "hop-00", "hop-02", "hop-03"]
            );
            assert_eq!(
                probe.store.borrow().get("target").unwrap().jump_session_ids,
                ["hop-00", "hop-01", "hop-02", "hop-03", "hop-04"]
            );
            cx.notify();
        });
        draw(cx);
    }

    #[gpui_kit::gpui::test]
    fn menu_only_jump_add_is_disabled_across_the_whole_trigger(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        for invalid_route in [false, true] {
            let (view, cx) = long_route_fixture(cx, 1, 640.);
            view.update(cx, |probe, cx| {
                if invalid_route {
                    probe.draft.borrow_mut().jump_session_ids = vec!["missing-hop".into()];
                } else {
                    // The only available candidate is already on the route.
                    probe
                        .store
                        .borrow_mut()
                        .cache
                        .sessions
                        .retain(|session| session.id == "hop-00" || session.id == "target");
                }
                cx.notify();
            });
            draw(cx);
            let before =
                view.read_with(cx, |probe, _| probe.draft.borrow().jump_session_ids.clone());
            let bounds = cx.debug_bounds("jump-add-trigger").unwrap();
            assert!(bounds.size.width > px(20.) && bounds.size.height > px(10.));
            for point in [
                bounds.center(),
                point(bounds.right() - px(3.), bounds.center().y),
            ] {
                cx.simulate_click(point, gpui_kit::Modifiers::default());
                draw(cx);
                assert!(
                    cx.update(|window, _| window.try_find("popup-menu").is_none()),
                    "disabled primary and caret must both refuse opening"
                );
                assert_eq!(
                    view.read_with(cx, |probe, _| probe.draft.borrow().jump_session_ids.clone()),
                    before
                );
                assert!(!view.read_with(cx, |probe, _| probe.store.borrow().path.exists()));
            }
        }
    }

    #[gpui_kit::gpui::test]
    fn jump_editor_reorders_legacy_chain_and_renders_without_mutating_saved_hops(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let target = session("target", "inner");
        let store = Rc::new(RefCell::new(ConfigStore {
            path: std::env::temp_dir().join(format!("xenterm-jump-ui-{}.db", uuid::Uuid::new_v4())),
            backup_dir: None,
            cache: ConfigFile {
                sessions: vec![
                    session("outer", ""),
                    session("inner", "outer"),
                    target.clone(),
                ],
                ..Default::default()
            },
            key: [0; 32],
            keyring_enabled: false,
            saved_state: std::sync::Mutex::new(SavedState::default()).into(),
        }));
        let draft = Rc::new(RefCell::new(SessionDraft::from_session(&target)));
        let (view, cx) = cx.add_window_view(move |_, cx| {
            let editor = cx.new(|_| SessionEditor::edit(store.clone(), target));
            Probe {
                draft,
                store,
                editor,
                width: None,
            }
        });
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        view.read_with(cx, |probe, _| {
            assert_eq!(
                route(&probe.draft.borrow(), &probe.store.borrow()).unwrap(),
                ["outer", "inner"]
            );
        });
        let down = cx
            .debug_bounds("jump-down-0")
            .expect("visible reorder button");
        cx.simulate_click(down.center(), gpui_kit::Modifiers::default());
        view.update(cx, |probe, cx| {
            assert_eq!(probe.draft.borrow().jump_session_ids, ["inner", "outer"]);
            assert!(probe.draft.borrow().jump_session_id.is_empty());
            assert_eq!(
                probe.store.borrow().get("inner").unwrap().jump_session_id,
                "outer"
            );
            assert_eq!(
                probe.store.borrow().get("target").unwrap().jump_session_id,
                "inner"
            );
            // The real editor is the observed owner; this isolated page probe
            // deliberately owns a separate entity, so refresh it explicitly.
            cx.notify();
        });
        for remaining in [1, 0] {
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
            });
            let remove = cx
                .debug_bounds("jump-remove-0")
                .expect("visible remove button");
            cx.simulate_click(remove.center(), gpui_kit::Modifiers::default());
            view.update(cx, |probe, cx| {
                assert_eq!(
                    route(&probe.draft.borrow(), &probe.store.borrow())
                        .unwrap()
                        .len(),
                    remaining
                );
                cx.notify();
            });
        }
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
    }
}
