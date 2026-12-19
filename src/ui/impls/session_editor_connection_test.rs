//! One cancellable draft test per editor. No tab, session save or global
//! prompt queue is involved. A late task may update only its own attempt.
use super::*;
use crate::config::SessionKind;
use crate::i18n::t;
use crate::session::protocol::{HostKeyDecision, HostKeyResponder, MfaResponder, SessionEvent};
use crate::ssh::LoginTestError;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::task::{AbortHandle, Id};

type TestResult = Result<&'static str, &'static str>;
const TEST_TIMEOUT: Duration = Duration::from_secs(45);

#[cfg(test)]
#[path = "session_editor_connection_tests.rs"]
mod tests;

fn timeout_message() -> &'static str {
    t(
        "连接测试超时，请检查地址、端口和网络。",
        "Connection test timed out. Check the address, port and network.",
    )
}

async fn test_with_timeout(
    timeout: Duration,
    session: Session,
    jumps: Vec<Session>,
    events: mpsc::UnboundedSender<SessionEvent>,
) -> TestResult {
    tokio::time::timeout(timeout, Box::pin(test_connection(session, jumps, events)))
        .await
        .unwrap_or_else(|_| Err(timeout_message()))
}

async fn test_connection(
    session: Session,
    jumps: Vec<Session>,
    events: mpsc::UnboundedSender<SessionEvent>,
) -> TestResult {
    match session.kind {
        SessionKind::Ssh => match crate::ssh::test_ssh_login(&session, &jumps, &events).await {
            Ok(()) => Ok(t(
                "连接成功，SSH 认证已通过。",
                "Connected and authenticated over SSH.",
            )),
            Err(LoginTestError::Connect) => Err(t(
                "SSH 连接失败，请检查地址、端口、代理和跳板机配置。",
                "Could not connect over SSH. Check the address, port, proxy and bastions.",
            )),
            Err(LoginTestError::Authentication) => Err(t(
                "SSH 认证失败，请检查用户名、密码或私钥。",
                "SSH authentication failed. Check the username, password or private key.",
            )),
            Err(LoginTestError::Timeout) => Err(timeout_message()),
        },
        SessionKind::Telnet => crate::terminal::telnet::connect_telnet(&session, &events)
            .await
            .map(|_| {
                t(
                    "Telnet 端口连接成功，未验证登录。",
                    "Telnet port reached. Login was not tested.",
                )
            })
            .map_err(|_| {
                t(
                    "无法连接 Telnet 端口，请检查地址、端口和代理。",
                    "Cannot reach the Telnet port. Check the address, port and proxy.",
                )
            }),
        SessionKind::Serial => crate::terminal::serial::open_serial(&session, &events)
            .await
            .map(|_| {
                t(
                    "串口打开成功，已关闭。",
                    "Serial port opened and closed successfully.",
                )
            })
            .map_err(|error| {
                if error.is::<tokio::time::error::Elapsed>() {
                    t(
                        "打开串口超时，请检查设备占用情况。",
                        "Serial open timed out. Check whether the device is busy.",
                    )
                } else {
                    t(
                        "无法打开串口，请检查设备、参数和占用情况。",
                        "Cannot open the serial port. Check the device, settings and availability.",
                    )
                }
            }),
        SessionKind::Local => Err(t(
            "本地终端无需测试连接。",
            "Local shells do not need a connection test.",
        )),
    }
}

enum Challenge {
    HostKey {
        detail: String,
        identity: (String, u16, String),
        responder: HostKeyResponder,
    },
    Mfa {
        detail: String,
        input: Entity<InputState>,
        responder: MfaResponder,
    },
}

#[derive(Default)]
pub(super) struct ConnectionTest {
    runtime: Option<tokio::runtime::Handle>,
    worker: Option<AbortHandle>,
    prompt: Option<Challenge>,
    // Password fallback reconnects on a fresh transport. Reuse a decision
    // only for the exact same peer and only for this one test.
    trusted: Vec<(String, u16, String)>,
    result: Option<TestResult>,
}

impl ConnectionTest {
    pub(super) fn has_feedback(&self) -> bool {
        self.worker.is_some() || self.result.is_some()
    }

    pub(super) fn reset(&mut self) {
        if let Some(worker) = self.worker.take() {
            worker.abort();
        }
        // Drop any unanswered one-shot sender as well. A handshake blocked
        // on a user decision will not necessarily be reading the socket.
        self.prompt = None;
        self.trusted.clear();
        self.result = None;
    }

    fn current(&self, id: Id) -> bool {
        self.worker.as_ref().is_some_and(|worker| worker.id() == id)
    }

    fn finish(&mut self, result: TestResult) {
        self.reset();
        self.result = Some(result);
    }

