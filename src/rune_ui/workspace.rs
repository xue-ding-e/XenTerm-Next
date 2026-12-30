//! Terminal workbench with independent file and monitor docks.
use super::theme::*;
use super::*;
use rune::{Cursor, Icon};
use rune_kit::{glyphs, shell::TabDragState};

const RAIL: f32 = 33.;
const HANDLE: f32 = 4.;
const FILES: f32 = 360.;
const MONITOR: f32 = 296.;
const PANEL: u32 = 0x151515;
const STRIP: u32 = 0x242424;
const TERMINAL: u32 = 0x0c0f17;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Left {
    None,
    Files,
    Connections,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Right {
    None,
    Monitor,
    Tunnels,
    Shortcuts,
}

pub(super) struct Layout {
    left: Left,
    right: Right,
    files_width: f32,
    list_width: f32,
    monitor_width: f32,
    prefer_right: bool,
    pub(super) reveal_split_dock: bool,
    resize_start: f32,
    pub(super) drag: TabDragState,
    pub(super) terminal_focus: bool,
    pub(super) disconnected: HashMap<String, String>,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            left: Left::Files,
            right: Right::Monitor,
            files_width: FILES,
            list_width: 600.,
            monitor_width: MONITOR,
            prefer_right: false,
            reveal_split_dock: false,
            resize_start: 0.,
            drag: Default::default(),
            terminal_focus: false,
            disconnected: HashMap::new(),
        }
    }
}

impl Layout {
    pub(super) fn hide_connections(&mut self) {
        if self.left == Left::Connections {
            self.left = Left::None;
        }
    }
    #[cfg(test)]
    pub(super) fn preview_shortcuts(&mut self) {
        self.right = Right::Shortcuts;
        self.prefer_right = true;
    }
    pub(super) fn files_active(&self) -> bool {
        self.left == Left::Files
    }

    fn widths(&self, width: f32, ssh: bool, details: bool) -> (f32, f32) {
        let room = (width - 2. * RAIL).max(0.);
        let available = (room - 340. - 2. * HANDLE).max(0.);
        let mut files = if self.left == Left::None || self.left == Left::Files && !ssh {
            0.
        } else {
            if details && self.files_active() {
                self.list_width
            } else {
                self.files_width
            }
        };
        let mut monitor = if self.right == Right::None || !ssh && self.right != Right::Shortcuts {
            0.
        } else {
            self.monitor_width
        };
        if files + monitor > available && available < 580. {
            if self.prefer_right && monitor > 0. {
                files = 0.;
            } else if files > 0. {
                monitor = 0.;
            }
        }
        // Only the dividers for visible panes consume space. At 700 pt this
        // leaves a full 290 pt dock and a 340 pt terminal. Counting a second
        // handle used to make the terminal shrink abruptly by 70 pt.
        let capacity = if files > 0. && monitor > 0. {
            available
        } else {
            (room - HANDLE - 340.)
                .max(290.)
                .min((room - HANDLE - 168.).max(0.))
        };
        if files > 0. && monitor > 0. {
            monitor = monitor.min(capacity - 290.).max(290.);
            files = files.min(capacity - monitor);
        } else {
            files = files.min(capacity);
            monitor = monitor.min(capacity);
        }
        if files < 289. {
            files = 0.;
        }
        if monitor < 275. {
            monitor = 0.;
        }
        (files, monitor)
    }

    fn left(&mut self, choice: Left, displayed: bool) {
        self.prefer_right = false;
        self.reveal_split_dock = !displayed || self.left != choice;
        self.left = if self.left == choice && displayed {
            Left::None
        } else {
            choice
        };
    }
    fn right(&mut self, choice: Right, displayed: bool) {
        self.prefer_right = true;
        self.reveal_split_dock = !displayed || self.right != choice;
        self.right = if self.right == choice && displayed {
            Right::None
        } else {
            choice
        };
    }
}

fn rail_button(
    _kit: &Kit,
    glyph: &'static Icon,
    label: &str,
    active: bool,
) -> rune_kit::IconButton {
    let fill = if active {
        Color::srgb(0x444444)
    } else {
        Color::TRANSPARENT
    };
    icon_button(label, glyph).side(24.).skin_with(move |b| {
        b.fill(fill)
            .icon(Color::srgb(0xd9d9d9))
            .icon_hover(Color::WHITE)
    })
}

fn rail() -> El {
    col()
        .w(RAIL)
        .h_full()
        .pt(6.)
        .gap(10.)
        .items_center()
        .fill(Color::srgb(STRIP))
}

