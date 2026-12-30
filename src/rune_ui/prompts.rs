//! Blocking questions belong to the requesting connection, even if another
//! terminal becomes active before the user answers them.
use super::theme::*;
use super::*;
use crate::session::protocol::HostKeyDecision;
use rune_kit::{Checkbox, Dialog};
use uuid::Uuid;

pub(super) mod view;

pub(super) struct Prompt {
    id: Uuid,
    tab: String,
    body: Body,
}

enum Body {
    HostKey {
        endpoint: String,
        algorithm: String,
        fingerprint: String,
        changed: bool,
        verified: bool,
        reply: HostKeyResponder,
    },
    Login {
        owner: String,
        host: String,
        user: TextEdit,
        secret: TextEdit,
        need_user: bool,
        need_secret: bool,
        reply: CredentialResponder,
    },
    Challenge {
        host: String,
        message: String,
        echo: bool,
        answer: TextEdit,
        reply: MfaResponder,
    },
    Paste {
        content: String,
        preview: String,
        count: usize,
    },
}

impl Prompt {
    pub(super) fn belongs_to(&self, id: &str) -> bool {
        self.tab == id
    }

    pub(super) fn cancel(self) {
        match self.body {
            Body::HostKey { reply, .. } => reply.decide(HostKeyDecision::Reject),
            Body::Login { reply, .. } => reply.respond(None),
            Body::Challenge { reply, .. } => reply.respond(None),
            Body::Paste { .. } => {}
        }
    }

    fn can_continue(&self) -> bool {
        match &self.body {
            Body::HostKey {
                changed, verified, ..
            } => !*changed || *verified,
            Body::Login {
                user,
                secret,
                need_user,
                need_secret,
                ..
            } => {
                (!*need_user || !user.text.trim().is_empty())
                    && (!*need_secret || !secret.text.is_empty())
            }
            Body::Challenge { answer, .. } => !answer.text.is_empty(),
            Body::Paste { .. } => true,
        }
    }
}

impl State {
    fn enqueue(&mut self, tab: &str, body: Body) {
        self.ime_preedit.clear();
        self.prompts.push_back(Prompt {
            id: Uuid::new_v4(),
            tab: tab.to_owned(),
            body,
        });
    }

    pub(super) fn enqueue_login(&mut self, tab: &str, event: SessionEvent) {
        match event {
            SessionEvent::HostKeyPrompt {
                host,
                port,
                key_type,
                fingerprint,
                changed,
                responder,
            } => {
                let endpoint = if host.contains(':') && !host.starts_with('[') {
                    format!("[{host}]:{port}")
                } else {
                    format!("{host}:{port}")
                };
                self.enqueue(
                    tab,
                    Body::HostKey {
                        endpoint,
                        algorithm: key_type,
                        fingerprint,
                        changed,
                        verified: false,
                        reply: responder,
                    },
                );
            }
            SessionEvent::CredentialPrompt {
                session_id,
                host,
                user,
                need_user,
                need_password,
                responder,
            } => {
                self.enqueue(
                    tab,
                    Body::Login {
                        owner: session_id,
                        host,
                        user: TextEdit::new(&user),
                        secret: TextEdit::default(),
                        need_user,
                        need_secret: need_password,
                        reply: responder,
                    },
                );
            }
            SessionEvent::MfaPrompt {
                host,
                prompt,
                echo,
                responder,
                ..
            } => {
                self.enqueue(
                    tab,
                    Body::Challenge {
                        host,
                        message: prompt,
                        echo,
                        answer: TextEdit::default(),
                        reply: responder,
                    },
                );
            }
            _ => unreachable!("only interactive authentication events create prompts"),
        }
    }

    pub(super) fn enqueue_paste(&mut self, tab: &str, content: String) {
        // Preview only. The original is sent through the terminal's paste encoder.
        let count = content.chars().count();
        let mut preview = content
            .chars()
            .take(4000)
            .collect::<String>()
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        preview = preview
            .chars()
            .map(|ch| match ch {
                '\n' | '\t' => ch,
                '\x00'..='\x1f' => char::from_u32(0x2400 + ch as u32).unwrap_or('�'),
                '\x7f' => '␡',
                _ => ch,
            })
            .collect();
        self.enqueue(
            tab,
            Body::Paste {
                content,
                preview,
                count,
            },
        );
    }

    pub(super) fn cancel_prompts_for(&mut self, tab: &str) {
        let mut remaining = std::collections::VecDeque::new();
        for request in self.prompts.drain(..) {
            if request.belongs_to(tab) {
                request.cancel();
            } else {
                remaining.push_back(request);
            }
        }
        self.prompts = remaining;
    }

    fn current_prompt(&mut self, id: Uuid) -> Option<&mut Body> {
        self.prompts
            .front_mut()
            .filter(|p| p.id == id)
            .map(|p| &mut p.body)
    }

    fn dismiss_prompt(&mut self, id: Uuid) {
        if self.prompts.front().is_some_and(|p| p.id == id) {
            if let Some(prompt) = self.prompts.pop_front() {
                prompt.cancel();
                self.status = crate::i18n::t("已取消", "Canceled").into();
            }
        }
    }

    fn answer_prompt(&mut self, id: Uuid, once: bool) {
        if !self
            .prompts
            .front()
            .is_some_and(|p| p.id == id && p.can_continue())
        {
            return;
        }
        let Some(prompt) = self.prompts.pop_front() else {
            return;
        };
        match prompt.body {
            Body::HostKey { changed, reply, .. } => {
                reply.decide(match (once, changed) {
                    (true, true) => HostKeyDecision::Reject,
                    (true, false) => HostKeyDecision::TrustOnce,
                    (false, _) => HostKeyDecision::Remember,
                });
            }
            Body::Login {
                owner,
                host,
                user,
                secret,
                need_user,
                need_secret,
                reply,
            } => {
                // The SFTP session is a private in-memory copy created for this tab.
                // Only supply missing fields to the exact matching pending hop.
                let name = user.text.trim().to_owned();
                if let Some((target, via)) = self.sftp_pending.get_mut(&prompt.tab) {
                    for s in std::iter::once(target)
                        .chain(via.iter_mut())
                        .filter(|s| s.id == owner && s.host == host)
                    {
                        if need_user && s.user.trim().is_empty() {
                            s.user = name.clone();
                        }
                        if need_secret && s.password.is_empty() {
                            s.password = Secret::new(secret.text.clone());
                        }
                    }
                }
                reply.respond(Some((name, secret.text.clone(), false)));
            }
            Body::Challenge { answer, reply, .. } => reply.respond(Some(answer.text.clone())),
            Body::Paste { content, .. } => self.send_paste_text(&prompt.tab, content),
        }
    }
}

pub(super) fn overlay(state: &State, kit: &Kit, size: (f32, f32), layers: &mut Vec<El>) {
    if let Some(prompt) = state.prompts.front() {
        view::show(state, prompt, kit, size, layers);
    }
}
