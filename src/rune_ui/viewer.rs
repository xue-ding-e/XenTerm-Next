//! Framebuffer presentation in logical points. Input is always sent in
//! remote pixels, relative to the displayed image, never the black bars.
use super::theme::*;
use super::*;
use crate::config::{DesktopEncoding, DisplayMode, RemoteDisplay};
use crate::i18n::{is_en, t};
use crate::remote_desktop::vnc::{
    spawn_vnc_with_auth_and_proxy, spawn_vnc_with_transport, VncEncodingPreference, VncOptions,
};
use crate::remote_desktop::{
    DesktopFrame, KeyEvent as DesktopKey, KeyModifiers, PixelFormat, PointerButton, PointerEvent,
    RemoteDesktopError, RemoteDesktopInput as Input, RemoteDesktopOutput as Output,
};
use rune_kit::glyphs;

const BAR: f32 = 40.;

// Even if the resolver changes, a configured jump must never select TCP.
fn vnc_route_matches(session: &Session, jumps: &[Session]) -> bool {
    let configured = !session.jump_session_id.is_empty() || !session.jump_session_ids.is_empty();
    if !configured {
        return jumps.is_empty();
    }
    session.proxy.trim().is_empty()
        && (1..=16).contains(&jumps.len())
        && jumps.iter().all(|hop| hop.kind == SessionKind::Ssh)
        && if session.jump_session_ids.is_empty() {
            jumps[0].id == session.jump_session_id
        } else {
            session.jump_session_id.is_empty()
                && jumps
                    .iter()
                    .map(|hop| &hop.id)
                    .eq(session.jump_session_ids.iter().rev())
        }
}

fn prepare_jump_prompt(event: &mut SessionEvent) -> bool {
    match event {
        SessionEvent::HostKeyPrompt { .. } => true,
        SessionEvent::CredentialPrompt { .. } => true,
        SessionEvent::MfaPrompt {
            host, prompt, echo, ..
        } => {
            // Never echo a response or render arbitrary server-supplied text.
            *host = t("SSH 跳板", "SSH jump host").into();
            *prompt = t(
                "请输入 SSH 验证码或应答",
                "Enter the SSH verification code or response",
            )
            .into();
            *echo = false;
            true
        }
        _ => false,
    }
}