fn left_rail(s: &State, kit: &Kit, visible: bool, ssh: bool) -> El {
    let mut bar = rail()
        .key("workspace-left-rail")
        .child(right_rule().fill(boundary()));
    if ssh {
        bar = bar.child(
            rail_button(
                kit,
                &glyphs::FOLDER,
                t("文件管理", "Files"),
                visible && s.layout.files_active(),
            )
            .on_press(move |s: &mut State, tx: &mut Tx| {
                s.layout.left(Left::Files, visible);
                tx.focus("terminal-surface", false);
            })
            .build(kit)
            .key("dock-files"),
        );
    }
    bar.child(
        rail_button(
            kit,
            &icons::SERVER,
            t("连接列表", "Connections"),
            visible && s.layout.left == Left::Connections,
        )
        .on_press(move |s: &mut State, tx: &mut Tx| {
            s.layout.left(Left::Connections, visible);
            tx.focus("terminal-surface", false);
        })
        .build(kit)
        .key("dock-connections"),
    )
    .child(
        rail_button(
            kit,
            &icons::TERMINAL,
            t("命令输入", "Command input"),
            s.active_aux().is_some_and(|aux| aux.show_command),
        )
        .on_press(|s: &mut State, tx: &mut Tx| {
            let Some(aux) = s.active_aux_mut() else {
                return;
            };
            aux.show_command = !aux.show_command;
            if aux.show_command {
                tx.focus_in("command-input", "input", true)
            } else {
                tx.focus("terminal-surface", false)
            }
        })
        .build(kit)
        .key("command-toggle"),
    )
    .child(
        rail_button(
            kit,
            &glyphs::SEARCH,
            t("查找终端输出", "Find in terminal"),
            s.active_aux().is_some_and(|aux| aux.find_edit.is_some()),
        )
        .on_press(|s: &mut State, tx: &mut Tx| s.toggle_find(tx))
        .build(kit)
        .key("find-toggle"),
    )
    .child(manager::trigger(
        s,
        kit,
        manager::Popup::ToolsRail,
        icon_button(t("更多工具", "More tools"), &icons::MORE).build(kit),
    ))
}

fn right_rail(s: &State, kit: &Kit, visible: bool, ssh: bool) -> El {
    let mut bar = rail()
        .key("workspace-right-rail")
        .child(el().absolute(0., 0.).w(HAIRLINE).h_full().fill(boundary()));
    for (choice, glyph, key, english) in [
        (
            Right::Monitor,
            &icons::ACTIVITY,
            "服务器监控",
            "Server monitor",
        ),
        (Right::Shortcuts, &icons::BOOK, "快捷命令", "Quick commands"),
        (
            Right::Tunnels,
            &icons::TUNNEL,
            "隧道与转发",
            "Tunnels and forwarding",
        ),
    ] {
        if ssh || choice == Right::Shortcuts {
            bar = bar.child(
                rail_button(
                    kit,
                    glyph,
                    t(key, english),
                    visible && s.layout.right == choice,
                )
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    s.layout.right(choice, visible);
                    tx.focus("terminal-surface", false);
                })
                .build(kit)
                .key(format!("dock-{key}")),
            );
        }
    }
    bar
}

fn divider(left: bool, width: f32, other: f32, viewport: f32) -> El {
    let max = (viewport - RAIL * 2. - other - 2. * HANDLE - 340.)
        .min(780.)
        .max(290.);
    el().key(if left {
        "files-divider"
    } else {
        "monitor-divider"
    })
    .h_full()
    .w(HANDLE)
    .fill(Color::srgb(0x1d2025))
    .child(
        el().absolute((HANDLE - HAIRLINE) * 0.5, 0.)
            .w(HAIRLINE)
            .h_full()
            .fill(boundary())
            .a11y_hidden(),
    )
    .hover(green())
    .cursor(Cursor::ResizeEw)
    .on_drag(move |s: &mut State, d, tx| {
        if matches!(d.phase, Phase::Down) {
            s.layout.resize_start = width;
        }
        let delta = if d.cancelled() {
            0.
        } else if left {
            d.dx
        } else {
            -d.dx
        };
        let next = (s.layout.resize_start + delta).clamp(290., max);
        if left {
            if s.layout.files_active() && s.active_sftp_view().is_some_and(SftpTabState::details) {
                s.layout.list_width = next;
            } else {
                s.layout.files_width = next;
            }
        } else {
            s.layout.monitor_width = next
        }
        if matches!(d.phase, Phase::Up) && !d.cancelled() {
            tx.focus("terminal-surface", false);
        }
        tx.instant();
    })
}

