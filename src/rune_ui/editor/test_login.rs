//! A draft test only runs when the user presses its button. Use the existing
//! SSH / Telnet transports without starting a shell or persisting the draft.
use super::*;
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
    let mut fields = col().w_full().gap(10.);
    let mut allow = true;
    let mut accept = "继续";
    let (label, message) = match attempt.request.as_ref()? {
        SessionEvent::HostKeyPrompt {
            host,
            port,
            fingerprint,
            changed,
            ..
        } => {
            accept = "仅本次信任";
            allow = !*changed;
            let title = if *changed {
                "主机密钥已变化，请先核对服务器身份。"
            } else {
                "请核对主机密钥指纹"
            };
            (title, format!("{host}:{port}\n{fingerprint}"))
        }
        SessionEvent::CredentialPrompt {
            host,
            need_user,
            need_password,
            ..
        } => {
            if *need_user {
                fields = fields.child(
                    TextInput::new(&attempt.username)
                        .width(None)
                        .placeholder("用户名")
                        .on_edit(|s: &mut State| &mut s.editor.probe.as_mut().unwrap().username)
                        .build(kit),
                );
            }
            if *need_password {
                fields = fields.child(
                    TextInput::new(&attempt.secret)
                        .width(None)
                        .secure()
                        .placeholder("登录密码")
                        .on_edit(|s: &mut State| &mut s.editor.probe.as_mut().unwrap().secret)
                        .build(kit),
                );
            }
            ("测试连接凭据", host.clone())
        }
        SessionEvent::MfaPrompt {
            host, prompt, echo, ..
        } => {
            let mut value = TextInput::new(&attempt.secret)
                .width(None)
                .placeholder("验证信息")
                .on_edit(|s: &mut State| &mut s.editor.probe.as_mut().unwrap().secret);
            if !echo {
                value = value.secure();
            }
            fields = fields.child(value.build(kit));
            ("交互认证", format!("{host}\n{prompt}"))
        }
        _ => return None,
    };
    let body = col()
        .key("probe-confirmation")
        .role("dialog")
        .label(label)
        .modal(true, State::cancel_draft)
        .w_full()
        .max_w(440.)
        .gap(14.)
        .radius(10.)
        .padding(18.)
        .fill(kit.c.layer_03)
        .child(text(label).font(kit.ty.body_medium).color(ink()))
        .child(
            text(message)
                .w_full()
                .wrap()
                .font(kit.ty.ui)
                .color(kit.c.text_muted),
        )
        .child(fields)
        .child(
            row()
                .w_full()
                .gap(8.)
                .items_center()
                .child(el().grow(1.))
                .child(
                    Button::new("取消")
                        .variant(ButtonVariant::Ghost)
                        .on_press(State::cancel_draft)
                        .build(kit),
                )
                .children(allow.then(|| action(accept).on_press(State::answer_draft).build(kit))),
        );
    Some(
        el().pin(Some(0.), Some(0.), Some(0.), Some(0.))
            .center()
            .padding(14.)
            .fill(Color::BLACK.alpha(0.65))
            .child(body),
    )
}