/// An offline pixel grid, never constructed by an application build.
#[cfg(test)]
pub(super) fn test_pattern(state: &mut State, crop: bool) {
    let id = "desktop-sample".to_owned();
    let mut session = Session::new_empty();
    session.id = id.clone();
    session.name = "VNC 显示样本".into();
    session.kind = SessionKind::Vnc;
    session.host = "192.0.2.100".into();
    session.port = 5900;
    state.store.borrow_mut().upsert(session);
    state.refresh();
    state.selected = Some(id.clone());
    state.workspace = Workspace::Terminal;
    state.open_tabs = vec![id.clone()];
    let mut view = Desktop::new(RemoteDisplay {
        mode: if crop {
            DisplayMode::Crop
        } else {
            DisplayMode::Fit
        },
        read_only: true,
        ..Default::default()
    });
    let (width, height) = (1024u32, 768u32);
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let ring = ((x as f32 - 512.).hypot(y as f32 - 384.) - 230.).abs() < 3.;
            let color = if ring || x == 512 || y == 384 {
                0x65d390
            } else if x % 64 == 0 || y % 64 == 0 {
                0x384253
            } else if (x / 64 + y / 64) % 2 == 0 {
                0x1a222e
            } else {
                0x212b39
            };
            rgba.extend_from_slice(&[(color >> 16) as u8, (color >> 8) as u8, color as u8, 255]);
        }
    }
    view.connected = true;
    view.image = Some(rune::Pixels::from_rgba(width, height, rgba));
    state.desktops.insert(id, view);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_workers_never_fall_back_to_direct_for_a_routed_session() {
        for kind in [SessionKind::Rdp, SessionKind::Vnc] {
            let mut session = Session::new_empty();
            session.kind = kind;
            assert!(desktop_route_error(&session).is_none());
            session.proxy = "socks5://127.0.0.1:1080".into();
            assert_eq!(
                desktop_route_error(&session).is_some(),
                kind == SessionKind::Rdp
            );
            session.proxy.clear();
            session.jump_session_id = "single-hop".into();
            assert_eq!(
                desktop_route_error(&session).is_some(),
                kind == SessionKind::Rdp
            );
            session.jump_session_id.clear();
            session.jump_session_ids = vec!["one".into(), "two".into()];
            assert_eq!(
                desktop_route_error(&session).is_some(),
                kind == SessionKind::Rdp
            );
            if kind == SessionKind::Vnc {
                assert!(!vnc_route_matches(&session, &[]));
            }
            session.proxy = "socks5://127.0.0.1:1080".into();
            assert!(desktop_route_error(&session).is_some());
            session.kind = SessionKind::Ssh;
            assert!(desktop_route_error(&session).is_none());
        }
    }

    #[test]
    fn vnc_jump_route_requires_the_resolved_immediate_hop_first() {
        let mut target = Session::new_empty();
        target.kind = SessionKind::Vnc;
        assert!(vnc_route_matches(&target, &[]));
        let mut chain = Vec::new();
        for index in 0..17 {
            let mut hop = Session::new_empty();
            hop.id = format!("hop-{index}");
            hop.kind = SessionKind::Ssh;
            target.jump_session_ids.push(hop.id.clone());
            chain.insert(0, hop);
            assert!(!vnc_route_matches(&target, &[]));
            assert_eq!(vnc_route_matches(&target, &chain), index < 16);
        }
        chain.truncate(2);
        target.jump_session_ids = chain.iter().map(|hop| hop.id.clone()).collect();
        assert!(!vnc_route_matches(&target, &chain));
        target.jump_session_ids.clear();
        target.jump_session_id = chain[0].id.clone();
        assert!(vnc_route_matches(&target, &chain));
        assert!(!vnc_route_matches(&target, &[]));
        target.proxy = "socks5://example.invalid:1080".into();
        assert!(!vnc_route_matches(&target, &chain));
        target.proxy.clear();
        chain[1].kind = SessionKind::Rdp;
        assert!(!vnc_route_matches(&target, &chain));
    }

    #[test]
    fn vnc_jump_prompts_ignore_status_and_mask_mfa() {
        assert!(!prepare_jump_prompt(&mut SessionEvent::Status(
            "private".into()
        )));
        let mut event = SessionEvent::MfaPrompt {
            session_id: "hop".into(),
            host: "private".into(),
            prompt: "private".into(),
            echo: true,
            responder: MfaResponder::new(tokio::sync::oneshot::channel().0),
        };
        assert!(prepare_jump_prompt(&mut event));
        assert!(matches!(
            event,
            SessionEvent::MfaPrompt { host, prompt, echo: false, .. }
                if !host.contains("private") && !prompt.contains("private")
        ));
    }

    #[test]
    fn narrow_toolbar_keeps_display_mode_order() {
        assert_eq!(mode_labels(319., false), ["适应", "1:1", "裁剪"]);
        assert_eq!(mode_labels(499., true), ["Fit", "1:1", "Crop"]);
        assert_eq!(
            mode_labels(500., false),
            ["适应窗口", "原始比例", "填充裁剪"]
        );
        assert_eq!(mode_labels(780., true), ["Fit", "Actual size", "Crop"]);
    }

    #[test]
    fn viewport_modes_keep_native_aspect_and_use_device_pixels() {
        for (width, height) in [(1400., 800.), (618., 855.), (512., 384.)] {
            for mode in [DisplayMode::Fit, DisplayMode::Crop, DisplayMode::Original] {
                let [x, y, w, h] = screen_rect(mode, (1024, 768), width, height, 1.25);
                assert!((w / h - 4. / 3.).abs() < 0.001);
                assert!((2. * x + w - width).abs() < 0.01 && (2. * y + h - height).abs() < 0.01);
                match mode {
                    DisplayMode::Fit => assert!(x >= -0.01 && y >= -0.01),
                    DisplayMode::Crop => assert!(x <= 0.01 && y <= 0.01),
                    DisplayMode::Original => assert!((w * 1.25 - 1024.).abs() < 0.01),
                }
            }
        }
    }
}

#[cfg(test)]
pub(super) fn preview_rdp(state: &mut State, login: bool) {
    let mut session = Session::new_empty();
    session.kind = SessionKind::Rdp;
    session.id = "rdp-example".into();
    session.host = "desktop.example.org".into();
    session.name = "远程工作站".into();
    session.port = 3389;
    session.user = "demo".into();
    state.store.borrow_mut().upsert(session.clone());
    state.refresh();
    state.set_protocol(ProtocolPage::Rdp);
    if login {
        state.desktop_login = Some(Login {
            hide_addresses: state.manager.hide_addresses,
            user: TextEdit::new(&session.user),
            secret: TextEdit::default(),
            session,
        });
    } else {
        let mut screen = Desktop::new(session.remote_display);
        screen.rdp = true;
        state.desktops.insert(session.id.clone(), screen);
        state.selected = Some(session.id.clone());
        state.open_tabs.push(session.id);
        state.workspace = Workspace::Terminal;
    }
}

pub(super) struct Desktop {
    generation: uuid::Uuid,
    preferences: RemoteDisplay,
    rdp: bool,
    pub(super) connected: bool,
    image: Option<rune::Pixels>,
    clipboard: Option<String>,
    last_error: Option<String>,
    position: (u32, u32),
    dragging: bool,
}

