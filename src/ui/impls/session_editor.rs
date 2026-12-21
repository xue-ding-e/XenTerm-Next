//! The session editor: create a session, or change one.
//!
//! ## What this is responsible for
//!
//! The form itself, and nothing else. What a filled-in form *means* is
//! [`crate::core::SessionDraft::to_session`]'s job — the defaults per kind, the rule
//! that a blank password keeps the saved one, the dropping of half-filled rows. Editing
//! that logic here would give the two frontends two answers to "what did the user
//! write", which is exactly the split `SessionDraft` was extracted to prevent.
//!
//! ## Why the fields are the library's, and the state is ours
//!
//! `SettingField`'s closures take `&mut App`, so they cannot borrow the view. The draft
//! therefore lives in an `Rc<RefCell<SessionDraft>>` that every field captures, and the
//! view re-reads it when it saves. That is the same shape `SettingsView` uses for the
//! config store, and it is why a field can be declared with two closures instead of a
//! message enum per control.

use std::cell::RefCell;
use std::rc::Rc;
use zeroize::Zeroize;

use gpui_kit::{
    component::{
        button::{Button, ButtonVariants},
        h_flex,
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
        setting::{SettingField, SettingGroup, SettingItem, SettingPage, Settings},
        switch::Switch,
        v_flex, ActiveTheme, AxisExt as _, Disableable as _, Icon, Sizable as _,
    },
    div,
    prelude::*,
    px, relative, AnyElement, Context, Entity, EntityInputHandler as _, Focusable as _, Hsla,
    IntoElement, Render, SharedString, Window,
};

use gpui_kit::assets::IconName;

use crate::config::{ConfigStore, Session};
use crate::core::{SessionDraft, SessionDraftError};

#[cfg(test)]
#[path = "session_editor_button_tests.rs"]
mod button_tests;
#[path = "session_editor_key_import.rs"]
mod key_import;
#[path = "session_editor_connection_test.rs"]
mod connection_test;

/// An editor-only action must activate its focused button, not the surrounding
/// Dialog's default Confirm (which closes the editor and clears its secrets).
/// In locked gpui-pre 0.3.8, bound actions run before raw KeyDown. Consuming
/// Confirm therefore leaves the native KeyUp click unarmed: one press, one action.
fn editor_action_button(
    id: &'static str,
    enabled: bool,
    activate: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut gpui_kit::App) + 'static,
) -> Button {
    let activate = Rc::new(activate);
    Button::new(id)
        .debug_selector(move || id.into())
        .disabled(!enabled)
        .on_click({
            let activate = activate.clone();
            move |event, window, cx| {
                if enabled {
                    activate(event, window, cx);
                }
            }
        })
        .on_action(
            move |_: &gpui_kit::component::dialog::Confirm, window, cx| {
                cx.stop_propagation();
                // Custom action listeners are separate from the toolkit's disabled
                // click path. Never let keyboard activation bypass that state.
                if enabled {
                    activate(&gpui_kit::ClickEvent::default(), window, cx);
                }
            },
        )
}

/// Actions the session editor delegates to its owning shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EditorOutcome {
    /// The user cancelled; nothing changed.
    Cancelled,
    /// The user saved; the session is already written and persisted.
    Saved,
    /// Keep this form open while the shell refreshes the shared profile.
    ReloadProfile,
    /// The user confirmed replacing this draft with the current saved session.
    UseLatest,
}

/// The session editor.
pub(crate) struct SessionEditor {
    /// The form's working state, shared with every field's closures.
    draft: Rc<RefCell<SessionDraft>>,
    /// The session being edited, for the two secrets a form must not echo back.
    original: Option<Session>,
    /// The store to write into.
    store: Rc<RefCell<ConfigStore>>,
    /// Set when the dialog is finished, so the shell can take the outcome.
    outcome: Option<EditorOutcome>,
    /// A failed save leaves the form open and explains how to recover safely.
    save_error: Option<&'static str>,
    original_changed: bool,
    /// A duplicate inherits secrets from an unsaved copy, so absence from
    /// the next disk snapshot is expected until the first successful save.
    original_saved: bool,
    connection_test: Rc<RefCell<connection_test::ConnectionTest>>,
    /// The port-forwarding rows. Their text fields are entities and so cannot be rebuilt
    /// every frame the way the settings fields are; the rows are kept here instead, and
    /// copied into the draft when the form is saved — the only moment they are read.
    forwards: Rc<RefCell<Vec<ForwardRow>>>,
    /// What the next forwarding row is called. A counter rather than a row index,
    /// because a row removed from the middle would otherwise hand its identity — and its
    /// element ids — to the row that took its place.
    next_forward_id: u64,
    /// The expect/response rows, on the same terms as the forwarding ones: their fields
    /// are entities, so the rows live here and reach the draft when the form is saved.
    triggers: Rc<RefCell<Vec<TriggerRow>>>,
    /// What the next trigger row is called, for the same reason as `next_forward_id`.
    next_trigger_id: u64,
    /// The password box, masked (audit N-低1): its text lives in the entity and
    /// reaches the draft when the form is saved, like the table rows.
    password: Option<Entity<InputState>>,
    /// Read-only, disposable previews. They never feed a replacement input or its undo history.
    secret_previews: [Option<Entity<TextareaState>>; 2],
    reset_previews: bool,
    key_import: key_import::KeyImportState,
    /// Weak handles only: hidden/replaced keyed fields retain no extra input state.
    text_fields:
        Rc<RefCell<std::collections::HashMap<&'static str, gpui_kit::WeakEntity<TextFieldState>>>>,
}

impl Drop for SessionEditor {
    fn drop(&mut self) {
        self.connection_test.borrow_mut().reset();
        let mut draft = self.draft.borrow_mut();
        draft.password.zeroize();
        draft.private_key_inline.zeroize();
    }
}

/// Keep the last model value separate from the input's transient IME preedit.
struct TextFieldState {
    input: Entity<InputState>,
    model_value: SharedString,
    write: Rc<dyn Fn(SharedString)>,
    _subscription: gpui_kit::Subscription,
}

impl TextFieldState {
    /// Accept only settled text. An active candidate is not a saved form value.
    fn flush(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let value = self.input.update(cx, |input, cx| {
            input
                .marked_text_range(window, cx)
                .is_none()
                .then(|| input.value())
        });
        let Some(value) = value else {
            return false;
        };
        if value != self.model_value {
            (self.write)(value.clone());
            self.model_value = value;
        }
        true
    }
}

/// One row of the trigger table: what to watch for, and what to answer.
struct TriggerRow {
    id: u64,
    expect: Entity<InputState>,
    response: Entity<InputState>,
    /// Send the answer followed by Enter, which is what a prompt wants.
    append_enter: bool,
    /// Keep answering every time the pattern appears, rather than once per session.
    repeat: bool,
}

impl TriggerRow {
    fn new(
        id: u64,
        draft: &crate::core::TriggerDraft,
        window: &mut Window,
        cx: &mut Context<SessionEditor>,
    ) -> Self {
        let mut field =
            |placeholder: &'static str, value: &str, cx: &mut Context<SessionEditor>| {
                cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(placeholder)
                        .default_value(value.to_string())
                })
            };
        Self {
            id,
            expect: field(
                crate::i18n::t("等待出现", "Wait for"),
                draft.expect.as_str(),
                cx,
            ),
            response: field(
                crate::i18n::t("回答", "Answer"),
                draft.response.as_str(),
                cx,
            ),
            append_enter: draft.append_enter,
            repeat: draft.repeat,
        }
    }

    /// What this row holds, as the draft the config takes.
    fn draft(&self, cx: &Context<SessionEditor>) -> crate::core::TriggerDraft {
        crate::core::TriggerDraft {
            expect: self.expect.read(cx).value().to_string(),
            response: self.response.read(cx).value().to_string(),
            append_enter: self.append_enter,
            repeat: self.repeat,
        }
    }
}

/// One row of the port-forwarding table.
///
/// The kind is a plain string because it is chosen from a cycling chip rather than
/// typed; the other four are inputs.
struct ForwardRow {
    id: u64,
    kind: String,
    name: Entity<InputState>,
    bind_port: Entity<InputState>,
    host: Entity<InputState>,
    host_port: Entity<InputState>,
}

impl ForwardRow {
    fn new(
        id: u64,
        draft: &crate::core::PortForwardDraft,
        window: &mut Window,
        cx: &mut Context<SessionEditor>,
    ) -> Self {
        let mut field =
            |placeholder: &'static str, value: &str, cx: &mut Context<SessionEditor>| {
                cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(placeholder)
                        .default_value(value.to_string())
                })
            };
        Self {
            id,
            kind: if draft.kind.trim().is_empty() {
                "local".to_string()
            } else {
                draft.kind.clone()
            },
            name: field(crate::i18n::t("名称", "Name"), draft.name.as_str(), cx),
            bind_port: field(
                crate::i18n::t("监听端口", "Listen port"),
                draft.bind_port.as_str(),
                cx,
            ),
            host: field(
                crate::i18n::t("目标主机", "Target host"),
                draft.host.as_str(),
                cx,
            ),
            host_port: field(
                crate::i18n::t("目标端口", "Target port"),
                draft.host_port.as_str(),
                cx,
            ),
        }
    }

    /// What this row holds, as the draft the config takes.
    fn draft(&self, cx: &Context<SessionEditor>) -> crate::core::PortForwardDraft {
        crate::core::PortForwardDraft {
            kind: self.kind.clone(),
            name: self.name.read(cx).value().to_string(),
            bind_addr: "127.0.0.1".to_string(),
            bind_port: self.bind_port.read(cx).value().to_string(),
            host: self.host.read(cx).value().to_string(),
            host_port: self.host_port.read(cx).value().to_string(),
        }
    }
}

impl SessionEditor {
    /// An editor for a brand-new session.
    pub(crate) fn new_session(store: Rc<RefCell<ConfigStore>>, group: String) -> Self {
        let mut draft = SessionDraft::new_ssh();
        draft.group = group;
        Self {
            draft: Rc::new(RefCell::new(draft)),
            original: None,
            store,
            outcome: None,
            save_error: None,
            original_changed: false,
            original_saved: false,
            connection_test: Default::default(),
            forwards: Rc::new(RefCell::new(Vec::new())),
            next_forward_id: 1,
            triggers: Rc::new(RefCell::new(Vec::new())),
            next_trigger_id: 1,
            password: None,
            secret_previews: [None, None],
            reset_previews: false,
            key_import: Default::default(),
            text_fields: Rc::new(RefCell::new(std::collections::HashMap::new())),
        }
    }

    /// An editor for an existing session.
    pub(crate) fn edit(store: Rc<RefCell<ConfigStore>>, session: Session) -> Self {
        let original_saved = store.borrow().get(&session.id).is_some();
        Self {
            draft: Rc::new(RefCell::new(SessionDraft::from_session(&session))),
            original: Some(session),
            store,
            outcome: None,
            save_error: None,
            original_changed: false,
            original_saved,
            connection_test: Default::default(),
            forwards: Rc::new(RefCell::new(Vec::new())),
            next_forward_id: 1,
            triggers: Rc::new(RefCell::new(Vec::new())),
            next_trigger_id: 1,
            password: None,
            secret_previews: [None, None],
            reset_previews: false,
            key_import: Default::default(),
            text_fields: Rc::new(RefCell::new(std::collections::HashMap::new())),
        }
    }

    /// Take the outcome, if the editor has finished.
    pub(crate) fn take_outcome(&mut self) -> Option<EditorOutcome> {
        self.outcome.take()
    }

    /// Compare the tested route across the instant the profile is swapped.
    /// An unrelated command-history write should not cancel a slow SSH test.
    pub(crate) fn tested_jumps(&self) -> Option<Vec<Session>> {
        let draft = self.draft.borrow();
        if !self.connection_test.borrow().has_feedback()
            || (draft.jump_session_ids.is_empty() && draft.jump_session_id.is_empty())
        {
            return None;
        }
        self.store
            .borrow()
            .resolve_jump_chain(&draft.to_session(None))
            .ok()
    }

    pub(crate) fn profile_reloaded(
        &mut self,
        previous_jumps: Option<Vec<Session>>,
        cx: &mut Context<Self>,
    ) {
        let was_changed = self.original_changed;
        let store = self.store.borrow();
        let draft = self.draft.borrow();
        let current = store.get(&draft.id);
        self.original_changed = current != self.original.as_ref().filter(|_| self.original_saved);
        if self.original_changed || previous_jumps != self.tested_jumps() {
            self.connection_test.borrow_mut().reset();
        }
        if self.original_changed {
            self.reset_previews = true;
            self.save_error = Some(if current.is_some() {
                crate::i18n::t(
                    "此会话已在别处修改。草稿已保留，可复制需要的修改，再载入最新会话。",
                    "This session changed elsewhere. Your draft is kept. Copy any edits you need before loading the latest session.",
                )
            } else {
                crate::i18n::t(
                    "此会话已在别处删除。草稿仍在此处，可复制需要保留的内容。",
                    "This session was deleted elsewhere. You can still copy the entries you want to keep from this draft.",
                )
            });
        } else if was_changed || self.save_error == Some(profile_conflict_message()) {
            self.save_error = None;
        }
        cx.notify();
    }

    pub(crate) fn latest_session(&self) -> Option<Session> {
        self.store.borrow().get(&self.draft.borrow().id).cloned()
    }