    fn prompt(
        &mut self,
        event: SessionEvent,
        window: &mut Window,
        cx: &mut Context<SessionEditor>,
    ) {
        match event {
            SessionEvent::HostKeyPrompt {
                changed: true,
                responder,
                ..
            } => {
                responder.respond(false);
                self.finish(Err(t(
                    "主机密钥与记录不符，已停止测试。请先核实服务器指纹。",
                    "Host key changed. Test stopped. Verify the server fingerprint first.",
                )));
            }
            SessionEvent::HostKeyPrompt {
                host,
                port,
                key_type,
                fingerprint,
                responder,
                ..
            } => {
                let identity = (host.clone(), port, fingerprint.clone());
                if self.trusted.contains(&identity) {
                    responder.decide(HostKeyDecision::TrustOnce);
                    return;
                }
                self.prompt = Some(Challenge::HostKey {
                    detail: format!("{host}:{port}  ·  {key_type}  ·  {fingerprint}"),
                    identity,
                    responder,
                });
            }
            SessionEvent::CredentialPrompt { responder, .. } => {
                responder.respond(None);
                self.finish(Err(t(
                    "请补全目标和跳板机的用户名及登录凭据，再测试连接。",
                    "Fill in the username and credentials for the target and bastions before testing.",
                )));
            }
            SessionEvent::MfaPrompt {
                host,
                prompt,
                responder,
                ..
            } => {
                let input = cx.new(|cx| InputState::new(window, cx).masked(true));
                let prompt: String = prompt
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(160)
                    .collect();
                self.prompt = Some(Challenge::Mfa {
                    detail: format!("{host}  ·  {prompt}"),
                    input,
                    responder,
                });
            }
            // Status and arbitrary network diagnostics may contain sensitive
            // input. Only the fixed, localized results above reach the footer.
            _ => return,
        }
        cx.notify();
    }
}

impl SessionEditor {
    pub(crate) fn with_runtime(self, runtime: tokio::runtime::Handle) -> Self {
        self.connection_test.borrow_mut().runtime = Some(runtime);
        self
    }

    pub(crate) fn route_changed(&mut self, cx: &mut Context<Self>) {
        self.connection_test.borrow_mut().reset();
        cx.notify();
    }

    fn start_connection_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.key_import.busy() || self.original_changed || self.outcome.is_some() {
            return;
        }
        self.connection_test.borrow_mut().reset();
        if !self.flush_text_fields(window, cx) {
            self.connection_test.borrow_mut().finish(Err(t(
                "请先确认或取消输入法候选，再测试连接。",
                "Confirm or cancel the input-method candidate before testing.",
            )));
            return;
        }
        self.sync_password(cx);
        let draft = self.draft.borrow();
        let mut test = self.connection_test.borrow_mut();
        if let Err(error) = draft.validate() {
            test.finish(Err(draft_validation_message(error)));
            return;
        }
        // Like Save, blank secret fields mean keep the saved value. Testing
        // does not allocate a session id or upsert the draft into the store.
        let session = draft.to_session(self.original.as_ref());
        let Ok(jumps) = self.store.borrow().resolve_jump_chain(&session) else {
            test.finish(Err(invalid_route_message()));
            return;
        };
        let Some(runtime) = test.runtime.as_ref() else {
            test.finish(Err(t(
                "连接服务不可用。",
                "Connection service unavailable.",
            )));
            return;
        };

