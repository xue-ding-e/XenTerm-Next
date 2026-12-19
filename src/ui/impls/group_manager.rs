//! The group manager: the folders the session list files sessions under.
//!
//! ## Why a dialog rather than the heading's menu
//!
//! The original renames and deletes a group from a right-click on its heading, and this
//! shell tried that first. It did not work: the heading is a row of the list's own, and a
//! right-click on it resolved to the session *below* it, so the menu that opened was about
//! the wrong thing. Rather than leave two actions that cannot be reached, they live here —
//! one surface, reachable by construction, listing every group with what it holds.
//!
//! ## One form, adding or editing
//!
//! The same shape as the quick-command manager, and for the same reason: a dialog that
//! opens to edit and closes to add makes the user track which mode they are in. With one
//! form on screen, the difference is what the button says and whether a row is selected.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::{
    component::{
        button::{Button, ButtonVariants},
        h_flex,
        input::{Enter, Input, InputEvent, InputState},
        v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _,
    },
    div,
    prelude::*,
    px, AnyElement, Context, Entity, FontWeight, IntoElement, Render, SharedString, Subscription,
    Window,
};

// The full Lucide catalog rather than the component library's curated subset.
use gpui_kit::assets::IconName;
use gpui_kit::gpui::{EntityInputHandler as _, Focusable as _};

use crate::config::ConfigStore;

/// What the manager wants the shell to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum GroupManagerAction {
    /// The groups changed, so the list that shows them should be rebuilt.
    Saved,
}

fn removed_group_message() -> SharedString {
    crate::i18n::t(
        "此分组已在别处删除或更名。输入已保留，可复制后取消。",
        "This folder was removed or renamed elsewhere. Copy your draft before cancelling.",
    )
    .into()
}

/// The group manager.
pub(crate) struct GroupManagerView {
    store: Rc<RefCell<ConfigStore>>,
    /// The group being renamed inline, with its own transient input. The
    /// edit deliberately does NOT touch the creation box: a half-typed new
    /// name there survives a rename elsewhere, and the old name never leaks
    /// into the "add" field.
    editing: Option<(String, Entity<InputState>, Subscription)>,
    rename_error: Option<SharedString>,
    order_error: Option<SharedString>,
    /// The always-present creation box at the top of the list.
    create: Entity<InputState>,
    pending: Option<GroupManagerAction>,
    _create_subscription: Subscription,
}

impl GroupManagerView {
    pub(crate) fn new(
        store: Rc<RefCell<ConfigStore>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let create = cx.new(|cx| {
            InputState::new(window, cx).placeholder(crate::i18n::t("新分组名称", "New group name"))
        });
        // The add button enables and disables with the box, so typing has to
        // repaint this view.
        let _create_subscription = cx.subscribe_in(
            &create,
            window,
            |_: &mut Self, _, _: &gpui_kit::component::input::InputEvent, _, cx| cx.notify(),
        );

        Self {
            store,
            editing: None,
            rename_error: None,
            order_error: None,
            create,
            pending: None,
            _create_subscription,
        }
    }

    /// Take the next action, if any.
    pub(crate) fn take_action(&mut self) -> Option<GroupManagerAction> {
        self.pending.take()
    }

    /// The groups this dialog manages, with how many sessions each holds.
    ///
    /// Built-in headings participate in ordering but remain protected from
    /// rename/delete: their identities determine shell and ungrouped membership.
    fn groups(&self) -> Vec<(String, usize)> {
        let store = self.store.borrow();
        let names = store.ordered_session_groups();
        names
            .into_iter()
            .map(|name| {
                let count = if name == "system" {
                    crate::app::session_models::builtin_local_sessions(store.wsl_profiles()).len()
                } else {
                    store.sessions().iter().filter(|session| {
                        if name == "default" {
                            session.group.is_empty() || crate::config::is_reserved_session_group(session.group.trim())
                        } else {
                            session.group == name
                        }
                    }).count()
                };
                (name, count)
            })
            .collect()
    }