    fn confirm_replace_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = window.prompt(
            gpui_kit::PromptLevel::Warning,
            crate::i18n::t(
                "用最新会话替换当前草稿？",
                "Replace this draft with the latest session?",
            ),
            None,
            &[
                crate::i18n::t("替换草稿", "Replace draft"),
                crate::i18n::t("保留草稿", "Keep draft"),
            ],
            cx,
        );
        cx.spawn_in(window, async move |editor, cx| {
            if answer.await == Ok(0) {
                let _ = editor.update(cx, |editor, cx| {
                    editor.outcome = Some(EditorOutcome::UseLatest);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// The port-forwarding rows, created on the first frame.
    ///
    /// They are built from the draft here rather than in the constructors because an
    /// input needs a window, and neither constructor has one. `next_forward_id` is what
    /// keeps this from re-seeding after the user has removed every row: only the initial
    /// id means "nothing has been created yet".
    fn seed_forwards(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.next_forward_id != 1 || !self.forwards.borrow().is_empty() {
            return;
        }
        let seeded: Vec<_> = self.draft.borrow().forwards.clone();
        for draft in seeded {
            let id = self.next_forward_id;
            self.next_forward_id += 1;
            self.forwards
                .borrow_mut()
                .push(ForwardRow::new(id, &draft, window, cx));
        }
    }

    /// Copy what the forwarding rows hold into the draft, which is what the save reads.
    ///
    /// The guard is the id counter and not "are there any rows": a user who deletes every
    /// rule and saves means to have none, and writing the empty list only when a row was
    /// ever created is what tells that apart from a form whose table was never seeded.
    /// Skipping the empty case outright — which this did until a test was written for it —
    /// silently kept the rules the user had just removed.
    fn sync_forwards(&self, cx: &Context<Self>) {
        if self.next_forward_id == 1 && self.forwards.borrow().is_empty() {
            return;
        }
        let rows: Vec<_> = self
            .forwards
            .borrow()
            .iter()
            .map(|row| row.draft(cx))
            .collect();
        self.draft.borrow_mut().forwards = rows;
    }

    /// The trigger rows, created on the first frame, for the reason `seed_forwards`
    /// records.
    fn seed_triggers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.next_trigger_id != 1 || !self.triggers.borrow().is_empty() {
            return;
        }
        let seeded: Vec<_> = self.draft.borrow().triggers.clone();
        for draft in seeded {
            let id = self.next_trigger_id;
            self.next_trigger_id += 1;
            self.triggers
                .borrow_mut()
                .push(TriggerRow::new(id, &draft, window, cx));
        }
    }

    /// Copy the trigger rows into the draft, on the same terms as the forwarding ones.
    fn sync_triggers(&self, cx: &Context<Self>) {
        if self.next_trigger_id == 1 && self.triggers.borrow().is_empty() {
            return;
        }
        let rows: Vec<_> = self
            .triggers
            .borrow()
            .iter()
            .map(|row| row.draft(cx))
            .collect();
        self.draft.borrow_mut().triggers = rows;
    }

    pub(crate) fn heading(&self) -> &'static str {
        if self.original.is_some() {
            crate::i18n::t("编辑会话", "Edit session")
        } else {
            crate::i18n::t("新建会话", "New session")
        }
    }

    /// Buttons keep focus. Flush committed IME text before taking either a
    /// connection-test snapshot or the final saved session.
    fn flush_text_fields(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let fields: Vec<_> = self
            .text_fields
            .borrow()
            .values()
            .filter_map(|field| field.upgrade())
            .collect();
        fields
            .iter()
            .all(|field| field.update(cx, |field, cx| field.flush(window, cx)))
    }

    pub(crate) fn session_id(&self) -> String {
        self.draft.borrow().id.clone()
    }

    /// Only finish the dialog after the store has accepted the change on disk.
    fn save(&mut self, cx: &Context<Self>) {
        if self.key_import.busy() || self.original_changed {
            return;
        }
        // The forwarding rows hold their own text, so it is copied into the draft first:
        // what the save reads is the draft, and a row typed into but never copied across
        // would be a rule the form showed and the file did not have.
        self.sync_forwards(cx);
        self.sync_triggers(cx);
        self.sync_password(cx);
        let session = {
            let mut draft = self.draft.borrow_mut();
            // Validation is local and happens before mutating the store or assigning
            // an id. Saving an offline target must never wait for a connection test.
            if let Err(error) = draft.validate() {
                self.save_error = Some(draft_validation_message(error));
                self.outcome = None;
                return;
            }
            // Keep this id through a failed save and retry, rather than minting a
            // new identity on every click (or leaving an unsaved row in the store).
            if draft.id.is_empty() {
                draft.id = uuid::Uuid::new_v4().to_string();
            }
            draft.to_session(self.original.as_ref())
        };
        if self.store.borrow().resolve_jump_chain(&session).is_err() {
            self.save_error = Some(invalid_route_message());
            self.outcome = None;
            return;
        }
        let result = self.store.borrow_mut().upsert_and_save(session.clone());
        match result {
            Ok(()) => {
                self.save_error = None;
                self.outcome = Some(EditorOutcome::Saved);
                self.original_saved = true;
                self.original = Some(session);
            }
            Err(error) => {
                // The diagnostic is deliberately selected from static text: an
                // arbitrary error chain must never echo credentials into the UI/log.
                let message = save_failure_message(&error);
                tracing::warn!("could not save the session: {message}");
                self.save_error = Some(message);
                self.outcome = None;
            }
        }
    }

    /// Drop all credential UI entities, including selection/undo history. The toolkit's
    /// text storage is not zeroizable, so do not claim that this erases every heap copy.
    /// No clipboard write occurs: copying a revealed selection is a separate user action.
    pub(crate) fn clear_sensitive_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.connection_test.borrow_mut().reset();
        self.key_import.cancel();
        self.clear_secret_previews(window, cx);
        if let Some(input) = self.password.take() {
            input.update(cx, |input, cx| {
                if input.focus_handle(cx).is_focused(window) {
                    window.blur(cx);
                }
                input.set_value("", window, cx);
            });
        }
        let mut draft = self.draft.borrow_mut();
        draft.password.zeroize();
        draft.private_key_inline.zeroize();
    }

    fn hide_secret_preview(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(preview) = self.secret_previews[index].take() {
            preview.update(cx, |preview, cx| {
                if preview.focus_handle(cx).is_focused(window) {
                    window.blur(cx);
                }
                // Root's focused-input registry or the previous frame can retain an
                // entity. Clear text, selection and undo history before releasing ours.
                preview.set_value("", window, cx);
            });
        }
    }

    fn clear_secret_previews(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for index in 0..2 {
            self.hide_secret_preview(index, window, cx);
        }
    }

    fn set_secret_reveal_allowed(
        &mut self,
        allowed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.draft.borrow_mut().allow_secret_reveal = allowed;
        if !allowed {
            self.clear_secret_previews(window, cx);
        }
        cx.notify();
    }

    fn toggle_secret_preview(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.original_changed || !self.draft.borrow().allow_secret_reveal {
            self.clear_secret_previews(window, cx);
            return;
        }
        if self.secret_previews[index].is_some() {
            self.hide_secret_preview(index, window, cx);
            cx.notify();
            return;
        }
        let Some(original) = self.original.as_ref() else {
            return;
        };
        let secret = if index == 0 {
            &original.password
        } else {
            &original.private_key_inline
        };
        // Never reveal a ciphertext/marker if a profile could not decrypt the value.
        if secret.is_empty() || secret.is_local_ciphertext() {
            return;
        }
        self.secret_previews[index] = Some(cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(if index == 0 { 2 } else { 5 })
                .default_value(secret.as_str().to_string())
        }));
        cx.notify();
    }

    fn saved_secret_field(&self, index: usize, cx: &Context<Self>) -> SettingField<SharedString> {
        let editor = cx.entity().downgrade();
        let allowed = !self.original_changed && self.draft.borrow().allow_secret_reveal;
        let preview = self.secret_previews[index].clone();
        let available = self.original.as_ref().is_some_and(|session| {
            let secret = if index == 0 {
                &session.password
            } else {
                &session.private_key_inline
            };
            !secret.is_empty() && !secret.is_local_ciphertext()
        });
        SettingField::element(
            move |options: &gpui_kit::component::setting::RenderOptions,
                  _: &mut Window,
                  _: &mut gpui_kit::App| {
                let editor = editor.clone();
                let visible = preview.is_some();
                let field = v_flex()
                    // Element fields have an intrinsic-width wrapper in horizontal
                    // rows. A percentage alone shrinks this to the reveal button;
                    // use the same width rule as the editable password field.
                    .map(|field| {
                        if options.layout().is_horizontal() {
                            field.w_64()
                        } else {
                            field.w_full()
                        }
                    })
                    .gap_2()
                    .child(
                        Button::new(if index == 0 {
                            "saved-password-reveal"
                        } else {
                            "saved-key-reveal"
                        })
                        .debug_selector(move || {
                            if index == 0 {
                                "saved-password-reveal".into()
                            } else {
                                "saved-key-reveal".into()
                            }
                        })
                        .icon(if visible {
                            IconName::EyeOff
                        } else {
                            IconName::Eye
                        })
                        .label(if visible {
                            crate::i18n::t("隐藏", "Hide")
                        } else {
                            crate::i18n::t("查看已保存值", "Show saved value")
                        })
                        .disabled(!allowed || !available)
                        .on_click(move |_, window, cx| {
                            if let Some(editor) = editor.upgrade() {
                                editor.update(cx, |editor, cx| {
                                    editor.toggle_secret_preview(index, window, cx)
                                });
                            }
                        }),
                    )
                    .when_some(preview.clone(), |field, preview| {
                        field.child(Textarea::new(&preview).readonly(true).h(px(if index == 0 {
                            60.
                        } else {
                            120.
                        })))
                    });
                // Observe the real Settings mode without changing its layout.
                #[cfg(test)]
                let field = field.debug_selector(move || {
                    tests::saved_preview_layout_selector(index, options.layout().is_horizontal())
                        .into()
                });
                field.into_any_element()
            },
        )
    }

    /// Copy what the password box holds into the draft. Empty keeps the
    /// original password — `to_session` decides that, unchanged.
    fn sync_password(&self, cx: &Context<Self>) {
        if let Some(input) = self.password.as_ref() {
            let mut draft = self.draft.borrow_mut();
            draft.password.zeroize();
            draft.password = input.read(cx).value().to_string();
        }
    }

    /// Create the masked password box on the first frame that draws it (an
    /// input needs a window; the constructors have none).
    fn seed_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.password.is_some() {
            return;
        }
        let initial = self.draft.borrow().password.clone();
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(crate::i18n::t(
                    "留空保留已保存的密码",
                    "Leave empty to keep the saved password",
                ))
                .default_value(initial)
        });
        // set_value intentionally suppresses InputEvent::Change. Watch the
        // actual value so both typing and a programmatic replacement retire
        // a previous result, while cursor movement leaves a running test alone.
        cx.observe(&input, |editor, input, cx| {
            let mut test = editor.connection_test.borrow_mut();
            if test.has_feedback()
                && input.read(cx).value().as_ref() != editor.draft.borrow().password
            {
                test.reset();
                cx.notify();
            }
        })
        .detach();
        self.password = Some(input);
    }

    /// One text field bound to a draft field without reconciling away IME preedit.
    fn text(
        &self,
        id: &'static str,
        get: impl Fn(&SessionDraft) -> String + 'static,
        set: impl Fn(&mut SessionDraft, String) + 'static,
    ) -> SettingField<SharedString> {
        let draft = self.draft.clone();
        let fields = self.text_fields.clone();
        let connection_test = self.connection_test.clone();
        let set = Rc::new(set);
        SettingField::element(
            move |options: &gpui_kit::component::setting::RenderOptions,
                  window: &mut Window,
                  cx: &mut gpui_kit::App| {
                let value = SharedString::from(get(&draft.borrow()));
                let state = window.use_keyed_state(id, cx, |window, cx| {
                    let input =
                        cx.new(|cx| InputState::new(window, cx).default_value(value.clone()));
                    let draft = draft.clone();
                    let set = set.clone();
                    let connection_test = connection_test.clone();
                    let write: Rc<dyn Fn(SharedString)> = Rc::new(move |value| {
                        set(&mut draft.borrow_mut(), value.to_string());
                        if !matches!(id, "name" | "group" | "note") {
                            connection_test.borrow_mut().reset();
                        }
                    });
                    let subscription = cx.subscribe_in(
                        &input,
                        window,
                        move |state: &mut TextFieldState, _, event, window, cx| {
                            if matches!(event, InputEvent::Change | InputEvent::Blur) {
                                state.flush(window, cx);
                            }
                        },
                    );
                    TextFieldState {
                        input,
                        model_value: value.clone(),
                        write,
                        _subscription: subscription,
                    }
                });
                fields.borrow_mut().insert(id, state.downgrade());
                state.update(cx, |state, cx| {
                    // Preedit notifies without Change. Comparing its display value
                    // with the draft would clear the mark and move the caret to the
                    // end. Defer reconciliation until no composition is active.
                    let current = state.input.update(cx, |input, cx| {
                        input
                            .marked_text_range(window, cx)
                            .is_none()
                            .then(|| input.value())
                    });
                    let Some(current) = current else {
                        return;
                    };
                    if current != state.model_value {
                        // unmark_text and empty-preedit cancellation can finish a
                        // visible edit without Change. The final local text wins;
                        // a cancellation with no net edit still allows the external
                        // value below. Never restore a stale external value over a
                        // newly accepted candidate.
                        (state.write)(current.clone());
                        state.model_value = current;
                    } else if state.model_value != value {
                        state.input.update(cx, |input, cx| {
                            input.set_value(value.clone(), window, cx);
                        });
                        state.model_value = value.clone();
                    }
                });
                Input::new(&state.read(cx).input)
                    .disabled(options.is_disabled())
                    .with_size(options.size())
                    .map(|input| {
                        if options.layout().is_horizontal() {
                            input.w_64()
                        } else {
                            input.w_full()
                        }
                    })
                    .into_any_element()
            },
        )
    }

    /// One dropdown bound to a draft field.
    ///
    /// `editor` is what makes the dependent fields follow: the kind dropdown
    /// decides whether the connection rows read as SSH or as serial, the auth
    /// dropdown decides which credential rows exist — and none of that is
    /// visible unless the editor itself is told to re-render. The setter only
    /// receives an `App`, so the handle travels with it.
    fn choice(
        draft: &Rc<RefCell<SessionDraft>>,
        editor: gpui_kit::WeakEntity<Self>,
        options: Vec<(SharedString, SharedString)>,
        get: impl Fn(&SessionDraft) -> String + 'static,
        set: impl Fn(&mut SessionDraft, String) + 'static,
    ) -> SettingField<SharedString> {
        let read = draft.clone();
        let write = draft.clone();
        SettingField::dropdown(
            options,
            move |_| SharedString::from(get(&read.borrow())),
            move |value, cx| {
                set(&mut write.borrow_mut(), value.to_string());
                if let Some(editor) = editor.upgrade() {
                    editor.update(cx, |editor, cx| {
                        // Changing transport/auth must not restore a previously visible secret.
                        editor.reset_previews = true;
                        editor.connection_test.borrow_mut().reset();
                        if editor.key_import.busy() {
                            editor.key_import.cancel();
                        }
                        cx.notify();
                    });
                }
            },
        )
    }
}

/// Static, localized form guidance; never interpolate an input or a secret.
fn draft_validation_message(error: SessionDraftError) -> &'static str {
    match error {
        SessionDraftError::Host => crate::i18n::t(
            "请输入有效主机名或 IP 地址，不要包含空格、协议或端口。输入已保留。",
            "Enter a valid hostname or IP address without spaces, a scheme or a port. Your entries are kept.",
        ),
        SessionDraftError::Port => crate::i18n::t(
            "端口须为 1–65535 的整数，或留空使用默认端口。输入已保留。",
            "Port must be a whole number from 1 to 65535, or blank for the default. Your entries are kept.",
        ),
        SessionDraftError::SerialDevice => crate::i18n::t(
            "请输入串口设备（例如 COM3 或 /dev/ttyUSB0）。输入已保留。",
            "Enter a serial device (for example COM3 or /dev/ttyUSB0). Your entries are kept.",
        ),
        SessionDraftError::BaudRate => crate::i18n::t(
            "波特率须为 1–4294967295 的整数。输入已保留。",
            "Baud rate must be a whole number from 1 to 4294967295. Your entries are kept.",
        ),
        SessionDraftError::DataBits => crate::i18n::t(
            "串口数据位须为 5、6、7 或 8。输入已保留。",
            "Serial data bits must be 5, 6, 7 or 8. Your entries are kept.",
        ),
        SessionDraftError::StopBits => crate::i18n::t(
            "串口停止位须为 1 或 2。输入已保留。",
            "Serial stop bits must be 1 or 2. Your entries are kept.",
        ),
        SessionDraftError::Parity => crate::i18n::t(
            "请选择有效的串口校验方式。输入已保留。",
            "Choose a valid serial parity option. Your entries are kept.",
        ),
        SessionDraftError::FlowControl => crate::i18n::t(
            "请选择有效的串口流控方式。输入已保留。",
            "Choose a valid serial flow control option. Your entries are kept.",
        ),
    }
}

fn invalid_route_message() -> &'static str {
    crate::i18n::t(
        "跳板链路无效，请在“多级跳板”页检查缺失会话、重复、循环或过多层级。",
        "Invalid SSH route. Check missing sessions, duplicates, cycles or too many hops on the SSH bastions page.",
    )
}

fn profile_conflict_message() -> &'static str {
    crate::i18n::t(
        "配置已在别处更改，正在自动刷新。输入已保留，刷新后请再次保存。",
        "Configuration changed elsewhere and is refreshing automatically. Your entries are kept. Save again after the refresh.",
    )
}

/// Actionable persistence errors without interpolating a session or raw error text.
fn save_failure_message(error: &anyhow::Error) -> &'static str {
    if error.is::<crate::config::SessionCredentialRollbackFailed>() {
        return crate::i18n::t(
            "无法确认保存结果或系统钥匙串中的原密码已恢复。输入已保留；请先保留修改并重新打开 XenTerm 尝试恢复，检查凭据后再重试。",
            "Could not confirm the save outcome or verify that the original keyring password was restored. Your entries are kept; copy pending edits, reopen XenTerm to attempt recovery, and check credentials before retrying.",
        );
    }
    if error.is::<crate::config::ConfigurationChanged>() {
        return profile_conflict_message();
    }
    if let Some(rusqlite::Error::SqliteFailure(failure, _)) = error.downcast_ref() {
        match failure.code {
            rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked => {
                return crate::i18n::t(
                    "配置数据库正忙。输入已保留，请稍后再试。",
                    "The configuration database is busy. Your entries are kept; try again shortly.",
                );
            }
            rusqlite::ErrorCode::DiskFull => {
                return crate::i18n::t(
                    "磁盘空间不足，无法保存。输入已保留，请释放空间后重试。",
                    "There is not enough disk space to save. Your entries are kept; free some space and retry.",
                );
            }
            _ => {}
        }
    }
    crate::i18n::t(
        "保存失败。输入已保留，请检查配置目录是否可写及磁盘空间，然后重试。",
        "Could not save. Your entries are kept; check that the configuration folder is writable and the disk has free space, then retry.",
    )
}