impl Desktop {
    fn new(preferences: RemoteDisplay) -> Self {
        Self {
            generation: uuid::Uuid::new_v4(),
            preferences,
            rdp: false,
            connected: false,
            image: None,
            clipboard: None,
            last_error: None,
            position: (0, 0),
            dragging: false,
        }
    }
}

pub(super) struct Login {
    hide_addresses: bool,
    session: Session,
    user: TextEdit,
    secret: TextEdit,
}

impl Login {
    fn ready(&self) -> bool {
        !self.user.text.trim().is_empty()
            && (!self.secret.text.is_empty() || !self.session.password.is_empty())
    }
}

pub(super) fn login_view(prompt: &Login, kit: &Kit, (_, height): (f32, f32), layers: &mut Vec<El>) {
    use super::prompts::view::target;
    let english = is_en();
    let button_width = if english { 88. } else { 60. };
    let login_field = |title: &'static str, field: El, focused: bool| {
        if !english {
            return super::prompts::view::login_field(title, field, focused, kit);
        }
        let border = if focused {
            accent()
        } else {
            Color::srgb(0x505050)
        };
        row()
            .w_full()
            .items_center()
            .gap(8.)
            .child(
                text(title)
                    .font(kit.ty.ui)
                    .color(ink())
                    .w(80.)
                    .single_line(),
            )
            .child(
                el().grow(1.).min_w(0.).child(
                    field
                        .radius(5.)
                        .fill(Color::srgb(0x292929))
                        .border(1., border),
                ),
            )
    };
    let user = TextInput::new(&prompt.user);
    let user = if prompt.hide_addresses {
        user.secure()
    } else {
        user
    };
    let user = user
        .plain()
        .text_style(kit.ty.ui)
        .height(32.)
        .width(None)
        .label(t("登录用户", "Username"))
        .placeholder(t("用户名或域名\\用户名", "Username or DOMAIN\\username"))
        .on_edit_opt(|s: &mut State| Some(&mut s.desktop_login.as_mut()?.user))
        .on_key_preview(|_: &mut State, e, tx| {
            if e.key != Key::Enter {
                return false;
            }
            tx.focus_in("rdp-secret", "input", true);
            true
        })
        .build(kit)
        .key("rdp-user");
    let secret = TextInput::new(&prompt.secret)
        .plain()
        .text_style(kit.ty.ui)
        .height(32.)
        .width(None)
        .label(t("登录密码", "Password"))
        .secure()
        .placeholder(if prompt.session.password.is_empty() {
            t("仅用于本次连接", "For this connection only")
        } else {
            t("留空使用已保存的密码", "Leave blank to use saved password")
        })
        .on_edit_opt(|s: &mut State| Some(&mut s.desktop_login.as_mut()?.secret))
        .on_key_preview(|s: &mut State, e, _| {
            if e.key != Key::Enter {
                return false;
            }
            s.submit_login();
            true
        })
        .build(kit)
        .key("rdp-secret");
    let cancel = |s: &mut State| s.desktop_login = None;
    let footer = row()
        .key("prompt-actions")
        .w_full()
        .gap(6.)
        .items_center()
        .child(el().grow(1.))
        .child(
            Button::new(t("取消", "Cancel"))
                .variant(ButtonVariant::Outline)
                .on_press(cancel)
                .build(kit)
                .size(button_width, 32.)
                .key("prompt-dismiss"),
        )
        .child(
            action(t("连接", "Connect"))
                .disabled(!prompt.ready())
                .on_press(State::submit_login)
                .build(kit)
                .size(button_width, 32.)
                .key("prompt-accept"),
        );
    let summary = if prompt.hide_addresses {
        target("", "rdp://••••••••", kit)
    } else {
        target(&prompt.session.name, &session_detail(&prompt.session), kit)
    };
    rune_kit::Dialog::new("rdp-login", t("远程桌面登录", "Remote desktop sign-in"))
        .content_key("rdp-login-overlay")
        .width(456.)
        .fit()
        .open(true)
        .layer_margin(if height < 520. { TITLEBAR } else { 16. })
        .body_padded(true)
        .body_scrollable(true)
        .click_outside(false)
        .child(
            col()
                .w_full()
                .gap(if height < 400. { 8. } else { 14. })
                .child(summary)
                .child(login_field(
                    t("登录用户", "Username"),
                    user,
                    prompt.user.focused,
                ))
                .child(login_field(
                    t("登录密码", "Password"),
                    secret,
                    prompt.secret.focused,
                )),
        )
        .footer(footer)
        .on_close(cancel)
        .build(kit, layers);
}

impl State {
    pub(super) fn start_desktop(&mut self, session: Session) {
        if session.kind == SessionKind::Rdp
            && (session.password.is_empty() || session.user.trim().is_empty())
        {
            let user = TextEdit::new(&session.user);
            self.desktop_login = Some(Login {
                hide_addresses: self.manager.hide_addresses,
                session,
                user,
                secret: TextEdit::default(),
            });
        } else {
            self.connect_desktop(session);
        }
    }