    /// Begin an inline rename: a fresh input seeded with the current name,
    /// living only for as long as the edit. The creation box is untouched.
    fn start_edit(&mut self, group: String, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(group.clone()));
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this: &mut Self, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.rename_error = None;
                }
                cx.notify();
            },
        );
        // Switching rows also retires the previous input. Carry its focus to
        // the replacement without taking focus from another control.
        if self
            .editing
            .as_ref()
            .is_some_and(|(_, previous, _)| previous.read(cx).focus_handle(cx).is_focused(window))
        {
            window.focus(&input.read(cx).focus_handle(cx), cx);
        }
        self.editing = Some((group, input, subscription));
        self.rename_error = None;
        cx.notify();
    }

    /// End the inline rename without changing the creation draft. If the
    /// disappearing input owns focus, hand it to the creation box first: a
    /// dialog's close button dispatches Cancel through the current focus path.
    fn finish_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let restore_focus = self
            .editing
            .as_ref()
            .is_some_and(|(_, input, _)| input.read(cx).focus_handle(cx).is_focused(window));
        if restore_focus {
            let focus = self.create.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        }
        self.editing = None;
        self.rename_error = None;
        cx.notify();
    }

    /// GPUI 0.7 single-line inputs emit PressEnter and propagate Enter.
    /// Consume that action at this input's parent, before the dialog can turn
    /// the same key into Confirm. An event subscription alone cannot stop it.
    fn confirm_rename(&mut self, _: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, input, _)) = self.editing.as_ref() else {
            cx.propagate();
            return;
        };
        if !input.read(cx).focus_handle(cx).is_focused(window) {
            cx.propagate();
            return;
        }
        // Native IMEs own candidate confirmation. If Enter reaches the action
        // path while marked text is still active, keep both draft and dialog;
        // never treat the unfinished composition as a group name.
        if input.update(cx, |input, cx| {
            input.marked_text_range(window, cx).is_some()
        }) {
            return;
        }
        self.save_rename(window, cx);
    }

    /// Add the group the creation box names, then clear the box.
    fn add_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.create.read(cx).value().trim().to_string();
        if name.is_empty() {
            return;
        }
        {
            let mut store = self.store.borrow_mut();
            let previous = store.cache.clone();
            store.add_group(name);
            if let Err(error) = store.save() {
                store.cache = previous;
                tracing::warn!("could not save the session groups: {error:#}");
                self.order_error = Some(
                    crate::i18n::t(
                        "分组未添加，输入已保留，请重试。",
                        "Folder not added. Your input is kept. Try again.",
                    )
                    .into(),
                );
                cx.notify();
                return;
            }
        }
        self.order_error = None;
        self.create
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.pending = Some(GroupManagerAction::Saved);
        cx.notify();
    }

    /// Write an inline rename through: the edited row's input names the new
    /// value; the row goes back to showing a plain name.
    fn save_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((old, input)) = self
            .editing
            .as_ref()
            .map(|(group, input, _)| (group.clone(), input.clone()))
        else {
            return;
        };
        let name = input.read(cx).value().trim().to_string();
        if name.is_empty() {
            self.rename_error =
                Some(crate::i18n::t("请输入分组名称。", "Enter a group name.").into());
            cx.notify();
            return;
        }
        if crate::config::is_reserved_session_group(&name) {
            self.rename_error = Some(
                crate::i18n::t("此分组名称由系统保留。", "This group name is reserved.").into(),
            );
            cx.notify();
            return;
        }
        if name == old {
            self.finish_edit(window, cx);
            return;
        }
        {
            let mut store = self.store.borrow_mut();
            if !store.ordered_session_groups().contains(&old) {
                self.rename_error = Some(removed_group_message());
                cx.notify();
                return;
            }
            if !name.eq_ignore_ascii_case(&old) && store.session_group_exists(&name) {
                self.rename_error = Some(
                    crate::i18n::t("此分组名称已存在。", "This group name already exists.").into(),
                );
                cx.notify();
                return;
            }
            // Snapshot immediately before this synchronous change: a failed
            // save must restore the group, its sessions and its folded state,
            // without discarding any earlier edits elsewhere in the store.
            let previous = store.cache.clone();
            store.rename_group(&old, name);
            if let Err(error) = store.save() {
                store.cache = previous;
                tracing::warn!("could not save the session groups: {error:#}");
                self.rename_error = Some(
                    crate::i18n::t("保存失败，请重试。", "Couldn't save. Please try again.").into(),
                );
                cx.notify();
                return;
            }
        }
        self.pending = Some(GroupManagerAction::Saved);
        self.finish_edit(window, cx);
    }

    /// Resolve neighbors at click time, so a stale row cannot use an old index.
    fn move_group(&mut self, name: &str, down: bool, cx: &mut Context<Self>) {
        let groups = self.store.borrow().ordered_session_groups();
        let Some(index) = groups.iter().position(|group| group == name) else {
            return;
        };
        let target = if down { index.checked_add(1) } else { index.checked_sub(1) };
        let Some(target) = target.and_then(|index| groups.get(index)) else {
            return;
        };
        let result = self.store.borrow_mut().move_session_group_and_save(name, target);
        match result {
            Ok(true) => {
                self.order_error = None;
                self.pending = Some(GroupManagerAction::Saved);
            }
            Ok(false) => {}
            Err(_) => {
                self.order_error = Some(crate::i18n::t(
                    "排序保存失败，请重试。", "Couldn't save the order. Please try again."
                ).into());
            }
        }
        cx.notify();
    }

    /// Delete a group, leaving its sessions ungrouped.
    fn delete(&mut self, group: &str, window: &mut Window, cx: &mut Context<Self>) {
        {
            let mut store = self.store.borrow_mut();
            let previous = store.cache.clone();
            store.remove_group(group);
            if let Err(error) = store.save() {
                store.cache = previous;
                tracing::warn!("could not save the session groups: {error:#}");
                self.order_error = Some(
                    crate::i18n::t("分组未删除，请重试。", "Folder not deleted. Try again.").into(),
                );
                cx.notify();
                return;
            }
        }
        self.order_error = None;
        self.pending = Some(GroupManagerAction::Saved);
        // An inline rename of the group that just went away is over.
        if self
            .editing
            .as_ref()
            .map(|(g, _, _)| g == group)
            .unwrap_or(false)
        {
            self.finish_edit(window, cx);
        }
        cx.notify();
    }

    /// The creation row: always at the top of the list, always ready. A new
    /// group is one keystroke away, not behind a mode switch — the old layout
    /// made the form the only way in, so adding a group meant reading a
    /// titled card first.
    fn create_row(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let can_add = !self.create.read(cx).value().trim().is_empty();

        h_flex()
            .w_full()
            .gap_2()
            .child(div().flex_1().min_w_0().child(Input::new(&self.create)))
            .child(
                Button::new("group-add")
                    .icon(Icon::new(IconName::Plus))
                    .label(crate::i18n::t("添加", "Add"))
                    .primary()
                    .small()
                    .disabled(!can_add)
                    .on_click(cx.listener(|this, _, window, cx| this.add_group(window, cx))),
            )
            .into_any_element()
    }

    /// One group: what it is called, what it holds, and what can be done to
    /// it. The row being renamed swaps its name for the input in place — the
    /// same inline-rename doctrine the tab strip follows, so the edit happens
    /// where the name lives instead of in a form somewhere else.
    fn row(&mut self, name: &str, count: usize, first: bool, last: bool, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let selected = self
            .editing
            .as_ref()
            .map(|(g, _, _)| g == name)
            .unwrap_or(false);
        let reserved = crate::config::is_reserved_session_group(name);
        let for_rename = name.to_string();
        let for_delete = name.to_string();
        let for_up = name.to_string();
        let for_down = name.to_string();
        let sessions = if count == 1 {
            crate::i18n::t("1 个会话", "1 session").to_string()
        } else {
            match crate::i18n::t("个会话", "sessions") {
                "个会话" => format!("{count} 个会话"),
                other => format!("{count} {other}"),
            }
        };

        h_flex()
            .w_full()
            .gap_2()
            .px_2()
            .py_1()
            .rounded_sm()
            .items_center()
            .when(selected, |this| this.bg(theme.muted))
            .hover(|this| this.bg(theme.muted))
            .child(
                Icon::new(IconName::Folder)
                    .size_4()
                    .text_color(theme.muted_foreground),
            )
            .child(if selected {
                // The edit, in place: its own transient input where the name
                // was — nothing of it flows into the creation box above.
                let Some((_, input, _)) = self.editing.as_ref() else {
                    return div().into_any_element();
                };
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        h_flex()
                            .w_full()
                            .gap_1()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .on_action(cx.listener(Self::confirm_rename))
                                    .child(Input::new(input)),
                            )
                            .child(
                                Button::new(SharedString::from(format!("group-save-{name}")))
                                    .icon(Icon::new(IconName::Check))
                                    .label(crate::i18n::t("保存", "Save"))
                                    .primary()
                                    .small()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.save_rename(window, cx)
                                    })),
                            )
                            .child(
                                Button::new(SharedString::from(format!("group-cancel-{name}")))
                                    .label(crate::i18n::t("取消", "Cancel"))
                                    .ghost()
                                    .small()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.finish_edit(window, cx)
                                    })),
                            ),
                    )
                    .when_some(self.rename_error.clone(), |this, error| {
                        this.child(
                            div()
                                .id("group-rename-error")
                                .debug_selector(|| "group-rename-error".to_string())
                                .text_xs()
                                .text_color(theme.danger)
                                .child(error),
                        )
                    })
                    .into_any_element()
            } else {
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .child(SharedString::from(name.to_string()))
                    .into_any_element()
            })
            .when(!selected, |this| {
                this.child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(SharedString::from(sessions)),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .flex_shrink_0()
                        .child(
                            Button::new(SharedString::from(format!("group-up-{name}")))
                                .icon(Icon::new(IconName::ArrowUp))
                                .ghost()
                                .small()
                                .disabled(first)
                                .tooltip(crate::i18n::t("上移", "Move up"))
                                .accessibility_label(crate::i18n::t("上移", "Move up"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.move_group(&for_up, false, cx)
                                })),
                        )
                        .child(
                            Button::new(SharedString::from(format!("group-down-{name}")))
                                .icon(Icon::new(IconName::ArrowDown))
                                .ghost()
                                .small()
                                .disabled(last)
                                .tooltip(crate::i18n::t("下移", "Move down"))
                                .accessibility_label(crate::i18n::t("下移", "Move down"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.move_group(&for_down, true, cx)
                                })),
                        )
                        .child(
                            Button::new(SharedString::from(format!("group-edit-{name}")))
                                .icon(Icon::new(IconName::Pencil))
                                .disabled(reserved)
                                .ghost()
                                .small()
                                .tooltip(crate::i18n::t("重命名", "Rename"))
                                .accessibility_label(crate::i18n::t("重命名", "Rename"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.start_edit(for_rename.clone(), window, cx)
                                })),
                        )
                        .child(
                            Button::new(SharedString::from(format!("group-delete-{name}")))
                                .icon(Icon::new(IconName::Trash))
                                .disabled(reserved)
                                .ghost()
                                .small()
                                .tooltip(crate::i18n::t("删除分组", "Delete group"))
                                .accessibility_label(crate::i18n::t("删除分组", "Delete group"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.delete(&for_delete, window, cx)
                                })),
                        ),
                )
            })
            .into_any_element()
    }
}

