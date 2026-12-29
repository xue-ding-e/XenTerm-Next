//! SFTP workspace. The browser owns the current listing and history. Only
//! the active branch is expanded, so navigating never shows stale siblings.
mod dialog;
mod list;
use super::theme::{self, TREE_ROW};
use super::{
    icons, local_download_dir, parent_remote_path, DownloadConflict, RemoteEntry, SftpTabState,
    State,
};
use crate::sftp::browser_state::normalize_remote_path;
use crate::ssh::{format_mtime, format_size};
use dialog::FileAction;
use rune::{col, el, icon, row, text, Color, El, Icon, Key, ScrollSpec, TextEdit};
use rune_kit::{glyphs, Kit, Menu, MenuItem, Progress, TextInput};

const HOME: Icon = Icon {
    name: "sftp-home",
    view: 16.,
    body: r#"<path d="M1 7.5L8 1.5L15 7.5M3 6V14H6.5V9.5H9.5V14H13V6" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round" fill="none"/>"#,
};
const LIST: Icon = Icon {
    name: "sftp-list-mode",
    view: 16.,
    body: r#"<path d="M2 3H3M2 8H3M2 13H3M6 3H14M6 8H14M6 13H14" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>"#,
};

#[derive(Default)]
pub(super) struct FilesUi {
    home: Option<String>,
    dialog: Option<dialog::FileDialog>,
    pending_read: Option<(String, bool)>,
    path: Option<TextEdit>,
    search: TextEdit,
    searching: bool,
    hide_dotfiles: bool,
    list: bool,
    table: rune_kit::TableState,
    columns_open: bool,
    collapsed: bool,
    selected: Option<String>,
    menu: Option<String>,
    menu_position: Option<(f32, f32)>,
}

#[cfg(test)]
impl FilesUi {
    pub(super) fn preview(&mut self, scene: &str) {
        self.list = scene == "files-list" || scene == "files-columns";
        self.columns_open = scene == "files-columns";
        if scene == "files-editor" {
            self.dialog=Some(dialog::FileDialog::new(FileAction::Edit,"/home/demo/README.md".into(),"README.md".into(),"# 开发环境\n\n使用本地测试数据渲染文件编辑器。\n\n- Documentation\n- Release notes\n".into()));
        }
        if scene == "files-menu" {
            self.menu = Some("/home/demo/README.md".to_owned());
            self.selected = self.menu.clone();
            self.menu_position = Some((190., 350.));
        }
    }
}

impl SftpTabState {
    /// Call before browser.set_entries on SftpEntries. The worker initially
    /// lists canonicalize("."), while a fresh browser starts at "/".
    pub(super) fn prepare_listing(&mut self, path: &str) {
        if path != self.directory() {
            self.ui.table.reset_selection();
        }
        if self.ui.home.is_none() {
            self.ui.home = Some(normalize_remote_path(path));
            if self.path.is_empty() {
                self.browser.navigate_to(path);
                self.ui.path = None;
            }
        }
    }

    pub(super) fn details(&self) -> bool {
        self.ui.list
    }

    fn directory(&self) -> &str {
        if self.path.is_empty() {
            self.browser.current_path()
        } else {
            &self.path
        }
    }

    fn path_edit(&self) -> TextEdit {
        let mut edit = TextEdit::default();
        edit.replace_text(self.directory());
        edit
    }

    fn visible(&self, entry: &RemoteEntry, query: &str) -> bool {
        !(self.ui.hide_dotfiles && entry.name.starts_with('.'))
            && (query.is_empty()
                || entry.name.to_lowercase().contains(query)
                || entry.full_path.to_lowercase().contains(query))
    }
}

enum Destination {
    Home,
    Parent,
    History(bool),
    Path(String),
}

impl State {
    fn files_navigate(&mut self, destination: Destination) {
        let Some(view) = self.active_sftp_view_mut() else {
            return;
        };
        let ui = &mut view.ui;
        ui.path = None;
        ui.menu = None;
        ui.selected = None;
        ui.collapsed = false;
        let target = match destination {
            Destination::Home => ui
                .home
                .clone()
                .or_else(|| view.browser.history().first().cloned())
                .unwrap_or_else(|| "/".into()),
            Destination::Parent => parent_remote_path(view.directory()),
            Destination::History(forward) => return self.navigate_sftp_history(forward),
            Destination::Path(path) => path,
        };
        let path = normalize_remote_path(&target);
        if view.path.is_empty() && path == view.browser.current_path() {
            view.path = path;
            self.refresh_sftp();
        } else if path == view.directory() {
            self.refresh_sftp();
        } else {
            self.navigate_sftp(path);
        }
    }