    fn submit_login(&mut self) {
        if !self.desktop_login.as_ref().is_some_and(Login::ready) {
            return;
        }
        if let Some(mut prompt) = self.desktop_login.take() {
            prompt.session.user = prompt.user.text.trim().to_owned();
            if !prompt.secret.text.is_empty() {
                prompt.session.password = Secret::new(std::mem::take(&mut prompt.secret.text));
            }
            self.connect_desktop(prompt.session);
        }
    }

    fn connect_desktop(&mut self, session: Session) {
        let jumps = if session.kind == SessionKind::Vnc {
            match self.store.borrow().resolve_vnc_route(&session) {
                Ok(route) if vnc_route_matches(&session, &route) => route,
                _ => {
                    self.status = t(
                        "VNC 路由无效，已阻止连接",
                        "Invalid VNC route. Connection blocked.",
                    )
                    .into();
                    return;
                }
            }
        } else {
            if let Some(reason) = desktop_route_error(&session) {
                self.status = reason.into();
                return;
            }
            Vec::new()
        };
        let id = session.id.clone();
        let display = session.remote_display;
        let rdp = session.kind == SessionKind::Rdp;
        let mut view = Desktop::new(display);
        view.rdp = rdp;
        let generation = view.generation;
        let (handle, mut outputs): (
            Box<dyn RemoteDesktopSession>,
            tokio::sync::mpsc::UnboundedReceiver<Output>,
        ) = if rdp {
            // A worker receives only the endpoint and display parameters.
            // Never forward the rest of a saved profile across this boundary.
            use crate::remote_desktop::rdp::{spawn_rdp, RdpStart};
            let connection = RdpStart {
                host: session.host,
                port: session.port,
                user: session.user,
                password: session.password.as_str().to_owned(),
                width: display.width,
                height: display.height,
                scale: display.scale.into(),
                read_only: display.read_only,
            };
            let (handle, rx) = spawn_rdp(self.runtime.handle(), id.clone(), connection);
            (Box::new(handle), rx)
        } else {
            let options = VncOptions {
                read_only: display.read_only,
                shared: display.shared,
                encoding: match display.encoding {
                    DesktopEncoding::Auto => VncEncodingPreference::Auto,
                    DesktopEncoding::Tight => VncEncodingPreference::Tight,
                    DesktopEncoding::Zrle => VncEncodingPreference::Zrle,
                    DesktopEncoding::Raw => VncEncodingPreference::Raw,
                },
            };
            let app = self.app_handle.clone();
            let tab = id.clone();
            let address = if session.host.contains(':') {
                format!("[{}]:{}", session.host, session.port)
            } else {
                format!("{}:{}", session.host, session.port)
            };
            let saved = session.password;
            let auth = async move {
                if !saved.is_empty() {
                    return Some(saved.as_str().to_owned());
                }
                // vnc-rs polls this future only when the server asks. Never
                // display a sign-in sheet for an unauthenticated desktop.
                let (reply, answer) = tokio::sync::oneshot::channel();
                app?.update_if(move |state, tx| {
                    if !state
                        .desktops
                        .get(&tab)
                        .is_some_and(|d| d.generation == generation)
                        || !state.desktop_handles.contains_key(&tab)
                    {
                        return false;
                    }
                    state.enqueue_login(
                        &tab,
                        SessionEvent::CredentialPrompt {
                            session_id: tab.clone(),
                            host: address,
                            user: String::new(),
                            need_user: false,
                            need_password: true,
                            responder: CredentialResponder::new(reply),
                        },
                    );
                    tx.instant();
                    true
                });
                let (_, secret, _) = answer.await.ok()??;
                Some(secret)
            };
            let (handle, outputs) = if jumps.is_empty() {
                spawn_vnc_with_auth_and_proxy(
                    self.runtime.handle(),
                    id.clone(),
                    session.host,
                    session.port,
                    session.proxy,
                    auth,
                    options,
                )
            } else {
                let app = self.app_handle.clone();
                let tab = id.clone();
                let host = session.host;
                let port = session.port;
                let connect = async move {
                    let app = app.ok_or(RemoteDesktopError::Closed)?;
                    let (events, mut prompts) = tokio::sync::mpsc::unbounded_channel();
                    let opening = crate::ssh::open_vnc_jump(&jumps, &host, port, &events);
                    tokio::pin!(opening);
                    // Poll the prompt bridge inside the connection future. Closing
                    // the tab drops both together, including pending responders.
                    loop {
                        tokio::select! {
                            result = &mut opening => return result.map_err(|_| {
                                RemoteDesktopError::Transport(t(
                                    "VNC 跳板连接失败或已取消",
                                    "VNC SSH connection failed or was cancelled",
                                ).into())
                            }),
                            Some(mut event) = prompts.recv() => {
                                if !prepare_jump_prompt(&mut event) {
                                    continue;
                                }
                                let tab = tab.clone();
                                app.update_if(move |state: &mut State, tx| {
                                    if !state.desktops.get(&tab).is_some_and(|view| {
                                        view.generation == generation
                                            && state.desktop_handles.contains_key(&tab)
                                    }) {
                                        return false;
                                    }
                                    state.enqueue_login(&tab, event);
                                    tx.instant();
                                    true
                                });
                            }
                        }
                    }
                };
                spawn_vnc_with_transport(
                    self.runtime.handle(),
                    id.clone(),
                    Box::pin(connect),
                    auth,
                    options,
                )
            };
            (Box::new(handle), outputs)
        };
        self.desktop_handles.insert(id.clone(), handle);
        self.desktops.insert(id.clone(), view);
        if !self.open_tabs.contains(&id) {
            self.open_tabs.push(id.clone());
        }
        self.select(id.clone());
        self.workspace = Workspace::Terminal;
        self.status = if rdp {
            t("正在连接 RDP", "Connecting to RDP")
        } else {
            t("正在连接 VNC", "Connecting to VNC")
        }
        .into();
        let Some(app) = self.app_handle.clone() else {
            return;
        };
        self.runtime.spawn(async move {
            // Rectangles are already assembled into complete frames. Keep
            // just the newest frame while a UI delivery is outstanding.
            let pending = Arc::new(Mutex::new(None));
            while let Some(output) = outputs.recv().await {
                let id = id.clone();
                if let Output::Frame(frame) = output {
                    if pending
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .replace(frame)
                        .is_some()
                    {
                        continue;
                    }
                    let waiting = Arc::clone(&pending);
                    app.update(move |s: &mut State, tx| {
                        let frame = waiting.lock().unwrap_or_else(|e| e.into_inner()).take();
                        if let Some(frame) = frame {
                            s.desktop_event(&id, generation, Output::Frame(frame));
                        }
                        tx.instant();
                    });
                } else {
                    app.update(move |s: &mut State, tx| {
                        s.desktop_event(&id, generation, output);
                        tx.instant();
                    });
                }
            }
        });
    }