impl Render for GroupManagerView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let danger = theme.danger;
        let groups = self.groups();

        let mut list: Vec<AnyElement> = Vec::new();
        if groups.is_empty() {
            list.push(
                div()
                    .w_full()
                    .py_4()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(crate::i18n::t(
                        "还没有分组。在上面输入名字添加一个，再从会话的右键菜单移入。",
                        "No groups yet. Type a name above to add one, then move sessions \
                         into it from their row menu.",
                    ))
                    .into_any_element(),
            );
        }
        for (index, (name, count)) in groups.iter().enumerate() {
            list.push(self.row(name, *count, index == 0, index + 1 == groups.len(), cx));
        }
        // A live update may remove the row being edited. Keep its input and
        // focus alive until the user can copy or cancel the rename draft.
        if let Some((name, _, _)) = &self.editing {
            if !groups.iter().any(|(group, _)| group == name) {
                let name = name.clone();
                self.rename_error = Some(removed_group_message());
                list.push(self.row(&name, 0, true, true, cx));
            }
        }

        // Creation is a row of the list, not a titled card above it: the
        // manager's job is a list of names, and "add one" is the first thing
        // you do with a list of names. Renaming keeps the inline swap — the
        // edited row's name becomes the input, where the change is visible
        // exactly where it lands.
        v_flex().size_full().bg(theme.background).child(
            v_flex()
                .id("group-manager")
                .size_full()
                .overflow_y_scroll()
                .gap_1()
                .p_3()
                .child(self.create_row(cx))
                .when_some(self.order_error.clone(), |this, error| {
                    this.child(div().id("group-order-error").text_xs().text_color(danger).child(error))
                })
                .children(list),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::gpui::TestAppContext;

    /// Every group is listed once, with the number of sessions in it.
    ///
    /// The original builds this list by walking the *sessions*, taking each group header the
    /// first time it appears — which is why a group holding three sessions shows up once with
    /// a count of three rather than three times with a count of one. That is exactly the shape
    /// a rewrite gets wrong quietly, and the count is the number the manager exists to show.
    ///
    /// The store is the machine's own, read and never written.
    #[gpui_kit::gpui::test]
    fn each_group_is_listed_once_with_its_session_count(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let store = Rc::new(RefCell::new(
            crate::config::ConfigStore::load().expect("the configuration this machine has"),
        ));
        let (view, cx) = cx.add_window_view({
            let store = store.clone();
            move |window, cx| GroupManagerView::new(store, window, cx)
        });
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });

        let listed = view.read_with(cx, |manager, _| manager.groups());
        let names: Vec<&String> = listed.iter().map(|(name, _)| name).collect();
        let mut sorted = names.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(
            names.len(),
            sorted.len(),
            "a group appears once, however many sessions it holds: {names:?}"
        );

        let store = store.borrow();
        for (name, count) in &listed {
            let actual = if name == "system" {
                crate::app::session_models::builtin_local_sessions(store.wsl_profiles()).len()
            } else {
                store.sessions().iter().filter(|session| {
                    if name == "default" {
                        session.group.is_empty() || crate::config::is_reserved_session_group(session.group.trim())
                    } else {
                        &session.group == name
                    }
                }).count()
            };
            assert_eq!(
                *count, actual,
                "the count beside {name:?} is the number of sessions in it"
            );
        }

        // A group with nothing in it is still a group: the original lists empty folders so
        // they can be renamed or deleted.
        for name in store.groups() {
            assert!(
                names.iter().any(|listed| *listed == name),
                "the empty group {name:?} is missing from the manager"
            );
        }
    }
}