    fn files_open(&mut self, path: &str, directory: bool, edit: bool) {
        if directory {
            self.files_navigate(Destination::Path(path.into()));
            return;
        }
        if let Some(view) = self.active_sftp_view_mut() {
            view.ui.selected = Some(path.into());
        }
        if let Some(handle) = self.active_sftp_handle() {
            handle.read_text(path.into(), edit);
            if let Some(view) = self.active_sftp_view_mut() {
                view.ui.pending_read = Some((path.to_string(), edit));
                view.status = "正在读取文件…".into();
            }
        }
    }

    fn files_download(&mut self, path: &str) {
        let local = local_download_dir(&self.store.borrow());
        let Some(view) = self.active_sftp_view_mut() else {
            return;
        };
        let job = view.browser.transfer_queue_mut().enqueue_download(
            path,
            &local,
            DownloadConflict::KeepBoth,
        );
        if let Some(handle) = self.active_sftp_handle() {
            handle.download(path.into(), local, DownloadConflict::KeepBoth);
        }
        self.status = format!("已加入下载队列 {job}");
    }
}

fn location(view: &SftpTabState, kit: &Kit, tab: &str, width: f32) -> El {
    // Lazily materialize the same document on the first edit. Rendering a
    // newly selected directory requires no mutation and no fallback global.
    let initial;
    let edit = match &view.ui.path {
        Some(edit) => edit,
        None => {
            initial = view.path_edit();
            &initial
        }
    };
    let id = tab.to_owned();
    TextInput::new(edit)
        .label("远程路径")
        .plain()
        .text_style(kit.ty.ui)
        .height(32.)
        .width(Some(width))
        .on_edit_opt(move |s: &mut State| {
            let v = s.sftp_views.get_mut(&id)?;
            if v.ui.path.is_none() {
                v.ui.path = Some(v.path_edit());
            }
            v.ui.path.as_mut()
        })
        .on_key_preview(|s: &mut State, event, _| {
            let Some(v) = s.active_sftp_view_mut() else {
                return false;
            };
            match event.key {
                Key::Escape => v.ui.path = None,
                Key::Enter => {
                    let raw =
                        v.ui.path
                            .as_ref()
                            .map_or(v.directory(), |e| e.text.as_str());
                    let path = if raw.is_empty() {
                        v.directory().to_owned()
                    } else if raw.starts_with('/') {
                        raw.to_owned()
                    } else {
                        format!("{}/{raw}", v.directory())
                    };
                    s.files_navigate(Destination::Path(path));
                }
                _ => return false,
            }
            true
        })
        .build(kit)
        .key(format!("sftp-path-{tab}"))
        .radius(2.)
        .fill(Color::srgb(0x151515))
        .border(
            theme::HAIRLINE,
            if edit.focused {
                theme::accent()
            } else {
                Color::srgb(0x454545)
            },
        )
}

fn search_box(kit: &Kit, view: &SftpTabState, tab: &str, width: f32) -> El {
    let id = tab.to_owned();
    TextInput::new(&view.ui.search)
        .placeholder("搜索文件名或路径")
        .leading_icon(&glyphs::SEARCH)
        .clear_button()
        .width(Some(width))
        .on_edit_opt(move |s: &mut State| s.sftp_views.get_mut(&id).map(|v| &mut v.ui.search))
        .on_key_preview(|s: &mut State, event, _| {
            if event.key == Key::Escape {
                if let Some(v) = s.active_sftp_view_mut() {
                    v.ui.searching = false;
                    v.ui.search.replace_text("");
                }
                return true;
            }
            event.key == Key::Enter
        })
        .build(kit)
        .key(format!("sftp-search-{tab}"))
}