    fn desktop_event(&mut self, id: &str, generation: uuid::Uuid, event: Output) {
        let Some(view) = self
            .desktops
            .get_mut(id)
            .filter(|d| d.generation == generation)
        else {
            return;
        };
        match event {
            Output::Connected(_) => {
                if !view.connected {
                    self.store.borrow_mut().record_session_connection(id);
                }
                view.connected = true;
                self.status = t("远程桌面已连接", "Remote desktop connected").into();
            }
            Output::Frame(frame) => {
                if let Some(pixels) = pixels(frame) {
                    view.image = Some(pixels);
                }
            }
            Output::Resized(size) => {
                self.status = format!("{} × {}", size.width, size.height);
            }
            Output::Error(error) => {
                view.last_error = Some(if view.rdp {
                    error.to_string()
                } else {
                    // Neither proxy errors nor RFB server messages are safe UI text.
                    match error {
                        RemoteDesktopError::Authentication(_) => {
                            t("VNC 认证失败", "VNC authentication failed")
                        }
                        RemoteDesktopError::Transport(_) => {
                            t("VNC 传输失败", "VNC transport failed")
                        }
                        _ => t("VNC 会话失败", "VNC session failed"),
                    }
                    .into()
                });
            }
            Output::Disconnected => {
                self.desktop_handles.remove(id);
                view.connected = false;
                view.dragging = false;
                view.clipboard = None;
                self.layout.disconnected.insert(
                    id.to_owned(),
                    view.last_error.take().unwrap_or_else(|| {
                        t("远程桌面已断开", "Remote desktop disconnected").into()
                    }),
                );
                self.cancel_prompts_for(id);
            }
            Output::Clipboard(text) => {
                view.clipboard = Some(text);
            }
            Output::Cursor { .. } | Output::AuthenticationRequired(_) => {}
        }
    }

    fn send_desktop(&self, input: Input) -> bool {
        let Some(id) = self.selected.as_ref() else {
            return false;
        };
        if !matches!(input, Input::Refresh)
            && self
                .desktops
                .get(id)
                .is_none_or(|d| d.preferences.read_only)
        {
            return false;
        }
        self.desktop_handles
            .get(id)
            .is_some_and(|h| h.send_input(input).is_ok())
    }

    fn readonly_desktop(&mut self) {
        let Some(id) = self.selected.as_ref() else {
            return;
        };
        let Some(view) = self.desktops.get_mut(id) else {
            return;
        };
        let Some(handle) = self.desktop_handles.get(id) else {
            return;
        };
        let next = !view.preferences.read_only;
        if next && view.dragging {
            let _ = handle.send_input(Input::Pointer(PointerEvent::move_to(
                view.position.0,
                view.position.1,
            )));
        }
        if handle.set_read_only(next).is_ok() {
            view.preferences.read_only = next;
            view.dragging = false;
        }
    }

