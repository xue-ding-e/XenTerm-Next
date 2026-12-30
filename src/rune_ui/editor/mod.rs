//! The editor keeps a draft separate from the live session and never populates
//! a text field with an existing password, proxy secret or inline private key.
use super::theme::*;
use super::*;
use crate::config::{AuthMethod, PortForward};
use crate::core::{tunnel, SessionDraft};
use crate::i18n::{is_en, t};
use rune::{icon, ScrollSpec};
use rune_kit::{glyphs, SegmentedControl, Select, SelectAppearance, SelectOption, Switch};

mod form;
mod options;
mod sections;
mod ssh;
mod test_login;
pub(super) use form::overlay;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Section {
    #[default]
    Basic,
    Display,
    Transport,
    Init,
    Hops,
    Proxy,
    Advanced,
    Other,
}

impl Section {
    fn label(self) -> &'static str {
        match self {
            Self::Basic => t(self.id(), "General"),
            Self::Display => t(self.id(), "Display"),
            Self::Transport => t(self.id(), "Terminal"),
            Self::Init => t(self.id(), "Startup"),
            Self::Hops => t(self.id(), "Jump hosts"),
            Self::Proxy => t(self.id(), "Proxy"),
            Self::Advanced => t(self.id(), "Forwarding"),
            Self::Other => t(self.id(), "Other"),
        }
    }

    // Keep widget keys and select option IDs independent of the UI language.
    fn id(self) -> &'static str {
        match self {
            Self::Basic => "基本信息",
            Self::Display => "显示设置",
            Self::Transport => "连接设置",
            Self::Init => "初始化",
            Self::Hops => "跳板机",
            Self::Proxy => "代理设置",
            Self::Advanced => "高级设置",
            Self::Other => "其他设置",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Authentication {
    #[default]
    Password,
    Key,
    Interactive,
    Prompt,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum ProxyMode {
    #[default]
    Inherit,
    Keep,
    Replace,
}

#[derive(Default)]
struct Forward {
    kind: String,
    name: TextEdit,
    bind: TextEdit,
    port: TextEdit,
    destination: TextEdit,
    destination_port: TextEdit,
}
impl From<tunnel::TunnelDraft> for Forward {
    fn from(d: tunnel::TunnelDraft) -> Self {
        Self {
            kind: d.kind,
            name: TextEdit::new(&d.name),
            bind: TextEdit::new(&d.bind_addr),
            port: TextEdit::new(&d.bind_port),
            destination: TextEdit::new(&d.host),
            destination_port: TextEdit::new(&d.host_port),
        }
    }
}
impl Forward {
    fn draft(&self) -> tunnel::TunnelDraft {
        tunnel::TunnelDraft {
            kind: self.kind.clone(),
            name: self.name.text.clone(),
            bind_addr: self.bind.text.clone(),
            bind_port: self.port.text.clone(),
            host: self.destination.text.clone(),
            host_port: self.destination_port.text.clone(),
        }
    }
}

#[derive(Default)]
struct LoginRule {
    expect: TextEdit,
    reply: TextEdit,
    enter: bool,
    repeat: bool,
    original: Option<usize>,
}

#[derive(Default)]
pub(super) struct Editor {
    pub(super) open: bool,
    id: Option<String>,
    kind: SessionKind,
    page: Section,
    ssh_viewport: Option<[f32; 4]>,
    ssh_settings: options::Draft,
    choice: Option<String>,
    group: String,
    name: TextEdit,
    host: TextEdit,
    port: TextEdit,
    username: TextEdit,
    note: TextEdit,
    auth: Authentication,
    secret: TextEdit,
    reveal: bool,
    key_path: TextEdit,
    saved_inline: bool,
    replace_key: bool,
    proxy_mode: ProxyMode,
    proxy: TextEdit,
    encoding: String,
    display: crate::config::RemoteDisplay,
    vt100: bool,
    integration: bool,
    hops: Vec<String>,
    hops_changed: bool,
    legacy_hop: bool,
    forwards: Vec<Forward>,
    forwards_changed: bool,
    rules: Vec<LoginRule>,
    probe: Option<test_login::Attempt>,
    message: Option<(bool, String)>,
}

impl Editor {
    fn from_session(session: &Session, store: &ConfigStore, editing: bool) -> Self {
        let legacy = session.jump_session_ids.is_empty() && !session.jump_session_id.is_empty();
        let hops = if legacy {
            let resolved = if session.kind == SessionKind::Vnc {
                store.resolve_vnc_route(session)
            } else {
                store.resolve_jump_chain(session)
            };
            resolved
                .map(|hops| hops.into_iter().rev().map(|s| s.id).collect())
                .unwrap_or_else(|_| vec![session.jump_session_id.clone()])
        } else {
            session.jump_session_ids.clone()
        };
        Self {
            open: true,
            id: editing.then(|| session.id.clone()),
            kind: session.kind,
            ssh_settings: options::Draft::from(&session.ssh_options),
            group: session.group.clone(),
            name: TextEdit::new(&session.name),
            host: TextEdit::new(&session.host),
            port: TextEdit::new(&session.port.to_string()),
            username: TextEdit::new(&session.user),
            auth: match session.auth {
                AuthMethod::Key => Authentication::Key,
                AuthMethod::KeyboardInteractive => Authentication::Interactive,
                AuthMethod::Password => Authentication::Password,
            },
            key_path: TextEdit::new(&session.private_key_path),
            saved_inline: !session.private_key_inline.is_empty(),
            note: TextEdit::new(&session.note),
            encoding: session.encoding.clone(),
            display: session.remote_display,
            vt100: session.vt100_drawing,
            integration: !session.disable_shell_integration,
            proxy_mode: if session.proxy.is_empty() {
                ProxyMode::Inherit
            } else {
                ProxyMode::Keep
            },
            hops,
            legacy_hop: legacy,
            forwards: tunnel::drafts(&session.forwards)
                .into_iter()
                .map(Forward::from)
                .collect(),
            rules: session
                .triggers
                .iter()
                .enumerate()
                .map(|(i, r)| LoginRule {
                    expect: TextEdit::new(&r.expect),
                    reply: TextEdit::default(),
                    enter: r.append_enter,
                    repeat: r.repeat,
                    original: Some(i),
                })
                .collect(),
            ..Default::default()
        }
    }

    fn pages(&self) -> &'static [Section] {
        use Section::*;
        match self.kind {
            SessionKind::Ssh => &[Basic, Transport, Hops, Proxy, Other, Init, Advanced],
            SessionKind::Telnet => &[Basic, Transport, Init, Proxy, Other],
            SessionKind::Rdp => &[Basic, Display],
            SessionKind::Vnc => &[Basic, Display, Hops, Proxy],
            _ => &[Basic],
        }
    }

    fn compose(&self, store: &ConfigStore) -> Result<Session, String> {
        let mut result = match &self.id {
            Some(id) => store.get(id).cloned().ok_or(t(
                "这项连接已被移除，请重新选择。",
                "This connection was removed. Select another one.",
            ))?,
            None => Session::new_empty(),
        };
        if matches!(self.kind, SessionKind::Ssh | SessionKind::Rdp)
            && self.username.text.trim().is_empty()
        {
            return Err(t("请输入登录用户。", "Enter a username.").into());
        }
        if self.name.text.trim().is_empty() {
            return Err(t("请输入连接名称。", "Enter a connection name.").into());
        }
        if !crate::config::validation::is_valid_hostname(self.host.text.trim()) {
            return Err(t("请输入有效的主机地址。", "Enter a valid host address.").into());
        }
        let port = self
            .port
            .text
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|p| *p > 0)
            .ok_or(t(
                "端口应在 1 到 65535 之间。",
                "Enter a port from 1 to 65535.",
            ))?;
        result.kind = self.kind;
        result.ssh_options = if self.kind == SessionKind::Ssh {
            self.ssh_settings.options()?
        } else {
            Default::default()
        };
        result.remote_display = self.display;
        result.name = self.name.text.trim().to_owned();
        result.group = self.group.clone();
        result.host = self.host.text.trim().to_owned();
        result.port = port;
        result.user = self.username.text.trim().to_owned();
        result.note = self.note.text.clone();
        if self.kind == SessionKind::Ssh {
            let next = match self.auth {
                Authentication::Password | Authentication::Prompt => AuthMethod::Password,
                Authentication::Key => AuthMethod::Key,
                Authentication::Interactive => AuthMethod::KeyboardInteractive,
            };
            if result.auth != next || self.auth == Authentication::Prompt {
                result.password = Secret::default();
            }
            result.auth = next;
            if next == AuthMethod::Key && (!self.saved_inline || self.replace_key) {
                if self.key_path.text.trim().is_empty() {
                    return Err(t("请选择私钥文件。", "Select a private key file.").into());
                }
                result.private_key_path = self.key_path.text.trim().to_string();
                result.private_key_inline = Secret::default();
            }
            if self.hops_changed {
                result.jump_session_id.clear();
                result.jump_session_ids = self.hops.clone();
            }
            if self.forwards_changed {
                result.forwards = self.validated_forwards()?;
            }
            store.resolve_jump_chain(&result).map_err(|_| {
                t(
                    "跳板链有空项、重复项或无效连接，请检查顺序。",
                    "Check the jump host order for missing, duplicate or invalid connections.",
                )
            })?;
        } else if self.kind == SessionKind::Vnc {
            if self.hops_changed {
                result.jump_session_id.clear();
                result.jump_session_ids = self.hops.clone();
            }
        } else if !result.jump_session_id.is_empty() || !result.jump_session_ids.is_empty() {
            return Err(t(
                "当前协议不支持 SSH 跳板链。",
                "This protocol does not support SSH jump hosts.",
            )
            .into());
        }
        if !self.secret.text.is_empty()
            && !matches!(
                self.auth,
                Authentication::Prompt | Authentication::Interactive
            )
        {
            result.password = Secret::new(self.secret.text.clone());
        }
        if matches!(
            self.kind,
            SessionKind::Ssh | SessionKind::Telnet | SessionKind::Vnc
        ) {
            result.encoding = self.encoding.clone();
            result.vt100_drawing = self.vt100;
            result.disable_shell_integration = !self.integration;
            match self.proxy_mode {
                ProxyMode::Inherit => result.proxy.clear(),
                ProxyMode::Keep => {}
                ProxyMode::Replace => {
                    let url = self.proxy.text.trim();
                    if url.is_empty()
                        || url.to_ascii_lowercase().starts_with("https://")
                        || crate::ssh::proxy::resolve(url).is_err()
                    {
                        return Err(t(
                            "请填写有效的 SOCKS5 或 HTTP 代理地址。",
                            "Enter a valid SOCKS5 or HTTP proxy address.",
                        )
                        .into());
                    }
                    result.proxy = url.to_string();
                }
            }
            let mut triggers = Vec::new();
            for rule in &self.rules {
                if rule.expect.text.trim().is_empty() {
                    return Err(t(
                        "请填写初始化规则的匹配文本。",
                        "Enter the text to match in the startup rule.",
                    )
                    .into());
                }
                let previous = rule.original.and_then(|index| result.triggers.get(index));
                let response = if rule.reply.text.is_empty() {
                    previous.map(|r| r.response.clone()).ok_or(t(
                        "请填写初始化规则的响应。",
                        "Enter a response for the startup rule.",
                    ))?
                } else {
                    Secret::new(rule.reply.text.clone())
                };
                triggers.push(crate::config::SessionTrigger {
                    expect: rule.expect.text.clone(),
                    response,
                    append_enter: rule.enter,
                    repeat: rule.repeat,
                });
            }
            result.triggers = triggers;
            if self.kind == SessionKind::Vnc {
                store.resolve_vnc_route(&result).map_err(|_| {
                    t(
                        "VNC 路由必须是直连、显式代理，或 1 到 16 个已保存的 SSH 跳板，且不能同时使用代理和跳板。",
                        "A VNC route must be direct, use an explicit proxy, or use 1 to 16 saved SSH jump hosts. A proxy and jump hosts cannot be combined.",
                    )
                })?;
            }
        } else if !result.proxy.trim().is_empty() {
            return Err(t(
                "当前远程桌面不支持该代理，请检查配置。",
                "This remote desktop connection does not support the configured proxy.",
            )
            .into());
        }
        result.validate_ssh_options().map_err(|_| {
            t(
                "请检查 SSH 连接设置和代理方式。",
                "Check the SSH connection and proxy settings.",
            )
        })?;
        SessionDraft::from_session(&result)
            .validate()
            .map_err(|_| t("请检查主机地址与端口。", "Check the host and port."))?;
        Ok(result)
    }

    fn validated_forwards(&self) -> Result<Vec<PortForward>, String> {
        let drafts = self.forwards.iter().map(Forward::draft).collect::<Vec<_>>();
        if drafts.iter().any(|d| d.bind_port.trim().is_empty()) {
            return Err(t(
                "请填写监听端口或移除空的转发规则。",
                "Enter a listening port or remove the empty forwarding rule.",
            )
            .into());
        }
        if drafts.iter().any(|d| {
            d.kind == "dynamic"
                && !d.bind_addr.trim().is_empty()
                && !d
                    .bind_addr
                    .trim()
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback())
        }) {
            return Err(t(
                "动态转发仅支持回环地址。",
                "Dynamic forwarding requires a loopback address.",
            )
            .into());
        }
        tunnel::validate(&drafts)
    }
}