fn toolbar(view: &SftpTabState, kit: &Kit) -> El {
    let ui = &view.ui;
    let toggle = |label: &'static str, glyph: &'static Icon, active: bool| {
        let button = theme::icon_tool(label, glyph);
        if active {
            button.skin_with(|b| b.fill(theme::selected()).icon(theme::accent()))
        } else {
            button
        }
    };
    let tools = row()
        .center_y()
        .gap(6.)
        .child(
            theme::icon_tool("主目录", &HOME)
                .on_press(|s: &mut State| s.files_navigate(Destination::Home))
                .build(kit),
        )
        .child(
            theme::icon_tool("后退", &glyphs::CHEVRON_LEFT)
                .disabled(!view.browser.can_go_back())
                .on_press(|s: &mut State| s.files_navigate(Destination::History(false)))
                .build(kit),
        )
        .child(
            theme::icon_tool("前进", &glyphs::CHEVRON_RIGHT)
                .disabled(!view.browser.can_go_forward())
                .on_press(|s: &mut State| s.files_navigate(Destination::History(true)))
                .build(kit),
        )
        .child(
            theme::icon_tool("上级目录", &icons::ARROW_UP)
                .disabled(view.directory() == "/")
                .on_press(|s: &mut State| s.files_navigate(Destination::Parent))
                .build(kit),
        )
        .child(
            theme::icon_tool("刷新", &icons::REFRESH)
                .on_press(State::refresh_sftp)
                .build(kit),
        )
        .child(
            toggle(
                if ui.hide_dotfiles {
                    "显示隐藏文件"
                } else {
                    "隐藏点文件"
                },
                if ui.hide_dotfiles {
                    &glyphs::EYE_OFF
                } else {
                    &glyphs::EYE
                },
                ui.hide_dotfiles,
            )
            .on_press(|s: &mut State| {
                if let Some(v) = s.active_sftp_view_mut() {
                    v.ui.hide_dotfiles = !v.ui.hide_dotfiles;
                    v.ui.menu = None;
                }
            })
            .build(kit),
        )
        .child(
            toggle("搜索", &glyphs::SEARCH, ui.searching)
                .on_press(|s: &mut State, tx: &mut rune::Tx| {
                    if let Some(v) = s.active_sftp_view_mut() {
                        v.ui.searching = !v.ui.searching;
                        v.ui.collapsed = false;
                        v.ui.menu = None;
                        if v.ui.searching {
                            if let Some(tab) = &s.selected {
                                tx.focus_in(format!("sftp-search-{tab}"), "input", true);
                            }
                        }
                    }
                })
                .build(kit),
        )
        .child(
            theme::icon_tool("上传文件", &icons::UPLOAD)
                .disabled(view.path.is_empty())
                .on_press(|s: &mut State| {
                    if let Some(paths) = rfd::FileDialog::new().pick_files() {
                        s.upload_sftp_files(&paths);
                    }
                })
                .build(kit),
        )
        .child(
            toggle(
                if ui.list {
                    "树形视图"
                } else {
                    "列表视图"
                },
                &LIST,
                ui.list,
            )
            .on_press(|s: &mut State| {
                if let Some(v) = s.active_sftp_view_mut() {
                    v.ui.list = !v.ui.list;
                    v.ui.columns_open = false;
                    v.ui.menu = None;
                }
            })
            .build(kit),
        );
    let tools = tools
        .child(
            theme::icon_tool("新建文件夹", &glyphs::FOLDER)
                .on_press(|s: &mut State| s.request_file_action(FileAction::NewFolder, None))
                .build(kit),
        )
        .child(
            theme::icon_tool("新建文件", &glyphs::PLUS)
                .on_press(|s: &mut State| s.request_file_action(FileAction::NewFile, None))
                .build(kit),
        );
    row()
        .key("sftp-tools")
        .w_full()
        .h(44.)
        .center_y()
        .scroll_x()
        .child(tools)
        .child(theme::rule())
}

fn menu_key(tab: &str, path: &str) -> String {
    format!("sftp-actions-{tab}:{path}")
}

fn more(view: &SftpTabState, kit: &Kit, tab: &str, entry: &RemoteEntry) -> El {
    let path = entry.full_path.clone();
    let open = view.ui.menu.as_ref() == Some(&path);
    Menu::new(menu_key(tab, &path))
        .open(open)
        .trigger(
            theme::icon_button("更多", &icons::MORE)
                .build(kit)
                .on_press(move |s: &mut State| {
                    if let Some(v) = s.active_sftp_view_mut() {
                        v.ui.selected = Some(path.clone());
                        v.ui.menu_position = None;
                        v.ui.menu = (!open).then(|| path.clone());
                    }
                }),
        )
        .build_trigger(kit)
}

