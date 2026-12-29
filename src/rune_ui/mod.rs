//! Rune desktop shell for the rewrite branch.
//!
//! The shell owns presentation state and delegates persistence to the existing
//! config store. SSH, SFTP, tunnel, CLI and MCP implementations stay below this
//! layer so the Rune migration cannot silently create a GUI-only capability.

#![cfg(feature = "rune-ui")]

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context as _, Result};
use rune::{Align, App, AppHandle, AppSpec, Cx, Color, DragPayload, El, Ime, Key, KeyEvent, PayloadHoverPhase, Phase, TextEdit, Tx, col, el, row, text};
use rune_kit::{Button, ButtonSkin, ButtonVariant, Cell, Kit, Progress, Sidebar, SidebarRow, SidebarSection, SortDir, TabStrip, Table, TableColumn, TableState, TableStyle, TextArea, TextInput};
use rune_kit::shell::{TabItem, TabItemStatus, TabOrientation, TabOverflow};

use crate::config::{ConfigStore, Secret, Session, SessionKind};
use crate::session::protocol::{
    CredentialResponder, HostKeyResponder, MfaResponder, RemoteEntry, RuntimeTunnelInfo,
    SessionEvent, SessionHandle,
};
use crate::sftp::{spawn_sftp, DownloadConflict, SftpCommand, SftpHandle};
use crate::sftp::browser_state::SftpBrowserState;
use crate::terminal::{BuiltScreen, TermBuffer};
#[cfg(feature = "remote-desktop")]
use crate::remote_desktop::{DesktopFrame, KeyEvent as DesktopKeyEvent, RemoteDesktopInput, RemoteDesktopOutput, RemoteDesktopSession};
#[cfg(feature = "remote-desktop")]
use crate::remote_desktop::vnc::{spawn_vnc, VncSession};

const RUNE_WINDOW_SIZE: (f32, f32) = (1600.0, 900.0);
const TERMINAL_CELL_WIDTH: f32 = 8.0;
const TERMINAL_CELL_HEIGHT: f32 = 18.0;
const TERMINAL_SURFACE_PADDING: f32 = 28.0;

