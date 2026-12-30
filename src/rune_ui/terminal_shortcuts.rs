//! Route native Rune command keys and synthetic input through the same code.
//! Never consume an AltGr character as a shortcut.
use super::*;

pub(super) fn chord(e: &KeyEvent) -> Option<char> {
    if e.mods.alt || !(e.mods.ctrl || e.mods.cmd) {
        return None;
    }
    match &e.key {
        Key::Command(c) => Some(c.to_ascii_lowercase()),
        Key::Text(s) if s.len() == 1 => Some(char::from(s.as_bytes()[0]).to_ascii_lowercase()),
        _ => None,
    }
}

// Terminal input bypasses Rune's TextEdit, so the PTY needs the same
// ordering as an editor when a user types immediately after Ctrl+V.
pub(super) struct PendingPaste {
    ticket: uuid::Uuid,
    text: Option<String>,
    following_keys: Vec<u8>,
}

impl State {
    pub(super) fn terminal_font_size(&self) -> u8 {
        self.selected
            .as_deref()
            .and_then(|id| self.zoom.override_of(id))
            .unwrap_or_else(|| self.zoom.base())
    }

    pub(super) fn terminal_metrics(&self, scale: f32) -> TerminalMetrics {
        self.metrics_for(self.selected.as_deref().unwrap_or_default(), scale)
    }

    pub(super) fn metrics_for(&self, tab: &str, scale: f32) -> TerminalMetrics {
        TerminalMetrics::new(
            scale,
            self.zoom
                .override_of(tab)
                .unwrap_or_else(|| self.zoom.base())
                .into(),
            self.store.borrow().terminal_line_spacing(),
        )
    }

    pub(super) fn zoom_terminal(&mut self, delta: i32, tx: &mut Tx) {
        if let Some(tab) = self.selected.clone() {
            self.zoom_tab(&tab, delta, tx);
        }
    }

    pub(super) fn zoom_tab(&mut self, id: &str, delta: i32, tx: &mut Tx) {
        if !self.term_buffers.contains_key(id) {
            return;
        }
        if delta == 0 {
            self.zoom.take_override(id);
        } else {
            self.zoom.zoom(id, delta);
        }
        // The measurement key includes the pixel pitch. This schedules a PTY
        // resize from the final layout, even if the viewport itself hasn't moved.
        tx.instant();
    }

    pub(super) fn terminal_shortcut(&mut self, e: &KeyEvent, tx: &mut Tx) -> bool {
        if e.key == Key::Tab && e.mods.ctrl && !e.mods.alt && self.open_tabs.len() > 1 {
            self.cycle_tab(e.mods.shift, tx);
            return true;
        }
        let primary = chord(e);
        let shift_insert = matches!(e.key, Key::Insert)
            && e.mods.shift
            && !(e.mods.alt || e.mods.ctrl || e.mods.cmd);
        match primary {
            // Ctrl+W alone is the shell's erase-word key.
            Some('w') if e.mods.shift => {
                if let Some(id) = self.selected.clone() {
                    self.close_and_refocus(id, tx);
                }
            }
            Some('2' | '3')
                if !e.mods.shift
                    && self
                        .selected_session()
                        .is_some_and(|s| split::supports(s.kind)) =>
            {
                let axis = if primary == Some('2') {
                    panes::Axis::Right
                } else {
                    panes::Axis::Down
                };
                self.split_terminal(axis, tx);
            }
            Some('=' | '+') => self.zoom_terminal(1, tx),
            Some('-') => self.zoom_terminal(-1, tx),
            Some('0') => self.zoom_terminal(0, tx),
            Some('f') if !e.mods.shift => self.toggle_find(tx),
            Some('c') if e.mods.shift => {
                let selected = self
                    .selected
                    .as_ref()
                    .and_then(|id| self.term_buffers.get(id))
                    .and_then(|buffer| buffer.lock().ok())
                    .map(|b| b.extract_selection_text())
                    .unwrap_or_default();
                if !selected.is_empty() {
                    tx.copy(selected);
                }
            }
            _ if primary == Some('v') || shift_insert => {
                let Some((id, generation)) = self.paste_target() else {
                    return true;
                };
                let ticket = uuid::Uuid::new_v4();
                if let Some(aux) = self.session_aux.get_mut(&id) {
                    aux.clipboard_reads.push_back(PendingPaste {
                        ticket,
                        text: None,
                        following_keys: Vec::new(),
                    });
                }
                tx.read_clipboard(move |s: &mut State, content, _| {
                    if s.paste_target()
                        .is_some_and(|(active, token)| active == id && token == generation)
                    {
                        s.complete_terminal_paste(&id, ticket, content.text());
                    } else if let Some(aux) = s
                        .session_aux
                        .get_mut(&id)
                        .filter(|a| a.generation == generation)
                    {
                        aux.clipboard_reads.clear();
                    }
                });
            }
            _ => return false,
        }
        true
    }