pub(super) fn overlays(state: &State, kit: &Kit, layer: &mut Vec<El>) {
    if dialog::show(state, kit, layer) {
        return;
    }

    let Some(view) = state.active_sftp_view() else {
        return;
    };
    if view.ui.list && view.ui.columns_open {
        if let Some(tab) = state.selected.as_deref() {
            list::columns(view, kit, tab, layer);
        }
        return;
    }
    let Some(path) = view.ui.menu.as_deref() else {
        return;
    };
    let Some(entry) = view.entries.iter().find(|e| e.full_path == path) else {
        return;
    };
    let Some(tab) = state.selected.as_deref() else {
        return;
    };
    let id = tab.to_owned();
    let mut menu = Menu::new(menu_key(tab, path))
        .open(true)
        .min_width(144.)
        .surface_fill(Color::srgb(0x303030))
        .border_color(Color::srgb(0x444444))
        .padding(4.)
        .on_close(move |s: &mut State| {
            if let Some(view) = s.sftp_views.get_mut(&id) {
                view.ui.menu = None;
            }
        });
    if let Some((x, y)) = view.ui.menu_position {
        menu = menu.at(x, y);
    }
    let action = |label: &str, f: fn(&mut State, &RemoteEntry)| {
        let id = tab.to_owned();
        let entry = entry.clone();
        MenuItem::new(label.to_owned()).on_select(move |s: &mut State| {
            if s.selected.as_deref() != Some(id.as_str()) {
                return;
            }
            let Some(v) = s.active_sftp_view_mut() else {
                return;
            };
            v.ui.menu = None;
            if v.entries
                .iter()
                .any(|e| e.full_path == entry.full_path && e.is_dir == entry.is_dir)
            {
                f(s, &entry);
            }
        })
    };
    menu = menu
        .item(action("刷新", |s, _| s.refresh_sftp()).icon(&icons::REFRESH))
        .item(
            action("新建文件", |s, _| {
                s.request_file_action(FileAction::NewFile, None)
            })
            .icon(&glyphs::FILE),
        )
        .item(
            action("新建文件夹", |s, _| {
                s.request_file_action(FileAction::NewFolder, None)
            })
            .icon(&glyphs::FOLDER),
        );
    if !entry.is_dir {
        menu = menu
            .item(action("下载", |s, e| s.files_download(&e.full_path)).icon(&icons::DOWNLOAD))
            .item(action("编辑", |s, e| s.files_open(&e.full_path, false, true)).icon(&icons::EDIT))
            .separator();
    }
    for (label, value) in [
        ("复制文件名", entry.name.clone()),
        ("复制绝对路径", entry.full_path.clone()),
    ] {
        menu = menu.item(MenuItem::new(label).icon(&glyphs::COPY).on_select_tx(
            move |s: &mut State, tx| {
                if let Some(v) = s.active_sftp_view_mut() {
                    v.ui.menu = None;
                }
                tx.copy(value.clone());
            },
        ));
    }
    menu.separator()
        .item(
            action("重命名", |s, e| {
                s.request_file_action(FileAction::Rename, Some(e))
            })
            .icon(&icons::EDIT),
        )
        .item(
            action("修改权限", |s, e| {
                s.request_file_action(FileAction::Permissions, Some(e))
            })
            .icon(&glyphs::LOCK),
        )
        .item(
            action("删除", |s, e| {
                s.request_file_action(FileAction::Delete, Some(e))
            })
            .icon(&icons::TRASH)
            .danger(true),
        )
        .build_overlay(kit, layer);
}

fn folder(open: bool) -> El {
    static FOLDER: Icon = Icon {
        name: "remote-folder-solid",
        view: 16.,
        body: r#"<path fill="currentColor" d="M1 3h5l2 2h7v9H1Z"/><path d="M1 6h14" stroke="white" opacity=".35"/>"#,
    };
    icon(&FOLDER, 16.).color(Color::srgb(if open { 0xfbd567 } else { 0xf4c451 }))
}
fn arrow(open: bool) -> El {
    icon(
        if open {
            &glyphs::TRIANGLE_DOWN
        } else {
            &glyphs::TRIANGLE_RIGHT
        },
        12.,
    )
    .color(theme::ink())
}

