//! Rune desktop shell for the rewrite branch.
//!
//! The shell owns presentation state and delegates persistence to the existing
//! config store. SSH, SFTP, tunnel, CLI and MCP implementations stay below this
//! layer so the Rune migration cannot silently create a GUI-only capability.

#![cfg(feature = "rune-ui")]

mod chrome;
mod editor;
mod files;
mod icons;
mod manager;
mod monitor;
mod prompts;
mod quick;
mod terminal_grid;
mod theme;
#[cfg(feature = "remote-desktop")]
mod viewer;
mod workspace;

#[cfg(test)]
mod ssh_e2e;
#[cfg(test)]
mod visual;
use manager::{BrowseScope, Manager};
use theme::workbench_kit;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context as _, Result};
use rune::{
    col, el, row, text, App, AppHandle, AppSpec, Color, Cx, DragPayload, El, Ime, Key, KeyEvent,
    PayloadHoverPhase, Phase, TextEdit, Tx,
};
use rune_kit::shell::{TabItem, TabItemStatus, TabOrientation, TabOverflow};
use rune_kit::{Button, ButtonVariant, Kit, Progress, TabStrip, TableState, TextInput};
#[cfg(test)]
use rune_kit::{SidebarRow, SidebarSection};

use crate::config::{ConfigStore, Secret, Session, SessionKind};
use crate::i18n::{is_en, t};
#[cfg(feature = "remote-desktop")]
use crate::remote_desktop::RemoteDesktopSession;
use crate::session::protocol::{
    CredentialResponder, HostKeyResponder, MfaResponder, RemoteEntry, RuntimeTunnelInfo,
    SessionEvent, SessionHandle,
};
use crate::sftp::browser_state::SftpBrowserState;
use crate::sftp::{spawn_sftp, DownloadConflict, SftpCommand, SftpHandle};
use crate::terminal::{BuiltScreen, TermBuffer};

const RUNE_WINDOW_SIZE: (f32, f32) = (1600.0, 900.0);
use terminal_grid::Metrics as TerminalMetrics;

/// The protocol workbench shown by Xterminal. The manager changes protocol
/// context before it changes the connection list, so each page keeps its own
/// search, grouping and empty state in one predictable shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum ProtocolPage {
    Ssh,
    Rdp,
    Telnet,
    Forward,
    Vnc,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Workspace {
    Manager,
    Terminal,
}

impl ProtocolPage {
    fn label(self) -> &'static str {
        match self {
            Self::Ssh => "SSH",
            Self::Rdp => "RDP",
            Self::Telnet => "Telnet",
            Self::Forward => t("隧道", "Tunnels"),
            Self::Vnc => "VNC",
        }
    }

    fn empty_title(self) -> &'static str {
        match self {
            Self::Ssh => t("暂无 SSH 连接", "No SSH connections"),
            Self::Rdp => t("暂无RDP连接", "No RDP connections"),
            Self::Telnet => t("暂无Telnet连接", "No Telnet connections"),
            Self::Forward => t("暂无运行中的隧道", "No active tunnels"),
            Self::Vnc => t("暂无VNC连接", "No VNC connections"),
        }
    }

    fn new_label(self) -> &'static str {
        match self {
            Self::Ssh => t("新建SSH连接", "New SSH connection"),
            Self::Rdp => t("新建RDP连接", "New RDP connection"),
            Self::Telnet => t("新建Telnet连接", "New Telnet connection"),
            Self::Forward => t("新建隧道", "New tunnel"),
            Self::Vnc => t("新建VNC连接", "New VNC connection"),
        }
    }
}