impl State {
    pub(super) fn toggle_find(&mut self, tx: &mut Tx) {
        let Some(aux) = self.active_aux_mut() else {
            return;
        };
        if aux.find_edit.take().is_none() {
            aux.find_edit = Some(TextEdit::default());
            tx.focus_in("terminal-find", "input", true);
        } else {
            self.find_terminal();
            tx.focus("terminal-surface", false);
        }
    }
}

fn secondary_bar(s: &State, kit: &Kit, desktop: bool) -> El {
    let label = if desktop {
        t("远程桌面", "Remote desktop")
    } else {
        t("终端", "Terminal")
    };
    let tab = row()
        .key("active-surface")
        .h(23.)
        .gap(4.)
        .pl(7.)
        .pr(2.)
        .items_center()
        .radius(4.)
        .border(HAIRLINE, green())
        .fill(Color::srgb(0x15281c))
        .child(text(label).font(kit.ty.ui_medium).color(accent()))
        .child(
            icon_button(t("关闭当前会话", "Close current session"), &glyphs::CLOSE)
                .side(17.)
                .skin_with(|b| b.icon(green()))
                .on_press(|s: &mut State, tx: &mut Tx| {
                    if let Some(id) = s.selected.clone() {
                        s.close_and_refocus(id, tx);
                    }
                })
                .build(kit)
                .key("close-current-terminal"),
        );
    row()
        .key("terminal-actions")
        .w_full()
        .h(30.)
        .px(5.)
        .items_center()
        .gap(6.)
        .fill(Color::srgb(PANEL))
        .child(rule().fill(boundary()))
        .child(tab)
        .child(manager::trigger(
            s,
            kit,
            manager::Popup::NewTab,
            icon_button(t("打开会话", "Open session"), &glyphs::PLUS).build(kit),
        ))
        .children(split::controls(s, kit))
        .child(el().grow(1.))
        .child(
            icon_button(t("返回连接中心", "Back to connections"), &icons::LINK)
                .side(22.)
                .skin_with(|b| b.icon(quiet()))
                .on_press(State::show_manager)
                .build(kit),
        )
}

fn find_box(edit: &TextEdit, generation: uuid::Uuid, kit: &Kit) -> El {
    let field = TextInput::new(edit)
        .plain()
        .height(26.)
        .width(None)
        .label(t("查找终端输出", "Find in terminal"))
        .leading_icon(&glyphs::SEARCH)
        .placeholder(t("查找终端输出", "Find in terminal"))
        .text_style(kit.ty.ui)
        .on_edit_opt(move |s: &mut State| {
            s.active_aux_mut()
                .filter(|a| a.generation == generation)
                .and_then(|a| a.find_edit.as_mut())
        })
        .on_key_preview(|s: &mut State, e, tx| match e.key {
            Key::Enter => {
                s.find_terminal();
                true
            }
            Key::Escape => {
                s.toggle_find(tx);
                true
            }
            _ => false,
        })
        .build(kit)
        .key("terminal-find")
        .fill(Color::srgb(0x262626))
        .radius(4.);
    row()
        .key("terminal-find-bar")
        .w_full()
        .h(36.)
        .items_center()
        .px(8.)
        .gap(6.)
        .fill(Color::srgb(PANEL))
        .child(
            el().pin(Some(0.), Some(0.), Some(0.), None)
                .h(HAIRLINE)
                .fill(boundary())
                .a11y_hidden(),
        )
        .child(el().grow(1.).min_w(0.).child(field))
        .child(
            Button::new(t("查找", "Find"))
                .variant(ButtonVariant::Ghost)
                .on_press(State::find_terminal)
                .build(kit),
        )
        .child(
            icon_button(t("关闭查找", "Close search"), &glyphs::CLOSE)
                .on_press(State::toggle_find)
                .build(kit),
        )
}