impl State {
    #[cfg(test)]
    pub(super) fn editor_preview(&mut self, page: &str) {
        self.open_connection_editor();
        if page == "vnc-options" || page == "rdp-options" {
            self.editor.page = Section::Display;
        } else if matches!(page, "proxy" | "proxy-env") {
            self.editor.page = Section::Proxy;
            self.editor.proxy_mode = if page == "proxy" {
                ProxyMode::Replace
            } else {
                ProxyMode::Inherit
            };
        } else if matches!(page, "init" | "init-empty") {
            self.editor.page = Section::Init;
            if page == "init" {
                self.editor.rules = (0..3)
                    .map(|i| LoginRule {
                        enter: i != 1,
                        repeat: i == 1,
                        ..Default::default()
                    })
                    .collect();
            }
        } else if page == "hops" {
            self.editor.page = Section::Hops;
            self.editor.hops = (1..13).map(|i| format!("demo-{i}")).collect();
        } else {
            self.editor.page = Section::Advanced;
            self.editor.forwards = (0..5)
                .map(|idx| {
                    Forward::from(tunnel::TunnelDraft {
                        kind: if idx == 0 {
                            "dynamic".into()
                        } else {
                            "local".into()
                        },
                        name: format!("{} {}", t("示例", "Example"), idx + 1),
                        bind_port: (1080 + idx).to_string(),
                        ..tunnel::blank_draft()
                    })
                })
                .collect();
        }
    }

