//! A draft test only runs when the user presses its button. Use the existing
//! SSH / Telnet transports without starting a shell or persisting the draft.
use super::*;
use crate::rune_ui::prompts::view::{login_field, target, warning};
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
            self.editor.message = Some((false, "已停止测试。".into()));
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
            self.editor.message = Some((true, "配置格式正确，未发起连接。".into()));
            return;
        }
        let Ok(hops) = self.store.borrow().resolve_jump_chain(&session) else {
            self.editor.message = Some((false, "请检查跳板链。".into()));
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
                        .map(|_|"SSH 认证通过。")
                        .map_err(|error|match error{
                            LoginTestError::Connect=>"连接失败，请检查主机、路由和主机密钥。",
                            LoginTestError::Authentication=>"认证失败，请核对登录凭据。",
                            LoginTestError::Timeout=>"SSH 连接超时。",
                        }),
                    SessionKind::Telnet=>crate::terminal::telnet::connect_telnet(&session,&tx).await
                        .map(|_|"Telnet 端口可达，未验证登录。").map_err(|_|"Telnet 端口无法连接。"),
                    _=>unreachable!(),
                }
            };
            let session_timeout=tokio::time::timeout(Duration::from_secs(45),login);
            tokio::pin!(session_timeout);
            let result=loop{
                tokio::select!{
                    result=&mut session_timeout=>break result.unwrap_or(Err("测试连接超时。")),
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
        self.editor.message = Some((true, "正在测试连接…".into()));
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
        self.editor.message = Some((false, "已取消测试。".into()));
    }
}

pub(super) fn prompt(state: &State, kit: &Kit) -> Option<El> {
    let attempt = state.editor.probe.as_ref()?;
    let name = state.editor.name.text.trim();
    let mut content = col().w_full().gap(14.);
    let mut allow = true;
    let mut accept = "继续";
    let mut dismiss = "取消";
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
            accept = "仅本次信任";
            dismiss = "拒绝";
            allow = !*changed;
            content = content
                .child(target(name, &format!("{host}:{port}"), kit))
                .child(warning(
                    if *changed {
                        "主机密钥与上次记录不同，无法继续测试。请通过可信渠道核对指纹。"
                    } else {
                        "首次连接这台主机，请与管理员提供的指纹核对。"
                    },
                    *changed,
                    kit,
                ))
                .child(
                    col()
                        .w_full()
                        .gap(6.)
                        .child(
                            text(format!("主机指纹  ·  {key_type}"))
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
                "主机密钥已更改"
            } else {
                "确认主机身份"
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
                    "登录用户",
                    TextInput::new(&attempt.username)
                        .plain()
                        .width(None)
                        .height(32.)
                        .text_style(kit.ty.ui)
                        .label("登录用户")
                        .placeholder("请输入用户名")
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
                    "登录密码",
                    "仅用于本次测试",
                    true,
                ));
            }
            "测试连接凭据"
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
                    "验证信息",
                    "请输入验证信息",
                    !echo,
                ));
            "交互认证"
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
                .size(60., 32.),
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