    fn pointer(
        &mut self,
        pos: (u32, u32),
        button: Option<PointerButton>,
        pressed: bool,
        wheel_delta: i32,
    ) {
        let Some(view) = self
            .selected
            .as_ref()
            .and_then(|id| self.desktops.get_mut(id))
        else {
            return;
        };
        if view.preferences.read_only {
            return;
        }
        view.position = pos;
        if let Some(PointerButton::Left) = button {
            view.dragging = pressed;
        }
        self.send_desktop(Input::Pointer(PointerEvent {
            x: pos.0,
            y: pos.1,
            button,
            pressed,
            wheel_delta,
        }));
    }

    fn desktop_click(&mut self, pos: (u32, u32), button: PointerButton) {
        self.pointer(pos, Some(button), true, 0);
        self.pointer(pos, Some(button), false, 0);
    }

    fn desktop_key(&self, code: u32, pressed: bool) {
        self.send_desktop(Input::Key(DesktopKey::new(
            code,
            pressed,
            KeyModifiers::default(),
        )));
    }

    pub(super) fn desktop_text(&self, value: &str) {
        for ch in value.chars() {
            let code = if ch as u32 <= 255 {
                ch as u32
            } else {
                0x0100_0000 | ch as u32
            };
            self.desktop_key(code, true);
            self.desktop_key(code, false);
        }
    }

    fn desktop_chord(&self, e: &KeyEvent) -> bool {
        let code = match &e.key {
            Key::Text(_) | Key::Command(_) => 0,
            Key::Enter => 0xff0d,
            Key::Escape => 0xff1b,
            Key::Backspace => 0xff08,
            Key::Tab => 0xff09,
            Key::Home => 0xff50,
            Key::Left => 0xff51,
            Key::Up => 0xff52,
            Key::Right => 0xff53,
            Key::Down => 0xff54,
            Key::PageUp => 0xff55,
            Key::PageDown => 0xff56,
            Key::End => 0xff57,
            Key::Insert => 0xff63,
            Key::Delete => 0xffff,
            Key::Function(n) if (1..=12).contains(n) => 0xffbd + u32::from(*n),
            _ => return false,
        };
        // Rune delivers typed key strokes. Pair every press and release so a
        // focus change never leaves Ctrl or Shift held on the remote desktop.
        let mods = [
            (e.mods.ctrl, 0xffe3),
            (e.mods.alt, 0xffe9),
            (e.mods.logo, 0xffeb),
            (e.mods.shift, 0xffe1),
        ];
        for (held, key) in mods {
            if held {
                self.desktop_key(key, true);
            }
        }
        match &e.key {
            Key::Text(t) => self.desktop_text(t),
            Key::Command(c) => self.desktop_text(&c.to_string()),
            _ => {
                self.desktop_key(code, true);
                self.desktop_key(code, false);
            }
        }
        for (held, key) in mods.into_iter().rev() {
            if held {
                self.desktop_key(key, false);
            }
        }
        true
    }
}

fn pixels(mut frame: DesktopFrame) -> Option<rune::Pixels> {
    let (w, h) = (frame.size.width, frame.size.height);
    let count = (w as usize).checked_mul(h as usize)?;
    if count == 0 || count > 64 * 1024 * 1024 {
        return None;
    }
    match frame.format {
        PixelFormat::Bgra8 => {
            for p in frame.pixels.chunks_exact_mut(4) {
                p.swap(0, 2);
                p[3] = 255;
            }
        }
        PixelFormat::Rgb8 => {
            if frame.pixels.len() != count * 3 {
                return None;
            }
            frame.pixels = frame
                .pixels
                .chunks_exact(3)
                .flat_map(|p| [p[0], p[1], p[2], 255])
                .collect();
        }
        PixelFormat::Rgba8 => {}
    }
    (frame.pixels.len() == count * 4).then(|| rune::Pixels::from_rgba(w, h, frame.pixels))
}

fn screen_rect(
    mode: DisplayMode,
    remote: (u32, u32),
    width: f32,
    height: f32,
    dpi: f32,
) -> [f32; 4] {
    let (sw, sh) = (remote.0.max(1) as f32, remote.1.max(1) as f32);
    let ratio = match mode {
        DisplayMode::Fit => (width / sw).min(height / sh),
        DisplayMode::Original => 1. / dpi.max(0.1),
        DisplayMode::Crop => (width / sw).max(height / sh),
    };
    let (w, h) = (sw * ratio, sh * ratio);
    [(width - w) / 2., (height - h) / 2., w, h]
}