/// A payload produced by a long press and drag on a saved session row.
///
/// Rune's payload drag starts after the platform's drag threshold. On touch-like
/// input the same handler is armed by a long press, which gives the group switch
/// the interaction requested by the desktop design without a second gesture path.
#[derive(Clone, Debug, PartialEq, Eq)]
struct SessionDrag {
    id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SessionItem {
    id: String,
    name: String,
    detail: String,
    address: String,
    login: String,
    note: String,
    display_mode: &'static str,
    kind: SessionKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct GroupItem {
    name: String,
    sessions: Vec<SessionItem>,
}

#[derive(Default)]
struct SftpTabState {
    ui: files::FilesUi,
    browser: SftpBrowserState,
    entries: Vec<RemoteEntry>,
    path: String,
    status: String,
    transfers: HashMap<String, SftpTransferView>,
}

#[derive(Clone, Default)]
struct SftpTransferView {
    name: String,
    is_upload: bool,
    transferred: u64,
    total: u64,
    state: u8,
    msg: String,
}

#[derive(Default)]
struct SessionAuxState {
    generation: uuid::Uuid,
    monitor: monitor::MonitorData,
    round_trip_ms: Option<u64>,
    tunnels: Vec<RuntimeTunnelInfo>,
    connected: bool,
    tunnels_ready: bool,
    system: Option<String>,
    cores: Option<u32>,
    storage: Option<u64>,
    resource_cpu: Option<f32>,
    resource_memory: Option<(u64, u64)>,
    resource_user: String,
}

struct State {
    store: Rc<RefCell<ConfigStore>>,
    runtime: Arc<tokio::runtime::Runtime>,
    app_handle: Option<AppHandle<State>>,
    handles: HashMap<String, SessionHandle>,
    #[cfg(feature = "remote-desktop")]
    desktop_handles: HashMap<String, Box<dyn RemoteDesktopSession>>,
    #[cfg(feature = "remote-desktop")]
    desktop_login: Option<viewer::Login>,
    #[cfg(feature = "remote-desktop")]
    desktops: HashMap<String, viewer::Desktop>,
    groups: Vec<GroupItem>,
    manager: Manager,
    quick: quick::Commands,
    protocol_page: ProtocolPage,
    workspace: Workspace,
    browse_scope: BrowseScope,
    layout: workspace::Layout,
    connection_table: TableState,
    selected: Option<String>,
    open_tabs: Vec<String>,
    drag_over_group: Option<String>,
    nav_hint: Option<(&'static str, &'static str)>,
    status: String,
    terminal_outputs: HashMap<String, String>,
    terminal_sizes: HashMap<String, (u16, u16)>,
    grid_cache: RefCell<terminal_grid::GridCache>,
    command_edit: TextEdit,
    terminal_find_edit: TextEdit,
    session_search: TextEdit,
    editor: editor::Editor,
    term_buffers: HashMap<String, Arc<Mutex<TermBuffer>>>,
    terminal_screens: HashMap<String, BuiltScreen>,
    sftp_pending: HashMap<String, (Session, Vec<Session>)>,
    sftp_handles: HashMap<String, SftpHandle>,
    sftp_views: HashMap<String, SftpTabState>,
    session_aux: HashMap<String, SessionAuxState>,
    update_status: String,
    update_offer: Option<Box<crate::updates::Update>>,
    update_progress: Option<f32>,
    restart_ready: bool,
    prompts: std::collections::VecDeque<prompts::Prompt>,
    ime_preedit: String,
}

thread_local! {
    static INITIAL_STATE: RefCell<Option<(Rc<RefCell<ConfigStore>>, Arc<tokio::runtime::Runtime>)>> = const { RefCell::new(None) };
}

fn initial_state() -> State {
    INITIAL_STATE.with(|slot| {
        let (store, runtime) = slot
            .borrow_mut()
            .take()
            .expect("Rune state initializer was called without a prepared runtime");
        State::new(store, runtime)
    })
}

impl State {
    fn new(store: Rc<RefCell<ConfigStore>>, runtime: Arc<tokio::runtime::Runtime>) -> Self {
        let mut state = Self {
            store,
            runtime,
            app_handle: None,
            handles: HashMap::new(),
            #[cfg(feature = "remote-desktop")]
            desktop_handles: HashMap::new(),
            #[cfg(feature = "remote-desktop")]
            desktop_login: None,
            #[cfg(feature = "remote-desktop")]
            desktops: HashMap::new(),
            groups: Vec::new(),
            manager: Manager::default(),
            quick: quick::Commands::default(),
            protocol_page: ProtocolPage::Ssh,
            workspace: Workspace::Manager,
            browse_scope: BrowseScope::All,
            layout: workspace::Layout::default(),
            connection_table: TableState::new().key("connection-table").multi_select(true),
            selected: None,
            open_tabs: Vec::new(),
            drag_over_group: None,
            nav_hint: None,
            status: "Rune shell ready".to_string(),
            terminal_outputs: HashMap::new(),
            terminal_sizes: HashMap::new(),
            grid_cache: Default::default(),
            command_edit: TextEdit::default(),
            terminal_find_edit: TextEdit::default(),
            session_search: TextEdit::default(),
            editor: editor::Editor::default(),
            term_buffers: HashMap::new(),
            terminal_screens: HashMap::new(),
            sftp_pending: HashMap::new(),
            sftp_handles: HashMap::new(),
            sftp_views: HashMap::new(),
            session_aux: HashMap::new(),
            update_status: "更新检查未开始".to_string(),
            update_offer: None,
            update_progress: None,
            restart_ready: false,
            prompts: std::collections::VecDeque::new(),
            ime_preedit: String::new(),
        };
        state.refresh();
        state.load_manager_display();
        if !manager::recent_items(&state).is_empty() {
            state.browse_scope = BrowseScope::Recent;
        }
        state
    }

    fn refresh(&mut self) {
        let store = self.store.borrow();
        self.groups = grouped_sessions(&store);
        if self.selected.as_ref().is_some_and(|selected| {
            !self
                .groups
                .iter()
                .any(|group| group.sessions.iter().any(|session| &session.id == selected))
        }) {
            self.selected = None;
        }
    }

    fn select(&mut self, id: String) {
        if self.selected.as_ref() != Some(&id) {
            self.ime_preedit.clear();
        }
        self.selected = Some(id);
        self.status = t("已选择会话", "Session selected").to_string();
    }

    fn toggle_favorite(&mut self, id: String) {
        let result = self.store.borrow_mut().toggle_session_favorite(&id);
        self.status = match result {
            Ok(()) => t("收藏状态已更新", "Favorites updated").to_string(),
            Err(error) => format!("{} {error}", t("收藏保存失败", "Could not save favorites")),
        };
    }

    fn selected_session(&self) -> Option<&SessionItem> {
        let id = self.selected.as_deref()?;
        self.groups
            .iter()
            .flat_map(|group| group.sessions.iter())
            .find(|session| session.id == id)
    }

    fn active_sftp_view(&self) -> Option<&SftpTabState> {
        self.selected
            .as_deref()
            .and_then(|id| self.sftp_views.get(id))
    }

    fn active_sftp_view_mut(&mut self) -> Option<&mut SftpTabState> {
        let id = self.selected.clone()?;
        self.sftp_views.get_mut(&id)
    }

    fn active_sftp_handle(&self) -> Option<&SftpHandle> {
        self.selected
            .as_deref()
            .and_then(|id| self.sftp_handles.get(id))
    }

    fn active_aux(&self) -> Option<&SessionAuxState> {
        self.selected
            .as_deref()
            .and_then(|id| self.session_aux.get(id))
    }

    fn navigate_sftp(&mut self, path: String) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        let changed = self.sftp_views.get_mut(&id).is_some_and(|view| {
            let changed = view.browser.navigate_to(&path);
            if changed {
                view.path = view.browser.current_path().to_string();
                view.entries.clear();
                view.status = format!("{} {}", t("正在读取", "Opening"), view.path);
            }
            changed
        });
        if changed {
            if let Some(handle) = self.sftp_handles.get(&id) {
                handle.list_dir(path);
            }
        }
    }

    fn navigate_sftp_history(&mut self, forward: bool) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        let path = self.sftp_views.get_mut(&id).and_then(|view| {
            let path = if forward {
                view.browser.go_forward()
            } else {
                view.browser.go_back()
            }?;
            view.path = path.clone();
            view.entries.clear();
            view.status = format!("{} {path}", t("正在读取", "Opening"));
            Some(path)
        });
        if let Some(path) = path {
            if let Some(handle) = self.sftp_handles.get(&id) {
                handle.list_dir(path);
            }
        }
    }