/// The protocol workbench shown by Xterminal. The manager changes protocol
/// context before it changes the connection list, so each page keeps its own
/// search, grouping and empty state in one predictable shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProtocolPage {
    Ssh,
    Rdp,
    Telnet,
    Forward,
    Vnc,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BrowseScope {
    All,
    Favorites,
    Recent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AuxPanel {
    None,
    Sftp,
    Tunnels,
    Resources,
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
            Self::Forward => "隧道",
            Self::Vnc => "VNC",
        }
    }

    fn empty_title(self) -> &'static str {
        match self {
            Self::Ssh => "暂无收藏连接",
            Self::Rdp => "暂无RDP连接",
            Self::Telnet => "暂无Telnet连接",
            Self::Forward => "暂无运行中的隧道",
            Self::Vnc => "暂无VNC连接",
        }
    }

    fn new_label(self) -> &'static str {
        match self {
            Self::Ssh => "新建SSH连接",
            Self::Rdp => "新建RDP连接",
            Self::Telnet => "新建Telnet连接",
            Self::Forward => "新建隧道",
            Self::Vnc => "新建VNC连接",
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
    kind: SessionKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct GroupItem {
    name: String,
    sessions: Vec<SessionItem>,
}

#[derive(Default)]
struct SftpTabState {
    browser: SftpBrowserState,
    entries: Vec<RemoteEntry>,
    path: String,
    status: String,
    file_view: Option<(String, String, String)>,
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
    tunnels: Vec<RuntimeTunnelInfo>,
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
    vnc_handles: HashMap<String, VncSession>,
    #[cfg(feature = "remote-desktop")]
    desktop_pixels: HashMap<String, rune::Pixels>,
    groups: Vec<GroupItem>,
    collapsed_groups: HashSet<String>,
    protocol_page: ProtocolPage,
    workspace: Workspace,
    browse_scope: BrowseScope,
    aux_panel: AuxPanel,
    connection_table: TableState,
    selected: Option<String>,
    open_tabs: Vec<String>,
    drag_over_group: Option<String>,
    status: String,
    terminal_outputs: HashMap<String, String>,
    terminal_sizes: HashMap<String, (u16, u16)>,
    command_edit: TextEdit,
    terminal_find_edit: TextEdit,
    session_search: TextEdit,
    group_editor_open: bool,
    group_edit: TextEdit,
    connection_editor_open: bool,
    connection_editing_id: Option<String>,
    connection_editor_section: usize,
    connection_name_edit: TextEdit,
    connection_host_edit: TextEdit,
    connection_port_edit: TextEdit,
    connection_user_edit: TextEdit,
    connection_note_edit: TextEdit,
    connection_password_edit: TextEdit,
    term_buffers: HashMap<String, Arc<Mutex<TermBuffer>>>,
    terminal_screens: HashMap<String, BuiltScreen>,
    sftp_pending: HashMap<String, (Session, Vec<Session>)>,
    sftp_handles: HashMap<String, SftpHandle>,
    sftp_views: HashMap<String, SftpTabState>,
    sftp_search_edit: TextEdit,
    session_aux: HashMap<String, SessionAuxState>,
    update_status: String,
    update_offer: Option<Box<crate::updates::Update>>,
    update_progress: Option<f32>,
    restart_ready: bool,
    pending_host_key: Option<(String, u16, String, bool, HostKeyResponder)>,
    pending_credential: Option<(String, String, CredentialResponder)>,
    credential_user: TextEdit,
    credential_secret: TextEdit,
    pending_mfa: Option<(String, String, bool, MfaResponder)>,
    mfa_edit: TextEdit,
    pending_paste: Option<String>,
    ime_preedit: String,
    pending_sftp_delete: Option<String>,
    pending_sftp_rename: Option<String>,
    sftp_rename_edit: TextEdit,
    file_view_edit: TextEdit,
    file_view_editing: bool,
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
            vnc_handles: HashMap::new(),
            #[cfg(feature = "remote-desktop")]
            desktop_pixels: HashMap::new(),
            groups: Vec::new(),
            collapsed_groups: HashSet::new(),
            protocol_page: ProtocolPage::Ssh,
            workspace: Workspace::Manager,
            browse_scope: BrowseScope::All,
            aux_panel: AuxPanel::None,
            connection_table: TableState::new().multi_select(true),
            selected: None,
            open_tabs: Vec::new(),
            drag_over_group: None,
            status: "Rune shell ready".to_string(),
            terminal_outputs: HashMap::new(),
            terminal_sizes: HashMap::new(),
            command_edit: TextEdit::default(),
            terminal_find_edit: TextEdit::default(),
            session_search: TextEdit::default(),
            group_editor_open: false,
            group_edit: TextEdit::default(),
            connection_editor_open: false,
            connection_editing_id: None,
            connection_editor_section: 0,
            connection_name_edit: TextEdit::default(),
            connection_host_edit: TextEdit::default(),
            connection_port_edit: TextEdit::default(),
            connection_user_edit: TextEdit::default(),
            connection_note_edit: TextEdit::default(),
            connection_password_edit: TextEdit::default(),
            term_buffers: HashMap::new(),
            terminal_screens: HashMap::new(),
            sftp_pending: HashMap::new(),
            sftp_handles: HashMap::new(),
            sftp_views: HashMap::new(),
            sftp_search_edit: TextEdit::default(),
            session_aux: HashMap::new(),
            update_status: "更新检查未开始".to_string(),
            update_offer: None,
            update_progress: None,
            restart_ready: false,
            pending_host_key: None,
            pending_credential: None,
            credential_user: TextEdit::default(),
            credential_secret: TextEdit::default(),
            pending_mfa: None,
            mfa_edit: TextEdit::default(),
            pending_paste: None,
            ime_preedit: String::new(),
            pending_sftp_delete: None,
            pending_sftp_rename: None,
            sftp_rename_edit: TextEdit::default(),
            file_view_edit: TextEdit::default(),
            file_view_editing: false,
        };
        state.refresh();
        state
    }

    fn refresh(&mut self) {
        let store = self.store.borrow();
        self.groups = grouped_sessions(&store);
        if self
            .selected
            .as_ref()
            .is_some_and(|selected| !self.groups.iter().any(|group| {
                group.sessions.iter().any(|session| &session.id == selected)
            }))
        {
            self.selected = None;
        }
    }

    fn select(&mut self, id: String) {
        self.selected = Some(id);
        self.status = "Session selected".to_string();
    }

    fn toggle_favorite(&mut self, id: String) {
        let result = self.store.borrow_mut().toggle_session_favorite(&id);
        self.status = match result {
            Ok(()) => "收藏状态已更新".to_string(),
            Err(error) => format!("收藏保存失败: {error}"),
        };
    }

    fn move_session_to_group(&mut self, drag: SessionDrag, target_group: String) {
        let target = if target_group == "default" {
            String::new()
        } else {
            target_group
        };
        let mut store = self.store.borrow_mut();
        let Some(mut session) = store.get(&drag.id).cloned() else {
            self.status = "The dragged session no longer exists".to_string();
            return;
        };
        if session.group == target {
            self.status = "Session is already in this group".to_string();
            return;
        }
        session.group = target;
        match store.upsert_and_save(session) {
            Ok(()) => {
                drop(store);
                self.refresh();
                self.status = "Session moved".to_string();
            }
            Err(error) => {
                self.status = format!("Could not move session: {error}");
            }
        }
    }

    fn selected_session(&self) -> Option<&SessionItem> {
        let id = self.selected.as_deref()?;
        self.groups
            .iter()
            .flat_map(|group| group.sessions.iter())
            .find(|session| session.id == id)
    }

    fn active_sftp_view(&self) -> Option<&SftpTabState> {
        self.selected.as_deref().and_then(|id| self.sftp_views.get(id))
    }

    fn active_sftp_view_mut(&mut self) -> Option<&mut SftpTabState> {
        let id = self.selected.clone()?;
        self.sftp_views.get_mut(&id)
    }

    fn active_sftp_handle(&self) -> Option<&SftpHandle> {
        self.selected.as_deref().and_then(|id| self.sftp_handles.get(id))
    }

    fn active_aux(&self) -> Option<&SessionAuxState> {
        self.selected.as_deref().and_then(|id| self.session_aux.get(id))
    }

    fn apply_sftp_search(&mut self) {
        let query = self.sftp_search_edit.text.clone();
        if let Some(view) = self.active_sftp_view_mut() {
            view.browser.set_search_query(query);
        }
    }

    fn navigate_sftp(&mut self, path: String) {
        let Some(id) = self.selected.clone() else { return };
        let changed = self
            .sftp_views
            .get_mut(&id)
            .is_some_and(|view| {
                let changed = view.browser.navigate_to(&path);
                if changed {
                    view.path = view.browser.current_path().to_string();
                    view.entries.clear();
                    view.status = format!("正在读取 {}", view.path);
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
        let Some(id) = self.selected.clone() else { return };
        let path = self.sftp_views.get_mut(&id).and_then(|view| {
            let path = if forward {
                view.browser.go_forward()
            } else {
                view.browser.go_back()
            }?;
            view.path = path.clone();
            view.entries.clear();
            view.status = format!("正在读取 {path}");
            Some(path)
        });
        if let Some(path) = path {
            if let Some(handle) = self.sftp_handles.get(&id) {
                handle.list_dir(path);
            }
        }
    }

    fn refresh_sftp(&mut self) {
        let Some(id) = self.selected.clone() else { return };
        let path = self.sftp_views.get(&id).map(|view| view.path.clone());
        if let Some(path) = path {
            if let Some(handle) = self.sftp_handles.get(&id) {
                handle.refresh_dir(path);
            }
        }
    }

    fn upload_sftp_files(&mut self, files: &[std::path::PathBuf]) {
        let Some(id) = self.selected.clone() else { return };
        let Some(remote_dir) = self.sftp_views.get(&id).map(|view| view.path.clone()) else { return };
        if files.is_empty() || !self.sftp_handles.contains_key(&id) {
            return;
        }
        let mut jobs = Vec::new();
        if let Some(view) = self.sftp_views.get_mut(&id) {
            for file in files {
                jobs.push((file.clone(), view.browser.transfer_queue_mut().enqueue_upload(file, &remote_dir)));
            }
            view.status = format!("已加入 {} 个上传任务", jobs.len());
        }
        if let Some(handle) = self.sftp_handles.get(&id) {
            for (file, _) in &jobs {
                handle.upload(file.clone(), remote_dir.clone());
            }
        }
    }

    fn confirm_sftp_delete(&mut self, accept: bool) {
        let Some(path) = self.pending_sftp_delete.take() else { return };
        if !accept {
            self.status = "已取消删除".to_string();
            return;
        }
        if let Some(handle) = self.active_sftp_handle() {
            handle.delete(path.clone());
            self.status = format!("已提交删除：{path}");
        }
    }

    fn request_sftp_rename(&mut self, path: String, name: String) {
        self.sftp_rename_edit.replace_text(name);
        self.pending_sftp_rename = Some(path);
    }

    fn confirm_sftp_rename(&mut self, accept: bool) {
        let Some(from) = self.pending_sftp_rename.take() else { return };
        if !accept {
            self.status = "已取消重命名".to_string();
            return;
        }
        let name = self.sftp_rename_edit.text.trim().to_string();
        if name.is_empty() || name.contains('/') || name.contains('\\') {
            self.status = "文件名不能为空且不能包含路径分隔符".to_string();
            self.pending_sftp_rename = Some(from);
            return;
        }
        let parent = parent_remote_path(&from);
        let to = if parent == "/" { format!("/{name}") } else { format!("{parent}/{name}") };
        if let Some(handle) = self.active_sftp_handle() {
            handle.rename(from.clone(), to.clone());
            self.status = format!("已提交重命名：{from} → {to}");
        }
    }

    fn save_sftp_file(&mut self) {
        let Some((path, _, _)) = self.active_sftp_view().and_then(|view| view.file_view.as_ref()) else { return };
        let path = path.clone();
        let content = self.file_view_edit.text.clone();
        if let Some(handle) = self.active_sftp_handle() {
            handle.write_text(path.clone(), content);
            self.status = format!("已提交保存：{path}");
        }
    }

    fn resize_terminal_tab(&mut self, id: &str, width: f32, height: f32) {
        if !self.handles.contains_key(id) {
            return;
        }
        let cols = ((width - TERMINAL_SURFACE_PADDING).max(TERMINAL_CELL_WIDTH)
            / TERMINAL_CELL_WIDTH)
            .floor()
            .clamp(20.0, 300.0) as u16;
        let rows = ((height - TERMINAL_SURFACE_PADDING).max(TERMINAL_CELL_HEIGHT)
            / TERMINAL_CELL_HEIGHT)
            .floor()
            .clamp(4.0, 160.0) as u16;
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
        let Some(screen) = self.terminal_screens.get(id) else { return false };
        if !screen.mouse_tracked {
            return false;
        }
        let Some(handle) = self.handles.get(id) else { return false };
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
            self.status = "Select a session first".to_string();
            return;
        };
        let Some(session) = resolve_ui_session(&self.store.borrow(), &session_id) else {
            self.status = "The selected session is no longer saved".to_string();
            return;
        };
        let _ = self.store.borrow_mut().mark_session_recent(&session_id);

        // Clicking an already opened connection focuses its existing tab. This
        // keeps the SSH PTY alive and matches Xterminal's default single-tab
        // behaviour for a saved connection.
        let already_open = self.handles.contains_key(&session_id)
            || {
                #[cfg(feature = "remote-desktop")]
                {
                    self.vnc_handles.contains_key(&session_id)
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
            self.status = "已切换到已打开的会话".to_string();
            return;
        }

        if session.kind == SessionKind::Rdp {
            self.status = "RDP 连接 worker 尚未接入，配置可以先保存".to_string();
            return;
        }
        if session.kind == SessionKind::Vnc {
            #[cfg(feature = "remote-desktop")]
            {
                self.connect_vnc(session);
            }
            #[cfg(not(feature = "remote-desktop"))]
            {
                self.status = "当前构建未启用 VNC 支持".to_string();
            }
            return;
        }

        let jump = match self.store.borrow().resolve_jump_chain(&session) {
            Ok(jump) => jump,
            Err(error) => {
                self.status = format!("Invalid jump route: {error}");
                return;
            }
        };
        let tab_id = session_id.clone();
        let session_kind = session.kind;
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
                self.runtime.handle(), tab_id.clone(), session,
            ),
            SessionKind::Rdp | SessionKind::Vnc => unreachable!("remote desktop sessions handled above"),
        };
        handle.set_resource_monitoring(true);
        self.handles.insert(tab_id.clone(), handle);
        if !self.open_tabs.iter().any(|id| id == &tab_id) {
            self.open_tabs.push(tab_id.clone());
        }
        self.terminal_outputs.insert(tab_id.clone(), String::new());
        self.terminal_sizes.insert(tab_id.clone(), (120, 40));
        self.term_buffers.insert(tab_id.clone(), Arc::new(Mutex::new(TermBuffer::new(40, 120))));
        self.terminal_screens.remove(&tab_id);
        if session_kind == SessionKind::Ssh {
            self.sftp_pending.insert(tab_id.clone(), sftp_session);
            self.sftp_views.insert(tab_id.clone(), SftpTabState::default());
        }
        self.session_aux.insert(tab_id.clone(), SessionAuxState::default());
        self.pending_host_key = None;
        self.pending_credential = None;
        self.pending_mfa = None;
        self.status = "Connecting".to_string();
        self.workspace = Workspace::Terminal;

        let app = self.app_handle.clone();
        self.runtime.spawn(async move {
            while let Some(event) = events.recv().await {
                let Some(app) = app.clone() else { break };
                let event_tab = tab_id.clone();
                app.update(move |state, tx| {
                    state.apply_session_event(&event_tab, event);
                    tx.instant();
                });
            }
        });
    }

    #[cfg(feature = "remote-desktop")]
    fn connect_vnc(&mut self, session: Session) {
        let id = session.id.clone();
        let (handle, mut outputs) = spawn_vnc(
            self.runtime.handle(),
            id.clone(),
            session.host.clone(),
            session.port,
            (!session.password.is_empty()).then(|| session.password.as_str().to_string()),
        );
        self.vnc_handles.insert(id.clone(), handle);
        if !self.open_tabs.iter().any(|tab| tab == &id) {
            self.open_tabs.push(id.clone());
        }
        self.selected = Some(id.clone());
        self.workspace = Workspace::Terminal;
        self.status = "正在连接 VNC".to_string();
        let app = self.app_handle.clone();
        self.runtime.spawn(async move {
            while let Some(output) = outputs.recv().await {
                let Some(app) = app.clone() else { break };
                let event_tab = id.clone();
                app.update(move |state, tx| {
                    state.apply_remote_desktop_event(&event_tab, output);
                    tx.instant();
                });
            }
        });
    }

    #[cfg(feature = "remote-desktop")]
    fn apply_remote_desktop_event(&mut self, tab_id: &str, output: RemoteDesktopOutput) {
        match output {
            RemoteDesktopOutput::Connected(info) => {
                self.status = format!("VNC 已连接 {}", info.protocol);
            }
            RemoteDesktopOutput::Resized(size) => {
                self.status = format!("VNC 画面 {}×{}", size.width, size.height);
            }
            RemoteDesktopOutput::Frame(frame) => {
                self.desktop_pixels.insert(tab_id.to_string(), pixels_from_frame(&frame));
                self.status = "VNC 画面已更新".to_string();
            }
            RemoteDesktopOutput::Clipboard(value) => {
                self.status = format!("VNC 剪贴板已更新（{} 字符）", value.chars().count());
            }
            RemoteDesktopOutput::Error(error) => {
                self.status = format!("VNC 错误: {error}");
            }
            RemoteDesktopOutput::Disconnected => {
                self.vnc_handles.remove(tab_id);
                self.status = "VNC 已断开，标签页已保留".to_string();
            }
            RemoteDesktopOutput::Cursor { .. } | RemoteDesktopOutput::AuthenticationRequired(_) => {}
        }
    }

    fn submit_command(&mut self) {
        let command = self.command_edit.text.trim().to_string();
        if command.is_empty() {
            return;
        }
        let Some(session_id) = self.selected.clone() else {
            self.status = "Select a session first".to_string();
            return;
        };
        let Some(handle) = self.handles.get(&session_id) else {
            self.status = "Connect the selected session first".to_string();
            return;
        };
        handle.send_raw(format!("{command}\r").into_bytes());
        self.command_edit.replace_text("");
        self.status = format!("Sent: {command}");
    }

    fn find_terminal(&mut self) {
        let Some(id) = self.selected.clone() else { return };
        let query = self.terminal_find_edit.text.trim().to_string();
        let Some(buffer) = self.term_buffers.get(&id) else { return };
        let Ok(mut buffer) = buffer.lock() else { return };
        buffer.set_find_query(&query);
        let found = buffer.scroll_to_first_find_match(&query);
        self.terminal_screens.insert(id, buffer.render());
        self.status = if query.is_empty() {
            "已清除终端查找".to_string()
        } else if found {
            format!("已定位终端查找结果: {query}")
        } else {
            format!("未找到: {query}")
        };
    }

    /// Send raw terminal input from the focused Rune surface. The command bar is
    /// still available as a convenience, but it is no longer the terminal's only
    /// input path.
    fn send_terminal_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        let Some(session_id) = self.selected.clone() else { return false };
        if (event.mods.ctrl || event.mods.cmd)
            && matches!(&event.key, Key::Text(value) if value.eq_ignore_ascii_case("v"))
        {
            tx.read_clipboard(|state: &mut State, content, _| {
                let text = content.text().to_string();
                if text.is_empty() {
                    state.status = "剪贴板没有可粘贴的文本".to_string();
                } else if crate::terminal::paste_needs_review(&text, true) {
                    state.pending_paste = Some(text);
                    state.status = "多行或大段粘贴需要确认".to_string();
                } else {
                    state.send_paste_text(text);
                }
            });
            return true;
        }
        #[cfg(feature = "remote-desktop")]
        if let Some(handle) = self.vnc_handles.get(&session_id) {
            let code = match &event.key {
                Key::Text(value) => value.chars().next().map(u32::from),
                Key::Enter => Some(0xFF0D),
                Key::Escape => Some(0xFF1B),
                Key::Backspace => Some(0xFF08),
                Key::Tab => Some(0xFF09),
                Key::Up => Some(0xFF52),
                Key::Down => Some(0xFF54),
                Key::Left => Some(0xFF51),
                Key::Right => Some(0xFF53),
                _ => None,
            };
            if let Some(code) = code {
                let _ = handle.send_input(RemoteDesktopInput::Key(DesktopKeyEvent::new(
                    code,
                    true,
                    Default::default(),
                )));
                return true;
            }
        }
        let Some(handle) = self.handles.get(&session_id) else { return false };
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
            Key::Function(number) if (1..=12).contains(number) =>
                char::from_u32(0xF703 + u32::from(*number)).unwrap().to_string(),
            _ => return false,
        };
        let bytes = crate::terminal::key_to_pty_bytes_with_shift(
            &key,
            event.mods.ctrl || event.mods.cmd,
            event.mods.alt,
            event.mods.shift,
            false,
        );
        if bytes.is_empty() {
            return false;
        }
        handle.send_raw(bytes);
        true
    }

    fn send_paste_text(&mut self, text: String) {
        let Some(id) = self.selected.clone() else { return };
        let Some(handle) = self.handles.get(&id) else {
            self.status = "连接尚未就绪，无法粘贴".to_string();
            return;
        };
        let bracketed = self.terminal_screens.get(&id).is_some_and(|screen| screen.bracketed_paste);
        handle.send_raw(crate::terminal::encode_pasted_text(&text, bracketed));
        self.status = format!("已粘贴 {} 字符", text.chars().count());
    }

    fn confirm_paste(&mut self, accept: bool) {
        let Some(text) = self.pending_paste.take() else { return };
        if accept {
            self.send_paste_text(text);
        } else {
            self.status = "已取消粘贴".to_string();
        }
    }

    fn handle_ime(&mut self, event: &Ime) -> bool {
        let Some(id) = self.selected.clone() else { return false };
        let Some(handle) = self.handles.get(&id) else { return false };
        match event {
            Ime::Preedit(text, ..) => {
                self.ime_preedit = text.clone();
                self.status = if text.is_empty() { "输入法组合已清除".to_string() } else { format!("输入法组合：{text}") };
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
        if self.update_status == "正在检查更新" || self.update_status == "正在下载更新" {
            return;
        }
        self.update_offer = None;
        self.update_progress = None;
        self.restart_ready = false;
        self.update_status = "正在检查更新".to_string();
        let Some(app) = self.app_handle.clone() else { return };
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
        let Some(offer) = self.update_offer.clone() else { return };
        if self.update_status == "正在下载更新" {
            return;
        }
        self.update_status = "正在下载更新".to_string();
        self.update_progress = Some(0.0);
        let Some(app) = self.app_handle.clone() else { return };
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

    fn apply_session_event(&mut self, tab_id: &str, event: SessionEvent) {
        match event {
            SessionEvent::Status(status) => self.status = status,
            SessionEvent::Connected => {
                self.status = "Connected".to_string();
                self.start_sftp_if_ready(tab_id);
            }
            SessionEvent::Output(chunk) => {
                let reply = self
                    .term_buffers
                    .get(tab_id)
                    .and_then(|buffer| {
                        let mut buffer = buffer.lock().ok()?;
                        let reply = buffer.ingest(chunk.as_bytes());
                        self.terminal_screens.insert(tab_id.to_string(), buffer.render());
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
                self.handles.remove(tab_id);
                self.status = format!("Closed: {reason}");
            }
            SessionEvent::HostKeyPrompt { host, port, fingerprint, changed, responder, .. } => {
                self.pending_host_key = Some((host.clone(), port, fingerprint, changed, responder));
                self.status = format!("Host key confirmation required for {host}:{port}");
            }
            SessionEvent::CredentialPrompt { session_id, host, user, responder, .. } => {
                self.credential_user.replace_text(user);
                self.credential_secret.replace_text("");
                self.pending_credential = Some((session_id, host.clone(), responder));
                self.status = format!("Credentials required for {host}");
            }
            SessionEvent::MfaPrompt { session_id, host, prompt, echo, responder } => {
                self.mfa_edit.replace_text("");
                self.pending_mfa = Some((session_id, prompt.clone(), echo, responder));
                self.status = format!("MFA required for {host}: {prompt}");
            }
            SessionEvent::SftpEntries { path, entries } => {
                let view = self.sftp_views.entry(tab_id.to_string()).or_default();
                if view.browser.set_entries(&path, entries.clone()) {
                    view.path = view.browser.current_path().to_string();
                    view.entries = entries;
                    view.status = format!("{} entries", view.entries.len());
                }
            }
            SessionEvent::SftpStatus(status) => {
                self.sftp_views.entry(tab_id.to_string()).or_default().status = status;
            }
            SessionEvent::SftpError(error) => {
                self.sftp_views.entry(tab_id.to_string()).or_default().status = error;
            }
            SessionEvent::SftpFileText { path, name, content, error, .. } => {
                let view = self.sftp_views.entry(tab_id.to_string()).or_default();
                let content = if error.is_empty() { content } else { error };
                if self.file_view_editing {
                    self.file_view_edit.replace_text(content.clone());
                }
                view.file_view = Some((path.clone(), name, content));
                view.status = format!("已读取 {path}");
            }
            SessionEvent::SftpTransfer { id, name, is_upload, transferred, total, state, msg } => {
                self.sftp_views.entry(tab_id.to_string()).or_default().transfers.insert(id, SftpTransferView {
                    name,
                    is_upload,
                    transferred,
                    total,
                    state,
                    msg,
                });
            }
            SessionEvent::TunnelUpdate(tunnels) => {
                self.session_aux.entry(tab_id.to_string()).or_default().tunnels = tunnels;
            }
            SessionEvent::ResourceStats { cpu_sampled, cpu_percent, mem_used_kib, mem_total_kib, current_user, .. } => {
                let aux = self.session_aux.entry(tab_id.to_string()).or_default();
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
        let Some((session, jump)) = self.sftp_pending.remove(tab_id) else {
            return;
        };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<SessionEvent>();
        self.sftp_handles.insert(tab_id.to_string(), spawn_sftp(self.runtime.handle(), session, jump, tx));
        let app = self.app_handle.clone();
        let tab_id = tab_id.to_string();
        self.runtime.spawn(async move {
            while let Some(event) = rx.recv().await {
                let Some(app) = app.clone() else { break };
                let event_tab = tab_id.clone();
                app.update(move |state, tx| {
                    state.apply_session_event(&event_tab, event);
                    tx.instant();
                });
            }
        });
    }

    fn answer_host_key(&mut self, accept: bool) {
        let Some((host, port, _, _, responder)) = self.pending_host_key.take() else {
            return;
        };
        responder.respond(accept);
        self.status = if accept {
            format!("Host key accepted for {host}:{port}")
        } else {
            format!("Host key rejected for {host}:{port}")
        };
    }

    fn answer_credentials(&mut self, accept: bool) {
        let Some((_, host, responder)) = self.pending_credential.take() else {
            return;
        };
        if accept {
            responder.respond(Some((
                self.credential_user.text.clone(),
                self.credential_secret.text.clone(),
                false,
            )));
            self.status = format!("Credentials submitted for {host}");
        } else {
            responder.respond(None);
            self.status = format!("Credentials rejected for {host}");
        }
    }

    fn answer_mfa(&mut self, accept: bool) {
        let Some((_, _, _, responder)) = self.pending_mfa.take() else {
            return;
        };
        responder.respond(accept.then(|| self.mfa_edit.text.clone()));
        self.status = if accept {
            "MFA response submitted".to_string()
        } else {
            "MFA response rejected".to_string()
        };
    }

    fn open_group_editor(&mut self) {
        self.group_edit.replace_text("");
        self.group_editor_open = true;
    }

    fn save_group(&mut self) {
        let name = self.group_edit.text.trim().to_string();
        if name.is_empty() {
            self.status = "分组名称不能为空".to_string();
            return;
        }
        {
            let mut store = self.store.borrow_mut();
            store.add_group(name);
            if let Err(error) = store.save() {
                self.status = format!("保存分组失败: {error}");
                return;
            }
        }
        self.group_editor_open = false;
        self.refresh();
        self.status = "分组已保存".to_string();
    }

    fn open_connection_editor(&mut self) {
        if self.protocol_page == ProtocolPage::Forward {
            self.status = "隧道编辑器正在接入，已连接 SSH 的动态转发面板可用".to_string();
            return;
        }
        self.connection_editing_id = None;
        self.connection_editor_section = 0;
        self.connection_name_edit.replace_text("");
        self.connection_host_edit.replace_text("");
        self.connection_port_edit.replace_text(match self.protocol_page {
            ProtocolPage::Telnet => "23",
            ProtocolPage::Rdp => "3389",
            ProtocolPage::Vnc => "5900",
            _ => "22",
        });
        self.connection_user_edit.replace_text("root");
        self.connection_note_edit.replace_text("");
        self.connection_password_edit.replace_text("");
        self.connection_editor_open = true;
    }

    fn edit_connection(&mut self, id: String) {
        let Some(session) = self.store.borrow().get(&id).cloned() else {
            self.status = "连接已不存在".to_string();
            return;
        };
        self.protocol_page = match session.kind {
            SessionKind::Telnet => ProtocolPage::Telnet,
            SessionKind::Rdp => ProtocolPage::Rdp,
            SessionKind::Vnc => ProtocolPage::Vnc,
            _ => ProtocolPage::Ssh,
        };
        self.connection_editing_id = Some(id);
        self.connection_editor_section = 0;
        self.connection_name_edit.replace_text(session.name);
        self.connection_host_edit.replace_text(session.host);
        self.connection_port_edit.replace_text(session.port.to_string());
        self.connection_user_edit.replace_text(session.user);
        self.connection_note_edit.replace_text(session.note);
        self.connection_password_edit.replace_text("");
        self.connection_editor_open = true;
    }

    fn save_connection(&mut self) {
        let name = self.connection_name_edit.text.trim().to_string();
        let host = self.connection_host_edit.text.trim().to_string();
        if name.is_empty() || host.is_empty() {
            self.status = "名称和地址不能为空".to_string();
            return;
        }
        let port = self.connection_port_edit.text.trim().parse::<u16>().unwrap_or_else(|_| match self.protocol_page {
            ProtocolPage::Telnet => 23,
            ProtocolPage::Rdp => 3389,
            ProtocolPage::Vnc => 5900,
            _ => 22,
        });
        let mut session = self
            .connection_editing_id
            .as_deref()
            .and_then(|id| self.store.borrow().get(id).cloned())
            .unwrap_or_else(Session::new_empty);
        let editing_existing_secret = session.password.as_str().to_string();
        session.name = name;
        session.host = host;
        session.port = port;
        session.user = self.connection_user_edit.text.trim().to_string();
        session.note = self.connection_note_edit.text.trim().to_string();
        let entered_secret = self.connection_password_edit.text.clone();
        session.password = if entered_secret.is_empty() {
            Secret::new(editing_existing_secret)
        } else {
            Secret::new(entered_secret)
        };
        session.kind = match self.protocol_page {
            ProtocolPage::Telnet => SessionKind::Telnet,
            ProtocolPage::Rdp => SessionKind::Rdp,
            ProtocolPage::Vnc => SessionKind::Vnc,
            _ => SessionKind::Ssh,
        };
        let id = session.id.clone();
        let result = self.store.borrow_mut().upsert_and_save(session);
        match result {
            Ok(()) => {
                self.connection_editor_open = false;
                self.connection_editing_id = None;
                self.refresh();
                self.selected = Some(id);
                self.status = "连接已保存".to_string();
            }
            Err(error) => self.status = format!("保存连接失败: {error}"),
        }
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
        if let Some(handle) = self.vnc_handles.remove(&id) {
            let _ = handle.close();
        }
        self.open_tabs.retain(|tab| tab != &id);
        self.term_buffers.remove(&id);
        self.terminal_screens.remove(&id);
        self.terminal_outputs.remove(&id);
        self.terminal_sizes.remove(&id);
        #[cfg(feature = "remote-desktop")]
        self.desktop_pixels.remove(&id);
        if self.selected.as_deref() == Some(id.as_str()) {
            self.selected = self.open_tabs.last().cloned();
        }
        if self.open_tabs.is_empty() {
            self.workspace = Workspace::Manager;
            self.aux_panel = AuxPanel::None;
        }
        self.status = "会话标签已关闭".to_string();
    }

    fn show_manager(&mut self) {
        self.workspace = Workspace::Manager;
        self.status = "连接中心".to_string();
    }

    fn show_terminal(&mut self) {
        if self.open_tabs.is_empty() {
            self.status = "请先连接一个会话".to_string();
            return;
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
        let Some(ch) = input[i..].chars().next() else { break };
        if ch == '\n' || ch == '\r' || ch == '\t' || !ch.is_control() {
            output.push(ch);
        }
        i += ch.len_utf8();
    }
    output
}

fn terminal_grid(screen: &BuiltScreen, kit: &Kit) -> El {
    let mut lines: Vec<El> = Vec::new();
    let mut current_row = -1;
    let mut current_col = 0;
    let mut line = row().key("terminal-row-0").w_full().h(18.0).font(kit.ty.mono);
    for span in &screen.spans {
        if span.row != current_row {
            if current_row >= 0 {
                lines.push(line);
            }
            current_row = span.row;
            current_col = 0;
            line = row()
                .key(format!("terminal-row-{current_row}"))
                .w_full()
                .h(18.0)
                .font(kit.ty.mono);
        }
        if span.col > current_col {
            line = line.child(text(" ".repeat((span.col - current_col) as usize)).font(kit.ty.mono));
        }
        let color = Color {
            r: f32::from(span.fg.r) / 255.0,
            g: f32::from(span.fg.g) / 255.0,
            b: f32::from(span.fg.b) / 255.0,
            a: f32::from(span.fg.a) / 255.0,
        };
        let font = if span.bold { kit.ty.body_medium } else { kit.ty.mono };
        line = line.child(text(span.text.clone()).font(font).color(color));
        current_col = span.col + span.cells;
    }
    if current_row >= 0 {
        lines.push(line);
    }
    if lines.is_empty() {
        lines.push(text(" ").font(kit.ty.mono));
    }
    let selection = screen.selection.iter().map(|selection| {
        el()
            .absolute(selection.col as f32 * TERMINAL_CELL_WIDTH, selection.row as f32 * TERMINAL_CELL_HEIGHT)
            .w(selection.len as f32 * TERMINAL_CELL_WIDTH)
            .h(TERMINAL_CELL_HEIGHT)
            .fill(Color { r: 0.18, g: 0.36, b: 0.62, a: 0.65 })
    });
    let cursor = (screen.cursor_row >= 0).then(|| {
        el()
            .absolute(screen.cursor_col as f32 * TERMINAL_CELL_WIDTH, screen.cursor_row as f32 * TERMINAL_CELL_HEIGHT)
            .w(TERMINAL_CELL_WIDTH)
            .h(TERMINAL_CELL_HEIGHT)
            .border(1.0, Color { r: 0.76, g: 0.86, b: 1.0, a: 0.9 })
    });
    el()
        .key("terminal-grid")
        .w_full()
        .h_full()
        .children(selection)
        .child(col().key("terminal-grid-lines").w_full().h_full().gap(0.0).children(lines))
        .children(cursor)
}

#[cfg(feature = "remote-desktop")]
fn pixels_from_frame(frame: &DesktopFrame) -> rune::Pixels {
    let mut rgba = frame.pixels.clone();
    if matches!(frame.format, crate::remote_desktop::PixelFormat::Bgra8) {
        for pixel in rgba.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
    }
    rune::Pixels::from_rgba(frame.size.width, frame.size.height, rgba)
}

fn sftp_panel(state: &State, kit: &Kit) -> El {
    let view = state.active_sftp_view();
    let entries = view
        .map(|view| view.browser.filtered_entries().into_iter().cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    let path = view.map(|view| view.path.clone()).unwrap_or_default();
    let status = view.map(|view| view.status.clone()).unwrap_or_default();
    let queue_size = view.map(|view| view.browser.transfer_queue().jobs().len()).unwrap_or(0);
    let transfers = view
        .map(|view| view.transfers.values().cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    let title = if entries.is_empty() {
        "SFTP"
    } else {
        "SFTP 目录"
    };
    let search = TextInput::new(&state.sftp_search_edit)
        .placeholder("搜索远程文件")
        .on_edit(|state: &mut State| &mut state.sftp_search_edit)
        .on_key_preview(|state: &mut State, event, _| {
            if event.key == Key::Enter { state.apply_sftp_search(); true } else { false }
        })
        .build(kit)
        .key("sftp-search");
    let back = Button::new("后退")
        .variant(ButtonVariant::Ghost)
        .on_press(|state: &mut State| state.navigate_sftp_history(false))
        .build(kit);
    let forward = Button::new("前进")
        .variant(ButtonVariant::Ghost)
        .on_press(|state: &mut State| state.navigate_sftp_history(true))
        .build(kit);
    let up = Button::new("上级")
        .variant(ButtonVariant::Ghost)
        .on_press(|state: &mut State| {
            let path = parent_remote_path(state.active_sftp_view().map(|view| view.path.as_str()).unwrap_or(""));
            state.navigate_sftp(path);
        })
        .build(kit)
        .key("sftp-up");
    let refresh = Button::new("刷新")
        .variant(ButtonVariant::Ghost)
        .on_press(|state: &mut State| state.refresh_sftp())
        .build(kit);
    let mut body = col().key("sftp-list").w_full().gap(2.0);
    if entries.is_empty() {
        body = body.child(text(if status.is_empty() {
            "连接 SSH 后将显示远程目录"
        } else {
            status.as_str()
        }).font(kit.ty.text_xsmall).color(kit.c.text_faint));
    } else {
        for entry in entries.iter().take(24) {
            let marker = if entry.is_dir { "▸" } else { " " };
            let mut item = row()
                    .key(format!("sftp-entry-{}", entry.full_path))
                    .w_full()
                    .h(20.0)
                    .gap(8.0)
                    .center_y()
                    .child(text(marker).font(kit.ty.mono).color(kit.c.icon_muted))
                    .child(text(entry.name.clone()).font(kit.ty.text_small).color(kit.c.text_muted));
            if entry.is_dir {
                let path = entry.full_path.clone();
                item = item.on_press(move |state: &mut State| {
                    state.navigate_sftp(path.clone());
                });
            } else {
                let path = entry.full_path.clone();
                let download_path = entry.full_path.clone();
                item = item.on_press(move |state: &mut State| {
                    if let Some(handle) = state.active_sftp_handle() {
                        handle.read_text(path.clone(), false);
                    }
                });
                let download_button = Button::new("下载")
                    .variant(ButtonVariant::Ghost)
                    .on_press(move |state: &mut State| {
                        let local_dir = local_download_dir(&state.store.borrow());
                        let job_id = state.active_sftp_view_mut().map(|view| {
                            view.browser.transfer_queue_mut().enqueue_download(
                                &download_path,
                                &local_dir,
                                DownloadConflict::KeepBoth,
                            )
                        });
                        if let Some(handle) = state.active_sftp_handle() {
                            handle.download(download_path.clone(), local_dir, DownloadConflict::KeepBoth);
                        }
                        if let Some(job_id) = job_id {
                            state.status = format!("已加入下载队列 {job_id}");
                        }
                    })
                    .build(kit);
                item = item.child(download_button);
                let edit_path = entry.full_path.clone();
                let edit_button = Button::new("编辑")
                    .variant(ButtonVariant::GhostMuted)
                    .on_press(move |state: &mut State| {
                        state.file_view_editing = true;
                        state.file_view_edit.replace_text("");
                        if let Some(handle) = state.active_sftp_handle() {
                            handle.read_text(edit_path.clone(), true);
                        }
                    })
                    .build(kit);
                item = item.child(edit_button);
            }
            let delete_path = entry.full_path.clone();
            let rename_path = entry.full_path.clone();
            let rename_name = entry.name.clone();
            item = item.child(Button::new("重命名")
                .variant(ButtonVariant::GhostMuted)
                .on_press(move |state: &mut State| state.request_sftp_rename(rename_path.clone(), rename_name.clone()))
                .build(kit));
            item = item.child(Button::new("删除")
                .variant(ButtonVariant::GhostMuted)
                .on_press(move |state: &mut State| state.pending_sftp_delete = Some(delete_path.clone()))
                .build(kit));
            body = body.child(item);
        }
    }
    for transfer in transfers.into_iter().rev().take(4) {
        let progress = (transfer.total > 0).then(|| (transfer.transferred as f32 / transfer.total as f32).clamp(0.0, 1.0));
        let phase = match transfer.state {
            0 => if transfer.is_upload { "上传中" } else { "下载中" },
            1 => "已完成",
            2 => "失败",
            _ => "等待",
        };
        body = body.child(col().key(format!("sftp-transfer-{}", transfer.name)).w_full().gap(2.0)
            .child(row().w_full().child(text(format!("{} · {}", phase, transfer.name)).font(kit.ty.text_xsmall).color(kit.c.text_muted)).child(el().grow(1.0)).child(text(transfer.msg).font(kit.ty.text_xsmall).color(kit.c.text_faint)))
            .children(progress.map(|value| Progress::new(Some(value)).build(kit))));
    }
    col()
        .key("sftp-panel")
        .w_full()
        .max_h(220.0)
        .gap(8.0)
        .radius(kit.radius.md)
        .fill(kit.c.layer_01)
        .padding(12.0)
        .accepts_files(|path| path.is_file())
        .on_drop_hover(|state: &mut State, over, _| {
            state.status = if over { "松开以上传到当前远程目录" } else { "" }.to_string();
        })
        .on_drop_files(|state: &mut State, files, _| state.upload_sftp_files(files))
        .child(row().w_full().center_y().child(text(format!("{title} {path}")).font(kit.ty.ui_medium).color(kit.c.text_base)).child(el().grow(1.0)).child(text(format!("{queue_size} 个传输")).font(kit.ty.text_xsmall).color(kit.c.text_faint)).child(back).child(forward).child(up).child(refresh))
        .child(row().w_full().gap(6.0).child(search).child(Button::new("应用").variant(ButtonVariant::Ghost).on_press(|state: &mut State| state.apply_sftp_search()).build(kit)))
        .child(body)
}

fn file_view_overlay(state: &State, kit: &Kit) -> Option<El> {
    let Some((path, name, content)) = state.active_sftp_view().and_then(|view| view.file_view.as_ref()) else { return None };
    let content_view = if state.file_view_editing {
        TextArea::new(&state.file_view_edit)
            .rows(18)
            .on_edit(|state: &mut State| &mut state.file_view_edit)
            .build(kit)
            .key("file-view-editor")
    } else {
        col().key("file-view-content").w_full().grow(1.0).min_h(0.0).fill(kit.c.bg_deep).padding(12.0).child(text(content.clone()).font(kit.ty.mono).color(kit.c.text_muted))
    };
    let action = if state.file_view_editing {
        Button::new("保存").variant(ButtonVariant::Contrast).on_press(|state: &mut State| state.save_sftp_file()).build(kit)
    } else {
        Button::new("编辑").variant(ButtonVariant::Ghost).on_press(|state: &mut State| {
            if let Some((_, _, content)) = state.active_sftp_view().and_then(|view| view.file_view.as_ref()) {
                state.file_view_edit.replace_text(content.clone());
                state.file_view_editing = true;
            }
        }).build(kit)
    };
    Some(
        el()
            .key("file-view-overlay")
            .absolute(260.0, 110.0)
            .w(760.0)
            .h(560.0)
            .radius(kit.radius.lg)
            .fill(kit.c.layer_03)
            .border(1.0, kit.c.border_base)
            .padding(20.0)
            .child(col().w_full().h_full().gap(12.0)
                .child(row().w_full().center_y().child(text(name.clone()).font(kit.ty.body_medium).color(kit.c.text_base)).child(text(path.clone()).font(kit.ty.text_xsmall).color(kit.c.text_faint)).child(el().grow(1.0)).child(action).child(Button::new("关闭").variant(ButtonVariant::Ghost).on_press(|state: &mut State| { if let Some(view) = state.active_sftp_view_mut() { view.file_view = None; } state.file_view_editing = false; }).build(kit)))
                .child(content_view))
    )
}

fn tunnel_panel(state: &State, kit: &Kit) -> El {
    let tunnels = state.active_aux().map(|aux| aux.tunnels.as_slice()).unwrap_or(&[]);
    let mut body = col().key("tunnel-list").w_full().gap(2.0);
    if tunnels.is_empty() {
        body = body.child(text("当前没有运行中的转发或 SOCKS 隧道").font(kit.ty.text_xsmall).color(kit.c.text_faint));
    } else {
        for tunnel in tunnels {
            let state_color = if tunnel.active { kit.c.success.fg } else { kit.c.text_faint };
            body = body.child(
                row()
                    .key(format!("tunnel-{}", tunnel.id))
                    .w_full()
                    .h(20.0)
                    .gap(8.0)
                    .center_y()
                    .child(text(if tunnel.active { "●" } else { "○" }).font(kit.ty.mono).color(state_color))
                    .child(text(format!("{} {}:{}", tunnel.name, tunnel.bind_addr, tunnel.bind_port)).font(kit.ty.text_small).color(kit.c.text_muted))
                    .child(el().grow(1.0))
                    .child(text(tunnel.status.clone()).font(kit.ty.text_xsmall).color(kit.c.text_faint)),
            );
        }
    }
    col()
        .key("tunnel-panel")
        .w_full()
        .max_h(180.0)
        .gap(8.0)
        .radius(kit.radius.md)
        .fill(kit.c.layer_01)
        .padding(12.0)
        .child(text("动态隧道 / SOCKS").font(kit.ty.ui_medium).color(kit.c.text_base))
        .child(body)
}

fn resource_panel(state: &State, kit: &Kit) -> El {
    let aux = state.active_aux();
    let cpu = aux.and_then(|aux| aux.resource_cpu).map(|value| format!("CPU {:.1}%", value)).unwrap_or_else(|| "CPU 等待采样".to_string());
    let memory = aux.and_then(|aux| aux.resource_memory).map(|(used, total)| {
        format!("内存 {:.1} / {:.1} GiB", used as f64 / 1_048_576.0, total as f64 / 1_048_576.0)
    }).unwrap_or_else(|| "内存等待采样".to_string());
    col()
        .key("resource-panel")
        .w_full()
        .max_h(120.0)
        .gap(6.0)
        .radius(kit.radius.md)
        .fill(kit.c.layer_01)
        .padding(12.0)
        .child(text("远端资源").font(kit.ty.ui_medium).color(kit.c.text_base))
        .child(text(format!("{cpu} · {memory}")).font(kit.ty.text_small).color(kit.c.text_muted))
        .child(text(match aux.map(|aux| aux.resource_user.as_str()) {
            Some(user) if !user.is_empty() => user,
            _ => "等待远端用户",
        }).font(kit.ty.text_xsmall).color(kit.c.text_faint))
}

fn tab_strip(state: &State, kit: &Kit) -> El {
    if state.open_tabs.is_empty() {
        return row().key("tab-strip-empty").w_full().h(30.0).center_y()
            .child(text("没有打开的会话").font(kit.ty.text_xsmall).color(kit.c.text_faint));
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
            .status(if state.handles.contains_key(id) {
                None
            } else {
                Some(TabItemStatus::Busy)
            })
    });
    TabStrip::<State>::new("session-tabs", TabOrientation::Horizontal)
        .tabs(tabs)
        .active(state.selected.as_deref())
        .overflow(TabOverflow::ShrinkThenScroll {
            min_width: 120.0,
            max_width: 260.0,
            pinned_width: 120.0,
            fade_width: 16.0,
        })
        .scroll_x_wheel(true)
        .on_select(|state: &mut State, id, _| state.select(id.to_string()))
        .on_close(|state: &mut State, id, _| state.close_tab(id.to_string()))
        .on_double_click(|state: &mut State, id, _| state.select(id.to_string()))
        .build(kit)
        .key("tab-strip")
}

fn host_key_overlay(state: &State, kit: &Kit) -> Option<El> {
    let Some((host, port, fingerprint, changed, _)) = &state.pending_host_key else {
        return None;
    };
    let warning = if *changed {
        "服务器 Host Key 已变化，请确认这不是中间人攻击"
    } else {
        "这是首次看到该服务器的 Host Key，请核对指纹"
    };
    Some(
        el()
            .key("host-key-overlay")
            .absolute(330.0, 180.0)
            .w(620.0)
            .radius(kit.radius.lg)
            .fill(kit.c.layer_03)
            .border(1.0, kit.c.warning.border)
            .padding(20.0)
            .child(col().gap(12.0)
                .child(text("Host Key 确认").font(kit.ty.body_medium).color(kit.c.text_base))
                .child(text(format!("{host}:{port}")).font(kit.ty.mono).color(kit.c.text_muted))
                .child(text(warning).font(kit.ty.body).color(kit.c.warning.fg))
                .child(text(fingerprint.clone()).font(kit.ty.mono).color(kit.c.text_faint))
                .child(row().gap(8.0).child(el().grow(1.0))
                    .child(Button::new("拒绝").variant(ButtonVariant::Ghost).on_press(|state: &mut State| state.answer_host_key(false)).build(kit))
                    .child(Button::new("接受并记住").variant(ButtonVariant::Contrast).on_press(|state: &mut State| state.answer_host_key(true)).build(kit))))
    )
}

fn group_editor_overlay(state: &State, kit: &Kit) -> Option<El> {
    if !state.group_editor_open { return None }
    let input = TextInput::new(&state.group_edit)
        .label("分组名称")
        .placeholder("输入分组名称")
        .on_edit(|state: &mut State| &mut state.group_edit)
        .on_key_preview(|state: &mut State, event, _| {
            if event.key == Key::Enter {
                state.save_group();
                true
            } else if event.key == Key::Escape {
                state.group_editor_open = false;
                true
            } else {
                false
            }
        })
        .build(kit)
        .key("group-editor-input");
    Some(
        el()
            .key("group-editor-overlay")
            .absolute(420.0, 250.0)
            .w(440.0)
            .radius(kit.radius.lg)
            .fill(kit.c.layer_03)
            .border(1.0, kit.c.border_base)
            .padding(20.0)
            .child(col().gap(12.0)
                .child(text("新建分组").font(kit.ty.body_medium).color(kit.c.text_base))
                .child(input)
                .child(row().gap(8.0).child(el().grow(1.0))
                    .child(Button::new("取消").variant(ButtonVariant::Ghost).on_press(|state: &mut State| state.group_editor_open = false).build(kit))
                    .child(Button::new("保存").variant(ButtonVariant::Contrast).on_press(|state: &mut State| state.save_group()).build(kit))))
    )
}

fn connection_editor_overlay(state: &State, kit: &Kit) -> Option<El> {
    if !state.connection_editor_open { return None }
    let name = TextInput::new(&state.connection_name_edit)
        .label("名称")
        .placeholder("例如：月团团生产服务器")
        .on_edit(|state: &mut State| &mut state.connection_name_edit)
        .build(kit)
        .key("connection-name");
    let host = TextInput::new(&state.connection_host_edit)
        .label("地址")
        .placeholder("服务器地址或 IP")
        .on_edit(|state: &mut State| &mut state.connection_host_edit)
        .build(kit)
        .key("connection-host");
    let port = TextInput::new(&state.connection_port_edit)
        .label("端口")
        .placeholder("22")
        .on_edit(|state: &mut State| &mut state.connection_port_edit)
        .build(kit)
        .key("connection-port");
    let user = TextInput::new(&state.connection_user_edit)
        .label("用户名")
        .placeholder("root")
        .on_edit(|state: &mut State| &mut state.connection_user_edit)
        .build(kit)
        .key("connection-user");
    let secret = TextInput::new(&state.connection_password_edit)
        .label("密码")
        .placeholder("可选")
        .secure()
        .on_edit(|state: &mut State| &mut state.connection_password_edit)
        .build(kit)
        .key("connection-password");
    let note = TextInput::new(&state.connection_note_edit)
        .label("备注")
        .placeholder("可选")
        .on_edit(|state: &mut State| &mut state.connection_note_edit)
        .build(kit)
        .key("connection-note");
    let remote_desktop_editor = matches!(state.protocol_page, ProtocolPage::Rdp | ProtocolPage::Vnc);
    let section_tabs = remote_desktop_editor.then(|| row().w_full().gap(6.0)
        .child(Button::new("基础").variant(if state.connection_editor_section == 0 { ButtonVariant::Contrast } else { ButtonVariant::GhostMuted }).on_press(|state: &mut State| state.connection_editor_section = 0).build(kit))
        .child(Button::new("显示").variant(if state.connection_editor_section == 1 { ButtonVariant::Contrast } else { ButtonVariant::GhostMuted }).on_press(|state: &mut State| state.connection_editor_section = 1).build(kit))
        .child(Button::new("高级").variant(if state.connection_editor_section == 2 { ButtonVariant::Contrast } else { ButtonVariant::GhostMuted }).on_press(|state: &mut State| state.connection_editor_section = 2).build(kit)));
    let section_hint = if !remote_desktop_editor || state.connection_editor_section == 0 {
        text("基础").font(kit.ty.text_small).color(kit.c.text_muted)
    } else if state.connection_editor_section == 1 {
        text(if state.protocol_page == ProtocolPage::Vnc { "显示与画质" } else { "显示、分辨率与色深" }).font(kit.ty.text_small).color(kit.c.text_muted)
    } else {
        text("高级连接选项").font(kit.ty.text_small).color(kit.c.text_muted)
    };
    let section_content = if !remote_desktop_editor || state.connection_editor_section == 0 {
        col().w_full().gap(10.0).child(name).child(row().w_full().gap(10.0).child(host).child(port)).child(user).child(secret).child(note)
    } else if state.connection_editor_section == 1 {
        col().w_full().gap(10.0)
            .child(text(if state.protocol_page == ProtocolPage::Vnc { "认证方式：VNC 密码" } else { "认证方式：用户名 + 密码" }).font(kit.ty.text_small).color(kit.c.text_muted))
            .child(text(if state.protocol_page == ProtocolPage::Vnc { "画质、压缩和缩放参数将在远程桌面 worker 接入后使用" } else { "分辨率和色深参数将在 RDP worker 接入后使用" }).font(kit.ty.text_small).color(kit.c.text_faint))
    } else {
        col().w_full().gap(10.0)
            .child(text("跳板链与代理配置可在 SSH 连接编辑器中设置" ).font(kit.ty.text_small).color(kit.c.text_muted))
            .child(text("RDP/VNC 跳板路由目前会被配置校验明确拒绝，避免静默直连" ).font(kit.ty.text_small).color(kit.c.text_faint))
    };
    Some(
        el()
            .key("connection-editor-overlay")
            .absolute(180.0, 60.0)
            .w(760.0)
            .h(700.0)
            .radius(kit.radius.lg)
            .fill(kit.c.bg_base)
            .border(1.0, kit.c.border_base)
            .padding(20.0)
            .child(col().w_full().h_full().gap(12.0)
                .child(row().w_full().center_y()
                    .child(text(format!("新建{}连接", state.protocol_page.label())).font(kit.ty.body_medium).color(kit.c.text_base))
                    .child(el().grow(1.0))
                    .child(Button::new("×").variant(ButtonVariant::Ghost).on_press(|state: &mut State| state.connection_editor_open = false).build(kit)))
                .children(section_tabs)
                .child(section_hint)
                .child(section_content)
                .child(el().grow(1.0))
                .child(row().w_full().gap(8.0)
                    .child(el().grow(1.0))
                    .child(Button::new("取消").variant(ButtonVariant::Ghost).on_press(|state: &mut State| state.connection_editor_open = false).build(kit))
                    .child(Button::new("保存").variant(ButtonVariant::Contrast).on_press(|state: &mut State| state.save_connection()).build(kit))))
    )
}

fn credential_overlay(state: &State, kit: &Kit) -> Option<El> {
    let Some((_, host, _)) = &state.pending_credential else {
        return None;
    };
    let user = TextInput::new(&state.credential_user)
        .label("用户名")
        .placeholder("用户名")
        .on_edit(|state: &mut State| &mut state.credential_user)
        .build(kit)
        .key("credential-user");
    let secret = TextInput::new(&state.credential_secret)
        .label("密码")
        .placeholder("密码")
        .secure()
        .on_edit(|state: &mut State| &mut state.credential_secret)
        .build(kit)
        .key("credential-secret");
    Some(
        el()
            .key("credential-overlay")
            .absolute(330.0, 150.0)
            .w(620.0)
            .radius(kit.radius.lg)
            .fill(kit.c.layer_03)
            .border(1.0, kit.c.warning.border)
            .padding(20.0)
            .child(col().gap(12.0)
                .child(text("SSH 凭据").font(kit.ty.body_medium).color(kit.c.text_base))
                .child(text(format!("请输入 {host} 的登录凭据")).font(kit.ty.body).color(kit.c.text_muted))
                .child(user)
                .child(secret)
                .child(row().gap(8.0).child(el().grow(1.0))
                    .child(Button::new("取消").variant(ButtonVariant::Ghost).on_press(|state: &mut State| state.answer_credentials(false)).build(kit))
                    .child(Button::new("继续连接").variant(ButtonVariant::Contrast).on_press(|state: &mut State| state.answer_credentials(true)).build(kit))))
    )
}

fn mfa_overlay(state: &State, kit: &Kit) -> Option<El> {
    let Some((_, prompt, echo, _)) = &state.pending_mfa else {
        return None;
    };
    let mut input = TextInput::new(&state.mfa_edit)
        .label("验证码")
        .placeholder("输入验证码")
        .on_edit(|state: &mut State| &mut state.mfa_edit);
    if !*echo {
        input = input.secure();
    }
    let input = input.build(kit).key("mfa-input");
    Some(
        el()
            .key("mfa-overlay")
            .absolute(330.0, 180.0)
            .w(620.0)
            .radius(kit.radius.lg)
            .fill(kit.c.layer_03)
            .border(1.0, kit.c.warning.border)
            .padding(20.0)
            .child(col().gap(12.0)
                .child(text("MFA 验证").font(kit.ty.body_medium).color(kit.c.text_base))
                .child(text(prompt.clone()).font(kit.ty.body).color(kit.c.text_muted))
                .child(input)
                .child(row().gap(8.0).child(el().grow(1.0))
                    .child(Button::new("取消").variant(ButtonVariant::Ghost).on_press(|state: &mut State| state.answer_mfa(false)).build(kit))
                    .child(Button::new("提交").variant(ButtonVariant::Contrast).on_press(|state: &mut State| state.answer_mfa(true)).build(kit))))
    )
}

fn paste_overlay(state: &State, kit: &Kit) -> Option<El> {
    let paste_text = state.pending_paste.as_ref()?;
    let preview: String = paste_text.chars().take(4000).collect();
    Some(
        el()
            .key("paste-overlay")
            .absolute(280.0, 130.0)
            .w(700.0)
            .h(520.0)
            .radius(kit.radius.lg)
            .fill(kit.c.layer_03)
            .border(1.0, kit.c.warning.border)
            .padding(20.0)
            .child(col().w_full().h_full().gap(12.0)
                .child(text("确认粘贴").font(kit.ty.body_medium).color(kit.c.text_base))
                .child(text(format!("这段内容包含多行或较大文本，共 {} 字符。发送后可能立即执行命令。", paste_text.chars().count())).font(kit.ty.text_small).color(kit.c.warning.fg))
                .child(col().key("paste-preview").w_full().grow(1.0).min_h(0.0).fill(kit.c.bg_deep).padding(12.0).child(text(preview).font(kit.ty.mono).color(kit.c.text_muted)))
                .child(row().w_full().gap(8.0)
                    .child(el().grow(1.0))
                    .child(Button::new("取消").variant(ButtonVariant::Ghost).on_press(|state: &mut State| state.confirm_paste(false)).build(kit))
                    .child(Button::new("粘贴").variant(ButtonVariant::Contrast).on_press(|state: &mut State| state.confirm_paste(true)).build(kit))))
    )
}

fn sftp_delete_overlay(state: &State, kit: &Kit) -> Option<El> {
    let path = state.pending_sftp_delete.as_ref()?;
    Some(
        el()
            .key("sftp-delete-overlay")
            .absolute(380.0, 260.0)
            .w(520.0)
            .radius(kit.radius.lg)
            .fill(kit.c.layer_03)
            .border(1.0, kit.c.warning.border)
            .padding(20.0)
            .child(col().gap(12.0)
                .child(text("确认删除远程条目").font(kit.ty.body_medium).color(kit.c.text_base))
                .child(text(path.clone()).font(kit.ty.mono).color(kit.c.text_muted))
                .child(text("删除操作会直接发送到当前 SFTP 会话，请确认目标路径。" ).font(kit.ty.text_small).color(kit.c.warning.fg))
                .child(row().w_full().gap(8.0)
                    .child(el().grow(1.0))
                    .child(Button::new("取消").variant(ButtonVariant::Ghost).on_press(|state: &mut State| state.confirm_sftp_delete(false)).build(kit))
                    .child(Button::new("删除").variant(ButtonVariant::Contrast).on_press(|state: &mut State| state.confirm_sftp_delete(true)).build(kit))))
    )
}

fn sftp_rename_overlay(state: &State, kit: &Kit) -> Option<El> {
    let path = state.pending_sftp_rename.as_ref()?;
    let input = TextInput::new(&state.sftp_rename_edit)
        .label("新名称")
        .placeholder("输入文件名")
        .on_edit(|state: &mut State| &mut state.sftp_rename_edit)
        .build(kit)
        .key("sftp-rename-input");
    Some(
        el()
            .key("sftp-rename-overlay")
            .absolute(360.0, 240.0)
            .w(560.0)
            .radius(kit.radius.lg)
            .fill(kit.c.layer_03)
            .border(1.0, kit.c.border_base)
            .padding(20.0)
            .child(col().gap(12.0)
                .child(text("重命名远程条目").font(kit.ty.body_medium).color(kit.c.text_base))
                .child(text(path.clone()).font(kit.ty.mono).color(kit.c.text_muted))
                .child(input)
                .child(row().w_full().gap(8.0)
                    .child(el().grow(1.0))
                    .child(Button::new("取消").variant(ButtonVariant::Ghost).on_press(|state: &mut State| state.confirm_sftp_rename(false)).build(kit))
                    .child(Button::new("保存").variant(ButtonVariant::Contrast).on_press(|state: &mut State| state.confirm_sftp_rename(true)).build(kit))))
    )
}

fn session_detail(session: &Session) -> String {
    match session.kind {
        SessionKind::Ssh => format!("{}@{}:{}", session.user, session.host, session.port),
        SessionKind::Telnet => format!("telnet://{}:{}", session.host, session.port),
        SessionKind::Serial => format!("{} · {} baud", session.serial_port, session.baud_rate),
        SessionKind::Local => "本地终端".to_string(),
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
    store
        .get(id)
        .cloned()
        .or_else(|| builtin_local_sessions().into_iter().find(|session| session.id == id))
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
        let group_name = display_group(session);
        let Some(group) = groups.iter_mut().find(|group| group.name == group_name) else {
            groups.push(GroupItem {
                name: group_name.to_string(),
                sessions: Vec::new(),
            });
            let group = groups.last_mut().expect("group was just pushed");
            group.sessions.push(SessionItem {
                id: session.id.clone(),
                name: session.name.clone(),
                detail: session_detail(session),
                kind: session.kind,
            });
            continue;
        };
        group.sessions.push(SessionItem {
            id: session.id.clone(),
            name: if session.name.trim().is_empty() {
                session.host.clone()
            } else {
                session.name.clone()
            },
            detail: session_detail(session),
            kind: session.kind,
        });
    }

    groups
}

fn session_row(item: &SessionItem, selected: bool) -> El {
    let id = item.id.clone();
    let payload_id = item.id.clone();
    SidebarRow::new(item.name.clone())
        .subtitle(item.detail.clone())
        .selected(selected)
        .on_select(move |state: &mut State, _| state.select(id.clone()))
        .build(&Kit::neutral(true))
        .key(format!("session-{}", item.id))
        .w_full()
        .h(40.0)
        .long_press_delay(Duration::from_millis(380))
        .drag_threshold(5.0)
        .on_drag_payload(move |_: &State| Some(DragPayload::new(SessionDrag {
            id: payload_id.clone(),
        })))
        .on_payload_drag_start(|state: &mut State, _, _| {
            state.status = "Dragging session".to_string();
        })
        .on_payload_drag_end(|state: &mut State, _, _| {
            state.status = "Drag finished".to_string();
        })
}

fn group_section(state: &State, group: &GroupItem, kit: &Kit) -> El {
    let group_name = group.name.clone();
    let group_name_for_drop = group_name.clone();
    let group_name_for_hover = group_name.clone();
    let group_name_for_toggle = group_name.clone();
    let collapsed = state.collapsed_groups.contains(&group_name);
    let rows = group
        .sessions
        .iter()
        .map(|item| session_row(item, state.selected.as_deref() == Some(item.id.as_str())))
        .collect::<Vec<_>>();
    let mut section = SidebarSection::new(group_name.clone())
        .key(format!("group-{}", group_name))
        .count(group.sessions.len())
        .collapsed(collapsed)
        .on_toggle(move |state: &mut State, _| {
            if !state.collapsed_groups.insert(group_name_for_toggle.clone()) {
                state.collapsed_groups.remove(&group_name_for_toggle);
            }
        })
        .rows(rows)
        .build(kit)
        .accepts_payload(|_: &State, payload| payload.is::<SessionDrag>())
        .on_payload_hover(move |state: &mut State, hover, _| match hover.phase() {
            PayloadHoverPhase::Enter | PayloadHoverPhase::Over => {
                state.drag_over_group = Some(group_name_for_hover.clone());
            }
            PayloadHoverPhase::Leave => {
                if state.drag_over_group.as_deref() == Some(group_name_for_hover.as_str()) {
                    state.drag_over_group = None;
                }
            }
        })
        .on_payload_drop_as(move |state: &mut State, drag: &SessionDrag, _, _| {
            state.move_session_to_group(drag.clone(), group_name_for_drop.clone());
        });
    if state.drag_over_group.as_deref() == Some(group_name.as_str()) {
        section = section.fill(kit.c.pressed);
    }
    section
}

fn protocol_matches(page: ProtocolPage, kind: SessionKind) -> bool {
    match page {
        ProtocolPage::Ssh => matches!(kind, SessionKind::Ssh | SessionKind::Local | SessionKind::Serial),
        ProtocolPage::Telnet => kind == SessionKind::Telnet,
        ProtocolPage::Rdp => kind == SessionKind::Rdp,
        ProtocolPage::Forward => false,
        ProtocolPage::Vnc => kind == SessionKind::Vnc,
    }
}

fn protocol_tabs(state: &State, kit: &Kit) -> El {
    let pages = [ProtocolPage::Ssh, ProtocolPage::Rdp, ProtocolPage::Telnet, ProtocolPage::Forward, ProtocolPage::Vnc];
    let tabs = TabStrip::<State>::new("protocol-tabs", TabOrientation::Horizontal)
        .tabs(pages.into_iter().map(|page| {
            TabItem::<State>::new(page.label(), page.label()).closable(false)
        }))
        .active(Some(state.protocol_page.label()))
        .overflow(TabOverflow::ShrinkThenScroll {
            min_width: 92.0,
            max_width: 180.0,
            pinned_width: 92.0,
            fade_width: 16.0,
        })
        .scroll_x_wheel(true)
        .on_select(|state: &mut State, id, _| {
            state.protocol_page = match id {
                "RDP" => ProtocolPage::Rdp,
                "Telnet" => ProtocolPage::Telnet,
                "隧道" => ProtocolPage::Forward,
                "VNC" => ProtocolPage::Vnc,
                _ => ProtocolPage::Ssh,
            };
            state.selected = None;
            state.workspace = Workspace::Manager;
            state.status = format!("{} 工作台", state.protocol_page.label());
        })
        .build(kit)
        .key("protocol-tabs")
        .h_full();
    row()
        .key("protocol-bar")
        .w_full()
        .h(52.0)
        .padding(8.0)
        .fill(kit.c.bg_deep)
        .child(tabs)
}

fn filtered_groups(state: &State) -> Vec<GroupItem> {
    let query = state.session_search.text.trim().to_lowercase();
    state.groups.iter().filter_map(|group| {
        let sessions = group.sessions.iter().filter(|session| {
            let scope_matches = match state.browse_scope {
                BrowseScope::All => true,
                BrowseScope::Favorites => state.store.borrow().is_session_favorite(&session.id),
                BrowseScope::Recent => state.store.borrow().session_recent().iter().any(|id| id == &session.id),
            };
            scope_matches && protocol_matches(state.protocol_page, session.kind)
                && (query.is_empty()
                    || session.name.to_lowercase().contains(&query)
                    || session.detail.to_lowercase().contains(&query))
        }).cloned().collect::<Vec<_>>();
        (!sessions.is_empty() || query.is_empty()).then_some(GroupItem {
            name: group.name.clone(),
            sessions,
        })
    }).collect()
}

fn session_sidebar(state: &State, groups: &[GroupItem], kit: &Kit, show_search: bool) -> El {
    let search = show_search.then(|| TextInput::new(&state.session_search)
        .placeholder("搜索会话或地址")
        .on_edit(|state: &mut State| &mut state.session_search)
        .build(kit)
        .key("session-search"));
    let header = col()
        .w_full()
        .gap(8.0)
        .child(row().w_full().gap(6.0)
            .child(Button::new("☰ 收起").variant(ButtonVariant::GhostMuted).build(kit).h(34.0))
            .child(Button::new("刷新").variant(ButtonVariant::GhostMuted).on_press(|state: &mut State| { state.refresh(); state.status = "列表已刷新".to_string(); }).build(kit).h(34.0))
            .child(Button::new("+ 分组").variant(ButtonVariant::GhostMuted).on_press(|state: &mut State| state.open_group_editor()).build(kit).h(34.0))
            .child(Button::new("+ SSH").variant(ButtonVariant::GhostMuted).on_press(|state: &mut State| state.open_connection_editor()).build(kit).h(34.0)))
        .children(search);
    groups.iter().map(|group| group_section(state, group, kit))
        .fold(Sidebar::new().label("全部").header(header), |sidebar, section| sidebar.child(section))
        .build(kit)
}

fn manager_rows(state: &State) -> Vec<SessionItem> {
    let mut rows: Vec<_> = filtered_groups(state).into_iter().flat_map(|group| group.sessions).collect();
    if let Some((column, direction)) = state.connection_table.sort() {
        rows.sort_by(|left, right| {
            let ordering = match column {
                "name" => left.name.cmp(&right.name),
                "address" => left.detail.cmp(&right.detail),
                "system" => format!("{:?}", left.kind).cmp(&format!("{:?}", right.kind)),
                _ => std::cmp::Ordering::Equal,
            };
            direction.apply(ordering)
        });
    }
    rows
}

fn connection_table(state: &State, _groups: &[GroupItem], kit: &Kit) -> El {
    let rows = manager_rows(state);
    if rows.is_empty() {
        return col().key("connection-table-empty").w_full().h_full().min_h(0.0).radius(kit.radius.md).fill(kit.c.bg_base)
            .padding(70.0)
            .child(text(state.protocol_page.empty_title()).font(kit.ty.body_medium).color(kit.c.text_base))
            .child(text(format!("点击右上角“{}”按钮添加首个连接。", state.protocol_page.new_label())).font(kit.ty.text_small).color(kit.c.text_muted));
    }
    let cell_kit = kit.clone();
    let table = Table::new(
        |state: &State| &state.connection_table,
        |state: &mut State| &mut state.connection_table,
        |state: &State| manager_rows(state).len(),
        |state: &State, index| Cow::Owned(manager_rows(state)[index].id.clone()),
    )
        .key("connection-table")
        .name("连接列表")
        .column(TableColumn::new("favorite", "收藏").width(62.0).resizable(false))
        .column(TableColumn::new("system", "系统").width(76.0).resizable(false))
        .column(TableColumn::new("latency", "延迟").width(84.0).resizable(false))
        .column(TableColumn::new("name", "名称").flex(2.0).min(180.0).sortable())
        .column(TableColumn::new("address", "地址").flex(2.0).min(160.0).sortable())
        .column(TableColumn::new("info", "信息").flex(1.0).min(130.0))
        .column(TableColumn::new("operation", "操作").width(220.0).resizable(false).align(Align::End))
        .cell(move |state: &State, index, column| {
            let item = manager_rows(state)[index].clone();
            let system = match item.kind {
                SessionKind::Local => "本地",
                SessionKind::Telnet => "Telnet",
                SessionKind::Serial => "串口",
                SessionKind::Ssh => "SSH",
                SessionKind::Rdp => "RDP",
                SessionKind::Vnc => "VNC",
            };
            match column {
                "favorite" => {
                    let id = item.id.clone();
                    Cell::el(Button::new(if state.store.borrow().is_session_favorite(&item.id) { "★" } else { "☆" })
                        .variant(ButtonVariant::GhostMuted)
                        .on_press(move |state: &mut State| state.toggle_favorite(id.clone()))
                        .build(&cell_kit))
                }
                "system" => Cell::text(system),
                "latency" => Cell::text("—").muted(),
                "name" => Cell::text(item.name),
                "address" => Cell::text(item.detail).mono(),
                "info" => Cell::text(if state.handles.contains_key(&item.id) { "已连接" } else { "" }).muted(),
                "operation" => {
                    let id = item.id.clone();
                    let connect_id = id.clone();
                    let edit_id = id.clone();
                    let connected = state.handles.contains_key(&id);
                    Cell::el(rune::row()
                        .gap(4.0)
                        .items_center()
                        .child(Button::new(if connected { "打开" } else { "连接" })
                            .variant(ButtonVariant::Contrast)
                            .skin_with(|skin: ButtonSkin| skin
                                .fill(Color { r: 0.12, g: 0.62, b: 0.34, a: 1.0 })
                                .ink(Color::WHITE)
                                .icon(Color::WHITE))
                            .on_press(move |state: &mut State| {
                                state.select(connect_id.clone());
                                state.connect_selected();
                            })
                             .build(&cell_kit)
                             .h(40.0)
                             .w(72.0))
                        .child(Button::new("编辑")
                            .variant(ButtonVariant::GhostMuted)
                            .on_press(move |state: &mut State| state.edit_connection(edit_id.clone()))
                             .build(&cell_kit)
                             .h(40.0)
                             .w(52.0)))
                }
                _ => Cell::text(""),
            }
        })
        .on_select(|state: &mut State, id, _| state.select(id.to_string()))
        .on_open(|state: &mut State, id, _| { state.select(id.to_string()); state.connect_selected(); })
        .on_sort(|_: &mut State, _: &str, _: SortDir, _| {})
        .style(TableStyle { row_height: 54.0, header_height: 48.0, cell_pad: 14.0, ..TableStyle::from_kit(kit) })
        .zebra(true)
        .build(state, kit)
        .w_full()
        .h_full()
        .min_h(0.0);
    col().key("connection-table-frame").w_full().h_full().min_h(0.0).radius(kit.radius.md).fill(kit.c.bg_base).child(table)
}

fn manager_workspace(state: &State, kit: &Kit) -> El {
    let groups = filtered_groups(state);
    let new_label = state.protocol_page.new_label();
    let manager_search = TextInput::new(&state.session_search)
        .placeholder("ssh root@* / 搜索")
        .on_edit(|state: &mut State| &mut state.session_search)
        .build(kit)
        .w(280.0)
        .key("manager-search");
    let toolbar = row()
        .key("manager-toolbar")
        .w_full()
        .h(52.0)
        .gap(10.0)
        .center_y()
        .child(text("最近连接").font(kit.ty.body_medium).color(kit.c.text_base))
        .child(manager_search)
        .child(el().w(14.0))
        .child(Button::new("全部").variant(if state.browse_scope == BrowseScope::All { ButtonVariant::Contrast } else { ButtonVariant::GhostMuted }).on_press(|state: &mut State| state.browse_scope = BrowseScope::All).build(kit).h(36.0))
        .child(Button::new("收藏").variant(if state.browse_scope == BrowseScope::Favorites { ButtonVariant::Contrast } else { ButtonVariant::GhostMuted }).on_press(|state: &mut State| state.browse_scope = BrowseScope::Favorites).build(kit).h(36.0))
        .child(Button::new("最近").variant(if state.browse_scope == BrowseScope::Recent { ButtonVariant::Contrast } else { ButtonVariant::GhostMuted }).on_press(|state: &mut State| state.browse_scope = BrowseScope::Recent).build(kit).h(36.0))
        .child(el().grow(1.0))
        .child(Button::new("刷新").variant(ButtonVariant::Ghost).on_press(|state: &mut State| { state.refresh(); state.status = "列表已刷新".to_string(); }).build(kit).h(36.0))
        .child(Button::new(new_label)
            .variant(ButtonVariant::Contrast)
            .skin_with(|skin: ButtonSkin| skin
                .fill(Color { r: 0.12, g: 0.62, b: 0.34, a: 1.0 })
                .ink(Color::WHITE)
                .icon(Color::WHITE))
            .on_press(|state: &mut State| state.open_connection_editor())
            .build(kit).h(36.0).min_w(132.0));
    row().key("manager-body").w_full().h_full().gap(16.0)
        .child(col().key("manager-sidebar").w(316.0).h_full().child(session_sidebar(state, &groups, kit, false)))
        .child(col().key("manager-content").w_full().h_full().grow(1.0).gap(12.0)
            .child(toolbar)
            .child(connection_table(state, &groups, kit)))
}

fn workspace_rail(state: &State, kit: &Kit) -> El {
    col()
        .key("workspace-rail")
        .w(72.0)
        .h_full()
        .gap(10.0)
        .padding(8.0)
        .fill(kit.c.bg_deep)
        .child(Button::new("连")
            .variant(if state.workspace == Workspace::Manager { ButtonVariant::Contrast } else { ButtonVariant::GhostMuted })
            .on_press(|state: &mut State| state.show_manager())
            .build(kit)
            .h(40.0)
            .key("rail-manager"))
        .child(Button::new("终")
            .variant(if state.workspace == Workspace::Terminal { ButtonVariant::Contrast } else { ButtonVariant::GhostMuted })
            .on_press(|state: &mut State| state.show_terminal())
            .build(kit)
            .h(40.0)
            .key("rail-terminal"))
        .child(el().grow(1.0))
        .child(Button::new("设")
            .variant(ButtonVariant::GhostMuted)
            .on_press(|state: &mut State| state.status = "设置工作台正在接入".to_string())
            .build(kit)
            .h(40.0)
            .key("rail-settings"))
}

fn terminal_workspace(state: &State, kit: &Kit) -> El {
    let selected = state.selected_session();
    let title = selected.map(|session| session.name.as_str()).unwrap_or("选择一个会话");
    let detail = selected.map(|session| session.detail.as_str()).unwrap_or("终端");
    let active_screen = state.selected.as_deref().and_then(|id| state.terminal_screens.get(id));
    let active_output = state.selected.as_deref().and_then(|id| state.terminal_outputs.get(id)).map(String::as_str).unwrap_or("");
    #[cfg(feature = "remote-desktop")]
    let active_pixels = state.selected.as_deref().and_then(|id| state.desktop_pixels.get(id)).cloned();
    #[cfg(feature = "remote-desktop")]
    let terminal_content = if let Some(pixels) = active_pixels {
        el().key("remote-desktop-surface").w_full().h_full().pixels(&pixels)
    } else {
        match active_screen {
            Some(screen) => terminal_grid(screen, kit),
            None => text(active_output).font(kit.ty.mono).color(kit.c.text_faint),
        }
    };
    #[cfg(not(feature = "remote-desktop"))]
    let terminal_content = match active_screen {
        Some(screen) => terminal_grid(screen, kit),
        None => text(active_output).font(kit.ty.mono).color(kit.c.text_faint),
    };
    let terminal_layout_id = state.selected.clone();
    let terminal_drag_id = state.selected.clone();
    let command_input = TextInput::new(&state.command_edit)
        .label("Command")
        .placeholder("输入命令，按 Enter 发送")
        .on_edit(|state: &mut State| &mut state.command_edit)
        .on_key_preview(|state: &mut State, event, _| {
            if event.key == Key::Enter { state.submit_command(); true } else { false }
        })
        .build(kit)
        .key("command-input");
    let restart_button = state.restart_ready.then(|| Button::new("立即重启").variant(ButtonVariant::Contrast)
        .on_press(|state: &mut State| state.restart_after_update()).build(kit));
    let download_button = state.update_offer.is_some().then(|| Button::new("下载更新").variant(ButtonVariant::Contrast)
        .on_press(|state: &mut State| state.download_update()).build(kit));
    let terminal_find = TextInput::new(&state.terminal_find_edit)
        .placeholder("查找终端输出")
        .on_edit(|state: &mut State| &mut state.terminal_find_edit)
        .on_key_preview(|state: &mut State, event, _| {
            if event.key == Key::Enter { state.find_terminal(); true } else { false }
        })
        .build(kit)
        .key("terminal-find");
    let toggle_panel = |panel: AuxPanel| Button::new(match panel { AuxPanel::Sftp => "SFTP", AuxPanel::Tunnels => "转发", AuxPanel::Resources => "资源", AuxPanel::None => "" })
        .variant(if state.aux_panel == panel { ButtonVariant::Contrast } else { ButtonVariant::GhostMuted })
        .on_press(move |state: &mut State| { state.aux_panel = if state.aux_panel == panel { AuxPanel::None } else { panel }; })
        .build(kit);
    let main = col().key("terminal-workspace").w_full().h_full().grow(1.0).padding(20.0).gap(12.0)
        .child(row().w_full().center_y().child(text(title).font(kit.ty.body_medium).color(kit.c.text_base)).child(text(detail).font(kit.ty.text_small).color(kit.c.text_muted)).child(el().grow(1.0)).child(toggle_panel(AuxPanel::Sftp)).child(toggle_panel(AuxPanel::Tunnels)).child(toggle_panel(AuxPanel::Resources)).child(Button::new("刷新").variant(ButtonVariant::Ghost).build(kit)).child(Button::new("断开").variant(ButtonVariant::Ghost).on_press(|state: &mut State| {
            if let Some(id) = state.selected.clone() {
                if let Some(handle) = state.handles.remove(&id) { handle.close(); }
                #[cfg(feature = "remote-desktop")]
                if let Some(handle) = state.vnc_handles.remove(&id) { let _ = handle.close(); }
            }
        }).build(kit)))
        .child(tab_strip(state, kit))
        .child(col().key("terminal-surface").w_full().grow(1.0).min_h(0.0).radius(kit.radius.md).fill(kit.c.bg_deep).padding(14.0)
            .focusable(true)
            .ime_cursor()
            .on_press(|_: &mut State, tx: &mut Tx| tx.focus("terminal-surface", true))
            .on_wheel(|state: &mut State, event, _| {
                let Some(id) = state.selected.clone() else { return false };
                let col = (event.x.max(0.0) / TERMINAL_CELL_WIDTH).floor() as i32;
                let row = (event.y.max(0.0) / TERMINAL_CELL_HEIGHT).floor() as i32;
                if state.send_terminal_mouse(&id, if event.dy < 0.0 { 64 } else { 65 }, false, col, row) {
                    return true;
                }
                let Some(buffer) = state.term_buffers.get(&id) else { return false };
                let Ok(mut buffer) = buffer.lock() else { return false };
                let moved = buffer.scroll_by_lines((-event.dy / TERMINAL_CELL_HEIGHT).clamp(-24.0, 24.0));
                if moved {
                    state.terminal_screens.insert(id, buffer.render());
                }
                moved
            })
            .on_layout(move |state: &mut State, rect| {
                if let Some(id) = terminal_layout_id.as_deref() {
                    state.resize_terminal_tab(id, rect[2], rect[3]);
                }
            })
            .on_drag(move |state: &mut State, drag, tx| {
                let Some(id) = terminal_drag_id.as_deref() else { return };
                let (cols, rows) = state.terminal_sizes.get(id).copied().unwrap_or((120, 40));
                let col = ((drag.x.max(0.0) / TERMINAL_CELL_WIDTH).floor() as u16).min(cols.saturating_sub(1));
                let row = ((drag.y.max(0.0) / TERMINAL_CELL_HEIGHT).floor() as u16).min(rows.saturating_sub(1));
                match drag.phase {
                    Phase::Down if state.send_terminal_mouse(id, 0, false, i32::from(col), i32::from(row)) => return,
                    Phase::Move if state.send_terminal_mouse(id, 32, false, i32::from(col), i32::from(row)) => return,
                    Phase::Up if state.send_terminal_mouse(id, 0, true, i32::from(col), i32::from(row)) => return,
                    _ => {}
                }
                let Some(buffer) = state.term_buffers.get(id) else { return };
                let Ok(mut buffer) = buffer.lock() else { return };
                match drag.phase {
                    Phase::Down => buffer.begin_selection(row, col, false, false),
                    Phase::Move => buffer.extend_selection(row, col),
                    Phase::Up if !drag.cancelled() => {
                        if let Some(selected) = buffer.finish_selection() {
                            tx.copy(selected.clone());
                            state.status = format!("已复制终端文本（{} 字符）", selected.chars().count());
                        }
                    }
                    Phase::Up => buffer.clear_selection(),
                }
                let rendered = buffer.render();
                drop(buffer);
                state.terminal_screens.insert(id.to_string(), rendered);
            })
            .on_key_preview(|state: &mut State, event, tx| state.send_terminal_key(event, tx))
            .child(terminal_content))
        .child(row().w_full().gap(8.0).child(terminal_find).child(Button::new("查找").variant(ButtonVariant::Ghost).on_press(|state: &mut State| state.find_terminal()).build(kit)).child(command_input).child(Button::new("发送").variant(ButtonVariant::Contrast).on_press(|state: &mut State| state.submit_command()).build(kit)))
        .child(col().key("update-card").w_full().gap(6.0).radius(kit.radius.md).fill(kit.c.layer_01).padding(10.0)
            .child(row().w_full().center_y()
                .child(text(state.update_status.clone()).font(kit.ty.text_small).color(kit.c.text_muted))
                .child(el().grow(1.0))
                .child(Button::new("检查更新").variant(ButtonVariant::Ghost).on_press(|state: &mut State| state.check_updates()).build(kit))
                .children(download_button)
                .children(restart_button))
            .children(state.update_progress.map(|value| Progress::new(Some(value)).show_value().build(kit).key("update-progress"))))
        .child(text(state.status.clone()).font(kit.ty.text_xsmall).color(kit.c.text_faint));
    let left_side = match state.aux_panel {
        AuxPanel::Sftp => Some(col().key("aux-sftp").w(340.0).h_full().padding(12.0).child(sftp_panel(state, kit))),
        _ => None,
    };
    let right_side = match state.aux_panel {
        AuxPanel::Tunnels => Some(col().key("aux-tunnels").w(340.0).h_full().padding(12.0).child(tunnel_panel(state, kit))),
        AuxPanel::Resources => Some(col().key("aux-resources").w(340.0).h_full().padding(12.0).child(resource_panel(state, kit))),
        _ => None,
    };
    let workspace = row().key("terminal-workspace-row").w_full().h_full().children(left_side).child(main).children(right_side);
    row().key("terminal-shell").w_full().h_full().child(col().w(300.0).h_full().child(session_sidebar(state, &filtered_groups(state), kit, true))).child(workspace)
}

fn view(state: &State, _: &mut Cx<State>) -> El {
    let kit = Kit::neutral(true);
    let body = match state.workspace {
        Workspace::Manager => manager_workspace(state, &kit),
        Workspace::Terminal => terminal_workspace(state, &kit),
    };
    let overlay = host_key_overlay(state, &kit)
        .or_else(|| credential_overlay(state, &kit))
        .or_else(|| mfa_overlay(state, &kit))
        .or_else(|| paste_overlay(state, &kit))
        .or_else(|| sftp_delete_overlay(state, &kit))
        .or_else(|| sftp_rename_overlay(state, &kit))
        .or_else(|| file_view_overlay(state, &kit))
        .or_else(|| connection_editor_overlay(state, &kit))
        .or_else(|| group_editor_overlay(state, &kit));
    let shell = col().key("rune-shell").w_full().h_full().fill(kit.c.page)
        .child(protocol_tabs(state, &kit))
        .child(row().key("rune-content-row").w_full().h_full().child(workspace_rail(state, &kit)).child(col().w_full().h_full().grow(1.0).child(body)));
    match overlay { Some(overlay) => shell.child(overlay), None => shell }
}

pub(crate) fn run() -> Result<()> {
    let store = ConfigStore::load().context("load XenTerm sessions for the Rune shell")?;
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
        ..AppSpec::new(
            "XenTerm",
            RUNE_WINDOW_SIZE,
            initial_state,
            view,
        )
    };
    let app = App::new(spec).on_ime(|state: &mut State, event, _| state.handle_ime(event));
    let handle = app.handle();
    app.init(move || {
        let mut state = initial_state();
        state.app_handle = Some(handle.clone());
        state
    })
    .run();
    Ok(())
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
        let payload = SessionDrag { id: "stable-id".to_string() };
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
            .on_drag_payload(|_: &DragProbe| Some(DragPayload::new(SessionDrag { id: "source".into() })))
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
        let mut runtime = Runtime::new(DragProbe::default(), drag_probe_view, (400.0, 100.0), Env::new(true, 1.0));
        runtime.frame(0.0);
        let (source_x, source_y) = runtime.find("source").expect("source row is mounted");
        let (target_x, target_y) = runtime.find("target").expect("target group is mounted");
        runtime.pointer_down(source_x, source_y);
        runtime.pointer_move(source_x + 20.0, source_y);
        assert!(runtime.is_app_dragging(), "source row should enter Rune payload drag");
        runtime.pointer_move(target_x, target_y);
        runtime.frame(2.0 / 60.0);
        runtime.pointer_up(target_x, target_y);
        runtime.frame(1.0 / 60.0);
        assert_eq!(runtime.state.starts, 1);
        assert_eq!(runtime.state.drops, 1);
    }
}