    pub(super) fn open_connection_editor(&mut self) {
        let page = self.sidebar_protocol();
        if page == ProtocolPage::Forward {
            self.open_forward_editor();
            return;
        }
        let mut item = Session::new_empty();
        (item.kind, item.port) = match page {
            ProtocolPage::Telnet => (SessionKind::Telnet, 23),
            ProtocolPage::Rdp => (SessionKind::Rdp, 3389),
            ProtocolPage::Vnc => (SessionKind::Vnc, 5900),
            _ => (SessionKind::Ssh, 22),
        };
        if item.kind != SessionKind::Ssh {
            item.user.clear();
        }
        if self.workspace == Workspace::Terminal {
            let store = self.store.borrow();
            if let Some(session) = self
                .selected
                .as_deref()
                .and_then(|id| store.get(self.panes.source(id)))
            {
                item.group.clone_from(&session.group);
            }
        } else if let BrowseScope::Group(name) = &self.browse_scope {
            if !crate::config::is_reserved_session_group(name) {
                item.group = name.clone();
            }
        }
        self.editor = Editor::from_session(&item, &self.store.borrow(), false);
    }

    pub(super) fn new_in_terminal_folder(&mut self, name: String) {
        self.open_connection_editor();
        self.editor.group = name;
    }

    /// The user must still review the form before saving or testing it.
    pub(super) fn prefill_destination(&mut self, host: &str, user: &str, port: u16) {
        if self.editor.open && self.editor.id.is_none() {
            self.editor.host.replace_text(host);
            self.editor.port.replace_text(&port.to_string());
            self.editor.username.replace_text(user);
            self.editor.name.replace_text(host);
        }
    }