    fn refresh_sftp(&mut self) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        let path = self.sftp_views.get(&id).map(|view| view.path.clone());
        if let Some(path) = path {
            if let Some(handle) = self.sftp_handles.get(&id) {
                handle.refresh_dir(path);
            }
        }
    }

    fn upload_sftp_files(&mut self, files: &[std::path::PathBuf]) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        let Some(remote_dir) = self.sftp_views.get(&id).map(|view| view.path.clone()) else {
            return;
        };
        if files.is_empty() || !self.sftp_handles.contains_key(&id) {
            return;
        }
        let mut jobs = Vec::new();
        if let Some(view) = self.sftp_views.get_mut(&id) {
            for file in files {
                jobs.push((
                    file.clone(),
                    view.browser
                        .transfer_queue_mut()
                        .enqueue_upload(file, &remote_dir),
                ));
            }
            view.status = if is_en() {
                format!("Uploads queued · {}", jobs.len())
            } else {
                format!("已加入 {} 个上传任务", jobs.len())
            };
        }
        if let Some(handle) = self.sftp_handles.get(&id) {
            for (file, _) in &jobs {
                handle.upload(file.clone(), remote_dir.clone());
            }
        }
    }

    fn resize_terminal_tab(&mut self, id: &str, width: f32, height: f32, metrics: TerminalMetrics) {
        if !self.term_buffers.contains_key(id) {
            return;
        }
        let (cols, rows) = metrics.viewport(width, height);
        if self.terminal_sizes.get(id).copied() == Some((cols, rows)) {
            return;
        }
        let rendered = self.term_buffers.get(id).and_then(|buffer| {
            let mut buffer = buffer.lock().ok()?;
            buffer.reflow(rows, cols);
            Some(buffer.render())
        });
        if let Some(rendered) = rendered {
            self.terminal_screens.insert(id.to_string(), rendered);
        }
        if let Some(handle) = self.handles.get(id) {
            handle.resize(u32::from(cols), u32::from(rows));
        }
        self.terminal_sizes.insert(id.to_string(), (cols, rows));
    }

    fn send_terminal_mouse(&self, id: &str, button: u8, release: bool, col: i32, row: i32) -> bool {
        let Some(screen) = self.terminal_screens.get(id) else {
            return false;
        };
        if !screen.mouse_tracked {
            return false;
        }
        let Some(handle) = self.handles.get(id) else {
            return false;
        };
        let (cols, rows) = self.terminal_sizes.get(id).copied().unwrap_or((120, 40));
        handle.send_raw(crate::terminal::encode_mouse_event(
            button,
            release,
            col,
            row,
            cols,
            rows,
            screen.mouse_encoding,
        ));
        true
    }

    fn connect_selected(&mut self) {
        let Some(session_id) = self.selected.clone() else {
            self.status = t("请先选择会话", "Select a session first").to_string();
            return;
        };
        let Some(session) = resolve_ui_session(&self.store.borrow(), &session_id) else {
            self.status = t(
                "找不到选中的会话",
                "The selected session is no longer saved",
            )
            .to_string();
            return;
        };
        self.layout.disconnected.remove(&session_id);
        let _ = self.store.borrow_mut().mark_session_recent(&session_id);

        // Clicking an already opened connection focuses its existing tab. This
        // keeps the SSH PTY alive and matches Xterminal's default single-tab
        // behaviour for a saved connection.
        let already_open = self.handles.contains_key(&session_id) || {
            #[cfg(feature = "remote-desktop")]
            {
                self.desktop_handles.contains_key(&session_id)
            }
            #[cfg(not(feature = "remote-desktop"))]
            {
                false
            }
        };
        if already_open {
            if !self.open_tabs.iter().any(|id| id == &session_id) {
                self.open_tabs.push(session_id.clone());
            }
            self.selected = Some(session_id);
            self.workspace = Workspace::Terminal;
            self.status = t("已切换到已打开的会话", "Switched to open session").to_string();
            return;
        }

        if matches!(session.kind, SessionKind::Vnc | SessionKind::Rdp)
            && (!session.proxy.trim().is_empty()
                || !session.jump_session_id.trim().is_empty()
                || !session.jump_session_ids.is_empty())
        {
            self.status = t(
                "当前远程桌面尚不支持此代理或跳板路由，已阻止直连。",
                "This desktop cannot use that proxy or jump route. Direct connection blocked.",
            )
            .into();
            return;
        }
        if matches!(session.kind, SessionKind::Vnc | SessionKind::Rdp) {
            #[cfg(feature = "remote-desktop")]
            self.start_desktop(session);
            #[cfg(not(feature = "remote-desktop"))]
            {
                self.status = t(
                    "当前构建未启用远程桌面支持",
                    "Remote desktop support is unavailable in this build",
                )
                .to_string();
            }
            return;
        }

        let jump = match self.store.borrow().resolve_jump_chain(&session) {
            Ok(jump) => jump,
            Err(error) => {
                self.status = format!("{} {error}", t("跳板路由无效", "Invalid jump route"));
                return;
            }
        };
        let tab_id = session_id.clone();
        let session_kind = session.kind;
        let line_drawing = session.vt100_drawing;
        let sftp_session = (session.clone(), jump.clone());
        let (handle, mut events) = match session.kind {
            SessionKind::Ssh => crate::ssh::spawn_session(
                self.runtime.handle(),
                tab_id.clone(),
                session,
                jump,
                120,
                40,
            ),
            SessionKind::Local => crate::terminal::local::spawn_local_session(
                self.runtime.handle(),
                tab_id.clone(),
                session,
                120,
                40,
            ),
            SessionKind::Telnet => crate::terminal::telnet::spawn_telnet_session(
                self.runtime.handle(),
                tab_id.clone(),
                session,
                120,
                40,
            ),
            SessionKind::Serial => crate::terminal::serial::spawn_serial_session(
                self.runtime.handle(),
                tab_id.clone(),
                session,
            ),
            SessionKind::Rdp | SessionKind::Vnc => {
                unreachable!("remote desktop sessions handled above")
            }
        };
        handle.set_resource_monitoring(true);
        self.handles.insert(tab_id.clone(), handle);
        if !self.open_tabs.iter().any(|id| id == &tab_id) {
            self.open_tabs.push(tab_id.clone());
        }
        self.terminal_outputs.insert(tab_id.clone(), String::new());
        self.terminal_sizes.insert(tab_id.clone(), (120, 40));
        let mut buffer = terminal_grid::new_buffer(&self.store.borrow(), 40, 120);
        buffer.vt100_drawing = line_drawing;
        self.term_buffers
            .insert(tab_id.clone(), Arc::new(Mutex::new(buffer)));
        self.terminal_screens.remove(&tab_id);
        if session_kind == SessionKind::Ssh {
            self.sftp_pending.insert(tab_id.clone(), sftp_session);
            self.sftp_views
                .insert(tab_id.clone(), SftpTabState::default());
        }
        self.cancel_prompts_for(&tab_id);
        let generation = uuid::Uuid::new_v4();
        self.session_aux.insert(
            tab_id.clone(),
            SessionAuxState {
                generation,
                ..Default::default()
            },
        );
        self.status = t("正在连接", "Connecting").into();
        self.workspace = Workspace::Terminal;

        let app = self.app_handle.clone();
        self.runtime.spawn(async move {
            while let Some(event) = events.recv().await {
                let Some(app) = app.clone() else { break };
                let event_tab = tab_id.clone();
                app.update(move |state, tx| {
                    state.apply_session_event(&event_tab, generation, event);
                    tx.instant();
                });
            }
        });
    }

    fn submit_command(&mut self) {
        let command = self.command_edit.text.trim().to_string();
        if command.is_empty() {
            return;
        }
        let Some(session_id) = self.selected.clone() else {
            self.status = t("请先选择会话", "Select a session first").to_string();
            return;
        };
        let Some(handle) = self.handles.get(&session_id) else {
            self.status = t("请先连接所选会话", "Connect the selected session first").to_string();
            return;
        };
        handle.send_raw(format!("{command}\r").into_bytes());
        self.command_edit.replace_text("");
        self.status = t("已发送输入", "Input sent").to_owned();
    }

    fn find_terminal(&mut self) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        let query = self.terminal_find_edit.text.trim().to_string();
        let Some(buffer) = self.term_buffers.get(&id) else {
            return;
        };
        let Ok(mut buffer) = buffer.lock() else {
            return;
        };
        buffer.set_find_query(&query);
        let found = buffer.scroll_to_first_find_match(&query);
        self.terminal_screens.insert(id, buffer.render());
        self.status = if query.is_empty() {
            t("已清除终端查找", "Search cleared").to_string()
        } else if found {
            t("已定位终端查找结果", "Match found").to_owned()
        } else {
            t("未找到匹配项", "No matches").to_owned()
        };
    }

    /// Send raw terminal input from the focused Rune surface. The command bar is
    /// still available as a convenience, but it is no longer the terminal's only
    /// input path.
    fn send_terminal_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        let Some(session_id) = self.selected.clone() else {
            return false;
        };
        if (event.mods.ctrl || event.mods.cmd)
            && matches!(&event.key, Key::Text(value) if value.eq_ignore_ascii_case("v"))
        {
            let Some(generation) = self.session_aux.get(&session_id).map(|s| s.generation) else {
                return true;
            };
            tx.read_clipboard(move |state: &mut State, content, _| {
                if state.selected.as_deref() != Some(session_id.as_str())
                    || !state.handles.contains_key(&session_id)
                    || !state
                        .session_aux
                        .get(&session_id)
                        .is_some_and(|s| s.generation == generation)
                {
                    return;
                }
                let text = content.text().to_string();
                if text.is_empty() {
                    state.status =
                        t("剪贴板没有可粘贴的文本", "No text on the clipboard").to_string();
                } else if crate::terminal::paste_needs_review(&text, true) {
                    state.enqueue_paste(&session_id, text);
                    state.status = t(
                        "多行或大段粘贴需要确认",
                        "Review multiline or long text before pasting",
                    )
                    .to_string();
                } else {
                    state.send_paste_text(&session_id, text);
                }
            });
            return true;
        }
        let Some(handle) = self.handles.get(&session_id) else {
            return false;
        };
        let key = match &event.key {
            Key::Text(value) => value.clone(),
            Key::Command(value) => value.to_string(),
            Key::Enter => "\n".to_string(),
            Key::Tab => "\t".to_string(),
            Key::Backspace => "\u{0008}".to_string(),
            Key::Escape => "\u{001b}".to_string(),
            Key::Delete => "\u{F728}".to_string(),
            Key::Insert => "\u{F727}".to_string(),
            Key::Home => "\u{F729}".to_string(),
            Key::End => "\u{F72B}".to_string(),
            Key::PageUp => "\u{F72C}".to_string(),
            Key::PageDown => "\u{F72D}".to_string(),
            Key::Up => "\u{F700}".to_string(),
            Key::Down => "\u{F701}".to_string(),
            Key::Left => "\u{F702}".to_string(),
            Key::Right => "\u{F703}".to_string(),
            Key::Function(number) if (1..=12).contains(number) => {
                char::from_u32(0xF703 + u32::from(*number))
                    .unwrap()
                    .to_string()
            }
            _ => return false,
        };
        let bytes = crate::terminal::key_to_pty_bytes_with_shift(
            &key,
            event.mods.ctrl || event.mods.cmd,
            event.mods.alt,
            event.mods.shift,
            self.term_buffers
                .get(&session_id)
                .and_then(|b| b.lock().ok())
                .is_some_and(|b| b.parser.screen().application_cursor()),
        );
        if bytes.is_empty() {
            return false;
        }
        handle.send_raw(bytes);
        true
    }

    fn send_paste_text(&mut self, id: &str, text: String) {
        let Some(handle) = self.handles.get(id) else {
            self.status = t("连接尚未就绪，无法粘贴", "Connect before pasting").to_string();
            return;
        };
        let bracketed = self
            .terminal_screens
            .get(id)
            .is_some_and(|screen| screen.bracketed_paste);
        handle.send_raw(crate::terminal::encode_pasted_text(&text, bracketed));
        self.status = format!(
            "{} {}",
            t("已粘贴字符数", "Characters pasted"),
            text.chars().count()
        );
    }

    fn handle_ime(&mut self, event: &Ime) -> bool {
        #[cfg(feature = "remote-desktop")]
        if self.desktop_login.is_some() {
            return false;
        }
        if self.workspace != Workspace::Terminal
            || !self.layout.terminal_focus
            || self.editor.open
            || !self.prompts.is_empty()
            || self.search_open()
        {
            return false;
        }
        let Some(id) = self.selected.clone() else {
            return false;
        };
        #[cfg(feature = "remote-desktop")]
        if self.desktops.contains_key(&id) {
            if let Ime::Commit(text) = event {
                self.desktop_text(text);
            }
            return true;
        }
        let Some(handle) = self.handles.get(&id) else {
            return false;
        };
        match event {
            Ime::Preedit(text, ..) => {
                self.ime_preedit = text.clone();
                self.status = if text.is_empty() {
                    t("输入法组合已清除", "Composition cleared").to_string()
                } else {
                    t("输入法组合中", "Composing").to_string()
                };
            }
            Ime::Commit(text) => {
                self.ime_preedit.clear();
                if !text.is_empty() {
                    handle.send_raw(text.as_bytes().to_vec());
                }
            }
            Ime::Disabled => self.ime_preedit.clear(),
            Ime::Enabled | Ime::Select(_) => {}
        }
        true
    }

    fn check_updates(&mut self) {
        if self.update_status == "正在检查更新" || self.update_status == "正在下载更新"
        {
            return;
        }
        self.update_offer = None;
        self.update_progress = None;
        self.restart_ready = false;
        self.update_status = "正在检查更新".to_string();
        let Some(app) = self.app_handle.clone() else {
            return;
        };
        self.runtime.spawn_blocking(move || {
            let result = crate::updates::check();
            app.update(move |state, tx| {
                match result {
                    Ok(crate::updates::Check::Available(offer)) => {
                        state.update_status = format!("发现新版 {}", offer.version);
                        state.update_offer = Some(offer);
                        state.update_progress = None;
                    }
                    Ok(crate::updates::Check::Current) => {
                        state.update_status = "当前已经是最新版本".to_string();
                        state.update_progress = None;
                    }
                    Ok(crate::updates::Check::Unavailable) => {
                        state.update_status = "当前版本没有可用更新渠道".to_string();
                        state.update_progress = None;
                    }
                    Err(error) => {
                        tracing::warn!("Rune update check failed: {error:#}");
                        state.update_status = "更新检查失败".to_string();
                        state.update_progress = None;
                    }
                }
                tx.instant();
            });
        });
    }

    fn download_update(&mut self) {
        let Some(offer) = self.update_offer.clone() else {
            return;
        };
        if self.update_status == "正在下载更新" {
            return;
        }
        self.update_status = "正在下载更新".to_string();
        self.update_progress = Some(0.0);
        let Some(app) = self.app_handle.clone() else {
            return;
        };
        let progress_app = app.clone();
        self.runtime.spawn_blocking(move || {
            let result = offer.download_with_progress(None, move |done, total| {
                if total == 0 {
                    return;
                }
                let progress = (done as f32 / total as f32).clamp(0.0, 1.0);
                progress_app.update_if(move |state, tx| {
                    state.update_progress = Some(progress);
                    tx.instant();
                    true
                });
            });
            app.update(move |state, tx| {
                match result {
                    Ok(crate::updates::Download::Saved(path)) => {
                        state.update_status = format!("更新包已校验并保存到 {}", path.display());
                        state.update_offer = None;
                        state.update_progress = None;
                    }
                    #[cfg(windows)]
                    Ok(crate::updates::Download::InstallerStarted) => {
                        state.update_status = "安装程序已启动".to_string();
                        state.update_offer = None;
                        state.update_progress = None;
                    }
                    #[cfg(windows)]
                    Ok(crate::updates::Download::RestartToApply) => {
                        state.update_status = "更新已就绪，请重启 XenTerm".to_string();
                        state.update_offer = None;
                        state.update_progress = None;
                        state.restart_ready = true;
                    }
                    Err(error) => {
                        tracing::warn!("Rune update download failed: {error:#}");
                        state.update_status = "更新下载失败".to_string();
                        state.update_progress = None;
                    }
                }
                tx.instant();
            });
        });
    }

    fn apply_session_event(&mut self, tab_id: &str, generation: uuid::Uuid, event: SessionEvent) {
        // A reconnect can reuse a tab id before the previous workers have drained.
        if !self
            .session_aux
            .get(tab_id)
            .is_some_and(|s| s.generation == generation)
        {
            return;
        }
        if matches!(&event, SessionEvent::ResourceStats { .. }) {
            self.session_aux
                .entry(tab_id.to_string())
                .or_default()
                .monitor
                .observe(&event);
        }
        match event {
            SessionEvent::Status(status) => self.status = status,
            SessionEvent::RoundTrip(ms) => {
                if let Some(aux) = self.session_aux.get_mut(tab_id) {
                    aux.round_trip_ms = Some(ms);
                }
            }
            SessionEvent::Connected => {
                if let Some(aux) = self.session_aux.get_mut(tab_id) {
                    aux.connected = true;
                }
                self.status = t("已连接", "Connected").to_string();
                self.start_sftp_if_ready(tab_id);
            }
            SessionEvent::Output(chunk) => {
                let reply = self
                    .term_buffers
                    .get(tab_id)
                    .and_then(|buffer| {
                        let mut buffer = buffer.lock().ok()?;
                        let reply = buffer.ingest(chunk.as_bytes());
                        self.terminal_screens
                            .insert(tab_id.to_string(), buffer.render());
                        Some(reply)
                    })
                    .unwrap_or_default();
                if !reply.is_empty() {
                    if let Some(handle) = self.handles.get(tab_id) {
                        handle.send_raw(reply);
                    }
                }
                let output = self.terminal_outputs.entry(tab_id.to_string()).or_default();
                output.push_str(&strip_terminal_controls(&chunk));
                const MAX_RUNE_OUTPUT: usize = 256 * 1024;
                if output.len() > MAX_RUNE_OUTPUT {
                    let keep_from = output.len() - MAX_RUNE_OUTPUT;
                    let boundary = output[keep_from..]
                        .char_indices()
                        .next()
                        .map(|(offset, _)| keep_from + offset)
                        .unwrap_or(keep_from);
                    output.drain(..boundary);
                }
            }
            SessionEvent::Closed(reason) => {
                if let Some(aux) = self.session_aux.get_mut(tab_id) {
                    aux.connected = false;
                }
                self.handles.remove(tab_id);
                self.layout
                    .disconnected
                    .insert(tab_id.to_string(), reason.clone());
                self.status = format!("{} {reason}", t("连接已断开", "Disconnected"));
                self.cancel_prompts_for(tab_id);
                self.sftp_pending.remove(tab_id);
                if let Some(handle) = self.sftp_handles.remove(tab_id) {
                    handle.close();
                }
                if let Some(aux) = self.session_aux.get_mut(tab_id) {
                    aux.generation = uuid::Uuid::nil();
                    aux.tunnels.clear();
                    aux.tunnels_ready = false;
                }
            }
            SessionEvent::HostKeyPrompt { .. }
            | SessionEvent::CredentialPrompt { .. }
            | SessionEvent::MfaPrompt { .. } => self.enqueue_login(tab_id, event),
            SessionEvent::SftpEntries { path, entries } => {
                let view = self.sftp_views.entry(tab_id.to_string()).or_default();
                view.prepare_listing(&path);
                if view.browser.set_entries(&path, entries.clone()) {
                    view.path = view.browser.current_path().to_string();
                    view.entries = entries;
                    view.status.clear();
                }
            }
            SessionEvent::SftpStatus(status) => {
                self.sftp_views
                    .entry(tab_id.to_string())
                    .or_default()
                    .status = status;
            }
            SessionEvent::SftpError(error) => {
                self.sftp_views
                    .entry(tab_id.to_string())
                    .or_default()
                    .status = error;
            }
            SessionEvent::SftpFileText {
                path,
                name,
                content,
                error,
                edit,
            } => {
                if let Some(view) = self.sftp_views.get_mut(tab_id) {
                    view.receive_file(path, name, content, error, edit);
                }
            }
            SessionEvent::SftpTransfer {
                id,
                name,
                is_upload,
                transferred,
                total,
                state,
                msg,
            } => {
                self.sftp_views
                    .entry(tab_id.to_string())
                    .or_default()
                    .transfers
                    .insert(
                        id,
                        SftpTransferView {
                            name,
                            is_upload,
                            transferred,
                            total,
                            state,
                            msg,
                        },
                    );
            }
            SessionEvent::TunnelUpdate(tunnels) => {
                let aux = self.session_aux.entry(tab_id.to_string()).or_default();
                aux.tunnels = tunnels;
                aux.tunnels_ready = true;
            }
            SessionEvent::ResourceStats {
                cpu_sampled,
                cpu_percent,
                mem_used_kib,
                mem_total_kib,
                current_user,
                sys,
                local_storage,
                ..
            } => {
                let aux = self.session_aux.entry(tab_id.to_string()).or_default();
                if let Some(sys) = sys {
                    aux.system = sys
                        .overview
                        .iter()
                        .find(|(label, _)| {
                            matches!(label.as_str(), "操作系统" | "Operating system")
                        })
                        .map(|(_, name)| name.trim().to_owned())
                        .filter(|name| !name.is_empty() && name != "-");
                    aux.cores = sys
                        .cpu_info
                        .iter()
                        .find(|(label, _)| matches!(label.as_str(), "核心数" | "Cores"))
                        .and_then(|(_, n)| n.trim().parse().ok());
                }
                if let Some((_, total)) = local_storage {
                    aux.storage = Some(total);
                }
                if cpu_sampled {
                    aux.resource_cpu = Some(cpu_percent);
                }
                aux.resource_memory = Some((mem_used_kib, mem_total_kib));
                aux.resource_user = current_user;
            }
            _ => {}
        }
    }

    fn start_sftp_if_ready(&mut self, tab_id: &str) {
        let Some(generation) = self.session_aux.get(tab_id).map(|aux| aux.generation) else {
            return;
        };
        let Some((session, jump)) = self.sftp_pending.remove(tab_id) else {
            return;
        };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<SessionEvent>();
        self.sftp_handles.insert(
            tab_id.to_string(),
            spawn_sftp(self.runtime.handle(), session, jump, tx),
        );
        let app = self.app_handle.clone();
        let tab_id = tab_id.to_string();
        self.runtime.spawn(async move {
            while let Some(event) = rx.recv().await {
                let Some(app) = app.clone() else { break };
                let event_tab = tab_id.clone();
                app.update(move |state, tx| {
                    state.apply_session_event(&event_tab, generation, event);
                    tx.instant();
                });
            }
        });
    }

    fn restart_after_update(&mut self) {
        if !self.restart_ready {
            return;
        }
        for handle in self.handles.values() {
            handle.close();
        }
        for handle in self.sftp_handles.values() {
            let _ = handle.commands.send(SftpCommand::Close);
        }
        self.sftp_handles.clear();
        #[cfg(windows)]
        match crate::updates::restart_managed_runtime() {
            Ok(()) => std::process::exit(0),
            Err(error) => self.update_status = format!("无法自动重启: {error}"),
        }
        #[cfg(not(windows))]
        {
            self.update_status = "当前平台不支持一键重启".to_string();
        }
    }

    fn close_tab(&mut self, id: String) {
        self.cancel_prompts_for(&id);
        if let Some(handle) = self.handles.remove(&id) {
            handle.close();
        }
        if let Some(handle) = self.sftp_handles.remove(&id) {
            handle.close();
        }
        self.sftp_pending.remove(&id);
        self.sftp_views.remove(&id);
        self.session_aux.remove(&id);
        #[cfg(feature = "remote-desktop")]
        if let Some(handle) = self.desktop_handles.remove(&id) {
            let _ = handle.close();
        }
        self.layout.disconnected.remove(&id);
        self.open_tabs.retain(|tab| tab != &id);
        self.term_buffers.remove(&id);
        self.terminal_screens.remove(&id);
        self.grid_cache = Default::default();
        self.terminal_outputs.remove(&id);
        self.terminal_sizes.remove(&id);
        #[cfg(feature = "remote-desktop")]
        self.desktops.remove(&id);
        if self.selected.as_deref() == Some(id.as_str()) {
            self.selected = self.open_tabs.last().cloned();
        }
        if self.open_tabs.is_empty() {
            self.workspace = Workspace::Manager;
            self.layout.terminal_focus = false;
        }
        self.status = t("会话标签已关闭", "Session closed").to_string();
    }

    fn show_manager(&mut self) {
        self.workspace = Workspace::Manager;
        self.status = t("连接中心", "Connections").to_string();
    }

    fn show_terminal(&mut self) {
        if self.open_tabs.is_empty() {
            self.status = t("请先连接一个会话", "Open a session first").to_string();
            return;
        }
        if !self
            .open_tabs
            .iter()
            .any(|id| Some(id) == self.selected.as_ref())
        {
            self.selected = self.open_tabs.last().cloned();
        }
        self.workspace = Workspace::Terminal;
    }
}