fn image_surface(view: &Desktop, frame: &rune::Pixels, width: f32, height: f32, dpi: f32) -> El {
    let remote = frame.size();
    let [x, y, w, h] = screen_rect(view.preferences.mode, remote, width, height, dpi);
    let pos = move |px: f32, py: f32| -> (u32, u32) {
        let map = |v: f32, length: f32, extent: u32| {
            ((v / length.max(0.01) * extent as f32).floor() as u32).min(extent.saturating_sub(1))
        };
        (map(px, w, remote.0), map(py, h, remote.1))
    };
    let mut image = el()
        .size(w, h)
        .key("terminal-surface")
        .label(t("远程桌面画面", "Remote desktop display"))
        .pixels(frame)
        .focusable(true)
        .ime_cursor()
        .on_focus_change(|s: &mut State, on, _| s.layout.terminal_focus = on)
        .on_press(|_: &mut State, tx: &mut Tx| tx.focus("terminal-surface", false));
    if !view.preferences.read_only {
        image = image
            .on_key_preview(|s: &mut State, e, _| s.desktop_chord(e))
            .on_pointer_move_local(move |s: &mut State, p, _| {
                if !p.pressing {
                    s.pointer(pos(p.x, p.y), None, false, 0);
                }
            })
            .on_drag(move |s: &mut State, d, tx| {
                if d.phase == Phase::Down {
                    tx.focus("terminal-surface", false);
                }
                s.pointer(
                    pos(d.x, d.y),
                    Some(PointerButton::Left),
                    d.phase != Phase::Up && !d.cancelled(),
                    0,
                );
            })
            .on_secondary_press_local(move |s: &mut State, p, _| {
                s.desktop_click(pos(p.x, p.y), PointerButton::Right)
            })
            .on_middle_press(|s: &mut State| {
                if let Some(view) = s.selected.as_ref().and_then(|id| s.desktops.get(id)) {
                    s.desktop_click(view.position, PointerButton::Middle);
                }
            })
            .on_wheel(move |s: &mut State, event, _| {
                if event.dy == 0. {
                    return false;
                }
                let point = pos(event.x, event.y);
                s.pointer(point, None, false, if event.dy < 0. { 1 } else { -1 });
                s.pointer(point, None, false, 0);
                true
            });
    }
    if view.preferences.mode == DisplayMode::Original {
        col()
            .w_full()
            .h_full()
            .scroll_xy()
            .child(el().w(w.max(width)).h(h.max(height)).center().child(image))
    } else {
        el().w_full()
            .h_full()
            .clip_soft(0.)
            .child(image.absolute(x, y))
    }
}

const COMPACT_BAR_WIDTH: f32 = 500.;

fn mode_labels(width: f32, english: bool) -> [&'static str; 3] {
    match (english, width < COMPACT_BAR_WIDTH) {
        (true, true) => ["Fit", "1:1", "Crop"],
        (true, false) => ["Fit", "Actual size", "Crop"],
        (false, true) => ["适应", "1:1", "裁剪"],
        (false, false) => ["适应窗口", "原始比例", "填充裁剪"],
    }
}

