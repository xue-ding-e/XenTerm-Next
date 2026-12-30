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
mod panes;
mod prompts;
mod quick;
mod split;
mod terminal_grid;
mod terminal_shortcuts;
mod theme;
mod update;
#[cfg(feature = "remote-desktop")]
mod viewer;
mod workspace;

#[cfg(test)]
mod ssh_e2e;
#[cfg(test)]
mod telnet_e2e;
#[cfg(all(test, feature = "remote-desktop"))]
mod vnc_e2e;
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

/// Measured by resizing the native reference window in both axes. Rune
/// converts these logical client dimensions to the current monitor's DPI.
const RUNE_MIN_WINDOW_SIZE: (f32, f32) = (700., 500.);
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
    shell_directory: Option<String>,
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
    endpoint: Option<split::Endpoint>,
    // Keep edit history and selections with the PTY. A new connection,
    // including a reconnect under the same tab ID, starts with blank inputs.
    command_edit: TextEdit,
    show_command: bool,
    find_edit: Option<TextEdit>,
    clipboard_reads: std::collections::VecDeque<terminal_shortcuts::PendingPaste>,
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
    panes: panes::Panes,
    maximized_pane: Option<String>,
    drag_over_group: Option<String>,
    nav_hint: Option<(&'static str, &'static str)>,
    status: String,
    terminal_sizes: HashMap<String, (u16, u16)>,
    grid_cache: RefCell<HashMap<String, terminal_grid::GridCache>>,
    zoom: crate::core::FontZoom,
    session_search: TextEdit,
    editor: editor::Editor,
    term_buffers: HashMap<String, Arc<Mutex<TermBuffer>>>,
    terminal_screens: HashMap<String, BuiltScreen>,
    sftp_pending: HashMap<String, (Session, Vec<Session>)>,
    sftp_handles: HashMap<String, SftpHandle>,
    sftp_views: HashMap<String, SftpTabState>,
    session_aux: HashMap<String, SessionAuxState>,
    update: update::Panel,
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
        let base = TerminalMetrics::configured_size(&store.borrow());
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
            panes: panes::Panes::default(),
            maximized_pane: None,
            drag_over_group: None,
            nav_hint: None,
            status: "Rune shell ready".to_string(),
            terminal_sizes: HashMap::new(),
            grid_cache: Default::default(),
            zoom: crate::core::FontZoom::new(i32::from(base)),
            session_search: TextEdit::default(),
            editor: editor::Editor::default(),
            term_buffers: HashMap::new(),
            terminal_screens: HashMap::new(),
            sftp_pending: HashMap::new(),
            sftp_handles: HashMap::new(),
            sftp_views: HashMap::new(),
            session_aux: HashMap::new(),
            update: update::Panel::new(crate::version::VERSION),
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
        drop(store);
        self.reconcile_rows();
        if self.selected.as_ref().is_some_and(|selected| {
            !self.groups.iter().any(|group| {
                group
                    .sessions
                    .iter()
                    .any(|session| session.id == self.panes.source(selected))
            })
        }) {
            self.selected = None;
        }
    }

    fn select(&mut self, id: String) {
        if self.selected.as_ref() != Some(&id) {
            self.maximized_pane = None;
            if self.manager.popup == Some(manager::Popup::Pane) {
                self.manager.popup = None;
            }
            self.ime_preedit.clear();
            self.cancel_clipboard_reads();
        }
        self.panes.focus(&id);
        self.selected = Some(id);
        self.status = t("已选择会话", "Session selected").to_string();
    }

    fn toggle_favorite(&mut self, id: String) {
        let result = self.store.borrow_mut().toggle_session_favorite(&id);
        if self.browse_scope == BrowseScope::Favorites {
            self.reconcile_rows();
        }
        self.status = match result {
            Ok(()) => t("收藏状态已更新", "Favorites updated").to_string(),
            Err(error) => format!("{} {error}", t("收藏保存失败", "Could not save favorites")),
        };
    }

    fn selected_session(&self) -> Option<&SessionItem> {
        let id = self.panes.source(self.selected.as_deref()?);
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

    /// Inspect the text actually presented by the VT, including wrapping,
    /// erasure and screen switches, rather than a copy of raw wire output.
    #[cfg(test)]
    fn visible_terminal_text(&self, id: &str) -> String {
        self.term_buffers.get(id)
            .and_then(|buf| buf.lock().ok())
            .map(|buf| buf.displayed_text.join("\n"))
            .unwrap_or_default()
    }

    fn active_aux(&self) -> Option<&SessionAuxState> {
        self.selected
            .as_deref()
            .and_then(|id| self.session_aux.get(id))
    }

    fn active_aux_mut(&mut self) -> Option<&mut SessionAuxState> {
        self.session_aux.get_mut(self.selected.as_deref()?)
    }

    fn fill_command(&mut self, command: String) {
        let Some(aux) = self.active_aux_mut() else { return };
        aux.show_command = true;
        aux.command_edit.replace_text(command);
        self.layout.terminal_focus = false;
    }

    fn navigate_sftp(&mut self, path: String) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        self.navigate_sftp_for(&id, path);
    }

    fn navigate_sftp_for(&mut self, id: &str, path: String) {
        let changed = self.sftp_views.get_mut(id).is_some_and(|view| {
            let changed = view.browser.navigate_to(&path);
            if changed {
                view.path = view.browser.current_path().to_string();
                view.entries.clear();
                view.status = format!("{} {}", t("正在读取", "Opening"), view.path);
            }
            changed
        });
        if changed {
            if let Some(handle) = self.sftp_handles.get(id) {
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
        let source = self.panes.source(&session_id).to_owned();
        let Some(mut session) = resolve_ui_session(&self.store.borrow(), &source) else {
            self.status = t(
                "找不到选中的会话",
                "The selected session is no longer saved",
            )
            .to_string();
            return;
        };
        if session_id != source {
            if !split::supports(session.kind) {
                self.status = t(
                    "连接类型已变化，请重新打开连接",
                    "Connection type changed. Open it again.",
                )
                .into();
                return;
            }
        }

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

        if let Some(reason) = desktop_route_error(&session) {
            self.status = reason.into();
            return;
        }
        if matches!(session.kind, SessionKind::Vnc | SessionKind::Rdp) {
            self.layout.disconnected.remove(&session_id);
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

        let mut jump = match self.store.borrow().resolve_jump_chain(&session) {
            Ok(jump) => jump,
            Err(error) => {
                self.status = format!("{} {error}", t("跳板路由无效", "Invalid jump route"));
                return;
            }
        };
        let tab_id = session_id.clone();
        if tab_id != source {
            split::prepare_extra(&mut session, &mut jump);
        }
        self.layout.disconnected.remove(&tab_id);
        let endpoint = split::Endpoint::of(&session, &jump);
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
                endpoint: Some(endpoint),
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
        let Some(aux) = self.active_aux() else { return };
        if !aux.connected {
            self.status = t("连接尚未就绪", "Connection is not ready").into();
            return;
        }
        let command = &aux.command_edit.text;
        if command.trim().is_empty() {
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
        if let Some(aux) = self.active_aux_mut() {
            aux.command_edit.replace_text("");
        }
        self.status = t("已发送输入", "Input sent").to_owned();
    }

    fn find_terminal(&mut self) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        let query = self.active_aux()
            .and_then(|aux| aux.find_edit.as_ref())
            .map(|edit| edit.text.trim().to_owned())
            .unwrap_or_default();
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
        if self.terminal_shortcut(event, tx) {
            return true;
        }
        if !self.handles.contains_key(&session_id) {
            return false;
        }
        // AltGr on Windows produces text with Ctrl and Alt both held. Rune
        // distinguishes it from a shortcut by delivering Text, not Command.
        if let Key::Text(text) = &event.key {
            if cfg!(windows) && event.mods.ctrl && event.mods.alt && !text.is_empty() {
                self.send_terminal_input(&session_id, text.as_bytes().to_vec());
                return true;
            }
        }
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
        self.send_terminal_input(&session_id, bytes);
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
        if !self.handles.contains_key(&id) {
            return false;
        }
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
                    self.send_terminal_input(&id, text.as_bytes().to_vec());
                }
            }
            Ime::Disabled => self.ime_preedit.clear(),
            Ime::Enabled | Ime::Select(_) => {}
        }
        true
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
            SessionEvent::Status(status) if self.selected.as_deref() == Some(tab_id) => {
                self.status = status;
            }
            SessionEvent::RoundTrip(ms) => {
                if let Some(aux) = self.session_aux.get_mut(tab_id) {
                    aux.round_trip_ms = Some(ms);
                }
            }
            SessionEvent::Connected => {
                if let Some(aux) = self.session_aux.get_mut(tab_id) {
                    if !aux.connected {
                        self.store
                            .borrow_mut()
                            .record_session_connection(self.panes.source(tab_id));
                    }
                    aux.connected = true;
                }
                if self.selected.as_deref() == Some(tab_id) {
                    self.status = t("已连接", "Connected").to_string();
                }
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
            }
            SessionEvent::Closed(reason) => {
                // A background tab must not cancel composition in the active
                // one. A delayed IME Disabled cannot clear it after teardown.
                if self.selected.as_deref() == Some(tab_id) {
                    self.ime_preedit.clear();
                    self.cancel_clipboard_reads();
                }
                if let Some(aux) = self.session_aux.get_mut(tab_id) {
                    aux.connected = false;
                }
                self.handles.remove(tab_id);
                self.layout
                    .disconnected
                    .insert(tab_id.to_string(), reason.clone());
                if self.selected.as_deref() == Some(tab_id) {
                    self.status = format!("{} {reason}", t("连接已断开", "Disconnected"));
                }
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
            SessionEvent::CwdChanged(path) => self.remember_shell_directory(tab_id, path),
            SessionEvent::SftpEntries { path, entries } => {
                let view = self.sftp_views.entry(tab_id.to_string()).or_default();
                let initializing = view.path.is_empty();
                view.prepare_listing(&path);
                if view.browser.set_entries(&path, entries.clone()) {
                    view.path = view.browser.current_path().to_string();
                    view.entries = entries;
                    view.status.clear();
                    if initializing {
                        self.follow_shell_directory(tab_id);
                    }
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
                if let Some(view) = self.sftp_views.get_mut(tab_id) {
                    let refresh = view.receive_transfer(id, SftpTransferView {
                        name, is_upload, transferred, total, state, msg,
                    });
                    if refresh {
                        if let Some(handle) = self.sftp_handles.get(tab_id) {
                            handle.list_dir(view.path.clone());
                        }
                    }
                }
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
        if !self.update.begin_restart() {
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
            Err(error) => {
                tracing::warn!("Rune update restart failed: {error:#}");
                self.update.status = update::Status::RestartFailed;
            }
        }
        #[cfg(not(windows))]
        {
            self.update.status = update::Status::RestartUnsupported;
        }
    }

    fn close_and_refocus(&mut self, id: String, tx: &mut Tx) {
        let was_active = self.workspace == Workspace::Terminal && self.selected.as_ref() == Some(&id);
        self.close_tab(id);
        if was_active && self.workspace == Workspace::Terminal {
            self.reveal_terminal(tx);
        }
    }

    fn close_tab(&mut self, id: String) {
        if self
            .maximized_pane
            .as_deref()
            .is_some_and(|tab| self.panes.source(tab) == self.panes.source(&id))
        {
            self.maximized_pane = None;
        }
        self.cancel_prompts_for(&id);
        if let Some(handle) = self.handles.remove(&id) {
            // A just-created SSH pane may still be inside handshake or MFA,
            // before the worker can consume Close from its command queue.
            if self.panes.source(&id) != id
                && self.session_aux.get(&id).is_some_and(|a| {
                    !a.connected && a.endpoint.as_ref().is_some_and(split::Endpoint::network)
                })
            {
                handle.join.abort();
            }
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
        let sibling = self.panes.close(&id);
        self.open_tabs.retain(|tab| tab != &id);
        self.term_buffers.remove(&id);
        self.terminal_screens.remove(&id);
        self.grid_cache.get_mut().remove(&id);
        self.terminal_sizes.remove(&id);
        self.zoom.take_override(&id);
        #[cfg(feature = "remote-desktop")]
        self.desktops.remove(&id);
        if self.selected.as_deref() == Some(id.as_str()) {
            self.ime_preedit.clear();
            self.selected = sibling.or_else(|| self.open_tabs.last().cloned());
            if let Some(next) = &self.selected {
                self.panes.focus(next);
            }
        }
        if self.open_tabs.is_empty() {
            self.workspace = Workspace::Manager;
            self.layout.terminal_focus = false;
        }
        self.status = t("会话标签已关闭", "Session closed").to_string();
    }

    fn show_manager(&mut self) {
        self.cancel_clipboard_reads();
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
        if let Some(id) = &self.selected {
            self.panes.focus(id);
        }
        self.workspace = Workspace::Terminal;
    }
}

// Check before asking for credentials. VNC also resolves the saved hop
// records before opening its transport. RDP currently has no proxy adapter.
fn desktop_route_error(session: &Session) -> Option<&'static str> {
    let unsupported = match session.kind {
        SessionKind::Rdp => {
            !session.proxy.trim().is_empty()
                || !session.jump_session_id.is_empty()
                || !session.jump_session_ids.is_empty()
        }
        SessionKind::Vnc => crate::config::jump_chain::validate_vnc_route(session).is_err(),
        _ => false,
    };
    unsupported.then(|| {
        t(
            "当前远程桌面尚不支持此代理或跳板路由，已阻止直连。",
            "This desktop cannot use that proxy or jump route. Direct connection blocked.",
        )
    })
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

fn render_grid(
    state: &State,
    id: &str,
    screen: &BuiltScreen,
    kit: &Kit,
    metrics: TerminalMetrics,
) -> El {
    let active = state.selected.as_deref() == Some(id);
    let matches = state
        .term_buffers
        .get(id)
        .and_then(|buffer| buffer.lock().ok())
        .filter(|buffer| buffer.has_find_query())
        .map(|buffer| buffer.find_matches());
    let size = state
        .terminal_sizes
        .get(id)
        .copied()
        .unwrap_or((120, screen.rows_used.max(1) as u16));
    terminal_grid::terminal_grid(
        screen,
        kit,
        matches.as_deref().unwrap_or_default(),
        terminal_grid::Viewport {
            metrics,
            size,
            active,
            focused: active && state.layout.terminal_focus,
            preedit: if active { &state.ime_preedit } else { "" },
            cache: state
                .grid_cache
                .borrow_mut()
                .entry(id.to_owned())
                .or_default(),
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
        let label = state.tab_label(id);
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
                s.open_tabs.insert(event.to, id.clone());
                s.panes.reorder(&id, &s.open_tabs);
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
        .on_close(|state: &mut State, id, tx| state.close_and_refocus(id.to_string(), tx))
        .on_double_click(|state: &mut State, id, _| state.select(id.to_string()))
        .build(kit)
        .key("tab-strip")
        .w(width)
        .h(34.)
        .children(
            state
                .selected
                .as_ref()
                .filter(|_| state.workspace == Workspace::Terminal && state.open_tabs.len() > 1)
                .map(|active| {
                    // Retain the active tab when the window or visible tabs change;
                    // ordinary scrolling must not keep snapping back to it.
                    let target = format!("t-{active}");
                    el().key(format!("reveal-{active}-{}", state.open_tabs.len()))
                        .absolute(0., 0.)
                        .w_full()
                        .h(1.)
                        .a11y_hidden()
                        .on_layout_tx(move |_: &mut State, _, tx: &mut Tx| {
                            tx.scroll_into_view_in("session-tabs-scroll", target.clone());
                        })
                }),
        )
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

fn terminal_surface(state: &State, kit: &Kit, metrics: TerminalMetrics, tab: Option<&str>) -> El {
    let active = state.selected.as_deref() == tab;
    let tab = tab.unwrap_or_default();
    let active_screen = state.terminal_screens.get(tab);
    // TermBuffer is the only owner of terminal history. A second plain-text
    // transcript cannot model cursor addressing or split VT sequences.
    let terminal_content =
        active_screen.map(|screen| render_grid(state, tab, screen, kit, metrics));
    let terminal_layout_id = tab.to_owned();
    let wheel_id = tab.to_owned();
    let generation = state.session_aux.get(tab).map(|a| a.generation);
    let surface = col()
        .key(if active {
            "terminal-surface".to_string()
        } else {
            format!("inactive-{tab}")
        })
        .label(t("终端视口", "Terminal viewport"))
        .instant_changes()
        .focus_ring(1., -1., theme::boundary())
        .w_full()
        .grow(1.)
        .min_h(0.)
        .clip_soft(0.)
        .fill(kit.c.bg_deep)
        .on_wheel(move |state: &mut State, event, tx| {
            let id = wheel_id.clone();
            if state.session_aux.get(&id).map(|a| a.generation) != generation {
                return false;
            }
            if (event.mods.ctrl || event.mods.cmd) && !event.mods.alt && event.dy != 0. {
                if !event.momentum && !event.cancelled {
                    state.zoom_tab(&id, if event.dy < 0. { 1 } else { -1 }, tx);
                }
                return true;
            }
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
                "pty-measure-{}-{}-{}-{generation:?}",
                terminal_layout_id, metrics.width, metrics.height
            ))
            .pin(Some(0.), Some(0.), Some(0.), Some(0.))
            .a11y_hidden()
            .on_layout(move |state: &mut State, rect| {
                if state
                    .session_aux
                    .get(&terminal_layout_id)
                    .map(|a| a.generation)
                    == generation
                {
                    state.resize_terminal_tab(&terminal_layout_id, rect[2], rect[3], metrics);
                }
            }),
        );
    let context_id = tab.to_owned();
    // A terminal program that has enabled mouse reporting owns right-click.
    let surface = if active && active_screen.is_some_and(|screen| screen.mouse_tracked) {
        surface.on_secondary_press_local(move |s: &mut State, p, _| {
            if s.selected.as_ref() != Some(&context_id)
                || s.active_aux().map(|a| a.generation) != generation
            {
                return;
            }
            let size = s
                .terminal_sizes
                .get(&context_id)
                .copied()
                .unwrap_or((120, 40));
            let (col, row) = metrics.point(p.x, p.y, size);
            for release in [false, true] {
                s.send_terminal_mouse(&context_id, 2, release, i32::from(col), i32::from(row));
            }
        })
    } else {
        surface.on_secondary_press(move |s: &mut State, p, tx| {
            if s.session_aux.get(&context_id).map(|a| a.generation) != generation {
                return;
            }
            s.activate_pane(&context_id, tx);
            if s.selected.as_ref() == Some(&context_id) {
                s.table_menu(manager::Popup::Pane, p.x, p.y);
            }
        })
    };
    if !active {
        let id = tab.to_owned();
        return surface
            .on_press(move |s: &mut State, tx: &mut Tx| s.activate_pane(&id, tx))
            .children(terminal_content);
    }
    let terminal_drag_id = tab.to_owned();
    let focus_id = tab.to_owned();
    let key_id = tab.to_owned();
    surface
        .on_focus_change(move |s: &mut State, focused, _| {
            if s.selected.as_deref() == Some(&focus_id) {
                s.layout.terminal_focus = focused;
                if !focused {
                    s.ime_preedit.clear();
                    s.cancel_clipboard_reads();
                }
            }
        })
        .focusable(true)
        .on_press(|_: &mut State, tx: &mut Tx| tx.focus("terminal-surface", true))
        .on_drag(move |state: &mut State, drag, tx| {
            let id = terminal_drag_id.as_str();
            if state.session_aux.get(id).map(|a| a.generation) != generation {
                return;
            }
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
        .on_key_preview(move |state: &mut State, event, tx| {
            state.selected.as_deref() == Some(&key_id)
                && state.session_aux.get(&key_id).map(|a| a.generation) == generation
                && state.send_terminal_key(event, tx)
        })
        .children(terminal_content)
}

fn view(state: &State, cx: &mut Cx<State>) -> El {
    let kit = workbench_kit();
    let bar = chrome::titlebar(state, &kit, cx);
    let body = match state.workspace {
        Workspace::Manager => manager::workspace(state, &kit, cx.window_size()),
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
        // Element previews require a focus path. The layer also receives
        // shortcuts immediately after launch, but never behind an overlay.
        .key_layer(move |s: &mut State, event, tx| {
            shortcuts_enabled && s.global_keys(event, tx)
        })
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
    let app = build_app(store)?;
    // A live window can paint before Linux has resolved its first Han
    // fallback. Shape both weights used on the initial connection page while
    // Rune still resolves fonts synchronously on this thread.
    #[cfg(target_os = "linux")]
    if !is_en() {
        for weight in [400., 600.] {
            let _ = rune::text::measure("连接中心", &[], theme::ui(12., weight), None);
        }
    }
    app.run();
    Ok(())
}

fn window_spec() -> AppSpec<State> {
    AppSpec {
        min_size: Some(RUNE_MIN_WINDOW_SIZE),
        scenes: &[("default", |_| {})],
        ..AppSpec::new("XenTerm", RUNE_WINDOW_SIZE, initial_state, view)
    }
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
    let app = App::new(window_spec())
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
    fn rune_window_minimum_preserves_the_workbench() {
        let spec = window_spec();
        let (min, max) = rune::WindowOptions::default().size_limits(spec.min_size);
        assert_eq!(min, (700., 500.));
        assert_eq!(max, None);
        assert!(spec.size.0 >= min.0 && spec.size.1 >= min.1);
    }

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
    fn terminal_grid_handles_ansi_and_osc_without_printing_control_data() {
        let input = "\x1b[2J\x1b[HPS C:\\>\x1b]0;PowerShell\x07echo rune\r\n";
        let mut buffer = TermBuffer::new(5, 80);
        for byte in input.as_bytes() {
            buffer.ingest(std::slice::from_ref(byte));
        }
        let screen = buffer.render();
        assert_eq!(buffer.displayed_text[0], "PS C:\\>echo rune");
        assert_eq!((screen.cursor_col, screen.cursor_row), (0, 1));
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