fn parent_remote_path(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() || trimmed == "/" {
        return "/".to_string();
    }
    trimmed
        .rsplit_once('/')
        .map(|(parent, _)| if parent.is_empty() { "/" } else { parent })
        .unwrap_or("/")
        .to_string()
}

fn local_download_dir(store: &ConfigStore) -> String {
    if !store.download_dir().trim().is_empty() {
        return store.download_dir().to_string();
    }
    #[cfg(windows)]
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        return std::path::PathBuf::from(profile)
            .join("Downloads")
            .to_string_lossy()
            .into_owned();
    }
    std::env::current_dir()
        .unwrap_or_else(|_| std::path::PathBuf::from("."))
        .to_string_lossy()
        .into_owned()
}

/// Keep the first Rune terminal surface readable while the full cell-grid
/// renderer is being ported. The worker still receives and sends raw bytes.
/// This only removes common CSI and OSC presentation sequences from the text
/// preview, preserving line breaks, tabs and ordinary Unicode output.
fn strip_terminal_controls(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut output = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == 0x1b {
            if bytes.get(i + 1) == Some(&b'[') {
                i += 2;
                while i < bytes.len() && !(0x40..=0x7e).contains(&bytes[i]) {
                    i += 1;
                }
                i += usize::from(i < bytes.len());
                continue;
            }
            if bytes.get(i + 1) == Some(&b']') {
                i += 2;
                while i < bytes.len() {
                    if bytes[i] == 0x07 {
                        i += 1;
                        break;
                    }
                    if bytes[i] == 0x1b && bytes.get(i + 1) == Some(&b'\\') {
                        i += 2;
                        break;
                    }
                    i += 1;
                }
                continue;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        let Some(ch) = input[i..].chars().next() else {
            break;
        };
        if ch == '\n' || ch == '\r' || ch == '\t' || !ch.is_control() {
            output.push(ch);
        }
        i += ch.len_utf8();
    }
    output
}

fn render_grid(state: &State, screen: &BuiltScreen, kit: &Kit, metrics: TerminalMetrics) -> El {
    let matches = state
        .selected
        .as_ref()
        .and_then(|id| state.term_buffers.get(id))
        .and_then(|buffer| buffer.lock().ok())
        .filter(|buffer| buffer.has_find_query())
        .map(|buffer| buffer.find_matches());
    let size = state
        .selected
        .as_ref()
        .and_then(|id| state.terminal_sizes.get(id))
        .copied()
        .unwrap_or((120, screen.rows_used.max(1) as u16));
    terminal_grid::terminal_grid(
        screen,
        kit,
        matches.as_deref().unwrap_or_default(),
        terminal_grid::Viewport {
            metrics,
            size,
            focused: state.layout.terminal_focus,
            preedit: &state.ime_preedit,
            cache: &mut state.grid_cache.borrow_mut(),
        },
    )
}

fn tab_strip(state: &State, kit: &Kit, width: f32) -> El {
    if state.open_tabs.is_empty() {
        return row()
            .key("tab-strip-empty")
            .w_full()
            .h(30.0)
            .center_y()
            .child(
                text(t("没有打开的会话", "No active sessions"))
                    .font(kit.ty.text_xsmall)
                    .color(kit.c.text_faint),
            );
    }
    let tabs = state.open_tabs.iter().map(|id| {
        let label = state
            .groups
            .iter()
            .flat_map(|group| group.sessions.iter())
            .find(|session| &session.id == id)
            .map(|session| session.name.clone())
            .unwrap_or_else(|| id.clone());
        TabItem::<State>::new(id.clone(), label)
            .closable(true)
            .icon(&icons::GRIP)
            .status(
                state
                    .layout
                    .disconnected
                    .contains_key(id)
                    .then_some(TabItemStatus::Failed),
            )
    });
    TabStrip::<State>::new("session-tabs", TabOrientation::Horizontal)
        .tabs(tabs)
        .viewport_width(Some(width))
        .row_height(34.)
        .tab_radius(6.)
        .drag_state(&state.layout.drag, |s: &mut State| &mut s.layout.drag)
        .on_reorder(|s: &mut State, event, _| {
            if event.from < s.open_tabs.len()
                && event.to < s.open_tabs.len()
                && s.open_tabs[event.from] == event.id
            {
                let id = s.open_tabs.remove(event.from);
                s.open_tabs.insert(event.to, id);
            }
        })
        .active(if state.workspace == Workspace::Terminal {
            state.selected.as_deref()
        } else {
            None
        })
        .hover_none(true)
        .close_tab_stop(true)
        .fill(theme::chrome())
        .overflow(TabOverflow::ShrinkThenScroll {
            min_width: 120.0,
            max_width: 200.0,
            pinned_width: 120.0,
            fade_width: 16.0,
        })
        .scroll_x_wheel(true)
        .on_select(|state: &mut State, id, tx| {
            state.select(id.to_string());
            state.show_terminal();
            tx.focus("terminal-surface", false);
        })
        .on_close(|state: &mut State, id, _| state.close_tab(id.to_string()))
        .on_double_click(|state: &mut State, id, _| state.select(id.to_string()))
        .build(kit)
        .key("tab-strip")
        .w(width)
        .h(34.)
}

fn session_detail(session: &Session) -> String {
    match session.kind {
        SessionKind::Ssh => format!("{}@{}:{}", session.user, session.host, session.port),
        SessionKind::Telnet => format!("telnet://{}:{}", session.host, session.port),
        SessionKind::Serial => format!("{} · {} baud", session.serial_port, session.baud_rate),
        SessionKind::Local => t("本地终端", "Local terminal").to_string(),
        SessionKind::Rdp => format!("rdp://{}:{}", session.host, session.port),
        SessionKind::Vnc => format!("vnc://{}:{}", session.host, session.port),
    }
}

fn builtin_local_sessions() -> Vec<Session> {
    let mut sessions = Vec::new();
    #[cfg(windows)]
    {
        for (id, name, host) in [
            ("system:powershell", "PowerShell", "powershell"),
            ("system:cmd", "CMD", "cmd"),
        ] {
            let mut session = Session::new_empty();
            session.id = id.to_string();
            session.name = name.to_string();
            session.host = host.to_string();
            session.group = "system".to_string();
            session.kind = SessionKind::Local;
            sessions.push(session);
        }
    }
    #[cfg(not(windows))]
    {
        let mut session = Session::new_empty();
        session.id = "system:shell".to_string();
        session.name = "Shell".to_string();
        session.host = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string());
        session.group = "system".to_string();
        session.kind = SessionKind::Local;
        sessions.push(session);
    }
    sessions
}