fn composer(aux: &SessionAuxState, kit: &Kit) -> El {
    let generation = aux.generation;
    let field = TextInput::new(&aux.command_edit)
        .plain()
        .width(None)
        .height(28.)
        .placeholder(t(
            "输入命令，按 Enter 发送",
            "Type a command and press Enter to send",
        ))
        .label(t("命令", "Command"))
        .text_style(kit.ty.mono)
        .on_edit_opt(move |s: &mut State| {
            s.active_aux_mut()
                .filter(|a| a.generation == generation)
                .map(|a| &mut a.command_edit)
        })
        .on_key_preview(move |s: &mut State, e, tx| match e.key {
            _ if s.active_aux().is_none_or(|a| a.generation != generation) => true,
            Key::Enter => {
                s.submit_command();
                true
            }
            Key::Escape => {
                if let Some(aux) = s.active_aux_mut() {
                    aux.show_command = false;
                }
                tx.focus("terminal-surface", false);
                true
            }
            _ => false,
        })
        .build(kit)
        .key("command-input")
        .fill(Color::srgb(0x252525))
        .border(HAIRLINE, Color::srgb(0x444444))
        .radius(4.);
    row()
        .key("command-bar")
        .w_full()
        .h(40.)
        .items_center()
        .px(8.)
        .gap(6.)
        .fill(Color::srgb(PANEL))
        .child(
            el().pin(Some(0.), Some(0.), Some(0.), None)
                .h(HAIRLINE)
                .fill(boundary())
                .a11y_hidden(),
        )
        .child(el().grow(1.).min_w(0.).child(field))
        .child(
            action(t("发送", "Send"))
                .icon(&icons::SEND)
                .on_press(move |s: &mut State| {
                    if s.active_aux().is_some_and(|a| a.generation == generation) {
                        s.submit_command();
                    }
                })
                .build(kit)
                .h(28.),
        )
}

fn middle(state: &State, kit: &Kit, desktop: bool, scale: f32) -> El {
    let metrics = state.terminal_metrics(scale);
    let mut term_kit = kit.clone();
    term_kit.c.bg_deep = Color::srgb(TERMINAL);
    let tab = state.selected.as_deref();
    let tree = tab
        .filter(|id| state.maximized_pane.as_deref() != Some(id))
        .and_then(|id| state.panes.layout(id));
    let surface = match tree {
        Some(node) => split::view(state, &term_kit, node, scale),
        None => terminal_surface(state, &term_kit, metrics, tab),
    };
    let lost = state
        .selected
        .as_ref()
        .and_then(|id| state.layout.disconnected.get(id));
    let mut middle = col()
        .key("terminal-workspace")
        .grow(1.)
        .min_w(0.)
        .h_full()
        .fill(term_kit.c.bg_deep)
        .child(secondary_bar(state, kit, desktop))
        .children(state.active_aux().filter(|_| !desktop).and_then(|a| {
            a.find_edit
                .as_ref()
                .map(|edit| find_box(edit, a.generation, kit))
        }))
        .child(
            col()
                .key("terminal-viewport")
                .grow(1.)
                .min_h(0.)
                .w_full()
                .px(if desktop || tree.is_some() { 0. } else { 5. })
                .child(surface),
        );
    if let Some(reason) = lost {
        middle = middle.child(
            row()
                .key("disconnected")
                .w_full()
                .items_center()
                .px(10.)
                .h(38.)
                .gap(8.)
                .fill(Color::srgb(0x2c2419))
                .child(
                    text(t("已断开", "Disconnected"))
                        .font(kit.ty.ui_medium)
                        .color(kit.c.warning.fg),
                )
                .child(
                    text(reason)
                        .font(kit.ty.ui)
                        .color(quiet())
                        .grow(1.)
                        .min_w(0.)
                        .truncate(),
                )
                .child(
                    action(t("重新连接", "Reconnect"))
                        .on_press(|s: &mut State, tx: &mut Tx| {
                            s.connect_selected();
                            tx.focus("terminal-surface", false);
                            tx.instant();
                        })
                        .build(kit)
                        .key("reconnect-terminal")
                        .h(26.),
                ),
        );
    } else if let Some(aux) = state.active_aux().filter(|a| !desktop && a.show_command) {
        middle = middle.child(composer(aux, kit));
    }
    middle
}