fn document_icon(name: &str) -> El {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    let (glyph, tint) = match ext.as_str() {
        "sh" | "bashrc" | "zshrc" | "ps1" | "bat" => (&icons::TERMINAL, 0xd8b345),
        "js" | "ts" | "py" | "rs" | "json" | "toml" | "yaml" | "vue" | "go" => {
            (&glyphs::FILE_CODE, 0x89bbdf)
        }
        "png" | "webp" | "jpeg" | "jpg" | "svg" => (&glyphs::FILE_IMAGE, 0xad8fcf),
        "log" | "csv" | "sql" => (&glyphs::FILE_TEXT, 0x66ae68),
        "tar" | "zip" | "gz" | "xz" | "rar" => (&glyphs::FILE_TEXT, 0xd7b26a),
        _ => (&glyphs::FILE, 0xbbbbbb),
    };
    icon(glyph, 16.).color(Color::srgb(tint))
}

fn branch(mut body: El, view: &SftpTabState, kit: &Kit, width: f32) -> (El, f32) {
    let directory = view.directory();
    let mut path = String::new();
    let mut indent = 7f32;
    let max_indent = (width - 110.).clamp(0., 96.);
    for name in (directory == "/")
        .then_some("/")
        .into_iter()
        .chain(directory.split('/').filter(|s| !s.is_empty()))
    {
        if name != "/" {
            path.push('/');
            path.push_str(name);
        }
        let target = if path.is_empty() {
            "/".to_owned()
        } else {
            path.clone()
        };
        let current = target == directory;
        let expanded = !current || !view.ui.collapsed;
        body = body.child(
            row()
                .key(format!("sftp-branch-{target}"))
                .w_full()
                .h(TREE_ROW - 4.)
                .radius(4.)
                .fill(if current && view.ui.selected.is_none() {
                    theme::green()
                } else {
                    Color::TRANSPARENT
                })
                .pl(indent)
                .gap(7.)
                .center_y()
                .hover_fill(kit.c.hover)
                .child(arrow(expanded))
                .child(folder(expanded))
                .child(
                    text(name.to_owned())
                        .font(kit.ty.ui_medium)
                        .color(if current && view.ui.selected.is_none() {
                            Color::WHITE
                        } else {
                            theme::ink()
                        })
                        .truncate()
                        .shrink(),
                )
                .on_press(move |s: &mut State| {
                    if current {
                        if let Some(v) = s.active_sftp_view_mut() {
                            v.ui.collapsed = !v.ui.collapsed;
                            v.ui.menu = None;
                        }
                    } else {
                        s.files_navigate(Destination::Path(target.clone()));
                    }
                }),
        );
        body = body.child(el().h(4.));
        indent = (indent + 24.).min(max_indent);
    }
    (body, indent)
}

const MORE: f32 = 24.;

fn cell(value: impl Into<String>, width: f32) -> El {
    text(value.into())
        .font(theme::ui(11., 400.))
        .color(theme::quiet())
        .w(width)
        .truncate()
}

fn entry_row(
    view: &SftpTabState,
    kit: &Kit,
    tab: &str,
    entry: &RemoteEntry,
    width: f32,
    indent: f32,
) -> El {
    let path = entry.full_path.clone();
    let directory = entry.is_dir;
    let menu_path = path.clone();
    let selected = view.ui.selected.as_ref() == Some(&path);
    let name_width = width - MORE;
    let mut name = row()
        .w(name_width.max(0.))
        .pl(indent)
        .center_y()
        .gap(4.)
        .clip_soft(0.);
    name = name.child(if directory { arrow(false) } else { el().w(12.) });
    name = name
        .child(if directory {
            folder(false)
        } else {
            document_icon(&entry.name)
        })
        .child(
            text(entry.name.clone())
                .font(kit.ty.ui)
                .color(if selected {
                    theme::green()
                } else {
                    kit.c.text_base
                })
                .min_w(0.)
                .shrink()
                .truncate(),
        );
    let content = row()
        .center_y()
        .w((width - MORE).max(0.))
        .h_full()
        .child(name);
    let mut item = row()
        .key(format!("sftp-entry-{tab}:{path}"))
        .w(width)
        .h(TREE_ROW)
        .radius(4.)
        .hover_group()
        .on_secondary_press(move |s: &mut State, p, _| {
            if let Some(v) = s.active_sftp_view_mut() {
                v.ui.selected = Some(menu_path.clone());
                v.ui.menu = Some(menu_path.clone());
                v.ui.menu_position = Some((p.x, p.y));
            }
        })
        .center_y()
        .hover_fill(kit.c.hover);
    if selected {
        item = item.fill(theme::green().alpha(0.16));
    }
    item.child(content.on_press(move |s: &mut State| s.files_open(&path, directory, false)))
        .child(more(view, kit, tab, entry).group_opacity(
            if view.ui.menu.as_deref() == Some(entry.full_path.as_str()) {
                1.
            } else {
                0.
            },
            1.,
        ))
}