fn resolve_ui_session(store: &ConfigStore, id: &str) -> Option<Session> {
    store.get(id).cloned().or_else(|| {
        builtin_local_sessions()
            .into_iter()
            .find(|session| session.id == id)
    })
}

fn display_group(session: &Session) -> &str {
    if session.group.trim().is_empty() || crate::config::is_reserved_session_group(&session.group) {
        "default"
    } else {
        session.group.trim()
    }
}

fn grouped_sessions(store: &ConfigStore) -> Vec<GroupItem> {
    let mut groups: Vec<GroupItem> = store
        .ordered_session_groups()
        .into_iter()
        .map(|name| GroupItem {
            name,
            sessions: Vec::new(),
        })
        .collect();

    let builtins = builtin_local_sessions();
    for session in store.sessions().iter().chain(builtins.iter()) {
        let name = if session.id.starts_with("system:") {
            "system"
        } else {
            display_group(session)
        };
        let index = groups
            .iter()
            .position(|g| g.name == name)
            .unwrap_or_else(|| {
                groups.push(GroupItem {
                    name: name.into(),
                    sessions: vec![],
                });
                groups.len() - 1
            });
        groups[index].sessions.push(SessionItem {
            id: session.id.clone(),
            name: if session.name.trim().is_empty() {
                session.host.clone()
            } else {
                session.name.clone()
            },
            detail: session_detail(session),
            login: session.user.clone(),
            note: session.note.clone(),
            display_mode: match session.remote_display.mode {
                crate::config::DisplayMode::Fit => t("适应窗口", "Fit to window"),
                crate::config::DisplayMode::Original => t("原始比例", "Original size"),
                crate::config::DisplayMode::Crop => t("裁剪", "Crop"),
            },
            address: match session.kind {
                SessionKind::Telnet | SessionKind::Rdp | SessionKind::Vnc => {
                    if session.host.contains(':') && !session.host.starts_with('[') {
                        format!("[{}]:{}", session.host, session.port)
                    } else {
                        format!("{}:{}", session.host, session.port)
                    }
                }
                SessionKind::Serial => session.serial_port.clone(),
                SessionKind::Local => t("本地终端", "Local terminal").to_string(),
                _ => session.host.clone(),
            },
            kind: session.kind,
        });
    }
    groups
}

