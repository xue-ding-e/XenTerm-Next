//! A draft test only runs when the user presses its button. Use the existing
//! SSH / Telnet transports without starting a shell or persisting the draft.
use super::*;
use crate::rune_ui::prompts::view::{target, warning};
use crate::session::protocol::HostKeyDecision;
use crate::ssh::LoginTestError;

pub(super) struct Attempt {
    id: uuid::Uuid,
    task: tokio::task::AbortHandle,
    request: Option<SessionEvent>,
    username: TextEdit,
    secret: TextEdit,
}

impl Drop for Attempt {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl State {
    pub(super) fn check_draft(&mut self) {
        if self.editor.probe.take().is_some() {
            self.editor.message = Some((false, t("已停止测试。", "Test stopped.").into()));
            return;
        }
        let draft = self.editor.compose(&self.store.borrow());
        let session = match draft {
            Ok(s) => s,
            Err(msg) => {
                self.editor.message = Some((false, msg));
                return;
            }
        };
        if !matches!(session.kind, SessionKind::Ssh | SessionKind::Telnet) {
            self.editor.message = Some((
                true,
                t(
                    "配置格式正确，未发起连接。",
                    "Settings are valid. No connection was made.",
                )
                .into(),
            ));
            return;
        }
        let Ok(hops) = self.store.borrow().resolve_jump_chain(&session) else {
            self.editor.message = Some((
                false,
                t("请检查跳板链。", "Check the jump host chain.").into(),
            ));
            return;
        };
        let Some(app) = self.app_handle.clone() else {
            return;
        };
        let id = uuid::Uuid::new_v4();
        let task=self.runtime.spawn(async move{
            let (tx,mut rx)=tokio::sync::mpsc::unbounded_channel();
            let login=async{
                match session.kind{
                    SessionKind::Ssh=>crate::ssh::test_ssh_login(&session,&hops,&tx).await
                        .map(|_|t("SSH 认证通过。", "SSH authentication succeeded."))
                        .map_err(|error|match error{
                            LoginTestError::Connect=>t("连接失败，请检查主机、路由和主机密钥。", "Connection failed. Check the host, route and host key."),
                            LoginTestError::Authentication=>t("认证失败，请核对登录凭据。", "Authentication failed. Check your credentials."),
                            LoginTestError::Timeout=>t("SSH 连接超时。", "SSH connection timed out."),
                        }),
                    SessionKind::Telnet=>crate::terminal::telnet::connect_telnet(&session,&tx).await
                        .map(|_|t("Telnet 端口可达，未验证登录。", "Telnet port reached. Login was not verified.")).map_err(|_|t("Telnet 端口无法连接。", "Could not reach the Telnet port.")),
                    _=>unreachable!(),
                }
            };
            let session_timeout=tokio::time::timeout(Duration::from_secs(45),login);
            tokio::pin!(session_timeout);
            let result=loop{
                tokio::select!{
                    result=&mut session_timeout=>break result.unwrap_or(Err(t("测试连接超时。", "Connection test timed out."))),
                    Some(event)=rx.recv()=>{
                        if !matches!(&event,SessionEvent::HostKeyPrompt{..}|SessionEvent::CredentialPrompt{..}|SessionEvent::MfaPrompt{..}){continue;}
                        app.update(move |s:&mut State,_|{
                            if let Some(test)=s.editor.probe.as_mut().filter(|t|t.id==id){
                                if let SessionEvent::CredentialPrompt{user,..}=&event{test.username=TextEdit::new(user);}
                                test.secret=TextEdit::default();
                                test.request=Some(event);
                            }
                        });
                    }
                }
            };
            app.update(move|s:&mut State,_|{
                if s.editor.probe.as_ref().is_some_and(|t|t.id==id){
                    s.editor.probe=None;
                    s.editor.message=Some(match result{Ok(message)=>(true,message.into()),Err(message)=>(false,message.into())});
                }
            });
        });
        self.editor.probe = Some(Attempt {
            id,
            task: task.abort_handle(),
            request: None,
            username: TextEdit::default(),
            secret: TextEdit::default(),
        });
        self.editor.message = Some((true, t("正在测试连接…", "Testing connection…").into()));
    }

    fn answer_draft(&mut self) {
        let Some(test) = &mut self.editor.probe else {
            return;
        };
        match test.request.take() {
            Some(SessionEvent::HostKeyPrompt {
                responder, changed, ..
            }) => {
                responder.decide(if changed {
                    HostKeyDecision::Reject
                } else {
                    HostKeyDecision::TrustOnce
                });
            }
            Some(SessionEvent::CredentialPrompt { responder, .. }) => {
                responder.respond(Some((
                    test.username.text.clone(),
                    test.secret.text.clone(),
                    false,
                )));
            }
            Some(SessionEvent::MfaPrompt { responder, .. }) => {
                responder.respond(Some(test.secret.text.clone()))
            }
            _ => {}
        }
        test.secret = TextEdit::default();
    }