/// The port-forwarding table, as a settings field draws it.
///
/// A free function rather than a method because a field's closure is handed an `App` and
/// not this view's context: the rows are reached through the handle it shares with the
/// editor, and anything that changes them goes through the editor's entity, which is
/// safe in a click handler and would not be during a draw.
fn forwards_element(
    rows: Rc<RefCell<Vec<ForwardRow>>>,
    editor: gpui_kit::WeakEntity<SessionEditor>,
    border: Hsla,
    muted: Hsla,
) -> AnyElement {
    let mut list: Vec<AnyElement> = Vec::new();
    for row in rows.borrow().iter() {
        let id = row.id;
        let kind = row.kind.clone();
        let for_kind = editor.clone();
        let for_remove = editor.clone();
        list.push(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap_2()
                .items_center()
                .child(
                    // One chip per row that cycles the three kinds: they are a word each,
                    // and a click that says the next one is cheaper than three choices
                    // standing open in every row.
                    Button::new(SharedString::from(format!("forward-kind-{id}")))
                        .label(kind_word(&kind))
                        .small()
                        .outline()
                        .flex_shrink_0()
                        .tooltip(crate::i18n::t(
                            "点击切换：本地 / 远程 / 动态",
                            "Click to cycle: local / remote / dynamic",
                        ))
                        .on_click(move |_, _, cx| {
                            if let Some(editor) = for_kind.upgrade() {
                                let _ = editor.update(cx, |editor, cx| {
                                    if let Some(row) =
                                        editor.forwards.borrow_mut().iter_mut().find(|r| r.id == id)
                                    {
                                        row.kind = match row.kind.as_str() {
                                            "local" => "remote".to_string(),
                                            "remote" => "dynamic".to_string(),
                                            _ => "local".to_string(),
                                        };
                                    }
                                    cx.notify();
                                });
                            }
                        }),
                )
                // The row wraps in *units*, not per widget: name+listen
                // port is one, arrow+host+target port is another. Each unit
                // carries a relative basis (something for the wrap to
                // measure) and a floor, so a wide pane lays everything on one
                // line, and a narrow one moves whole units to a second line —
                // never a bare input crushed to a sliver, never a column
                // pouring out of the card. Placeholders live on the input
                // states, set when the row was built.
                .child(
                    h_flex()
                        .w(relative(0.52))
                        .min_w(px(230.))
                        .gap_2()
                        .items_center()
                        .child(div().flex_1().min_w(px(90.)).child(Input::new(&row.name)))
                        .child(
                            div()
                                .w(px(90.))
                                .flex_shrink_0()
                                .child(Input::new(&row.bind_port)),
                        ),
                )
                .child(
                    h_flex()
                        .w(relative(0.44))
                        .min_w(px(250.))
                        .gap_2()
                        .items_center()
                        .child(Icon::new(IconName::ArrowRight).size_3().text_color(muted))
                        .child(div().flex_1().min_w(px(110.)).child(Input::new(&row.host)))
                        .child(
                            div()
                                .w(px(90.))
                                .flex_shrink_0()
                                .child(Input::new(&row.host_port)),
                        ),
                )
                .child(
                    Button::new(SharedString::from(format!("forward-remove-{id}")))
                        .icon(IconName::Trash)
                        .ghost()
                        .small()
                        .tooltip(crate::i18n::t("删除这条规则", "Remove this rule"))
                        .accessibility_label(crate::i18n::t("删除这条规则", "Remove this rule"))
                        .on_click(move |_, _, cx| {
                            if let Some(editor) = for_remove.upgrade() {
                                let _ = editor.update(cx, |editor, cx| {
                                    editor.forwards.borrow_mut().retain(|row| row.id != id);
                                    cx.notify();
                                });
                            }
                        }),
                )
                .into_any_element(),
        );
    }

    let empty = list.is_empty();
    let for_add = editor;
    v_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .p_3()
        .rounded_md()
        .border_1()
        .border_color(border)
        .child(
            h_flex()
                .w_full()
                .gap_2()
                .items_center()
                .child(
                    Button::new("forward-add")
                        .icon(IconName::Plus)
                        .label(crate::i18n::t("添加规则", "Add a rule"))
                        .small()
                        .outline()
                        .flex_shrink_0()
                        .on_click(move |_, window, cx| {
                            if let Some(editor) = for_add.upgrade() {
                                let _ = editor.update(cx, |editor, cx| {
                                    let id = editor.next_forward_id;
                                    editor.next_forward_id += 1;
                                    let blank = crate::core::PortForwardDraft {
                                        kind: "local".to_string(),
                                        bind_addr: "127.0.0.1".to_string(),
                                        ..Default::default()
                                    };
                                    let row = ForwardRow::new(id, &blank, window, cx);
                                    editor.forwards.borrow_mut().push(row);
                                    cx.notify();
                                });
                            }
                        }),
                ),
        )
        // The note is its own line rather than the button row's tail: a note
        // long enough to meet the card edge reads as content leaking out of
        // the card, however honestly the truncation trims it.
        .child(div().text_xs().text_color(muted).child(crate::i18n::t(
            "监听固定为 127.0.0.1，动态规则不需要目标。",
            "The listener is 127.0.0.1; a dynamic rule needs no target.",
        )))
        .when(empty, |this| {
            this.child(div().text_xs().text_color(muted).child(crate::i18n::t(
                "还没有转发规则。会话连上后它们会一起启动。",
                "No forwarding rules yet. They start with the session.",
            )))
        })
        .children(list)
        .into_any_element()
}

/// The word for a rule's kind.
fn kind_word(kind: &str) -> &'static str {
    match kind {
        "remote" => crate::i18n::t("远程", "Remote"),
        "dynamic" => crate::i18n::t("动态", "Dynamic"),
        _ => crate::i18n::t("本地", "Local"),
    }
}

/// The trigger table, as a settings field draws it: what to watch for, and what to answer.
///
/// A free function for the reason `forwards_element` is one — a field's closure is handed
/// an `App`, not the editor's context — and built the same way: the rows come in through
/// the handle they share with the editor, and every change goes through the editor's
/// entity, which is safe in a handler and not during a draw.
fn triggers_element(
    rows: Rc<RefCell<Vec<TriggerRow>>>,
    editor: gpui_kit::WeakEntity<SessionEditor>,
    border: Hsla,
    muted: Hsla,
) -> AnyElement {
    let mut list: Vec<AnyElement> = Vec::new();
    for row in rows.borrow().iter() {
        let id = row.id;
        let append_enter = row.append_enter;
        let repeat = row.repeat;
        let for_enter = editor.clone();
        let for_repeat = editor.clone();
        let for_remove = editor.clone();
        list.push(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap_2()
                .items_center()
                // The watch field and the answer field are one unit each —
                // relative basis, floor — and the flags travel with the
                // answer: a wide pane lays the row out flat, a narrow one
                // moves the answer and its flags to a second line whole.
                .child(
                    h_flex()
                        .w(relative(0.5))
                        .min_w(px(200.))
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(110.))
                                .child(Input::new(&row.expect)),
                        )
                        .child(Icon::new(IconName::ArrowRight).size_3().text_color(muted)),
                )
                .child(
                    h_flex()
                        .w(relative(0.5))
                        .min_w(px(240.))
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(110.))
                                .child(Input::new(&row.response)),
                        ),
                )
                .child(
                    // Two flags rather than a menu: each is a sentence, and a switch that
                    // says what it does is one click from either state.
                    Button::new(SharedString::from(format!("trigger-enter-{id}")))
                        .icon(Icon::new(if append_enter {
                            IconName::SquareCheck
                        } else {
                            IconName::Square
                        }))
                        .label(crate::i18n::t("回车", "Enter"))
                        .small()
                        .ghost()
                        .flex_shrink_0()
                        .tooltip(crate::i18n::t(
                            "回答之后补一个回车，提示符等待的就是它。",
                            "Send Enter after the answer, which is what a prompt waits for.",
                        ))
                        .on_click(move |_, _, cx| {
                            if let Some(editor) = for_enter.upgrade() {
                                let _ = editor.update(cx, |editor, cx| {
                                    if let Some(row) = editor
                                        .triggers
                                        .borrow_mut()
                                        .iter_mut()
                                        .find(|row| row.id == id)
                                    {
                                        row.append_enter = !row.append_enter;
                                    }
                                    cx.notify();
                                });
                            }
                        }),
                )
                .child(
                    Button::new(SharedString::from(format!("trigger-repeat-{id}")))
                        .icon(Icon::new(if repeat {
                            IconName::SquareCheck
                        } else {
                            IconName::Square
                        }))
                        .label(crate::i18n::t("重复", "Repeat"))
                        .small()
                        .ghost()
                        .flex_shrink_0()
                        .tooltip(crate::i18n::t(
                            "每次出现都回答；关闭则整个会话只回答一次。",
                            "Answer every time it appears; off answers once per session.",
                        ))
                        .on_click(move |_, _, cx| {
                            if let Some(editor) = for_repeat.upgrade() {
                                let _ = editor.update(cx, |editor, cx| {
                                    if let Some(row) = editor
                                        .triggers
                                        .borrow_mut()
                                        .iter_mut()
                                        .find(|row| row.id == id)
                                    {
                                        row.repeat = !row.repeat;
                                    }
                                    cx.notify();
                                });
                            }
                        }),
                )
                .child(
                    Button::new(SharedString::from(format!("trigger-remove-{id}")))
                        .icon(IconName::Trash)
                        .ghost()
                        .small()
                        .tooltip(crate::i18n::t("删除这条规则", "Remove this rule"))
                        .accessibility_label(crate::i18n::t("删除这条规则", "Remove this rule"))
                        .on_click(move |_, _, cx| {
                            if let Some(editor) = for_remove.upgrade() {
                                let _ = editor.update(cx, |editor, cx| {
                                    editor.triggers.borrow_mut().retain(|row| row.id != id);
                                    cx.notify();
                                });
                            }
                        }),
                )
                .into_any_element(),
        );
    }

    let empty = list.is_empty();
    let for_add = editor;
    v_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .p_3()
        .rounded_md()
        .border_1()
        .border_color(border)
        .child(
            h_flex()
                .w_full()
                .gap_2()
                .items_center()
                .child(
                    Button::new("trigger-add")
                        .icon(IconName::Plus)
                        .label(crate::i18n::t("添加规则", "Add a rule"))
                        .small()
                        .outline()
                        .flex_shrink_0()
                        .on_click(move |_, window, cx| {
                            if let Some(editor) = for_add.upgrade() {
                                let _ = editor.update(cx, |editor, cx| {
                                    let id = editor.next_trigger_id;
                                    editor.next_trigger_id += 1;
                                    let blank = crate::core::TriggerDraft {
                                        append_enter: true,
                                        ..Default::default()
                                    };
                                    let row = TriggerRow::new(id, &blank, window, cx);
                                    editor.triggers.borrow_mut().push(row);
                                    cx.notify();
                                });
                            }
                        }),
                ),
        )
        .child(div().text_xs().text_color(muted).child(crate::i18n::t(
            "输出里出现左侧文字时，自动回答右侧内容。",
            "When the left text appears in the output, the right is sent.",
        )))
        .when(empty, |this| {
            this.child(div().text_xs().text_color(muted).child(crate::i18n::t(
                "还没有自动应答规则。",
                "No automatic answers yet.",
            )))
        })
        .children(list)
        .into_any_element()
}

