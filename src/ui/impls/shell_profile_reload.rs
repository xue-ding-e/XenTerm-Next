use super::*;
use crate::i18n::t;

impl Shell {
    /// Index-based editors must finish on their original baseline. Group
    /// operations resolve names at click time and can refresh in place.
    pub(super) fn can_reload_with_overlay(&self) -> bool {
        matches!(
            self.overlay,
            Overlay::None
                | Overlay::Editor(_)
                | Overlay::Groups(_)
                | Overlay::File(_)
                | Overlay::QuickConnect(_)
                | Overlay::Commands(_)
        )
    }

    pub(super) fn request_profile_reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_reload_with_overlay()
            || self.persistence_warning.reload == ReloadState::Loading
        {
            return;
        }
        if !self.state.store.borrow().has_pending_edits() {
            self.load_profile(false, window, cx);
            return;
        }
        self.persistence_warning.reload = ReloadState::PendingEdits;
        let answer = window.prompt(
            PromptLevel::Warning,
            t(
                "放弃未保存的配置修改并重新加载？",
                "Discard unsaved configuration changes and reload?",
            ),
            Some(t(
                "将载入磁盘版本。会话编辑框中的输入会保留。",
                "The saved profile will be loaded. Entries in the session editor will be kept.",
            )),
            &[
                t("放弃修改并加载", "Discard and reload"),
                t("保留修改", "Keep edits"),
            ],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                let _ =
                    this.update_in(cx, |shell, window, cx| shell.load_profile(true, window, cx));
            }
        })
        .detach();
        cx.notify();
    }

    pub(super) fn load_profile(
        &mut self,
        discard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let store = self.state.store.borrow();
        if store.persistence_error() == Some(PersistenceError::CredentialRecovery) {
            self.persistence_warning.reload = ReloadState::Idle;
            return;
        }
        let read = store.prepare_reload(discard);
        drop(store);
        self.persistence_warning.reload = ReloadState::Loading;
        let read = cx.background_executor().spawn(async move { read() });
        cx.spawn_in(window, async move |this, cx| {
            let snapshot = read.await;
            let _ = this.update_in(cx, |shell, window, cx| {
                if !shell.can_reload_with_overlay() {
                    shell.persistence_warning.reload = ReloadState::Detected;
                } else if let Ok(snapshot) = snapshot {
                    let (language, theme) = {
                        let store = shell.state.store.borrow();
                        (store.language().to_owned(), store.theme_pref().to_owned())
                    };
                    let previous_jumps = match &shell.overlay {
                        Overlay::Editor(editor) => editor.read(cx).tested_jumps(),
                        _ => None,
                    };
                    let result = shell.state.store.borrow_mut().apply_reload(snapshot);
                    match result {
                        ReloadResult::Applied | ReloadResult::ReplayedPreferences => {
                            shell.persistence_warning = PersistenceWarning::default();
                            if result == ReloadResult::ReplayedPreferences {
                                shell.state.store.borrow().save_in_background();
                            }
                            shell.refresh_profile_views(
                                &language,
                                &theme,
                                previous_jumps,
                                window,
                                cx,
                            );
                            window.refresh();
                        }
                        ReloadResult::PendingEdits => {
                            shell.persistence_warning.reload = ReloadState::PendingEdits
                        }
                        ReloadResult::Superseded => {
                            shell.persistence_warning.reload = ReloadState::Detected
                        }
                    }
                } else {
                    shell.persistence_warning.reload = ReloadState::Failed;
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn refresh_profile_views(
        &mut self,
        old_language: &str,
        old_theme: &str,
        previous_jumps: Option<Vec<crate::config::Session>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let store = self.state.store.borrow();
        if store.language() != old_language {
            initialize_ui_language(&store);
        }
        if store.theme_pref() != old_theme {
            super::super::theme_polish::set_mode(store.theme_pref(), Some(window), cx);
        }
        drop(store);
        if let Some(page) = &self.pages.sessions {
            page.update(cx, |page, cx| page.reload(cx));
        }
        if let Some(page) = &self.pages.settings {
            page.update(cx, |page, cx| page.profile_reloaded(window, cx));
        }
        match &self.overlay {
            Overlay::Editor(editor) => {
                editor.update(cx, |editor, cx| editor.profile_reloaded(previous_jumps, cx))
            }
            Overlay::Groups(manager) => manager.update(cx, |_, cx| cx.notify()),
            Overlay::QuickConnect(list) => list.update(cx, |list, cx| list.reload(cx)),
            _ => {}
        }
        self.pages
            .terminal
            .update(cx, |page, cx| page.profile_reloaded(cx));
    }
}