    fn paste_target(&self) -> Option<(String, uuid::Uuid)> {
        if self.workspace != Workspace::Terminal
            || !self.layout.terminal_focus
            || self.editor.open
            || self.search_open()
            || !self.prompts.is_empty()
        {
            return None;
        }
        let id = self.selected.as_ref()?;
        let aux = self.session_aux.get(id)?;
        (aux.connected && self.handles.contains_key(id)).then(|| (id.clone(), aux.generation))
    }

    pub(super) fn cancel_clipboard_reads(&mut self) {
        if let Some(aux) = self.active_aux_mut() {
            aux.clipboard_reads.clear();
        }
    }

    pub(super) fn send_terminal_input(&mut self, id: &str, bytes: Vec<u8>) {
        if let Some(read) = self
            .session_aux
            .get_mut(id)
            .and_then(|a| a.clipboard_reads.back_mut())
        {
            read.following_keys.extend(bytes);
        } else if let Some(handle) = self.handles.get(id) {
            handle.send_raw(bytes);
        }
    }

    fn complete_terminal_paste(&mut self, id: &str, ticket: uuid::Uuid, content: &str) {
        let Some(entry) = self
            .session_aux
            .get_mut(id)
            .and_then(|a| a.clipboard_reads.iter_mut().find(|p| p.ticket == ticket))
        else {
            return;
        };
        entry.text = Some(content.to_owned());
        loop {
            let Some(ready) = self.session_aux.get_mut(id).and_then(|a| {
                let queue = &mut a.clipboard_reads;
                if queue.front()?.text.is_some() {
                    queue.pop_front()
                } else {
                    None
                }
            }) else {
                break;
            };
            let text = ready.text.unwrap_or_default();
            if text.is_empty() {
                self.status = t("剪贴板没有可粘贴的文本", "No text on the clipboard").into();
            } else if crate::terminal::paste_needs_review(&text, true) {
                // A previously typed Enter must never confirm this prompt.
                self.cancel_clipboard_reads();
                self.enqueue_paste(id, text);
                self.status = t(
                    "多行或大段粘贴需要确认",
                    "Review multiline or long text before pasting",
                )
                .into();
                return;
            } else {
                self.send_paste_text(id, text);
            }
            if !ready.following_keys.is_empty() {
                if let Some(handle) = self.handles.get(id) {
                    handle.send_raw(ready.following_keys);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_events_plain_text_and_altgr_are_distinct() {
        let mut e = KeyEvent::from(Key::Command('v'));
        e.mods.ctrl = true;
        assert_eq!(chord(&e), Some('v'));
        e.key = Key::Text("V".to_string());
        assert_eq!(chord(&e), Some('v'));
        e.mods.alt = true;
        assert_eq!(chord(&e), None);
        assert_eq!(chord(&KeyEvent::from(Key::Text("v".into()))), None);
    }
}