fn terminal_surface(state: &State, kit: &Kit, metrics: TerminalMetrics) -> El {
    let active_screen = state
        .selected
        .as_deref()
        .and_then(|id| state.terminal_screens.get(id));
    let active_output = state
        .selected
        .as_deref()
        .and_then(|id| state.terminal_outputs.get(id))
        .map(String::as_str)
        .unwrap_or("");
    let terminal_content = match active_screen {
        Some(screen) => render_grid(state, screen, kit, metrics),
        None => text(active_output)
            .font(kit.ty.mono)
            .color(kit.c.text_faint),
    };
    let terminal_layout_id = state.selected.clone();
    let terminal_drag_id = state.selected.clone();
    col()
        .key("terminal-surface")
        .label(t("终端视口", "Terminal viewport"))
        .instant_changes()
        .focus_ring(1., -1., theme::boundary())
        .w_full()
        .grow(1.)
        .min_h(0.)
        .clip_soft(0.)
        .fill(kit.c.bg_deep)
        .on_focus_change(|s: &mut State, focused, _| {
            s.layout.terminal_focus = focused;
            if !focused {
                s.ime_preedit.clear();
            }
        })
        .focusable(true)
        .on_press(|_: &mut State, tx: &mut Tx| tx.focus("terminal-surface", true))
        .on_wheel(move |state: &mut State, event, _| {
            let Some(id) = state.selected.clone() else {
                return false;
            };
            let size = state.terminal_sizes.get(&id).copied().unwrap_or((120, 40));
            let (col, row) = metrics.point(event.x, event.y, size);
            let (col, row) = (i32::from(col), i32::from(row));
            if state.send_terminal_mouse(&id, if event.dy < 0.0 { 64 } else { 65 }, false, col, row)
            {
                return true;
            }
            let Some(buffer) = state.term_buffers.get(&id) else {
                return false;
            };
            let Ok(mut buffer) = buffer.lock() else {
                return false;
            };
            let moved = buffer.scroll_by_lines((-event.dy / metrics.height).clamp(-24.0, 24.0));
            if moved {
                state.terminal_screens.insert(id, buffer.render());
            }
            moved
        })
        // The surface retains keyboard focus. The measurement node changes
        // identity on tab or DPI switches so equal rectangles still reflow.
        .child(
            el().key(format!(
                "pty-measure-{}-{}-{}",
                terminal_layout_id.as_deref().unwrap_or_default(),
                metrics.width,
                metrics.height
            ))
            .pin(Some(0.), Some(0.), Some(0.), Some(0.))
            .a11y_hidden()
            .on_layout(move |state: &mut State, rect| {
                if let Some(id) = terminal_layout_id.as_deref() {
                    state.resize_terminal_tab(id, rect[2], rect[3], metrics);
                }
            }),
        )
        .on_drag(move |state: &mut State, drag, tx| {
            let Some(id) = terminal_drag_id.as_deref() else {
                return;
            };
            let (cols, rows) = state.terminal_sizes.get(id).copied().unwrap_or((120, 40));
            let (col, row) = metrics.point(drag.x, drag.y, (cols, rows));
            match drag.phase {
                Phase::Down
                    if state.send_terminal_mouse(id, 0, false, i32::from(col), i32::from(row)) =>
                {
                    return
                }
                Phase::Move
                    if state.send_terminal_mouse(id, 32, false, i32::from(col), i32::from(row)) =>
                {
                    return
                }
                Phase::Up
                    if state.send_terminal_mouse(id, 0, true, i32::from(col), i32::from(row)) =>
                {
                    return
                }
                _ => {}
            }
            let Some(buffer) = state.term_buffers.get(id) else {
                return;
            };
            let Ok(mut buffer) = buffer.lock() else {
                return;
            };
            match drag.phase {
                Phase::Down => buffer.begin_selection(row, col, false, false),
                Phase::Move => buffer.extend_selection(row, col),
                Phase::Up if !drag.cancelled() => {
                    if let Some(selected) = buffer.finish_selection() {
                        tx.copy(selected.clone());
                        state.status = format!(
                            "{} {}",
                            t("已复制字符数", "Characters copied"),
                            selected.chars().count()
                        );
                    }
                }
                Phase::Up => buffer.clear_selection(),
            }
            let rendered = buffer.render();
            drop(buffer);
            state.terminal_screens.insert(id.to_string(), rendered);
        })
        .on_key_preview(|state: &mut State, event, tx| state.send_terminal_key(event, tx))
        .child(terminal_content)
}