    pub(super) fn edit_connection(&mut self, id: String) {
        let Some(item) = self.store.borrow().get(&id).cloned() else {
            return;
        };
        if matches!(item.kind, SessionKind::Serial | SessionKind::Local) {
            self.manager.show_notice(t(
                "本地终端与串口使用独立的配置类型。",
                "Local terminals and serial ports have separate settings.",
            ));
            return;
        }
        self.editor = Editor::from_session(&item, &self.store.borrow(), true);
    }

    fn close_editor(&mut self) {
        self.editor = Editor::default();
    }

    fn save_connection(&mut self, tx: &mut Tx) {
        if self.editor.probe.is_some() {
            return;
        }
        let draft = self.editor.compose(&self.store.borrow());
        let session = match draft {
            Ok(session) => session,
            Err(error) => {
                self.editor.message = Some((false, error));
                return;
            }
        };
        let id = session.id.clone();
        let tunnel_focus = self.focused_tunnel();
        if self.store.borrow_mut().upsert_and_save(session).is_err() {
            self.editor.message = Some((
                false,
                t(
                    "无法保存更改，请检查配置目录是否可写。",
                    "Could not save changes. Check that the configuration folder is writable.",
                )
                .into(),
            ));
            return;
        }
        let new = self.editor.id.is_none();
        self.close_editor();
        self.refresh();
        if self.workspace == Workspace::Terminal {
            return;
        }
        if self.protocol_page == ProtocolPage::Forward {
            self.reveal_tunnel_owner(&id, tunnel_focus, tx);
            return;
        }
        if new && !matches!(self.browse_scope, BrowseScope::Group(_)) {
            self.set_scope(BrowseScope::All);
        }
        self.reveal_saved_connection(id, tx);
    }
}