// The render is one long method by choice: of its ~500 lines, most are the
// form's field declarations, each two to five lines of `SettingField` wiring
// that names a draft accessor and a store setter. Extracting them into a
// builder would move 25 values through a tuple (or a struct that exists only
// to carry them between two methods called once each) — a second naming of
// everything for no reading gain. The reusable pieces (`Self::text`,
// `saved_secret_field`, `forwards_element`, `triggers_element`) already are
// methods; what remains is the form's own inventory.
impl Render for SessionEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The next field render registers only this frame's visible controls.
        self.text_fields.borrow_mut().clear();
        if self.reset_previews {
            self.clear_secret_previews(window, cx);
            self.reset_previews = false;
        }
        self.seed_forwards(window, cx);
        self.seed_triggers(window, cx);
        self.seed_password(window, cx);
        let draft = self.draft.clone();
        let editor = cx.entity().downgrade();
        let theme = cx.theme().clone();
        // Which fields apply is read here, once per frame, because the form is rebuilt
        // every frame and the kind can change while it is open. `SettingField::visible`
        // takes a plain bool set at build time, so a field that showed or hid itself
        // would be stuck on whatever the kind was when the page was first built.
        let kind_value = draft.borrow().kind.clone();
        let is_serial = kind_value == "serial";
        let is_ssh = kind_value == "ssh";
        if !is_ssh && self.key_import.busy() {
            self.key_import.cancel();
        }

        let store_for_name = self.store.clone();
        let name = self.text("name", |d| d.name.clone(), |d, v| d.name = v);
        let _ = store_for_name;

        let kind = Self::choice(
            &draft,
            editor.clone(),
            vec![
                (SharedString::from("ssh"), SharedString::from("SSH")),
                (SharedString::from("telnet"), SharedString::from("Telnet")),
                (SharedString::from("serial"), SharedString::from("Serial")),
            ],
            |d| d.kind.clone(),
            |d, v| d.kind = v,
        );

        let host = self.text("host", |d| d.host.clone(), |d, v| d.host = v);
        let user = self.text("user", |d| d.user.clone(), |d, v| d.user = v);
        // Keep the exact text until Save. A number field parses f64 eagerly, losing
        // empty/non-numeric edits and truncating fractions before validation can see them.
        let port = self.text("port", |d| d.port.clone(), |d, v| d.port = v);

        let auth = Self::choice(
            &draft,
            editor.clone(),
            vec![
                (
                    SharedString::from("password"),
                    crate::i18n::t("密码", "Password").into(),
                ),
                (
                    SharedString::from("key"),
                    crate::i18n::t("私钥", "Private key").into(),
                ),
                (
                    SharedString::from("keyboard-interactive"),
                    crate::i18n::t("键盘交互", "Keyboard interactive").into(),
                ),
            ],
            |d| d.auth.clone(),
            |d, v| d.auth = v,
        );

        // Masked: a password being typed is shoulder-surfable in plain form
        // (audit N-低1). The entity keeps the text; `sync_password` moves it
        // into the draft at save time.
        // An `element` field is rendered without any of the styling the framework
        // gives its own fields, so a bare `Input` here collapsed to its intrinsic
        // width and the row drew a stamp-sized box. Mirror what `gpui-component`'s
        // `StringField::render` does — same size, same width rule — so this row
        // lines up with every other one in the form.
        let password = {
            let input = self
                .password
                .clone()
                .expect("seed_password ran above while rendering");
            SettingField::element(
                move |options: &gpui_kit::component::setting::RenderOptions,
                      _: &mut Window,
                      _: &mut gpui_kit::App| {
                    Input::new(&input)
                        .disabled(options.is_disabled())
                        .with_size(options.size())
                        .map(|this| {
                            if options.layout().is_horizontal() {
                                this.w_64()
                            } else {
                                this.w_full()
                            }
                        })
                        .into_any_element()
                },
            )
        };
        let reveal_allowed = {
            let allowed = draft.borrow().allow_secret_reveal;
            let editor = editor.clone();
            SettingField::element(
                move |options: &gpui_kit::component::setting::RenderOptions,
                      _: &mut Window,
                      _: &mut gpui_kit::App| {
                    let editor = editor.clone();
                    div()
                        .debug_selector(|| "allow-secret-reveal".into())
                        .w(px(36.))
                        .child(
                            Switch::new("allow-secret-reveal")
                                .checked(allowed)
                                .disabled(options.is_disabled())
                                .with_size(options.size())
                                .on_click(move |allowed, window, cx| {
                                    if let Some(editor) = editor.upgrade() {
                                        editor.update(cx, |editor, cx| {
                                            editor.set_secret_reveal_allowed(*allowed, window, cx)
                                        });
                                    }
                                }),
                        )
                        .into_any_element()
                },
            )
        };
        let saved_password = self.saved_secret_field(0, cx);
        let saved_key = self.saved_secret_field(1, cx);
        let key_import = self.key_import_field(cx);
        let key_path = self.text(
            "private_key_path",
            |d| d.private_key_path.clone(),
            |d, v| d.private_key_path = v,
        );
        let proxy = self.text("proxy", |d| d.proxy.clone(), |d, v| d.proxy = v);
        let note = self.text("note", |d| d.note.clone(), |d, v| d.note = v);

        // Groups are a free-text field, not a dropdown, because the list of groups is
        // derived from the sessions in them: a dropdown would only offer the groups that
        // already exist, and a new session is often the first of its group.
        let group = self.text("group", |d| d.group.clone(), |d, v| d.group = v);

        // ---- Serial-only fields, built whatever the kind is so a kind change mid-form
        // has values to show rather than empty ones. They are only *added* when the kind
        // is serial.
        let device = self.text(
            "serial_port",
            |d| d.serial_port.clone(),
            |d, v| d.serial_port = v,
        );
        let baud = self.text("baud_rate", |d| d.baud_rate.clone(), |d, v| d.baud_rate = v);
        let data_bits = self.text("data_bits", |d| d.data_bits.clone(), |d, v| d.data_bits = v);
        let stop_bits = self.text("stop_bits", |d| d.stop_bits.clone(), |d, v| d.stop_bits = v);
        let parity = Self::choice(
            &draft,
            editor.clone(),
            vec![
                (SharedString::from("none"), SharedString::from("None")),
                (SharedString::from("odd"), SharedString::from("Odd")),
                (SharedString::from("even"), SharedString::from("Even")),
            ],
            |d| d.parity.clone(),
            |d, v| d.parity = v,
        );
        let flow_control = Self::choice(
            &draft,
            editor.clone(),
            vec![
                (SharedString::from("none"), SharedString::from("None")),
                (
                    SharedString::from("hardware"),
                    SharedString::from("Hardware (RTS/CTS)"),
                ),
                (
                    SharedString::from("software"),
                    SharedString::from("Software (XON/XOFF)"),
                ),
            ],
            |d| d.flow_control.clone(),
            |d, v| d.flow_control = v,
        );

        let saving = {
            let read = draft.clone();
            let switch = draft.clone();
            SettingField::switch(
                move |_| read.borrow().disable_shell_integration,
                move |value, _| switch.borrow_mut().disable_shell_integration = value,
            )
        };
        let vt100 = {
            let read = draft.clone();
            let switch = draft.clone();
            SettingField::switch(
                move |_| read.borrow().vt100_drawing,
                move |value, _| switch.borrow_mut().vt100_drawing = value,
            )
        };

        let mut connection = SettingGroup::new()
            .title(crate::i18n::t("连接", "Connection"))
            .item(
                SettingItem::new(crate::i18n::t("名称", "Name"), name).description(crate::i18n::t(
                    "留空则按主机自动命名。",
                    "Left blank, named after the host.",
                )),
            )
            .item(SettingItem::new(crate::i18n::t("类型", "Type"), kind));

        // A serial session has no host, port or username — it has a device and a
        // framing — so showing those fields for one is a form asking for values it will
        // discard. The two sets are built per kind and only the matching one is added.
        if is_serial {
            connection = connection
                .item(SettingItem::new(
                    crate::i18n::t("串口设备", "Serial device"),
                    device,
                ))
                .item(SettingItem::new(
                    crate::i18n::t("波特率", "Baud rate"),
                    baud,
                ))
                .item(SettingItem::new(
                    crate::i18n::t("数据位", "Data bits"),
                    data_bits,
                ))
                .item(SettingItem::new(
                    crate::i18n::t("停止位", "Stop bits"),
                    stop_bits,
                ))
                .item(SettingItem::new(crate::i18n::t("校验", "Parity"), parity))
                .item(SettingItem::new(
                    crate::i18n::t("流控", "Flow control"),
                    flow_control,
                ));
        } else {
            connection = connection
                .item(SettingItem::new(crate::i18n::t("主机", "Host"), host))
                .item(
                    SettingItem::new(crate::i18n::t("端口", "Port"), port).description(
                        crate::i18n::t(
                            "留空使用默认端口：SSH 22，Telnet 23。",
                            "Leave blank for the default: SSH 22, Telnet 23.",
                        ),
                    ),
                )
                .item(SettingItem::new(crate::i18n::t("用户名", "Username"), user));
        }
        connection = connection.item(SettingItem::new(crate::i18n::t("分组", "Group"), group));

        // Authentication is an SSH idea: telnet and serial have neither a password
        // prompt nor a key, and offering one would be a field that writes a value
        // nothing reads.
        let mut credentials = SettingGroup::new().title(crate::i18n::t("认证", "Authentication"));
        if is_ssh {
            credentials = credentials
                .item(SettingItem::new(crate::i18n::t("方式", "Method"), auth))
                .item(
                    SettingItem::new(crate::i18n::t("密码", "Password"), password).description(
                        crate::i18n::t(
                            "留空保留原密码。私钥认证时，此字段是密钥口令。",
                            "Leave empty to keep the saved value. For key authentication this is the key passphrase.",
                        ),
                    ),
                )
                .item(
                    SettingItem::new(crate::i18n::t("私钥路径", "Private key path"), key_path)
                        .description(crate::i18n::t(
                            "使用私钥认证时填写。",
                            "Used when authenticating with a key.",
                        )),
                )
                .item(SettingItem::new(crate::i18n::t("私钥内容", "Private-key contents"), key_import));
        } else {
            // Telnet: a password can be needed, a key cannot.
            credentials = credentials.item(
                SettingItem::new(crate::i18n::t("密码", "Password"), password).description(
                    crate::i18n::t(
                        "留空表示保留已保存的密码。",
                        "Left blank, the saved password is kept.",
                    ),
                ),
            );
        }

        if !is_serial {
            credentials = credentials
                .item(SettingItem::new(crate::i18n::t("允许查看已保存凭据", "Allow viewing saved credentials"), reveal_allowed)
                    .description(crate::i18n::t("仅本机会话编辑器。仍需点击眼睛查看；关闭后再次打开总是隐藏。复制需自行选择文本。", "Local session editor only. A separate reveal click is required; reopening always starts hidden. Select text explicitly to copy.")))
                .item(SettingItem::new(crate::i18n::t("已保存密码 / 密钥口令", "Saved password / key passphrase"), saved_password));
            if is_ssh && draft.borrow().private_key_inline_mode {
                credentials = credentials.item(SettingItem::new(
                    crate::i18n::t("已保存内联私钥", "Saved inline private key"),
                    saved_key,
                ));
            }
        }

        let advanced = SettingGroup::new()
            .title(crate::i18n::t("高级", "Advanced"))
            .item(
                SettingItem::new(crate::i18n::t("代理", "Proxy"), proxy).description(
                    crate::i18n::t(
                        "例如 socks5://127.0.0.1:1080，留空则直连。",
                        "For example socks5://127.0.0.1:1080. Blank connects directly.",
                    ),
                ),
            )
            .item(SettingItem::new(crate::i18n::t("备注", "Note"), note))
            .item(
                SettingItem::new(
                    crate::i18n::t("跳过 Shell 集成", "Skip shell integration"),
                    saving,
                )
                .description(crate::i18n::t(
                    "Windows / pwsh 服务器上会破坏 shell，故跳过。",
                    "Skips it on Windows / pwsh servers, where it breaks the shell.",
                )),
            )
            .item(
                SettingItem::new(crate::i18n::t("VT100 制表符", "VT100 line drawing"), vt100)
                    .description(crate::i18n::t(
                        "UTF-8 下也启用 DEC 制表符。",
                        "Honours DEC Special Graphics even in UTF-8 mode.",
                    )),
            );

        // Port forwarding is an SSH idea: telnet has no channel to forward over and a
        // serial line has no remote end. The table is the settings framework's field for
        // this group, which is why it is built from a shared handle rather than from
        // `self`: a field's closure receives an `App`, not this view's context, and
        // reaching back into the view while it is drawing would be a render inside a
        // render.
        let forwards_field = {
            let rows = self.forwards.clone();
            let editor = cx.entity().downgrade();
            SettingField::element(
                move |_: &gpui_kit::component::setting::RenderOptions,
                      _: &mut Window,
                      cx: &mut gpui_kit::App| {
                    let theme = cx.theme();
                    forwards_element(
                        rows.clone(),
                        editor.clone(),
                        theme.border,
                        theme.muted_foreground,
                    )
                },
            )
        };

        // Its own page, rather than a fourth group on the session page: the table is as
        // wide as five fields and grows a row at a time, and a group that pushes the
        // connection fields off the bottom is a form that hides what it is for.
        let forwards_page = SettingPage::new(crate::i18n::t("端口转发", "Port forwarding")).group(
            SettingGroup::new().item(
                SettingItem::new(
                    crate::i18n::t("转发规则", "Forwarding rules"),
                    forwards_field,
                )
                .description(crate::i18n::t(
                "本地和远程规则随 SSH 会话启动。动态 SOCKS5 代理请在“动态代理”页面统一开启或关闭。",
                "Local and remote rules start with the SSH session. Manage dynamic SOCKS5 proxies from the Dynamic proxies page.",
                )),
            ),
        );

        // The triggers, on their own page for the same reason and in the same shape: what
        // to watch for and what to answer is a table, and a table belongs on a page with
        // room for it.
        let triggers_field = {
            let rows = self.triggers.clone();
            let editor = cx.entity().downgrade();
            SettingField::element(
                move |_: &gpui_kit::component::setting::RenderOptions,
                      _: &mut Window,
                      cx: &mut gpui_kit::App| {
                    let theme = cx.theme();
                    triggers_element(
                        rows.clone(),
                        editor.clone(),
                        theme.border,
                        theme.muted_foreground,
                    )
                },
            )
        };
        let triggers_page = SettingPage::new(crate::i18n::t("自动应答", "Automatic answers"))
            .group(
                SettingGroup::new().item(
                    SettingItem::new(crate::i18n::t("应答规则", "Answer rules"), triggers_field)
                        .description(crate::i18n::t(
                            "用于回答每次都要输入的提示，例如登录后的二次确认。",
                            "For prompts that always ask the same thing, such as a confirmation \
                         after login.",
                        )),
                ),
            );

        let cancel = Button::new("editor-cancel")
            .debug_selector(|| "editor-cancel".to_string())
            .icon(IconName::X)
            .label(crate::i18n::t("取消", "Cancel"))
            .ghost()
            .on_click(cx.listener(|this, _, window, cx| {
                this.clear_sensitive_inputs(window, cx);
                this.outcome = Some(EditorOutcome::Cancelled);
                cx.notify();
            }));

        let save = Button::new("editor-save")
            .debug_selector(|| "editor-save".to_string())
            .icon(IconName::Check)
            .label(crate::i18n::t("保存", "Save"))
            .disabled(self.key_import.busy() || self.original_changed)
            .primary()
            .on_click(cx.listener(|this, _, window, cx| {
                if !this.flush_text_fields(window, cx) {
                    this.outcome = None;
                    this.save_error = Some(crate::i18n::t(
                        "请先确认或取消输入法候选，再保存。",
                        "Confirm or cancel the input-method candidate before saving.",
                    ));
                    cx.notify();
                    return;
                }
                this.save(cx);
                if this.outcome == Some(EditorOutcome::Saved) {
                    this.clear_sensitive_inputs(window, cx);
                }
                cx.notify();
            }));

        v_flex()
            .size_full()
            .bg(theme.background)
            // No header of its own. The overlay that holds this dialog already draws one,
            // and it reads this editor's `heading()`, so a second title inside the form was
            // the same sentence twice — the footer is the only part of the frame this dialog
            // needs to draw itself.
            .child(
                // A settings page rather than a bare form: it already has the label /
                // description / control layout, the section headings and the scrolling,
                // and a hand-rolled column would be a second version of all three.
                // Field state is cached by row position. Give each transport its own
                // subtree so a reused row cannot keep the old field's setter (for
                // example, a serial device edit writing into the hidden SSH host).
                div()
                    .id(SharedString::from(format!("session-fields-{kind_value}")))
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(
                        Settings::new("session-editor")
                            .page(
                                SettingPage::new(crate::i18n::t("会话", "Session"))
                                    .group(connection)
                                    .group(credentials)
                                    .group(advanced),
                            )
                            .when(is_ssh, |settings| {
                                settings
                                    .page(super::jump_chain_editor::page(
                                        self.draft.clone(),
                                        self.store.clone(),
                                        cx.entity().downgrade(),
                                    ))
                                    .page(forwards_page)
                                    .page(triggers_page)
                            })
                            .into_any_element(),
                    ),
            )
            .child(
                v_flex()
                    .w_full()
                    .flex_shrink_0()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(theme.border)
                    .children(self.connection_test_prompt(cx))
                    .when_some(self.save_error, |footer, error| {
                        footer.child(
                            div()
                                .id("editor-save-error")
                                .debug_selector(|| "editor-save-error".to_string())
                                .text_sm()
                                .text_color(theme.danger)
                                .child(error),
                        )
                    })
                    .child(
                        h_flex()
                            .w_full()
                            .flex_wrap()
                            .justify_end()
                            .gap_2()
                            .child(self.connection_test_button(cx))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .children(self.connection_test_feedback(cx)),
                            )
                            .when(
                                self.original_changed
                                    && self.store.borrow().get(&self.draft.borrow().id).is_some(),
                                |row| {
                                    row.child(
                                        Button::new("editor-use-latest")
                                            .debug_selector(|| "editor-use-latest".into())
                                            .label(crate::i18n::t(
                                                "载入最新会话",
                                                "Load latest session",
                                            ))
                                            .on_click(cx.listener(|editor, _, window, cx| {
                                                editor.confirm_replace_draft(window, cx)
                                            })),
                                    )
                                },
                            )
                            .when(
                                self.store.borrow().persistence_error()
                                    == Some(crate::config::PersistenceError::Conflict),
                                |row| {
                                    row.child(
                                        Button::new("editor-reload-profile")
                                            .label(crate::i18n::t(
                                                "重新加载配置",
                                                "Reload configuration",
                                            ))
                                            .on_click(cx.listener(|editor, _, _, cx| {
                                                editor.outcome = Some(EditorOutcome::ReloadProfile);
                                                cx.notify();
                                            })),
                                    )
                                },
                            )
                            .child(cancel)
                            .child(save),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::PortForwardDraft;
    use gpui_kit::gpui::{Modifiers, TestAppContext};
    use std::{fs, path::PathBuf};

    /// A disposable database with no user-config lookup, backups, or keyring access.
    pub(super) struct StoreFixture {
        directory: PathBuf,
        pub(super) store: Rc<RefCell<ConfigStore>>,
    }

    impl StoreFixture {
        pub(super) fn new() -> Self {
            let directory =
                std::env::temp_dir().join(format!("xenterm-editor-test-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&directory).unwrap();
            let store = ConfigStore {
                path: directory.join("sessions.db"),
                backup_dir: None,
                cache: Default::default(),
                key: [7; 32],
                keyring_enabled: false,
                saved_state: Default::default(),
            };
            Self {
                directory,
                store: Rc::new(RefCell::new(store)),
            }
        }

        // A directory where SQLite needs a file fails on all platforms, including
        // privileged CI users for whom chmod-based "read only" fixtures still write.
        fn block_database(&self) {
            let path = self.store.borrow().path.clone();
            if path.exists() {
                fs::rename(&path, self.directory.join("saved.db")).unwrap();
            }
            fs::create_dir(&path).unwrap();
        }

        fn unblock_database(&self) {
            let path = self.store.borrow().path.clone();
            fs::remove_dir(&path).unwrap();
            let saved = self.directory.join("saved.db");
            if saved.exists() {
                fs::rename(saved, path).unwrap();
            }
        }

        pub(super) fn disk_sessions(&self) -> Vec<Session> {
            let connection = rusqlite::Connection::open(&self.store.borrow().path).unwrap();
            let mut statement = connection
                .prepare("SELECT data FROM sessions ORDER BY ordinal")
                .unwrap();
            statement
                .query_map([], |row| row.get::<_, String>(0))
                .unwrap()
                .map(|row| serde_json::from_str(&row.unwrap()).unwrap())
                .collect()
        }

        fn other_window(&self) -> ConfigStore {
            let store = self.store.borrow();
            let saved = store.saved_state.lock().unwrap().clone();
            ConfigStore {
                path: store.path.clone(),
                backup_dir: None,
                cache: store.cache.clone(),
                key: store.key,
                keyring_enabled: false,
                saved_state: std::sync::Mutex::new(saved).into(),
            }
        }
    }

    impl Drop for StoreFixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.directory);
        }
    }

    fn secret_fixture() -> Session {
        let mut session = Session::new_empty();
        session.host = "synthetic.invalid".into();
        session.password = crate::config::Secret::new("synthetic-saved-password");
        session.private_key_inline = crate::config::Secret::new(
            "-----BEGIN SYNTHETIC KEY-----\nfixture-only\n-----END SYNTHETIC KEY-----",
        );
        session
    }

    struct EditorDialogHarness;

    impl Render for EditorDialogHarness {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
        }
    }

    #[gpui_kit::gpui::test]
    fn connection_test_rejects_invalid_draft_without_saving_or_closing(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let fixture = StoreFixture::new();
        let (view, cx) = cx.add_window_view(|_, _| {
            SessionEditor::new_session(fixture.store.clone(), String::new())
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let test = cx.debug_bounds("editor-test-connection").unwrap();
        cx.simulate_click(test.center(), Default::default());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(cx.debug_bounds("editor-test-error").is_some());
        view.update(cx, |editor, _| {
            assert!(editor.draft.borrow().id.is_empty());
            assert!(editor.take_outcome().is_none());
        });
        assert!(!fixture.store.borrow().path.exists());
        let cancel = cx.debug_bounds("editor-cancel").unwrap();
        cx.simulate_click(cancel.center(), Default::default());
        view.update(cx, |editor, _| {
            assert_eq!(editor.take_outcome(), Some(EditorOutcome::Cancelled));
        });
    }

    #[gpui_kit::gpui::test]
    fn native_dialog_dismissal_clears_actual_editor_and_replacement_drops_old_view(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::component::{Root, WindowExt as _};
        cx.update(gpui_kit::init);
        let fixture = StoreFixture::new();
        let (_, cx) = cx.add_window_view(|window, cx| {
            let harness = cx.new(|_| EditorDialogHarness);
            Root::new(harness, window, cx)
        });
        for cancel_key in ["escape", "cmd-."] {
            let editor = cx.update(|window, cx| {
                super::super::dialogs::bind_macos_cancel(cx);
                let mut session = secret_fixture();
                session.allow_secret_reveal = true;
                let editor = cx.new(|_| SessionEditor::edit(fixture.store.clone(), session));
                super::super::shell::Shell::editor_dialog(editor.clone(), window, cx);
                window.draw(cx).clear(cx);
                editor.update(cx, |editor, cx| {
                    editor.toggle_secret_preview(0, window, cx);
                    editor.toggle_secret_preview(1, window, cx);
                    editor.password.as_ref().unwrap().update(cx, |input, cx| {
                        input.set_value("synthetic-unsaved", window, cx);
                        input.focus(window, cx);
                    });
                });
                window.draw(cx).clear(cx);
                editor
            });
            cx.simulate_keystrokes(cancel_key);
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                assert!(!window.has_active_dialog(cx));
                editor.read_with(cx, |editor, _| {
                    assert!(editor.secret_previews.iter().all(Option::is_none));
                    assert!(editor.password.is_none());
                    assert!(editor.draft.borrow().password.is_empty());
                    assert!(editor.outcome.is_none(), "native dismissal never saves");
                });
            });
        }
        // Programmatic replacement skips toolkit on_close. Releasing the old view
        // must still clear its shared draft, even while a field closure owns that draft.
        let (old, draft) = cx.update(|window, cx| {
            let mut session = secret_fixture();
            session.allow_secret_reveal = true;
            let editor = cx.new(|_| SessionEditor::edit(fixture.store.clone(), session));
            super::super::shell::Shell::editor_dialog(editor.clone(), window, cx);
            window.draw(cx).clear(cx);
            let draft = editor.update(cx, |editor, cx| {
                editor.toggle_secret_preview(0, window, cx);
                editor.draft.borrow_mut().password = "synthetic-old-draft".into();
                editor.draft.clone()
            });
            window.close_dialog(cx);
            window.draw(cx).clear(cx);
            (editor, draft)
        });
        let old_weak = old.downgrade();
        drop(old);
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        assert!(old_weak.upgrade().is_none());
        assert!(draft.borrow().password.is_empty());
        assert!(fixture.store.borrow().sessions().is_empty());
    }

    // Exercise the real dialog, responsive Settings row and Textarea geometry.
    // TestPlatform has no native font renderer, so these checks prove bounds,
    // not glyph rasterization or the number of wrapped lines on a desktop.
    fn draw_saved_preview_dialog(cx: &mut gpui_kit::gpui::VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.simulate_next_frame(cx);
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
    }

    pub(super) fn saved_preview_layout_selector(index: usize, horizontal: bool) -> &'static str {
        match (index, horizontal) {
            (0, true) => "saved-password-layout-horizontal",
            (0, false) => "saved-password-layout-vertical",
            (1, true) => "saved-key-layout-horizontal",
            (1, false) => "saved-key-layout-vertical",
            _ => panic!("invalid synthetic saved-preview index"),
        }
    }

    fn settle_saved_preview_dialog(
        cx: &mut gpui_kit::gpui::VisualTestContext,
        mode: Option<(usize, bool)>,
    ) {
        use std::time::{Duration, Instant};

        // Dialog entrance animation uses wall time. Once the target row is
        // visible, require its actual mode and bounds to settle with the footer;
        // a stable footer alone does not prove the content panel has settled.
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut previous = None;
        let mut stable = 0;
        loop {
            draw_saved_preview_dialog(cx);
            let footer = cx.debug_bounds("editor-save");
            let mode_bounds = mode.and_then(|(index, horizontal)| {
                cx.debug_bounds(saved_preview_layout_selector(index, horizontal))
            });
            let opposite_bounds = mode.and_then(|(index, horizontal)| {
                cx.debug_bounds(saved_preview_layout_selector(index, !horizontal))
            });
            let mode_ready = mode.is_none() || (mode_bounds.is_some() && opposite_bounds.is_none());
            let bounds = (footer, mode_bounds);
            if footer.is_some() && mode_ready && Some(bounds) == previous {
                stable += 1;
                if stable == 3 {
                    return;
                }
            } else {
                stable = 0;
            }
            assert!(
                Instant::now() < deadline,
                "saved-preview dialog did not settle: expected_mode={mode:?}, footer={footer:?}, mode_bounds={mode_bounds:?}, opposite_bounds={opposite_bounds:?}"
            );
            previous = Some(bounds);
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn check_saved_preview_dialog_layout(
        cx: &mut TestAppContext,
        auth: crate::config::AuthMethod,
        index: usize,
    ) {
        use gpui_kit::component::{Root, WindowExt as _};
        cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::component::Theme::global_mut(cx).font_size = px(16.);
        });
        let fixture = StoreFixture::new();
        let (_, cx) = cx.add_window_view(|window, cx| {
            let harness = cx.new(|_| EditorDialogHarness);
            Root::new(harness, window, cx)
        });
        cx.simulate_resize(gpui_kit::size(px(1200.), px(900.)));
        let editor = cx.update(|window, cx| {
            window.activate_window();
            let mut session = secret_fixture();
            session.name = "synthetic-layout-session".into();
            session.auth = auth;
            session.allow_secret_reveal = true;
            let editor = cx.new(|_| SessionEditor::edit(fixture.store.clone(), session));
            super::super::shell::Shell::editor_dialog(editor.clone(), window, cx);
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
                "layout-clipboard-sentinel".into(),
            ));
            editor
        });
        settle_saved_preview_dialog(cx, None);

        // The first empty text control in the actual dialog's focus chain is
        // Settings search. Filtering puts the tested row inside the viewport;
        // offscreen debug bounds alone would not establish a usable preview.
        focus_editor_field(cx, "");
        cx.simulate_input(if index == 0 {
            crate::i18n::t("已保存密码 / 密钥口令", "Saved password / key passphrase")
        } else {
            crate::i18n::t("已保存内联私钥", "Saved inline private key")
        });
        settle_saved_preview_dialog(cx, Some((index, true)));
        assert!(editor.read_with(cx, |editor, _| editor.secret_previews[index].is_none()));
        let reveal = if index == 0 {
            "saved-password-reveal"
        } else {
            "saved-key-reveal"
        };
        let eye = cx
            .debug_bounds(reveal)
            .expect("filtered saved-secret row is visible");
        cx.simulate_click(eye.center(), Modifiers::default());
        settle_saved_preview_dialog(cx, Some((index, true)));
        let preview = editor.read_with(cx, |editor, _| {
            editor.secret_previews[index]
                .clone()
                .expect("explicit reveal creates preview")
        });

        let mut wide_width = None;
        // Settings switches at a 480px *content-panel* width. Its sidebar
        // shrinks proportionally too, so an 820px window can remain horizontal.
        for window_width in [1200., 760., 1200.] {
            // The test platform's resize event, not Window::resize (a no-op on
            // TestWindow), must drive both the dialog and Settings breakpoint.
            cx.simulate_resize(gpui_kit::size(px(window_width), px(900.)));
            let horizontal = window_width == 1200.;
            settle_saved_preview_dialog(cx, Some((index, horizontal)));
            assert!(
                cx.debug_bounds(saved_preview_layout_selector(index, horizontal))
                    .is_some(),
                "saved-preview row must render the expected Settings layout mode"
            );
            assert!(
                cx.debug_bounds(saved_preview_layout_selector(index, !horizontal))
                    .is_none(),
                "saved-preview row must not retain the opposite Settings layout mode"
            );
            let eye = cx.debug_bounds(reveal).unwrap();
            let footer = cx.debug_bounds("editor-save").unwrap();
            let text_bounds = preview.read_with(cx, |preview, _| {
                assert!(preview.presentation().is_readonly());
                preview.input_bounds()
            });
            // input_bounds is the inner text viewport. Include the toolkit's
            // default presentation padding and 1px border to check the frame.
            let inset_x = gpui_kit::component::Size::default().input_px() + px(1.);
            let inset_y = gpui_kit::component::Size::default().input_py() + px(1.);
            let bounds = gpui_kit::Bounds::new(
                gpui_kit::point(text_bounds.left() - inset_x, text_bounds.top() - inset_y),
                gpui_kit::size(
                    text_bounds.size.width + inset_x * 2.,
                    text_bounds.size.height + inset_y * 2.,
                ),
            );
            assert!(
                bounds.size.width >= px(240.),
                "saved preview must not collapse to reveal-button width: {bounds:?}"
            );
            let expected_height = if index == 0 { 60. } else { 120. };
            assert!(
                bounds.size.height >= px(expected_height - 4.)
                    && bounds.size.height <= px(expected_height),
                "saved preview must retain its bounded height: {bounds:?}"
            );
            assert!(
                bounds.left() >= px(48.)
                    && bounds.right() <= px(window_width - 48.)
                    && bounds.top() >= eye.bottom()
                    && bounds.bottom() < footer.top(),
                "saved preview must be inside the visible dialog body: {bounds:?}"
            );
            if window_width == 1200. {
                assert!(
                    bounds.size.width <= px(256.),
                    "horizontal row uses the normal field width"
                );
                if let Some(width) = wide_width {
                    assert_eq!(
                        bounds.size.width, width,
                        "resizing back restores the field width"
                    );
                }
                wide_width = Some(bounds.size.width);
            } else {
                assert!(
                    bounds.size.width > wide_width.unwrap() + px(40.),
                    "stacked row should expand across the available content width: {bounds:?}"
                );
            }
            cx.update(|_, cx| {
                assert_eq!(
                    cx.read_from_clipboard().unwrap().text().as_deref(),
                    Some("layout-clipboard-sentinel")
                );
            });
        }
        cx.simulate_keystrokes("escape");
        assert!(!cx.update(|window, cx| window.has_active_dialog(cx)));
        assert!(preview.read_with(cx, |preview, _| preview.value().is_empty()));
        assert!(
            fixture.store.borrow().sessions().is_empty(),
            "layout never saves a session"
        );
    }

    #[gpui_kit::gpui::test]
    fn saved_password_preview_tracks_dialog_layout(cx: &mut TestAppContext) {
        check_saved_preview_dialog_layout(cx, crate::config::AuthMethod::Password, 0);
    }

    #[gpui_kit::gpui::test]
    fn saved_key_passphrase_preview_tracks_dialog_layout(cx: &mut TestAppContext) {
        check_saved_preview_dialog_layout(cx, crate::config::AuthMethod::Key, 0);
    }

    #[gpui_kit::gpui::test]
    fn saved_private_key_preview_tracks_dialog_layout(cx: &mut TestAppContext) {
        check_saved_preview_dialog_layout(cx, crate::config::AuthMethod::Key, 1);
    }

    #[gpui_kit::gpui::test]
    fn saved_secrets_require_permission_and_separate_click_and_never_autocopy(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let fixture = StoreFixture::new();
        let handle = Rc::new(RefCell::new(None));
        let (_, cx) = cx.add_window_view({
            let store = fixture.store.clone();
            let handle = handle.clone();
            move |window, cx| {
                let editor = cx.new(|_| SessionEditor::edit(store, secret_fixture()));
                *handle.borrow_mut() = Some(editor.clone());
                gpui_kit::component::Root::new(editor, window, cx)
            }
        });
        let view = handle.borrow_mut().take().unwrap();
        cx.update(|window, cx| {
            window.resize(gpui_kit::size(px(1100.), px(1900.)));
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
                "clipboard-sentinel".into(),
            ));
            window.draw(cx).clear(cx);
        });
        let eye = cx
            .debug_bounds("saved-password-reveal")
            .expect("real eye button");
        cx.simulate_click(eye.center(), Modifiers::default());
        view.update(cx, |editor, cx| {
            assert!(editor.secret_previews.iter().all(Option::is_none));
            assert!(editor
                .password
                .as_ref()
                .unwrap()
                .read(cx)
                .value()
                .is_empty());

            assert!(
                editor.secret_previews.iter().all(Option::is_none),
                "permission alone never loads credentials"
            );
        });
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        let permission = cx.debug_bounds("allow-secret-reveal").unwrap();
        cx.simulate_click(permission.center(), Modifiers::default());
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        let eye = cx.debug_bounds("saved-password-reveal").unwrap();
        cx.simulate_click(eye.center(), Modifiers::default());
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        let preview = view.read_with(cx, |editor, cx| {
            assert!(editor
                .password
                .as_ref()
                .unwrap()
                .read(cx)
                .value()
                .is_empty());
            assert!(editor.draft.borrow().password.is_empty());
            let preview = editor.secret_previews[0].clone().unwrap();
            assert_eq!(
                preview.read(cx).value().as_ref(),
                "synthetic-saved-password"
            );
            preview
        });
        cx.update(|window, cx| {
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().as_deref(),
                Some("clipboard-sentinel")
            );
            preview.update(cx, |state, cx| state.focus(window, cx));
        });
        cx.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-a cmd-c"
        } else {
            "ctrl-a ctrl-c"
        });
        cx.update(|_, cx| {
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().as_deref(),
                Some("synthetic-saved-password")
            );
        });
        cx.simulate_input("must-not-change-preview");
        assert_eq!(
            preview.read_with(cx, |state, _| state.value().to_string()),
            "synthetic-saved-password"
        );
        let eye = cx.debug_bounds("saved-password-reveal").unwrap();
        cx.simulate_click(eye.center(), Modifiers::default());
        assert!(view.read_with(cx, |editor, _| editor.secret_previews[0].is_none()));
        preview.read_with(cx, |preview, _| {
            assert!(
                preview.value().is_empty(),
                "even a retained preview has no text/history after hiding"
            );
            assert_eq!(preview.selected_range(), 0..0);
        });
        cx.update(|window, cx| {
            use gpui_kit::component::WindowExt as _;
            assert!(
                window.focused_input(cx).is_none(),
                "Root must not retain a focused hidden secret"
            );
        });
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        cx.update(|_, cx| {
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
                "hidden-sentinel".into(),
            ))
        });
        cx.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-a cmd-c"
        } else {
            "ctrl-a ctrl-c"
        });
        cx.update(|_, cx| {
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().as_deref(),
                Some("hidden-sentinel")
            )
        });
        let eye = cx.debug_bounds("saved-password-reveal").unwrap();
        cx.simulate_click(eye.center(), Modifiers::default());
        let fresh_preview =
            view.read_with(cx, |editor, _| editor.secret_previews[0].clone().unwrap());
        assert_ne!(fresh_preview.entity_id(), preview.entity_id());
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        let eye = cx.debug_bounds("saved-password-reveal").unwrap();
        cx.simulate_click(eye.center(), Modifiers::default());
        assert!(fresh_preview.read_with(cx, |state, _| state.value().is_empty()));
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        let eye = cx.debug_bounds("saved-key-reveal").unwrap();
        cx.simulate_click(eye.center(), Modifiers::default());
        view.update(cx, |editor, cx| {
            assert_eq!(
                editor.secret_previews[1]
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .value()
                    .as_ref(),
                secret_fixture().private_key_inline.as_str()
            );
            assert!(editor.draft.borrow().private_key_inline.is_empty());
        });
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        let permission = cx.debug_bounds("allow-secret-reveal").unwrap();
        cx.simulate_click(permission.center(), Modifiers::default());
        assert!(view.read_with(cx, |editor, _| editor
            .secret_previews
            .iter()
            .all(Option::is_none)));
        assert!(
            fixture.store.borrow().sessions().is_empty(),
            "viewing never saves"
        );
    }

    #[gpui_kit::gpui::test]
    fn reveal_cancel_save_and_reopen_keep_secrets_hidden_and_unchanged(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let fixture = StoreFixture::new();
        let mut original = secret_fixture();
        original.allow_secret_reveal = true;
        fixture
            .store
            .borrow_mut()
            .upsert_and_save(original.clone())
            .unwrap();
        let (view, cx) = cx.add_window_view({
            let store = fixture.store.clone();
            let original = original.clone();
            move |_, _| SessionEditor::edit(store, original)
        });
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            view.update(cx, |editor, cx| {
                assert!(editor.secret_previews.iter().all(Option::is_none));
                assert!(editor
                    .password
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .value()
                    .is_empty());
                editor.toggle_secret_preview(0, window, cx);
                editor.toggle_secret_preview(1, window, cx);
                editor.password.as_ref().unwrap().update(cx, |input, cx| {
                    input.set_value("synthetic-unsaved-password", window, cx)
                });
                editor.draft.borrow_mut().password = "synthetic-draft-password".into();
            });
            window.draw(cx).clear(cx);
        });
        let cancel = cx.debug_bounds("editor-cancel").unwrap();
        cx.simulate_click(cancel.center(), Modifiers::default());
        view.update(cx, |editor, cx| {
            assert_eq!(editor.take_outcome(), Some(EditorOutcome::Cancelled));
            assert!(editor.secret_previews.iter().all(Option::is_none));
            assert!(editor
                .password
                .as_ref()
                .is_none_or(|input| input.read(cx).value().is_empty()));
            assert!(editor.draft.borrow().password.is_empty());
        });
        assert_eq!(
            fixture.store.borrow().sessions()[0].password.as_str(),
            original.password.as_str()
        );
        // A fresh editor reuses the persisted opt-in, never a previous preview/selection.
        view.update(cx, |editor, _| {
            *editor = SessionEditor::edit(fixture.store.clone(), original.clone())
        });
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            view.update(cx, |editor, cx| {
                assert!(editor.secret_previews.iter().all(Option::is_none));
                assert!(editor
                    .password
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .value()
                    .is_empty());
                editor.toggle_secret_preview(0, window, cx);
                editor.save(cx);
                editor.clear_sensitive_inputs(window, cx);
                assert_eq!(editor.take_outcome(), Some(EditorOutcome::Saved));
                assert!(editor.secret_previews.iter().all(Option::is_none));
                assert!(editor.password.is_none());
            });
        });
        let saved = fixture.store.borrow().sessions()[0].clone();
        assert!(saved.allow_secret_reveal);
        assert_eq!(saved.password.as_str(), original.password.as_str());
        assert_eq!(
            saved.private_key_inline.as_str(),
            original.private_key_inline.as_str()
        );
        let disk = fixture.disk_sessions();
        assert!(disk[0].allow_secret_reveal);
        assert_ne!(disk[0].password.as_str(), original.password.as_str());
        assert_ne!(
            disk[0].private_key_inline.as_str(),
            original.private_key_inline.as_str()
        );
    }

    /// Find a real text control through the keyboard focus chain, without reaching
    /// into the toolkit's private state or substituting a draft setter for typing.
    fn focus_editor_field(
        cx: &mut gpui_kit::gpui::VisualTestContext,
        value: &str,
    ) -> gpui_kit::component::input::AnyInputState {
        use gpui_kit::component::WindowExt as _;
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            window.blur(cx);
        });
        for _ in 0..40 {
            let field = cx.update(|window, cx| {
                window.focus_next(cx);
                window.draw(cx).clear(cx);
                window
                    .focused_input(cx)
                    .filter(|input| input.value(cx).as_ref() == value)
            });
            if let Some(field) = field {
                return field;
            }
        }
        panic!("visible editor field was not keyboard-focusable: {value}");
    }

    #[gpui_kit::gpui::test]
    fn changing_transport_keeps_text_bound_to_the_visible_field(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let fixture = StoreFixture::new();
        let handle = Rc::new(RefCell::new(None));
        let (_, cx) = cx.add_window_view({
            let store = fixture.store.clone();
            let handle = handle.clone();
            move |window, cx| {
                let editor = cx.new(|_| SessionEditor::new_session(store, String::new()));
                editor.update(cx, |editor, _| {
                    let mut draft = editor.draft.borrow_mut();
                    draft.name = "transport-test-name".into();
                    draft.host = "offline.invalid".into();
                    draft.port = "2222".into();
                    draft.serial_port = "/dev/serial-fixture".into();
                    draft.note = "transport-note".into();
                });
                *handle.borrow_mut() = Some(editor.clone());
                gpui_kit::component::Root::new(editor, window, cx)
            }
        });
        let view = handle.borrow_mut().take().unwrap();
        cx.update(|window, cx| {
            window.resize(gpui_kit::size(px(1100.), px(1900.)));
            window.draw(cx).clear(cx);
        });
        for (kind, selection, initial, typed) in [
            (
                "serial",
                "down down down enter",
                "/dev/serial-fixture",
                "/dev/serial-edited",
            ),
            (
                "telnet",
                "down down enter",
                "offline.invalid",
                "telnet.invalid",
            ),
            ("ssh", "down enter", "telnet.invalid", "edited.invalid"),
        ] {
            // Type is the next tab stop after Name. Activate the actual dropdown,
            // then select SSH / Telnet / Serial through its real popup-menu actions.
            focus_editor_field(cx, "transport-test-name");
            cx.update(|window, cx| window.focus_next(cx));
            cx.simulate_keystrokes("enter");
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
            });
            cx.simulate_keystrokes(selection);
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
            });
            assert_eq!(
                view.read_with(cx, |editor, _| editor.draft.borrow().kind.clone()),
                kind
            );

            focus_editor_field(cx, initial);
            cx.simulate_keystrokes(if cfg!(target_os = "macos") {
                "cmd-a backspace"
            } else {
                "ctrl-a backspace"
            });
            cx.simulate_input(typed);
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
            });
            view.read_with(cx, |editor, _| {
                let draft = editor.draft.borrow();
                if kind == "serial" {
                    assert_eq!(draft.serial_port, typed);
                    assert_eq!(draft.host, "offline.invalid");
                } else {
                    assert_eq!(draft.host, typed);
                    assert_eq!(draft.serial_port, "/dev/serial-edited");
                }
                assert_eq!(draft.port, "2222");
                assert_eq!(draft.note, "transport-note");
                assert_eq!(draft.baud_rate, "115200");
                assert_eq!(draft.data_bits, "8");
                assert_eq!(draft.stop_bits, "1");
            });
        }
        assert!(fixture.store.borrow().sessions().is_empty());
    }

    #[gpui_kit::gpui::test]
    fn port_input_keeps_raw_edits_until_save(cx: &mut TestAppContext) {
        use gpui_kit::component::WindowExt as _;
        cx.update(gpui_kit::init);
        let fixture = StoreFixture::new();
        let handle = Rc::new(RefCell::new(None));
        let (_, cx) = cx.add_window_view({
            let store = fixture.store.clone();
            let handle = handle.clone();
            move |window, cx| {
                let editor = cx.new(|_| SessionEditor::new_session(store, String::new()));
                editor.update(cx, |editor, _| {
                    editor.draft.borrow_mut().host = "offline.invalid".into()
                });
                *handle.borrow_mut() = Some(editor.clone());
                gpui_kit::component::Root::new(editor, window, cx)
            }
        });
        let view = handle.borrow_mut().take().unwrap();
        cx.update(|window, cx| {
            window.resize(gpui_kit::size(px(1100.), px(1900.)));
            window.draw(cx).clear(cx);
            window.blur(cx);
        });
        let mut port_input = None;
        for _ in 0..40 {
            port_input = cx.update(|window, cx| {
                window.focus_next(cx);
                window.draw(cx).clear(cx);
                window
                    .focused_input(cx)
                    .filter(|input| input.value(cx).as_ref() == "22")
            });
            if port_input.is_some() {
                break;
            }
        }
        let port_input = port_input.expect("visible port input is keyboard-focusable");
        for raw in ["65536", "-1", "0", "abc", "22.5", ""] {
            cx.update(|window, cx| port_input.focus_handle(cx).focus(window, cx));
            cx.simulate_keystrokes(if cfg!(target_os = "macos") {
                "cmd-a backspace"
            } else {
                "ctrl-a backspace"
            });
            if !raw.is_empty() {
                cx.simulate_input(raw);
            }
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
            });
            view.update(cx, |editor, cx| {
                assert_eq!(
                    editor.draft.borrow().port,
                    raw,
                    "the control must not keep the previous number or truncate it"
                );
                editor.save(cx);
                if raw.is_empty() {
                    assert_eq!(editor.take_outcome(), Some(EditorOutcome::Saved));
                } else {
                    assert!(editor.take_outcome().is_none());
                    assert_eq!(
                        editor.save_error,
                        Some(draft_validation_message(SessionDraftError::Port))
                    );
                    assert!(editor.store.borrow().sessions().is_empty());
                    assert_eq!(editor.draft.borrow().port, raw);
                }
            });
        }
        assert_eq!(fixture.disk_sessions()[0].port, 22);
    }

    #[gpui_kit::gpui::test]
    fn invalid_form_clicks_keep_input_open_and_never_write_then_retry_once(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let fixture = StoreFixture::new();
        let (view, cx) = cx.add_window_view({
            let store = fixture.store.clone();
            move |_, _| SessionEditor::new_session(store, "fixture-group".into())
        });
        for (host, port, error) in [
            ("", "22", SessionDraftError::Host),
            ("   ", "22", SessionDraftError::Host),
            ("bad host", "22", SessionDraftError::Host),
            ("offline.invalid", "65536", SessionDraftError::Port),
            ("offline.invalid", "-1", SessionDraftError::Port),
            ("offline.invalid", "0", SessionDraftError::Port),
            ("offline.invalid", "abc", SessionDraftError::Port),
            ("offline.invalid", "22.5", SessionDraftError::Port),
        ] {
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                view.update(cx, |editor, cx| {
                    let mut draft = editor.draft.borrow_mut();
                    draft.host = host.into();
                    draft.port = port.into();
                    draft.note = "unsaved fixture note".into();
                    editor.password.as_ref().unwrap().update(cx, |input, cx| {
                        input.set_value("fixture-only-password", window, cx);
                    });
                });
                window.draw(cx).clear(cx);
            });
            for _ in 0..2 {
                let save = cx.debug_bounds("editor-save").unwrap();
                cx.simulate_click(save.center(), Modifiers::default());
                view.update(cx, |editor, cx| {
                    assert_eq!(editor.take_outcome(), None);
                    assert_eq!(editor.save_error, Some(draft_validation_message(error)));
                    let draft = editor.draft.borrow();
                    assert_eq!(draft.host, host);
                    assert_eq!(draft.port, port);
                    assert_eq!(draft.note, "unsaved fixture note");
                    assert_eq!(draft.group, "fixture-group");
                    assert_eq!(draft.password, "fixture-only-password");
                    assert_eq!(
                        editor.password.as_ref().unwrap().read(cx).value().as_ref(),
                        "fixture-only-password"
                    );
                    assert!(
                        draft.id.is_empty(),
                        "invalid input does not acquire a saved identity"
                    );
                });
                assert!(fixture.store.borrow().sessions().is_empty());
                assert!(!fixture.store.borrow().path.exists());
                cx.update(|window, cx| {
                    window.draw(cx).clear(cx);
                });
                assert!(cx.debug_bounds("editor-save-error").is_some());
            }
        }
        // Correct the input, keep optional name/user blank, and save without any
        // reachable host, authentication, or connection test. A second click is idempotent.
        view.update(cx, |editor, _| {
            editor.draft.borrow_mut().port = "65535".into()
        });
        for _ in 0..2 {
            let save = cx.debug_bounds("editor-save").unwrap();
            cx.simulate_click(save.center(), Modifiers::default());
            view.update(cx, |editor, _| {
                assert_eq!(editor.take_outcome(), Some(EditorOutcome::Saved));
                assert!(editor.save_error.is_none());
            });
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
            });
        }
        let disk = fixture.disk_sessions();
        assert_eq!(disk.len(), 1);
        assert_eq!(disk[0].name, "offline.invalid");
        assert_eq!(disk[0].port, 65535);
        assert!(disk[0].user.is_empty());
        assert!(cx.debug_bounds("editor-save-error").is_none());
    }

    #[gpui_kit::gpui::test]
    fn invalid_edit_preserves_existing_store_and_can_be_cancelled(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let fixture = StoreFixture::new();
        let mut draft = SessionDraft::new_ssh();
        draft.id = "valid-existing".into();
        draft.host = "original.invalid".into();
        let original = draft.to_session(None);
        fixture
            .store
            .borrow_mut()
            .upsert_and_save(original.clone())
            .unwrap();
        let (view, cx) = cx.add_window_view({
            let store = fixture.store.clone();
            move |_, _| SessionEditor::edit(store, original)
        });
        view.update(cx, |editor, cx| {
            editor.draft.borrow_mut().port = "65536".into();
            editor.save(cx);
            assert!(editor.take_outcome().is_none());
            assert_eq!(editor.draft.borrow().port, "65536");
        });
        assert_eq!(fixture.store.borrow().sessions()[0].port, 22);
        assert_eq!(fixture.disk_sessions()[0].port, 22);
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        let cancel = cx.debug_bounds("editor-cancel").unwrap();
        cx.simulate_click(cancel.center(), Modifiers::default());
        assert_eq!(
            view.update(cx, |editor, _| editor.take_outcome()),
            Some(EditorOutcome::Cancelled)
        );
        assert_eq!(fixture.disk_sessions()[0].port, 22);
    }

    #[gpui_kit::gpui::test]
    fn invalid_jump_route_keeps_editor_open_without_writing(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let fixture = StoreFixture::new();
        let (view, cx) = cx.add_window_view({
            let store = fixture.store.clone();
            move |_, _| SessionEditor::new_session(store, String::new())
        });
        view.update(cx, |editor, cx| {
            editor.draft.borrow_mut().host = "offline.invalid".into();
            editor.draft.borrow_mut().jump_session_ids = vec!["missing-hop".into()];
            editor.save(cx);
            assert!(editor.take_outcome().is_none());
            assert!(editor.save_error.is_some());
            assert!(editor.store.borrow().sessions().is_empty());
            assert!(!editor.store.borrow().path.exists());
            editor.draft.borrow_mut().jump_session_ids.clear();
            editor.save(cx);
            assert_eq!(editor.take_outcome(), Some(EditorOutcome::Saved));
            assert!(editor.save_error.is_none());
        });
        assert_eq!(fixture.disk_sessions().len(), 1);
    }

    #[gpui_kit::gpui::test]
    fn a_failed_new_session_save_keeps_the_form_and_retries_once(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let fixture = StoreFixture::new();
        fixture.block_database();
        let (view, cx) = cx.add_window_view({
            let store = fixture.store.clone();
            move |_, _| SessionEditor::new_session(store, "fixture-group".into())
        });
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            view.update(cx, |editor, cx| {
                editor.draft.borrow_mut().host = "fixture.example".into();
                editor.password.as_ref().unwrap().update(cx, |input, cx| {
                    input.set_value("fixture-only-password", window, cx);
                });
            });
        });

        let mut first_id = None;
        for _ in 0..2 {
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
            });
            let save = cx.debug_bounds("editor-save").expect("visible save button");
            cx.simulate_click(save.center(), Modifiers::default());
            view.update(cx, |editor, cx| {
                assert_eq!(editor.take_outcome(), None, "the dialog stays open");
                let error = editor.save_error.expect("the failure has an explanation");
                assert!(!error.contains("fixture-only-password"));
                let draft = editor.draft.borrow();
                assert_eq!(draft.host, "fixture.example");
                assert_eq!(draft.group, "fixture-group");
                assert_eq!(draft.password, "fixture-only-password");
                assert_eq!(
                    editor.password.as_ref().unwrap().read(cx).value().as_ref(),
                    "fixture-only-password"
                );
                assert!(!draft.id.is_empty());
                assert_eq!(first_id.get_or_insert(draft.id.clone()), &draft.id);
            });
            assert!(fixture.store.borrow().sessions().is_empty());
        }
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        assert!(cx.debug_bounds("editor-save-error").is_some());

        fixture.unblock_database();
        for _ in 0..2 {
            let save = cx.debug_bounds("editor-save").unwrap();
            cx.simulate_click(save.center(), Modifiers::default());
            view.update(cx, |editor, _| {
                assert_eq!(editor.take_outcome(), Some(EditorOutcome::Saved));
                assert!(editor.save_error.is_none());
            });
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
            });
            let store = fixture.store.borrow();
            assert_eq!(store.sessions().len(), 1);
            assert_eq!(Some(&store.sessions()[0].id), first_id.as_ref());
            assert_eq!(
                store.sessions()[0].password.as_str(),
                "fixture-only-password"
            );
            let disk = fixture.disk_sessions();
            assert_eq!(disk.len(), 1, "a retry never creates a duplicate session");
            assert_eq!(disk[0].id, store.sessions()[0].id);
            assert_eq!(disk[0].host, "fixture.example");
            assert_ne!(disk[0].password.as_str(), "fixture-only-password");
        }
        assert!(cx.debug_bounds("editor-save-error").is_none());
    }

    #[gpui_kit::gpui::test]
    fn a_failed_edit_restores_the_saved_session_until_retry(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let fixture = StoreFixture::new();
        let mut draft = SessionDraft::new_ssh();
        draft.id = "existing-fixture".into();
        draft.host = "original.example".into();
        draft.password = "original-fixture-password".into();
        let original = draft.to_session(None);
        fixture
            .store
            .borrow_mut()
            .upsert_and_save(original.clone())
            .unwrap();
        fixture.block_database();
        let (view, cx) = cx.add_window_view({
            let store = fixture.store.clone();
            let original = original.clone();
            move |_, _| SessionEditor::edit(store, original)
        });
        view.update(cx, |editor, cx| {
            editor.draft.borrow_mut().host = "edited.example".into();
            editor.save(cx);
            assert_eq!(editor.take_outcome(), None);
            assert!(editor.save_error.is_some());
            assert_eq!(editor.draft.borrow().host, "edited.example");
        });
        assert_eq!(
            serde_json::to_value(&fixture.store.borrow().sessions()[0]).unwrap(),
            serde_json::to_value(&original).unwrap(),
            "a failed edit must not change the live session"
        );
        fixture.unblock_database();
        fixture.store.borrow().save().unwrap();
        assert_eq!(fixture.disk_sessions()[0].host, "original.example");
        view.update(cx, |editor, cx| {
            editor.save(cx);
            assert_eq!(editor.take_outcome(), Some(EditorOutcome::Saved));
            assert!(editor.save_error.is_none());
        });
        let store = fixture.store.borrow();
        assert_eq!(store.sessions().len(), 1);
        assert_eq!(store.sessions()[0].host, "edited.example");
        assert_eq!(
            store.sessions()[0].password.as_str(),
            "original-fixture-password"
        );
        let disk = fixture.disk_sessions();
        assert_eq!(disk.len(), 1);
        assert_eq!(disk[0].id, original.id);
        assert_eq!(disk[0].host, "edited.example");
    }

    #[gpui_kit::gpui::test]
    fn a_conflicting_save_keeps_the_editor_draft_and_external_changes(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let fixture = StoreFixture::new();
        let mut draft = SessionDraft::new_ssh();
        draft.id = "conflicting-fixture".into();
        draft.host = "original.example".into();
        draft.password = "original-fixture-password".into();
        let original = draft.to_session(None);
        fixture
            .store
            .borrow_mut()
            .upsert_and_save(original.clone())
            .unwrap();

        // Another window starts from the same loaded snapshot, but its save
        // bookkeeping is independent of the editor's stale in-memory store.
        let mut other_window = fixture.other_window();
        let (view, cx) = cx.add_window_view({
            let store = fixture.store.clone();
            let original = original.clone();
            move |_, _| SessionEditor::edit(store, original)
        });
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            view.update(cx, |editor, cx| {
                editor.draft.borrow_mut().host = "pending.example".into();
                editor.password.as_ref().unwrap().update(cx, |input, cx| {
                    input.set_value("pending-fixture-password", window, cx);
                });
            });
        });

        let mut external = original.clone();
        external.host = "external.example".into();
        other_window.upsert_and_save(external).unwrap();

        for _ in 0..2 {
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
            });
            let save = cx.debug_bounds("editor-save").expect("visible save button");
            cx.simulate_click(save.center(), Modifiers::default());
            view.update(cx, |editor, cx| {
                assert_eq!(editor.take_outcome(), None, "the stale dialog stays open");
                assert_eq!(
                    editor.save_error,
                    Some(save_failure_message(&crate::config::ConfigurationChanged.into()))
                );
                let draft = editor.draft.borrow();
                assert_eq!(draft.id, original.id);
                assert_eq!(draft.host, "pending.example");
                assert_eq!(draft.password, "pending-fixture-password");
                assert_eq!(
                    editor.password.as_ref().unwrap().read(cx).value().as_ref(),
                    "pending-fixture-password"
                );
            });
            assert_eq!(fixture.store.borrow().sessions()[0].host, "original.example");
            let disk = fixture.disk_sessions();
            assert_eq!(disk.len(), 1);
            assert_eq!(disk[0].host, "external.example");
        }
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        assert!(cx.debug_bounds("editor-save-error").is_some());
        let snapshot = fixture.store.borrow().prepare_reload(false)().unwrap();
        assert_eq!(
            fixture.store.borrow_mut().apply_reload(snapshot),
            crate::config::ReloadResult::Applied
        );
        view.update(cx, |editor, cx| {
            editor.profile_reloaded(None, cx);
            assert!(editor.original_changed);
            assert_eq!(editor.draft.borrow().host, "pending.example");
            editor.save(cx);
            assert!(editor.take_outcome().is_none());
        });
        assert_eq!(fixture.disk_sessions()[0].host, "external.example");
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        let latest = cx.debug_bounds("editor-use-latest").unwrap();
        cx.simulate_click(latest.center(), Default::default());
        cx.simulate_prompt_answer(crate::i18n::t("保留草稿", "Keep draft"));
        cx.run_until_parked();
        view.update(cx, |editor, _| {
            assert!(editor.take_outcome().is_none());
            assert_eq!(editor.draft.borrow().host, "pending.example");
        });
        cx.simulate_click(latest.center(), Default::default());
        cx.simulate_prompt_answer(crate::i18n::t("替换草稿", "Replace draft"));
        cx.run_until_parked();
        view.update(cx, |editor, _| {
            assert_eq!(editor.take_outcome(), Some(EditorOutcome::UseLatest));
            assert_eq!(editor.latest_session().unwrap().host, "external.example");
        });
    }

    #[gpui_kit::gpui::test]
    fn live_profile_reload_keeps_draft_saveable_after_an_unrelated_edit(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let fixture = StoreFixture::new();
        let mut original = SessionDraft::new_ssh();
        original.id = "edited-session".into();
        original.host = "original.example".into();
        let original = original.to_session(None);
        fixture
            .store
            .borrow_mut()
            .upsert_and_save(original.clone())
            .unwrap();
        let mut other = fixture.other_window();
        let (view, cx) =
            cx.add_window_view(|_, _| SessionEditor::edit(fixture.store.clone(), original));
        view.update(cx, |editor, _| {
            editor.draft.borrow_mut().host = "edited.example".into()
        });
        other.set_download_dir("externally changed".into());
        other.save().unwrap();
        let snapshot = fixture.store.borrow().prepare_reload(false)().unwrap();
        assert_eq!(
            fixture.store.borrow_mut().apply_reload(snapshot),
            crate::config::ReloadResult::Applied
        );
        view.update(cx, |editor, cx| {
            editor.profile_reloaded(None, cx);
            editor.save(cx);
            assert_eq!(editor.take_outcome(), Some(EditorOutcome::Saved));
        });
        assert_eq!(fixture.disk_sessions()[0].host, "edited.example");
        assert_eq!(fixture.store.borrow().download_dir(), "externally changed");
    }

    #[test]
    fn configuration_conflict_guidance_requires_the_typed_error() {
        let expected = crate::i18n::t(
            "配置已在别处更改，正在自动刷新。输入已保留，刷新后请再次保存。",
            "Configuration changed elsewhere and is refreshing automatically. Your entries are kept. Save again after the refresh.",
        );
        let conflict = anyhow::Error::new(crate::config::ConfigurationChanged);
        assert_eq!(save_failure_message(&conflict), expected);
        let wrapped = conflict.context("fixture-secret-in-a-path-or-error");
        assert_eq!(save_failure_message(&wrapped), expected);
        assert!(!save_failure_message(&wrapped).contains("fixture-secret"));
        assert_ne!(
            save_failure_message(&anyhow::anyhow!("configuration changed elsewhere")),
            expected,
            "arbitrary error text must not be classified as a typed conflict"
        );
        let uncertain = wrapped.context(crate::config::SessionCredentialRollbackFailed);
        assert_ne!(save_failure_message(&uncertain), expected);
        assert!(!save_failure_message(&uncertain).contains("fixture-secret"));
    }

    #[test]
    fn save_diagnostics_do_not_echo_error_details() {
        let error = anyhow::anyhow!("fixture-secret-in-an-arbitrary-error");
        assert!(!save_failure_message(&error).contains("fixture-secret"));
        let uncertain = error.context(crate::config::SessionCredentialRollbackFailed);
        let message = save_failure_message(&uncertain);
        assert!(!message.contains("fixture-secret"));
        assert_eq!(
            message,
            crate::i18n::t(
                "无法确认保存结果或系统钥匙串中的原密码已恢复。输入已保留；请先保留修改并重新打开 XenTerm 尝试恢复，检查凭据后再重试。",
                "Could not confirm the save outcome or verify that the original keyring password was restored. Your entries are kept; copy pending edits, reopen XenTerm to attempt recovery, and check credentials before retrying.",
            )
        );
        for code in [rusqlite::ffi::SQLITE_BUSY, rusqlite::ffi::SQLITE_FULL] {
            let error = anyhow::Error::new(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(code),
                Some("fixture-secret-in-a-database-error".into()),
            ));
            assert!(!save_failure_message(&error).contains("fixture-secret"));
        }
    }

    #[gpui_kit::gpui::test]
    fn a_failed_save_can_still_be_cancelled(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let fixture = StoreFixture::new();
        fixture.block_database();
        let (view, cx) = cx.add_window_view({
            let store = fixture.store.clone();
            move |_, _| SessionEditor::new_session(store, String::new())
        });
        view.update(cx, |editor, cx| {
            editor.draft.borrow_mut().host = "offline.invalid".into();
            editor.save(cx);
            assert_eq!(editor.take_outcome(), None);
        });
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        let cancel = cx
            .debug_bounds("editor-cancel")
            .expect("visible cancel button");
        cx.simulate_click(cancel.center(), Modifiers::default());
        assert_eq!(
            view.update(cx, |editor, _| editor.take_outcome()),
            Some(EditorOutcome::Cancelled)
        );
        assert!(fixture.store.borrow().sessions().is_empty());
    }

    fn session_with_one_forward() -> Session {
        let mut draft = SessionDraft::new_ssh();
        draft.host = "example.com".into();
        draft.user = "root".into();
        draft.forwards = vec![PortForwardDraft {
            kind: "local".into(),
            name: "web".into(),
            bind_addr: "127.0.0.1".into(),
            bind_port: "8080".into(),
            host: "10.0.0.5".into(),
            host_port: "80".into(),
        }];
        draft.to_session(None)
    }

    /// The rows a session's rules arrive as, and the rules that leave when the rows do.
    ///
    /// This is round 31's bug at the level the user meets it. That round fixed the *data*
    /// path — a forwarding rule survives a trip through a form, and clearing the rows clears
    /// the rules — and both have unit tests in `core`. What was never tested is the view's
    /// half: that opening an editor on a session with a rule gives the form a row for it, and
    /// that removing every row leaves the draft with no rules rather than the ones it started
    /// with. The second is exactly the failure the round-31 fix was written for, and it is one
    /// guard in `sync_forwards` away from happening again.
    #[gpui_kit::gpui::test]
    fn the_forward_rows_follow_the_session_and_the_draft(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let fixture = StoreFixture::new();
        let store = fixture.store.clone();
        let session = session_with_one_forward();
        let (view, cx) = cx.add_window_view(move |_, _| SessionEditor::edit(store, session));
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });

        let rows = view.read_with(cx, |editor, _| editor.forwards.borrow().len());
        assert_eq!(rows, 1, "the session's rule arrives as one row");

        // Remove it the way the row's own button does, then let the form sync.
        view.update(cx, |editor, cx| {
            editor.forwards.borrow_mut().clear();
            editor.sync_forwards(cx);
        });
        let left = view.read_with(cx, |editor, _| editor.draft.borrow().forwards.len());
        assert_eq!(
            left, 0,
            "clearing the rows clears the rules, which is the bug round 31 fixed"
        );
    }

    // Protocol-level regressions against the real rendered form, not a native
    // Windows IME/candidate window. Only synthetic names and disposable profiles.
    const INPUT_FIXTURE_NAME: &str = "机房A\u{1f980}-server尾";

    fn repaint_input_editor(
        editor: &Entity<SessionEditor>,
        cx: &mut gpui_kit::gpui::VisualTestContext,
    ) {
        cx.run_until_parked();
        editor.update(cx, |_, cx| cx.notify());
        cx.update(|window, cx| {
            window.refresh();
            window.simulate_next_frame(cx);
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
    }

    fn open_input_editor<'a>(
        cx: &'a mut TestAppContext,
        fixture: &StoreFixture,
    ) -> (
        Entity<SessionEditor>,
        Entity<InputState>,
        &'a mut gpui_kit::gpui::VisualTestContext,
    ) {
        cx.update(gpui_kit::init);
        let mut session = Session::new_empty();
        session.name = INPUT_FIXTURE_NAME.into();
        session.host = "synthetic.invalid".into();
        session.group = "synthetic-group".into();
        fixture
            .store
            .borrow_mut()
            .upsert_and_save(session.clone())
            .unwrap();
        let mut editor = None;
        let store = fixture.store.clone();
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|_| SessionEditor::edit(store, session));
            editor = Some(view.clone());
            gpui_kit::component::Root::new(view, window, cx)
        });
        let editor = editor.unwrap();
        cx.simulate_resize(gpui_kit::size(px(1100.), px(1900.)));
        cx.update(|window, _| {
            assert_eq!(window.viewport_size(), gpui_kit::size(px(1100.), px(1900.)));
            window.activate_window();
        });
        repaint_input_editor(&editor, cx);
        let input = focus_editor_field(cx, INPUT_FIXTURE_NAME)
            .as_input()
            .unwrap()
            .clone();
        repaint_input_editor(&editor, cx);
        (editor, input, cx)
    }

    fn assert_input_protocol(
        input: &Entity<InputState>,
        text: &str,
        selected: std::ops::Range<usize>,
        marked: Option<std::ops::Range<usize>>,
        cx: &mut gpui_kit::gpui::VisualTestContext,
    ) {
        use gpui_kit::EntityInputHandler as _;
        cx.update(|window, cx| {
            input.update(cx, |input, cx| {
                let actual = (
                    input.value().to_string(),
                    input.selected_text_range(false, window, cx).unwrap().range,
                    input.marked_text_range(window, cx),
                );
                assert_eq!(
                    actual,
                    (text.to_owned(), selected, marked),
                    "repaint must retain text, UTF-16 caret/selection and marked range"
                );
            });
        });
    }

    fn input_undo(cx: &mut gpui_kit::gpui::VisualTestContext) {
        cx.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-z"
        } else {
            "ctrl-z"
        });
    }

    #[gpui_kit::gpui::test]
    fn name_ime_preedit_repeats_at_middle_then_commits_and_saves(cx: &mut TestAppContext) {
        use gpui_kit::EntityInputHandler as _;
        let fixture = StoreFixture::new();
        let (editor, input, cx) = open_input_editor(cx, &fixture);
        cx.update(|_, cx| {
            input.update(cx, |input, cx| {
                let offset = "机房A\u{1f980}".len();
                input.set_selected_range(offset..offset, cx);
            })
        });
        for preedit in ["n", "ni", "你"] {
            let count = preedit.encode_utf16().count();
            cx.update(|window, cx| {
                input.update(cx, |input, cx| {
                    input.replace_and_mark_text_in_range(
                        None,
                        preedit,
                        Some(count..count),
                        window,
                        cx,
                    );
                })
            });
            for _ in 0..3 {
                repaint_input_editor(&editor, cx);
                assert_input_protocol(
                    &input,
                    &format!("机房A\u{1f980}{preedit}-server尾"),
                    5 + count..5 + count,
                    Some(5..5 + count),
                    cx,
                );
            }
            assert_eq!(
                editor.read_with(cx, |editor, _| editor.draft.borrow().name.clone()),
                INPUT_FIXTURE_NAME,
                "preedit alone is not a committed draft change"
            );
        }
        cx.update(|window, cx| {
            input.update(cx, |input, cx| {
                input.replace_text_in_range(None, "你", window, cx);
            })
        });
        repaint_input_editor(&editor, cx);
        assert_input_protocol(&input, "机房A\u{1f980}你-server尾", 6..6, None, cx);
        cx.simulate_input("X");
        repaint_input_editor(&editor, cx);
        assert_input_protocol(&input, "机房A\u{1f980}你X-server尾", 7..7, None, cx);
        assert_eq!(fixture.disk_sessions()[0].name, INPUT_FIXTURE_NAME);
        let save = cx.debug_bounds("editor-save").unwrap();
        cx.simulate_click(save.center(), Modifiers::default());
        repaint_input_editor(&editor, cx);
        assert_eq!(
            editor.update(cx, |editor, _| editor.take_outcome()),
            Some(EditorOutcome::Saved)
        );
        assert_eq!(
            fixture.store.borrow().sessions()[0].name,
            "机房A\u{1f980}你X-server尾"
        );
        assert_eq!(fixture.disk_sessions()[0].name, "机房A\u{1f980}你X-server尾");
    }

    #[gpui_kit::gpui::test]
    fn name_ime_replaces_utf16_selection_and_keeps_separate_undo_steps(cx: &mut TestAppContext) {
        use gpui_kit::EntityInputHandler as _;
        let fixture = StoreFixture::new();
        let (editor, input, cx) = open_input_editor(cx, &fixture);
        cx.update(|window, cx| {
            input.update(cx, |input, cx| {
                // Replace the emoji (UTF-16 3..5), with a selection inside preedit.
                input.replace_and_mark_text_in_range(Some(3..5), "ni\u{1f980}", Some(2..4), window, cx);
            })
        });
        repaint_input_editor(&editor, cx);
        assert_input_protocol(&input, "机房Ani\u{1f980}-server尾", 5..7, Some(3..7), cx);
        cx.update(|window, cx| {
            input.update(cx, |input, cx| {
                // None replaces the full mark, not just the selected emoji in it.
                input.replace_and_mark_text_in_range(None, "你好", Some(1..2), window, cx);
            })
        });
        repaint_input_editor(&editor, cx);
        assert_input_protocol(&input, "机房A你好-server尾", 4..5, Some(3..5), cx);
        cx.update(|window, cx| {
            input.update(cx, |input, cx| {
                input.replace_text_in_range(None, "你好", window, cx);
            })
        });
        repaint_input_editor(&editor, cx);
        assert_input_protocol(&input, "机房A你好-server尾", 5..5, None, cx);
        cx.simulate_input("x");
        repaint_input_editor(&editor, cx);
        assert_input_protocol(&input, "机房A你好x-server尾", 6..6, None, cx);
        input_undo(cx);
        repaint_input_editor(&editor, cx);
        assert_input_protocol(&input, "机房A你好-server尾", 5..5, None, cx);
        input_undo(cx);
        repaint_input_editor(&editor, cx);
        assert_eq!(
            input.read_with(cx, |input, _| input.value()).as_ref(),
            INPUT_FIXTURE_NAME
        );
        assert_eq!(
            editor.read_with(cx, |editor, _| editor.draft.borrow().name.clone()),
            INPUT_FIXTURE_NAME
        );
    }

    #[gpui_kit::gpui::test]
    fn name_ime_cancellation_preserves_caret_history_and_editor_cancel(cx: &mut TestAppContext) {
        use gpui_kit::EntityInputHandler as _;
        let fixture = StoreFixture::new();
        let (editor, input, cx) = open_input_editor(cx, &fixture);
        for _ in 0..2 {
            cx.update(|window, cx| {
                input.update(cx, |input, cx| {
                    input.replace_and_mark_text_in_range(Some(3..3), "ni", Some(2..2), window, cx);
                })
            });
            repaint_input_editor(&editor, cx);
            assert_input_protocol(&input, "机房Ani\u{1f980}-server尾", 5..5, Some(3..5), cx);
            cx.update(|window, cx| {
                input.update(cx, |input, cx| {
                    input.replace_and_mark_text_in_range(None, "", None, window, cx);
                })
            });
            repaint_input_editor(&editor, cx);
            assert_input_protocol(&input, INPUT_FIXTURE_NAME, 3..3, None, cx);
        }
        cx.simulate_input("x");
        repaint_input_editor(&editor, cx);
        assert_input_protocol(&input, "机房Ax\u{1f980}-server尾", 4..4, None, cx);
        input_undo(cx);
        repaint_input_editor(&editor, cx);
        assert_input_protocol(&input, INPUT_FIXTURE_NAME, 3..3, None, cx);
        cx.simulate_input("unsaved");
        repaint_input_editor(&editor, cx);
        let cancel = cx.debug_bounds("editor-cancel").unwrap();
        cx.simulate_click(cancel.center(), Modifiers::default());
        assert_eq!(
            editor.update(cx, |editor, _| editor.take_outcome()),
            Some(EditorOutcome::Cancelled)
        );
        assert_eq!(
            fixture.store.borrow().sessions()[0].name,
            INPUT_FIXTURE_NAME
        );
        assert_eq!(fixture.disk_sessions()[0].name, INPUT_FIXTURE_NAME);
    }

    #[gpui_kit::gpui::test]
    fn name_ascii_middle_typing_and_selected_replacement_survive_repaints(cx: &mut TestAppContext) {
        let fixture = StoreFixture::new();
        let (editor, input, cx) = open_input_editor(cx, &fixture);
        cx.update(|_, cx| {
            input.update(cx, |input, cx| {
                let offset = "机房A\u{1f980}".len();
                input.set_selected_range(offset..offset, cx);
            })
        });
        for (typed, expected, offset) in [
            ("x", "机房A\u{1f980}x-server尾", 6),
            ("y", "机房A\u{1f980}xy-server尾", 7),
        ] {
            cx.simulate_input(typed);
            repaint_input_editor(&editor, cx);
            assert_input_protocol(&input, expected, offset..offset, None, cx);
            assert_eq!(
                editor.read_with(cx, |editor, _| editor.draft.borrow().name.clone()),
                expected
            );
        }
        cx.simulate_keystrokes("shift-left shift-left");
        repaint_input_editor(&editor, cx);
        assert_input_protocol(&input, "机房A\u{1f980}xy-server尾", 5..7, None, cx);
        cx.simulate_input("Z");
        repaint_input_editor(&editor, cx);
        assert_input_protocol(&input, "机房A\u{1f980}Z-server尾", 6..6, None, cx);
    }

    #[gpui_kit::gpui::test]
    fn name_external_changes_defer_during_preedit_commit_wins_cancel_applies_external(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::EntityInputHandler as _;
        let fixture = StoreFixture::new();
        let (editor, input, cx) = open_input_editor(cx, &fixture);
        for finish in ["commit", "cancel", "unmark"] {
            editor.update(cx, |editor, cx| {
                editor.draft.borrow_mut().name = INPUT_FIXTURE_NAME.into();
                cx.notify();
            });
            repaint_input_editor(&editor, cx);
            cx.update(|window, cx| {
                input.update(cx, |input, cx| {
                    input.replace_and_mark_text_in_range(Some(3..3), "ni", Some(1..2), window, cx);
                })
            });
            repaint_input_editor(&editor, cx);
            editor.update(cx, |editor, cx| {
                editor.draft.borrow_mut().name = "external-name".into();
                cx.notify();
            });
            repaint_input_editor(&editor, cx);
            assert_input_protocol(&input, "机房Ani\u{1f980}-server尾", 4..5, Some(3..5), cx);
            cx.update(|window, cx| {
                input.update(cx, |input, cx| match finish {
                    "commit" => input.replace_text_in_range(None, "你", window, cx),
                    "unmark" => input.unmark_text(window, cx),
                    _ => input.replace_and_mark_text_in_range(None, "", None, window, cx),
                })
            });
            repaint_input_editor(&editor, cx);
            let (expected, selection) = match finish {
                "commit" => ("机房A你\u{1f980}-server尾", 4..4),
                "unmark" => ("机房Ani\u{1f980}-server尾", 4..5),
                _ => ("external-name", 13..13),
            };
            assert_input_protocol(&input, expected, selection, None, cx);
            assert_eq!(
                editor.read_with(cx, |editor, _| editor.draft.borrow().name.clone()),
                expected
            );
        }
    }

    #[gpui_kit::gpui::test]
    fn group_ime_unmark_and_blur_keep_visible_text_in_the_draft(cx: &mut TestAppContext) {
        use gpui_kit::EntityInputHandler as _;
        let fixture = StoreFixture::new();
        let (editor, _, cx) = open_input_editor(cx, &fixture);
        let input = focus_editor_field(cx, "synthetic-group")
            .as_input()
            .unwrap()
            .clone();
        cx.update(|window, cx| {
            input.update(cx, |input, cx| {
                input.replace_and_mark_text_in_range(Some(9..9), "中", Some(1..1), window, cx);
            })
        });
        repaint_input_editor(&editor, cx);
        assert_input_protocol(&input, "synthetic中-group", 10..10, Some(9..10), cx);
        cx.update(|window, cx| input.update(cx, |input, cx| input.unmark_text(window, cx)));
        repaint_input_editor(&editor, cx);
        assert_input_protocol(&input, "synthetic中-group", 10..10, None, cx);
        cx.update(|window, cx| window.blur(cx));
        repaint_input_editor(&editor, cx);
        assert_eq!(
            editor.read_with(cx, |editor, _| editor.draft.borrow().group.clone()),
            "synthetic中-group"
        );
        assert_eq!(
            fixture.disk_sessions()[0].group,
            "synthetic-group",
            "blur does not persist the editor"
        );
    }

    #[gpui_kit::gpui::test]
    fn reopening_session_editor_does_not_reuse_previous_text_or_setter(cx: &mut TestAppContext) {
        use gpui_kit::component::{Root, WindowExt as _};
        cx.update(gpui_kit::init);
        let fixture = StoreFixture::new();
        let (_, cx) = cx.add_window_view(|window, cx| {
            let harness = cx.new(|_| EditorDialogHarness);
            Root::new(harness, window, cx)
        });
        cx.simulate_resize(gpui_kit::size(px(1200.), px(900.)));
        cx.update(|window, _| {
            assert_eq!(window.viewport_size(), gpui_kit::size(px(1200.), px(900.)));
            window.activate_window();
        });
        let first = cx.update(|window, cx| {
            let mut session = Session::new_empty();
            session.name = "first-synthetic-session".into();
            session.host = "first.invalid".into();
            let editor = cx.new(|_| SessionEditor::edit(fixture.store.clone(), session));
            super::super::shell::Shell::editor_dialog(editor.clone(), window, cx);
            editor
        });
        repaint_input_editor(&first, cx);
        let first_input = focus_editor_field(cx, "first-synthetic-session")
            .as_input()
            .unwrap()
            .clone();
        let second = cx.update(|window, cx| {
            // Replace in the same dialog slot without an intervening empty frame.
            window.close_dialog(cx);
            let mut session = Session::new_empty();
            session.name = "second-synthetic-session".into();
            session.host = "second.invalid".into();
            let editor = cx.new(|_| SessionEditor::edit(fixture.store.clone(), session));
            super::super::shell::Shell::editor_dialog(editor.clone(), window, cx);
            editor
        });
        repaint_input_editor(&second, cx);
        let second_input = focus_editor_field(cx, "second-synthetic-session")
            .as_input()
            .unwrap()
            .clone();
        assert_ne!(first_input.entity_id(), second_input.entity_id());
        cx.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-a"
        } else {
            "ctrl-a"
        });
        cx.simulate_input("second-edited");
        repaint_input_editor(&second, cx);
        assert_eq!(
            second.read_with(cx, |editor, _| editor.draft.borrow().name.clone()),
            "second-edited"
        );
        assert_eq!(
            first.read_with(cx, |editor, _| editor.draft.borrow().name.clone()),
            "first-synthetic-session"
        );
        assert_eq!(
            first_input.read_with(cx, |input, _| input.value()).as_ref(),
            "first-synthetic-session"
        );
        assert!(fixture.store.borrow().sessions().is_empty());
    }

    #[gpui_kit::gpui::test]
    fn name_ime_save_waits_for_candidate_then_flushes_unmark_without_blur(cx: &mut TestAppContext) {
        use gpui_kit::EntityInputHandler as _;
        let fixture = StoreFixture::new();
        let (editor, input, cx) = open_input_editor(cx, &fixture);
        cx.update(|window, cx| {
            input.update(cx, |input, cx| {
                input.replace_and_mark_text_in_range(Some(3..3), "中", Some(1..1), window, cx);
            })
        });
        repaint_input_editor(&editor, cx);
        assert_input_protocol(&input, "机房A中\u{1f980}-server尾", 4..4, Some(3..4), cx);
        let save = cx.debug_bounds("editor-save").unwrap();
        cx.simulate_click(save.center(), Modifiers::default());
        assert_eq!(editor.update(cx, |editor, _| editor.take_outcome()), None);
        assert_eq!(fixture.disk_sessions()[0].name, INPUT_FIXTURE_NAME);
        assert_input_protocol(&input, "机房A中\u{1f980}-server尾", 4..4, Some(3..4), cx);
        cx.update(|window, cx| input.update(cx, |input, cx| input.unmark_text(window, cx)));
        // No explicit blur or repaint between accepting the preedit and Save.
        // Button's prevent_default means clicking it does not guarantee Blur.
        cx.simulate_click(save.center(), Modifiers::default());
        assert_eq!(
            editor.update(cx, |editor, _| editor.take_outcome()),
            Some(EditorOutcome::Saved)
        );
        assert_eq!(fixture.disk_sessions()[0].name, "机房A中\u{1f980}-server尾");
        assert_eq!(
            editor.read_with(cx, |editor, _| editor.draft.borrow().name.clone()),
            "机房A中\u{1f980}-server尾"
        );
    }

    #[gpui_kit::gpui::test]
    fn name_ime_cancelled_selection_keeps_final_text_for_both_empty_protocols(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::EntityInputHandler as _;
        let fixture = StoreFixture::new();
        let (editor, input, cx) = open_input_editor(cx, &fixture);
        for commit_empty in [false, true] {
            editor.update(cx, |editor, cx| {
                editor.draft.borrow_mut().name = INPUT_FIXTURE_NAME.into();
                cx.notify();
            });
            repaint_input_editor(&editor, cx);
            cx.update(|window, cx| {
                input.update(cx, |input, cx| {
                    input.replace_and_mark_text_in_range(Some(3..5), "ni", Some(2..2), window, cx);
                })
            });
            repaint_input_editor(&editor, cx);
            assert_input_protocol(&input, "机房Ani-server尾", 5..5, Some(3..5), cx);
            cx.update(|window, cx| {
                input.update(cx, |input, cx| {
                    if commit_empty {
                        // Windows' lparam == 0 cancellation uses the replacement path.
                        input.replace_text_in_range(None, "", window, cx);
                    } else {
                        input.replace_and_mark_text_in_range(None, "", None, window, cx);
                    }
                })
            });
            repaint_input_editor(&editor, cx);
            // The toolkit removes the marked replacement, not restores the old
            // selected emoji. Preserve that visible result and its draft parity.
            assert_input_protocol(&input, "机房A-server尾", 3..3, None, cx);
            assert_eq!(
                editor.read_with(cx, |editor, _| editor.draft.borrow().name.clone()),
                "机房A-server尾"
            );
        }
        let save = cx.debug_bounds("editor-save").unwrap();
        cx.simulate_click(save.center(), Modifiers::default());
        assert_eq!(fixture.disk_sessions()[0].name, "机房A-server尾");
    }
}