fn view(state: &State, cx: &mut Cx<State>) -> El {
    let kit = workbench_kit();
    let bar = chrome::titlebar(state, &kit, cx);
    let body = match state.workspace {
        Workspace::Manager => manager::workspace(state, &kit, cx.window_width()),
        Workspace::Terminal => workspace::view(
            state,
            &kit,
            cx.window_size(),
            cx.env().scale,
            cx.is_full_screen(),
        ),
    };
    let mut layers = vec![];
    prompts::overlay(state, &kit, cx.window_size(), &mut layers);
    #[cfg(feature = "remote-desktop")]
    if layers.is_empty() {
        if let Some(prompt) = &state.desktop_login {
            viewer::login_view(prompt, &kit, cx.window_size(), &mut layers);
        }
    }
    if !layers.is_empty() {
        // Only the current blocking question may own focus and input.
    } else if state.editor.open {
        editor::overlay(state, &kit, cx.window_size(), &mut layers);
    } else {
        manager::overlays(state, &kit, &mut layers, cx.window_size());
        if layers.is_empty() {
            quick::overlay(state, &kit, cx.window_size(), &mut layers);
        }
        if layers.is_empty()
            && state.workspace == Workspace::Terminal
            && state.layout.files_active()
        {
            files::overlays(state, &kit, &mut layers);
        }
    }
    let shortcuts_enabled = layers.is_empty() && !state.manager.drawer;
    if shortcuts_enabled {
        chrome::tooltip(state, &kit, &mut layers);
    }
    col()
        .key("rune-shell")
        .w_full()
        .h_full()
        .fill(kit.c.page)
        .on_key_preview(move |s: &mut State, event, tx| {
            shortcuts_enabled && s.global_keys(event, tx)
        })
        .child(bar)
        // Never cross-fade a terminal with the previous page. The PTY can
        // deliver its first output before the next animation tick.
        .child(
            col()
                .key("rune-pages")
                .instant_changes()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(body),
        )
        .children(layers)
}