    fn cancel_draft(&mut self) {
        self.editor.probe = None;
        self.editor.message = Some((false, t("已取消测试。", "Test canceled.").into()));
    }
}

pub(super) fn prompt(state: &State, kit: &Kit) -> Option<El> {
    let attempt = state.editor.probe.as_ref()?;
    let name = state.editor.name.text.trim();
    let mut content = col().w_full().gap(14.);
    let mut allow = true;
    let mut accept = t("继续", "Continue");
    let mut dismiss = t("取消", "Cancel");
    let mut width = 456.;
    let title = match attempt.request.as_ref()? {
        SessionEvent::HostKeyPrompt {
            host,
            port,
            key_type,
            fingerprint,
            changed,
            ..
        } => {
            width = 520.;
            accept = t("仅本次信任", "Trust once");
            dismiss = t("拒绝", "Reject");
            allow = !*changed;
            content = content
                .child(target(name, &format!("{host}:{port}"), kit))
                .child(warning(
                    if *changed {
                        t("主机密钥与上次记录不同，无法继续测试。请通过可信渠道核对指纹。", "The host key differs from the saved key. The test cannot continue. Verify the fingerprint through a trusted channel.")
                    } else {
                        t("首次连接这台主机，请与管理员提供的指纹核对。", "First connection to this host. Compare the fingerprint with the one supplied by your administrator.")
                    },
                    *changed,
                    kit,
                ))
                .child(
                    col()
                        .w_full()
                        .gap(6.)
                        .child(
                            text(format!("{}  ·  {key_type}", t("主机指纹", "Host fingerprint")))
                                .font(kit.ty.ui_medium)
                                .color(ink())
                                .w_full()
                                .wrap_anywhere(),
                        )
                        .child(
                            col()
                                .w_full()
                                .padding(10.)
                                .radius(5.)
                                .fill(Color::srgb(0x161616))
                                .child(
                                    text(fingerprint)
                                        .w_full()
                                        .font(kit.ty.mono)
                                        .color(ink())
                                        .selectable(true)
                                        .wrap_anywhere(),
                                ),
                        ),
                );
            if *changed {
                t("主机密钥已更改", "Host key changed")
            } else {
                t("确认主机身份", "Verify host identity")
            }
        }
        SessionEvent::CredentialPrompt {
            host,
            need_user,
            need_password,
            ..
        } => {
            content = content.child(target(name, host, kit));
            if *need_user {
                content = content.child(login_field(
                    t("登录用户", "Username"),
                    TextInput::new(&attempt.username)
                        .plain()
                        .width(None)
                        .height(32.)
                        .text_style(kit.ty.ui)
                        .label(t("登录用户", "Username"))
                        .placeholder(t("请输入用户名", "Enter username"))
                        .on_edit_opt(|s: &mut State| Some(&mut s.editor.probe.as_mut()?.username))
                        .build(kit)
                        .key("probe-user"),
                    attempt.username.focused,
                    kit,
                ));
            }
            if *need_password {
                content = content.child(answer_field(
                    attempt,
                    kit,
                    t("登录密码", "Password"),
                    t("仅用于本次测试", "For this test only"),
                    true,
                ));
            }
            t("测试连接凭据", "Test credentials")
        }
        SessionEvent::MfaPrompt {
            host, prompt, echo, ..
        } => {
            content = content
                .child(target(name, host, kit))
                .child(
                    text(prompt)
                        .w_full()
                        .wrap_anywhere()
                        .font(kit.ty.ui)
                        .color(ink()),
                )
                .child(answer_field(
                    attempt,
                    kit,
                    t("验证信息", "Reply"),
                    t("请输入验证信息", "Enter response"),
                    !echo,
                ));
            t("交互认证", "Interactive authentication")
        }
        _ => return None,
    };
    let footer = row()
        .w_full()
        .items_center()
        .gap(6.)
        .child(el().grow(1.))
        .child(
            Button::new(dismiss)
                .variant(ButtonVariant::Outline)
                .on_press(State::cancel_draft)
                .build(kit)
                .size(if is_en() { 74. } else { 60. }, 32.),
        )
        .children(allow.then(|| {
            action(accept)
                .on_press(State::answer_draft)
                .build(kit)
                .min_w(60.)
                .h(32.)
        }));
    let mut layers = Vec::new();
    rune_kit::Dialog::new("probe-dialog", title)
        .content_key("probe-confirmation")
        .open(true)
        .width(width)
        .fit()
        .layer_margin(16.)
        .body_padded(true)
        .body_scrollable(true)
        .click_outside(false)
        .on_close(State::cancel_draft)
        .child(content)
        .footer(footer)
        .build(kit, &mut layers);
    Some(
        el().pin(Some(0.), Some(0.), Some(0.), Some(0.))
            .children(layers),
    )
}

fn login_field(title: &str, field: El, focused: bool, kit: &Kit) -> El {
    if !is_en() {
        return crate::rune_ui::prompts::view::login_field(title, field, focused, kit);
    }
    col()
        .w_full()
        .gap(5.)
        .child(text(title).font(kit.ty.ui).color(ink()))
        .child(field.radius(5.).fill(Color::srgb(0x292929)).border(
            1.,
            if focused {
                accent()
            } else {
                Color::srgb(0x505050)
            },
        ))
}

fn answer_field(attempt: &Attempt, kit: &Kit, label: &str, placeholder: &str, secure: bool) -> El {
    let mut field = TextInput::new(&attempt.secret)
        .plain()
        .width(None)
        .height(32.)
        .text_style(kit.ty.ui)
        .label(label)
        .placeholder(placeholder)
        .on_edit_opt(|s: &mut State| Some(&mut s.editor.probe.as_mut()?.secret));
    if secure {
        field = field.secure();
    }
    login_field(
        label,
        field.build(kit).key("probe-answer"),
        attempt.secret.focused,
        kit,
    )
}