fn status_line(state: &State, kit: &Kit) -> El {
    let mut bar = row()
        .key("terminal-status")
        .w_full()
        .h(32.)
        .px(12.)
        .gap(10.)
        .items_center()
        .fill(Color::srgb(STRIP))
        .child(
            el().pin(Some(0.), Some(0.), Some(0.), None)
                .h(HAIRLINE)
                .fill(boundary()),
        );
    if let Some(item) = state.selected_session() {
        let lost = state.layout.disconnected.contains_key(&item.id);
        #[cfg(feature = "remote-desktop")]
        let connecting = state.desktops.get(&item.id).is_some_and(|d| !d.connected);
        #[cfg(not(feature = "remote-desktop"))]
        let connecting = false;
        let connecting = connecting
            || (state.handles.contains_key(&item.id)
                && !state.session_aux.get(&item.id).is_some_and(|a| a.connected));
        bar = bar
            .child(el().size(6., 6.).radius(3.).fill(if lost {
                kit.c.danger.fg
            } else if connecting {
                kit.c.warning.fg
            } else {
                green()
            }))
            .child(
                text(item.kind.as_str().to_ascii_uppercase())
                    .font(kit.ty.ui)
                    .color(quiet()),
            )
            .child(
                text(&item.name)
                    .font(kit.ty.ui)
                    .color(quiet())
                    .min_w(0.)
                    .shrink()
                    .truncate(),
            );
    }
    bar = bar.child(el().grow(1.));
    let size = state.terminal_font_size();
    if size != state.zoom.base() {
        bar = bar.child(
            Button::new(format!("{size} pt"))
                .help(t("还原字号  Ctrl+0", "Reset font size  Ctrl+0"))
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State, tx: &mut Tx| {
                    s.zoom_terminal(0, tx);
                    tx.focus("terminal-surface", false);
                })
                .build(kit)
                .key("terminal-zoom-reset")
                .h(24.),
        );
    }
    if let Some((columns, rows)) = state
        .selected
        .as_ref()
        .and_then(|id| state.terminal_sizes.get(id))
    {
        bar = bar.child(
            text(format!("{columns} × {rows}"))
                .font(kit.ty.ui)
                .color(quiet()),
        );
    }
    bar
}

pub(super) fn view(
    state: &State,
    kit: &Kit,
    (width, _height): (f32, f32),
    _scale: f32,
    _full_screen: bool,
) -> El {
    let kind = state.selected_session().map(|s| s.kind);
    let ssh = kind == Some(SessionKind::Ssh);
    let desktop = matches!(kind, Some(SessionKind::Rdp | SessionKind::Vnc));
    #[cfg(feature = "remote-desktop")]
    if desktop {
        return col()
            .key("desktop-shell")
            .w_full()
            .h_full()
            .min_h(0.)
            .child(super::viewer::desktop_view(
                state,
                kit,
                width,
                (_height - TITLEBAR - 32.).max(1.),
                _scale,
                _full_screen,
            ))
            .child(status_line(state, kit));
    }
    let (mut l, mut r) = state.layout.widths(
        width,
        ssh,
        state.active_sftp_view().is_some_and(SftpTabState::details),
    );
    // At the desktop minimum a second terminal would otherwise have only
    // ~20 columns. Keep the rails, and let the user explicitly reopen a
    // dock. The saved dock sizes and visibility of unsplit tabs stay intact.
    if !state.layout.reveal_split_dock {
        if let Some(tree) = state
            .selected
            .as_deref()
            .and_then(|id| state.panes.layout(id))
        {
            let need = tree.preferred_width();
            let room = width - RAIL * 2. - HANDLE * 2.;
            if room - l - r < need {
                if state.layout.prefer_right {
                    l = 0.;
                } else {
                    r = 0.;
                }
                if room - l - r < need {
                    l = 0.;
                    r = 0.;
                }
            }
        }
    }
    let mut body = row().key("workspace-panes").w_full().min_h(0.).grow(1.);
    if !desktop {
        body = body.child(left_rail(state, kit, l > 0., ssh));
    }
    if l > 0. && !desktop {
        let panel = if state.layout.left == Left::Connections {
            manager::terminal_sidebar(state, kit, l)
        } else {
            files::panel(state, kit, l)
        };
        body = body
            .child(
                col()
                    .key("left-dock")
                    .w(l)
                    .h_full()
                    .min_h(0.)
                    .fill(Color::srgb(PANEL))
                    .child(panel),
            )
            .child(divider(true, l, r, width));
    }
    body = body.child(middle(state, kit, desktop, _scale));
    if r > 0. && !desktop {
        let panel = match state.layout.right {
            Right::Monitor => monitor::panel(state, kit),
            Right::Tunnels => manager::tunnel_dock(state, kit),
            Right::Shortcuts => quick::panel(state, kit),
            Right::None => el(),
        };
        body = body.child(divider(false, r, l, width)).child(
            col()
                .key("right-dock")
                .w(r)
                .h_full()
                .min_h(0.)
                .fill(Color::srgb(PANEL))
                .child(panel),
        );
    }
    if !desktop {
        body = body.child(right_rail(state, kit, r > 0., ssh));
    }
    col()
        .key("terminal-shell")
        .w_full()
        .h_full()
        .min_h(0.)
        .fill(Color::srgb(PANEL))
        .child(body)
        .child(status_line(state, kit))
}