pub(crate) fn run() -> Result<()> {
    let store = ConfigStore::load().context("load XenTerm sessions for the Rune shell")?;
    build_app(store)?.run();
    Ok(())
}

// Both the native executable and the offscreen SSH test use the same app,
// including the AppHandle queue, IME handler, chrome and session runtime.
fn build_app(store: ConfigStore) -> Result<App<State>> {
    crate::i18n::set_language(store.language());
    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .context("create the Rune session runtime")?,
    );
    INITIAL_STATE.with(|slot| {
        *slot.borrow_mut() = Some((Rc::new(RefCell::new(store)), runtime));
    });
    let spec = AppSpec::<State> {
        scenes: &[("default", |_| {})],
        ..AppSpec::new("XenTerm", RUNE_WINDOW_SIZE, initial_state, view)
    };
    let app = App::new(spec)
        .titlebar(chrome::frame())
        .on_ime(|state: &mut State, event, _| state.handle_ime(event));
    let handle = app.handle();
    Ok(app.init(move || {
        let mut state = initial_state();
        state.app_handle = Some(handle.clone());
        state
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    #[test]
    fn reserved_and_empty_session_groups_are_displayed_as_default() {
        let mut session = Session::new_empty();
        session.group = String::new();
        assert_eq!(display_group(&session), "default");
        session.group = "system".to_string();
        assert_eq!(display_group(&session), "default");
        session.group = "月团团".to_string();
        assert_eq!(display_group(&session), "月团团");
    }

    #[test]
    fn session_drag_payload_keeps_the_stable_session_id() {
        let payload = SessionDrag {
            id: "stable-id".to_string(),
        };
        assert_eq!(payload.id, "stable-id");
    }

    #[test]
    fn terminal_preview_removes_common_ansi_sequences_but_keeps_text() {
        let input = "\x1b[2J\x1b[HPS C:\\>\x1b]0;PowerShell\x07echo rune\r\n";
        assert_eq!(strip_terminal_controls(input), "PS C:\\>echo rune\r\n");
    }

    #[test]
    fn parent_remote_path_handles_root_and_nested_directories() {
        assert_eq!(parent_remote_path("/"), "/");
        assert_eq!(parent_remote_path("/root"), "/");
        assert_eq!(parent_remote_path("/root/projects"), "/root");
        assert_eq!(parent_remote_path("/root/projects/"), "/root");
    }

    #[derive(Default)]
    struct DragProbe {
        starts: usize,
        drops: usize,
    }

    fn drag_probe_view(_: &DragProbe, _: &mut Cx<DragProbe>) -> El {
        let kit = Kit::neutral(true);
        let source = SidebarRow::new("source")
            .subtitle("root@source:22")
            .build(&kit)
            .key("source")
            .w(180.0)
            .h(40.0)
            .drag_threshold(5.0)
            .on_drag_payload(|_: &DragProbe| {
                Some(DragPayload::new(SessionDrag {
                    id: "source".into(),
                }))
            })
            .on_payload_drag_start(|state: &mut DragProbe, _, _| state.starts += 1);
        let target = SidebarSection::new("target")
            .count(0)
            .build(&kit)
            .key("target")
            .w(180.0)
            .h(40.0)
            .accepts_payload(|_: &DragProbe, payload| payload.is::<SessionDrag>())
            .on_payload_hover(|_: &mut DragProbe, _, _| {})
            .on_payload_drop_as(|state: &mut DragProbe, _: &SessionDrag, _, _| state.drops += 1);
        row().gap(8.0).child(source).child(target)
    }

    #[test]
    fn sidebar_drag_source_reaches_a_group_drop_target() {
        let mut runtime = Runtime::new(
            DragProbe::default(),
            drag_probe_view,
            (400.0, 100.0),
            Env::new(true, 1.0),
        );
        runtime.frame(0.0);
        let (source_x, source_y) = runtime.find("source").expect("source row is mounted");
        let (target_x, target_y) = runtime.find("target").expect("target group is mounted");
        runtime.pointer_down(source_x, source_y);
        runtime.pointer_move(source_x + 20.0, source_y);
        assert!(
            runtime.is_app_dragging(),
            "source row should enter Rune payload drag"
        );
        runtime.pointer_move(target_x, target_y);
        runtime.frame(2.0 / 60.0);
        runtime.pointer_up(target_x, target_y);
        runtime.frame(1.0 / 60.0);
        assert_eq!(runtime.state.starts, 1);
        assert_eq!(runtime.state.drops, 1);
    }
}