        let (events, mut receiver) = mpsc::unbounded_channel();
        let mut worker = runtime.spawn(test_with_timeout(TEST_TIMEOUT, session, jumps, events));
        let id = worker.id();
        test.worker = Some(worker.abort_handle());
        cx.spawn_in(window, async move |editor, cx| {
            loop {
                tokio::select! {
                    result = &mut worker => {
                        let _ = editor.update(cx, |editor, cx| {
                            let mut test = editor.connection_test.borrow_mut();
                            if test.current(id) {
                                test.finish(result.unwrap_or_else(|_| Err(t(
                                    "连接测试已中断，请重试。", "Connection test interrupted. Try again.",
                                ))));
                                cx.notify();
                            }
                        });
                        break;
                    }
                    Some(event) = receiver.recv() => {
                        let keep = editor.update_in(cx, |editor, window, cx| {
                            let mut test = editor.connection_test.borrow_mut();
                            if !test.current(id) {
                                return false;
                            }
                            test.prompt(event, window, cx);
                            test.current(id)
                        });
                        if keep.ok() != Some(true) {
                            worker.abort();
                            break;
                        }
                    }
                }
            }
        }).detach();
    }

    pub(super) fn connection_test_button(&self, cx: &mut Context<Self>) -> Button {
        let running = self.connection_test.borrow().worker.is_some();
        // GPUI keys its focus handle by id. Keep it stable when the action
        // switches to Cancel so Escape still reaches the surrounding dialog.
        editor_action_button(
            "editor-test-connection",
            running || !(self.key_import.busy() || self.original_changed),
            cx.listener(move |editor, _, window, cx| {
                if running {
                    editor.connection_test.borrow_mut().reset();
                } else {
                    editor.start_connection_test(window, cx);
                }
                cx.notify();
            }),
        )
        .icon(if running {
            IconName::Square
        } else {
            IconName::Plug
        })
        .label(if running {
            t("取消测试", "Cancel test")
        } else {
            t("测试连接", "Test connection")
        })
        .outline()
    }

    fn answer_test_prompt(&mut self, id: Id, window: &mut Window, cx: &mut Context<Self>) {
        let mut test = self.connection_test.borrow_mut();
        if !test.current(id) {
            return;
        }
        match test.prompt.take() {
            Some(Challenge::HostKey {
                responder,
                identity,
                ..
            }) => {
                test.trusted.push(identity);
                responder.decide(HostKeyDecision::TrustOnce);
            }
            Some(Challenge::Mfa {
                input, responder, ..
            }) => {
                input.update(cx, |input, cx| {
                    responder.respond(Some(input.value().to_string()));
                    input.set_value("", window, cx);
                    if input.focus_handle(cx).is_focused(window) {
                        window.blur(cx);
                    }
                });
            }
            None => {}
        }
        cx.notify();
    }

    pub(super) fn connection_test_prompt(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let test = self.connection_test.borrow();
        if let Some(prompt) = &test.prompt {
            let id = test.worker.as_ref()?.id();
            let (caption, detail, label) = match prompt {
                Challenge::HostKey { detail, .. } => (
                    t(
                        "首次连接，请核对主机指纹。",
                        "First connection. Verify the host fingerprint.",
                    ),
                    detail,
                    t("仅本次信任", "Trust once"),
                ),
                Challenge::Mfa { detail, .. } => (
                    t("服务器请求额外验证", "Additional verification requested"),
                    detail,
                    t("继续验证", "Continue"),
                ),
            };
            let mut row = h_flex().w_full().gap_2();
            if let Challenge::Mfa { input, .. } = prompt {
                row = row.child(
                    div()
                        .w_48()
                        .on_action(cx.listener(
                            move |editor, _: &gpui_kit::component::input::Enter, window, cx| {
                                cx.stop_propagation();
                                editor.answer_test_prompt(id, window, cx);
                            },
                        ))
                        .child(Input::new(input)),
                );
            }
            let submit = editor_action_button(
                "editor-test-confirm",
                true,
                cx.listener(move |editor, _, window, cx| editor.answer_test_prompt(id, window, cx)),
            )
            .label(label)
            .small()
            .outline();
            return Some(
                v_flex()
                    .debug_selector(|| "editor-test-prompt".into())
                    .w_full()
                    .gap_1()
                    .text_sm()
                    .child(caption)
                    .child(
                        div()
                            .id("test-prompt-detail")
                            .w_full()
                            .max_h(px(72.))
                            .overflow_y_scroll()
                            .whitespace_normal()
                            .child(detail.clone()),
                    )
                    .child(row.child(submit))
                    .into_any_element(),
            );
        }
        None
    }

    pub(super) fn connection_test_feedback(&self, cx: &Context<Self>) -> Option<AnyElement> {
        use gpui_kit::component::spinner::Spinner;
        let test = self.connection_test.borrow();
        if test.prompt.is_some() {
            return None;
        }
        let theme = cx.theme();
        let (selector, icon, message) = match test.result {
            Some(Ok(message)) => (
                "editor-test-success",
                Icon::new(IconName::CircleCheck)
                    .size_4()
                    .text_color(theme.success)
                    .into_any_element(),
                message,
            ),
            Some(Err(message)) => (
                "editor-test-error",
                Icon::new(IconName::CircleX)
                    .size_4()
                    .text_color(theme.danger)
                    .into_any_element(),
                message,
            ),
            None if test.worker.is_some() => (
                "editor-test-running",
                Spinner::new()
                    .small()
                    .color(theme.muted_foreground)
                    .into_any_element(),
                t("正在测试连接…", "Testing connection…"),
            ),
            None => return None,
        };
        Some(
            h_flex()
                .debug_selector(move || selector.into())
                .w_full()
                .min_w_0()
                .gap_1()
                .text_sm()
                .text_color(theme.foreground)
                .child(icon)
                .child(div().flex_1().min_w_0().whitespace_normal().child(message))
                .into_any_element(),
        )
    }
}