fn listing(view: &SftpTabState, kit: &Kit, tab: &str, available: f32) -> El {
    let ui = &view.ui;
    let width = available.max(100.);
    let (mut body, indent) = branch(col().w(width), view, kit, width);
    if !ui.collapsed {
        let query = if ui.searching {
            ui.search.text.trim().to_lowercase()
        } else {
            String::new()
        };
        let mut empty = true;
        for entry in view.entries.iter().filter(|e| view.visible(e, &query)) {
            empty = false;
            body = body.child(entry_row(view, kit, tab, entry, width, indent));
        }
        if empty {
            let msg = if !query.is_empty() {
                "没有匹配的文件"
            } else if !view.entries.is_empty() {
                "隐藏文件已过滤"
            } else if view.path.is_empty() {
                "连接 SSH 后将显示远程目录"
            } else {
                "暂无文件"
            };
            body = body.child(cell(msg, width));
        }
    }
    col()
        .key(format!("sftp-list-{tab}:{}:{}", view.directory(), ui.list))
        .w_full()
        .grow(1.)
        .min_h(0.)
        .scroll_xy()
        .child(body)
}

fn transfers(view: &SftpTabState, kit: &Kit, width: f32) -> El {
    let mut jobs: Vec<_> = view.transfers.iter().collect();
    jobs.sort_by_key(|(id, t)| (t.state != 0, *id));
    let mut body = col().w_full().gap(4.);
    for (id, t) in jobs {
        let phase = match t.state {
            0 if t.is_upload => "上传中",
            0 => "下载中",
            1 => "已完成",
            2 => "失败",
            _ => "等待",
        };
        let progress = (t.total > 0).then(|| (t.transferred as f32 / t.total as f32).clamp(0., 1.));
        body = body.child(
            col()
                .key(format!("sftp-transfer-{id}"))
                .w_full()
                .child(cell(format!("{phase} · {}  {}", t.name, t.msg), width))
                .children(progress.map(|value| Progress::new(Some(value)).build(kit))),
        );
    }
    col()
        .key("sftp-transfers")
        .w_full()
        .max_h(108.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(body)
}

pub(super) fn panel(state: &State, kit: &Kit, width: f32) -> El {
    let mut panel = col()
        .pt(9.)
        .key("sftp-panel")
        .w(width)
        .h_full()
        .min_h(0.)
        .pl(9.)
        .pr(9.)
        .fill(Color::srgb(0x141414))
        .clip_soft(0.);
    let inner = (width - 18.).max(0.);
    let Some(view) = state.active_sftp_view() else {
        return panel.child(cell("连接 SSH 后将显示远程目录", inner));
    };
    let tab = state.selected.as_deref().unwrap_or_default();
    panel = panel
        .accepts_files({
            let ready = !view.path.is_empty();
            move |p| ready && p.is_file()
        })
        .on_drop_hover(|s: &mut State, over, _| {
            s.status = if over {
                "松开以上传到当前远程目录"
            } else {
                ""
            }
            .into();
        })
        .on_drop_files(|s: &mut State, files, _| s.upload_sftp_files(files))
        .child(location(view, kit, tab, inner))
        .child(toolbar(view, kit));
    if view.ui.searching {
        panel = panel.child(search_box(kit, view, tab, inner));
    }
    panel = panel.child(if view.ui.list {
        list::table(state, view, kit, tab)
    } else {
        listing(view, kit, tab, inner)
    });
    if !view.transfers.is_empty() {
        panel = panel.child(transfers(view, kit, inner));
    }
    let count = view.browser.transfer_queue().jobs().len();
    if count > 0 || !view.status.is_empty() {
        let status = if count > 0 {
            format!("{count} 个传输 · {}", view.status)
        } else {
            view.status.clone()
        };
        panel = panel.child(cell(status, inner));
    }
    panel
}