fn bar(view: &Desktop, kit: &Kit, width: f32, full: bool) -> El {
    let compact = width < COMPACT_BAR_WIDTH;
    let build_button = |button: Button| {
        let button = button.build(kit);
        if compact {
            button.px(5.)
        } else {
            button
        }
    };
    let [fit, original, crop] = mode_labels(width, is_en());
    let boundary = Color::srgb(0x505050);
    let mut bar = row()
        .key("desktop-toolbar")
        .w_full()
        .h(BAR)
        .gap(if compact { 3. } else { 6. })
        .items_center()
        .px(if compact { 4. } else { 10. })
        .fill(Color::srgb(0x1b1b1b))
        .child(rule().h(1.).fill(boundary));
    if width < 320. {
        bar = bar.scroll_x().scroll_x_wheel(true);
    }
    for (mode, label, help) in [
        (DisplayMode::Fit, fit, t("适应窗口", "Fit to window")),
        (
            DisplayMode::Original,
            original,
            t("原始比例", "Actual size (1:1)"),
        ),
        (DisplayMode::Crop, crop, t("填充裁剪", "Fill and crop")),
    ] {
        let active = view.preferences.mode == mode;
        bar = bar.child(
            build_button(
                Button::new(label)
                    .help(help)
                    .pressed(active)
                    .variant(ButtonVariant::Ghost)
                    .skin_with(move |b| {
                        if active {
                            b.fill(selected()).ink(accent())
                        } else {
                            b
                        }
                    })
                    .on_press(move |s: &mut State| {
                        if let Some(d) = s.selected.as_ref().and_then(|id| s.desktops.get_mut(id)) {
                            d.preferences.mode = mode;
                        }
                    }),
            )
            .key(format!("display-{mode:?}")),
        );
    }
    if width >= 780. {
        if let Some(frame) = &view.image {
            let (w, h) = frame.size();
            bar = bar.child(
                text(format!("{w} × {h}"))
                    .key("desktop-resolution")
                    .font(kit.ty.ui)
                    .color(quiet())
                    .min_w(0.)
                    .shrink()
                    .truncate(),
            );
        }
    }
    let read_only = view.preferences.read_only;
    let access = if read_only {
        t("只读", "Read-only")
    } else {
        t("可控制", "Control")
    };
    let hint = if read_only {
        t("启用控制", "Enable control")
    } else {
        t("切换为只读", "Switch to read-only")
    };
    bar = bar
        .child(el().key("desktop-spacer").grow(1.))
        .child(
            el().key("desktop-divider")
                .w(1.)
                .h(20.)
                .fill(boundary)
                .a11y_hidden(),
        )
        .child(
            build_button(
                tool(
                    access,
                    if read_only {
                        &glyphs::LOCK
                    } else {
                        &icons::EDIT
                    },
                )
                .help(hint)
                .on_press(State::readonly_desktop),
            )
            .key("desktop-read-only"),
        );
    if width >= 555. && !view.rdp {
        let generation = view.generation;
        bar = bar
            .child(
                icon_tool(t("读取远端剪贴板", "Copy remote clipboard"), &glyphs::COPY)
                    .disabled(view.clipboard.is_none())
                    .on_press(|s: &mut State, tx: &mut Tx| {
                        if let Some(content) = s
                            .selected
                            .as_ref()
                            .and_then(|id| s.desktops.get(id))
                            .and_then(|v| v.clipboard.as_ref())
                        {
                            tx.copy(content.clone());
                        }
                    })
                    .build(kit)
                    .key("desktop-copy"),
            )
            .child(
                icon_tool(
                    t("发送本机剪贴板文本", "Send local clipboard text"),
                    &icons::SEND,
                )
                .disabled(read_only)
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    let id = s.selected.clone();
                    tx.read_clipboard(move |s: &mut State, data, _| {
                        // The tab ID can be reused during an async clipboard read.
                        let current = s.selected.as_ref().and_then(|key| s.desktops.get(key));
                        if s.selected == id
                            && current.is_some_and(|d| d.generation == generation && d.connected)
                            && !data.text().is_empty()
                        {
                            s.send_desktop(Input::Clipboard(data.text().to_string()));
                        }
                    });
                })
                .build(kit)
                .key("desktop-send-clipboard"),
            );
    }
    if !view.rdp {
        bar = bar.child(
            icon_tool(t("刷新画面", "Refresh screen"), &icons::REFRESH)
                .on_press(|s: &mut State| {
                    s.send_desktop(Input::Refresh);
                })
                .build(kit)
                .key("desktop-refresh"),
        );
    }
    bar.child(
        icon_tool(
            if full {
                t("退出全屏", "Exit full screen")
            } else {
                t("全屏", "Full screen")
            },
            &glyphs::FIT,
        )
        .on_press(move |_: &mut State, tx: &mut Tx| tx.set_full_screen(!full))
        .build(kit)
        .key("desktop-fullscreen"),
    )
}

pub(super) fn desktop_view(
    state: &State,
    kit: &Kit,
    width: f32,
    height: f32,
    dpi: f32,
    full: bool,
) -> El {
    let mut root = col()
        .key("desktop-viewport")
        .w_full()
        .grow(1.)
        .min_h(0.)
        .fill(Color::srgb(0x0a0a0a));
    let Some((id, view)) = state
        .selected
        .as_ref()
        .and_then(|id| state.desktops.get(id).map(|v| (id, v)))
    else {
        return root;
    };
    let h = (height - BAR).max(1.);
    root = root.child(bar(view, kit, width, full));
    let mut surface = el().key("desktop-canvas").w_full().h(h).clip_soft(0.);
    if let Some(image) = &view.image {
        surface = surface.child(image_surface(view, image, width, h, dpi));
    }
    if let Some(reason) = state.layout.disconnected.get(id) {
        surface = surface.child(
            col()
                .pin(Some(0.), Some(0.), Some(0.), Some(0.))
                .padding(30.)
                .gap(16.)
                .center()
                .fill(Color::BLACK.alpha(0.7))
                .child(text(reason).font(kit.ty.ui).color(ink()).wrap())
                .child(
                    action(t("重新连接", "Reconnect"))
                        .on_press(State::connect_selected)
                        .build(kit),
                ),
        );
    } else if view.image.is_none() {
        surface = surface.center().child(
            text(if view.connected {
                t("正在等待远程画面…", "Waiting for the remote screen…")
            } else {
                t("正在建立远程桌面连接…", "Connecting to the remote desktop…")
            })
            .font(kit.ty.ui)
            .color(quiet()),
        );
    }
    root.child(surface)
}
