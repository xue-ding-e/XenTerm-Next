//! SFTP workspace. The browser owns the current listing and history. Only
//! the active branch is expanded, so navigating never shows stale siblings.
mod dialog;
mod list;
mod toolbar;
mod transfers;
use super::theme::{self, TREE_ROW};
use super::{
    icons, local_download_dir, parent_remote_path, DownloadConflict, RemoteEntry, SftpTabState,
    State,
};
use crate::i18n::{is_en, t};
use crate::sftp::browser_state::normalize_remote_path;
use crate::ssh::{format_mtime, format_size};
use dialog::FileAction;
use rune::{col, el, icon, row, text, Color, El, Icon, Key, ScrollSpec, TextEdit};
use rune_kit::{glyphs, Kit, Menu, MenuItem, Progress, ScrollBar, TextInput};

fn edge() -> Color {
    Color::srgb(0x505459)
}

fn field_border(focused: bool) -> Color {
    if focused {
        theme::accent()
    } else {
        Color::srgb(0x64696f)
    }
}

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
    overflow: Option<usize>,
    transfers_expanded: bool,
    #[cfg(test)]
    preview_jobs: Option<std::collections::HashMap<String, super::SftpTransferView>>,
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
        self.searching = scene == "files-search";
        self.overflow = (scene == "files-overflow").then_some(8);
        self.transfers_expanded = scene == "files-transfers";
        self.preview_jobs =
            matches!(scene, "files-transfers" | "files-transfers-compact").then(transfers::preview);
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
    pub(super) fn remember_shell_directory(&mut self, tab: &str, path: String) {
        if !path.starts_with('/') || path.chars().any(char::is_control) {
            return;
        }
        let Some(view) = self.sftp_views.get_mut(tab) else {
            return;
        };
        view.shell_directory = Some(normalize_remote_path(&path));
        self.follow_shell_directory(tab);
    }

    pub(super) fn follow_shell_directory(&mut self, tab: &str) {
        if !self.store.borrow().sftp_follow_cd() || !self.sftp_handles.contains_key(tab) {
            return;
        }
        let Some(view) = self.sftp_views.get_mut(tab) else {
            return;
        };
        let Some(next) = view.shell_directory.as_ref() else {
            return;
        };
        let ui = &mut view.ui;
        if view.path.is_empty()
            || next == &view.path
            || ui.dialog.is_some()
            || ui.pending_read.is_some()
            || ui.menu.is_some()
            || ui
                .path
                .as_ref()
                .is_some_and(|e| e.focused || e.text != view.path)
        {
            return;
        }
        let next = next.clone();
        ui.path = None;
        ui.selected = None;
        ui.table.reset_selection();
        ui.collapsed = false;
        self.navigate_sftp_for(tab, next);
    }

    fn toggle_follow_directory(&mut self, tx: &mut rune::Tx) {
        let enabled = {
            let mut store = self.store.borrow_mut();
            let next = !store.sftp_follow_cd();
            store.set_sftp_follow_cd(next);
            if store.save().is_err() {
                store.set_sftp_follow_cd(!next);
                self.manager
                    .show_notice(t("无法保存目录跟随设置。", "Could not save folder sync."));
                return;
            }
            next
        };
        if enabled {
            for tab in self.sftp_views.keys().cloned().collect::<Vec<_>>() {
                self.follow_shell_directory(&tab);
            }
        }
        tx.focus("terminal-surface", false);
        tx.instant();
    }

    fn files_navigate(&mut self, destination: Destination) {
        let Some(view) = self.active_sftp_view_mut() else {
            return;
        };
        let ui = &mut view.ui;
        ui.overflow = None;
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
                view.status = t("正在读取文件…", "Reading file…").into();
            }
        }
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
        .label(t("远程路径", "Remote path"))
        .leading_icon(&glyphs::FOLDER)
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
        .radius(4.)
        .fill(Color::srgb(0x101214))
        .border(1., field_border(edit.focused))
}

fn search_box(kit: &Kit, view: &SftpTabState, tab: &str, width: f32) -> El {
    let id = tab.to_owned();
    TextInput::new(&view.ui.search)
        .height(28.)
        .label(t("搜索文件名或路径", "Search by name or path"))
        .placeholder(t("搜索文件名或路径", "Search by name or path"))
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
        .border(1., field_border(view.ui.search.focused))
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
            theme::icon_button(t("更多", "More actions"), &icons::MORE)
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
    if let (Some(n), Some(tab)) = (view.ui.overflow, state.selected.as_deref()) {
        toolbar::overlay(view, kit, tab, n, layer);
        return;
    }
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
        .min_width(if is_en() { 196. } else { 144. })
        .surface_fill(Color::srgb(0x303030))
        .border_color(edge())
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
        .item(action(t("刷新", "Refresh"), |s, _| s.refresh_sftp()).icon(&icons::REFRESH))
        .item(
            action(t("新建文件", "New file"), |s, _| {
                s.request_file_action(FileAction::NewFile, None)
            })
            .icon(&glyphs::FILE),
        )
        .item(
            action(t("新建文件夹", "New folder"), |s, _| {
                s.request_file_action(FileAction::NewFolder, None)
            })
            .icon(&glyphs::FOLDER),
        );
    if !entry.is_dir {
        menu = menu
            .item(
                action(t("下载", "Download"), |s, e| {
                    s.files_download(&e.full_path)
                })
                .icon(&icons::DOWNLOAD),
            )
            .item(
                action(t("编辑", "Edit"), |s, e| {
                    s.files_open(&e.full_path, false, true)
                })
                .icon(&icons::EDIT),
            )
            .separator();
    }
    for (label, value) in [
        (t("复制文件名", "Copy file name"), entry.name.clone()),
        (
            t("复制绝对路径", "Copy absolute path"),
            entry.full_path.clone(),
        ),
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
            action(t("重命名", "Rename"), |s, e| {
                s.request_file_action(FileAction::Rename, Some(e))
            })
            .icon(&icons::EDIT),
        )
        .item(
            action(t("修改权限", "Change permissions"), |s, e| {
                s.request_file_action(FileAction::Permissions, Some(e))
            })
            .icon(&glyphs::LOCK),
        )
        .item(
            action(t("删除", "Delete"), |s, e| {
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
    let max_indent = (width - 166.).clamp(7., 96.);
    let step = if width < 320. { 18. } else { 24. };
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
                    theme::selected()
                } else {
                    Color::TRANSPARENT
                })
                .pl(indent)
                .gap(5.)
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
                        .min_w(0.)
                        .truncate()
                        .shrink()
                        .help_when_truncated(target.clone()),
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
        indent = (indent + step).min(max_indent);
    }
    (body, indent)
}

const MORE: f32 = theme::TOOL;

fn cell(value: impl Into<String>, width: f32) -> El {
    let value = value.into();
    text(value.clone())
        .font(theme::ui(11., 400.))
        .color(theme::quiet())
        .w(width)
        .truncate()
        .help_when_truncated(value)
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
        .gap(5.)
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
                .color(kit.c.text_base)
                .min_w(0.)
                .shrink()
                .truncate()
                .help_when_truncated(entry.name.clone()),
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
        item = item.fill(theme::selected());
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
    let width = available.max(0.);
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
                t("没有匹配的文件", "No matching files")
            } else if !view.entries.is_empty() {
                t("隐藏文件已过滤", "Hidden files filtered out")
            } else if view.path.is_empty() {
                t(
                    "连接 SSH 后将显示远程目录",
                    "Connect via SSH to browse files",
                )
            } else {
                t("暂无文件", "No files")
            };
            body = body.child(
                row()
                    .w_full()
                    .h(TREE_ROW)
                    .pl(indent)
                    .center_y()
                    .child(cell(msg, (width - indent).max(0.))),
            );
        }
    }
    col()
        .key(format!("sftp-list-{tab}:{}:{}", view.directory(), ui.list))
        .w_full()
        .grow(1.)
        .min_h(0.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(body)
        .scroll_bar_styled(theme::scroll_style(kit))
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
        .fill(Color::srgb(0x202225))
        .clip_soft(0.)
        .child(theme::right_rule().w(1.).fill(edge()));
    let inner = (width - 18.).max(0.);
    let Some(view) = state.active_sftp_view() else {
        return panel.child(cell(
            t(
                "连接 SSH 后将显示远程目录",
                "Connect via SSH to browse files",
            ),
            inner,
        ));
    };
    let tab = state.selected.as_deref().unwrap_or_default();
    let drop_owner = state.active_aux().map(|a| a.generation);
    let drop_directory = view.path.clone();
    let follow = state.store.borrow().sftp_follow_cd();
    let label = if follow {
        t("停止跟随终端目录", "Stop following terminal folder")
    } else {
        t("跟随终端目录", "Follow terminal folder")
    };
    panel = panel
        .accepts_files({
            let ready = !view.path.is_empty();
            move |p| ready && p.is_file()
        })
        .on_drop_hover(|s: &mut State, over, _| {
            s.status = if over {
                t(
                    "松开以上传到当前远程目录",
                    "Drop to upload to the current remote directory",
                )
            } else {
                ""
            }
            .into();
        })
        .on_drop_files(move |s: &mut State, files, _| {
            if drop_owner.is_some()
                && drop_owner == s.active_aux().map(|a| a.generation)
                && s.active_sftp_view()
                    .is_some_and(|v| v.path == drop_directory)
            {
                s.upload_sftp_files(files);
            }
        })
        .child(
            row()
                .key("sftp-location")
                .w_full()
                .gap(6.)
                .items_center()
                .child(location(view, kit, tab, (inner - 32.).max(0.)))
                .child(
                    theme::icon_button(label, &icons::NAV_LINK)
                        .side(26.)
                        .skin_with(move |b| {
                            if follow {
                                b.icon(theme::accent()).fill(theme::selected())
                            } else {
                                b
                            }
                        })
                        .on_press(State::toggle_follow_directory)
                        .build(kit)
                        .key("sftp-follow-cwd"),
                ),
        )
        .child(toolbar::bar(view, kit, tab, inner));
    if view.ui.searching {
        panel = panel.child(
            col()
                .w_full()
                .py(5.)
                .child(search_box(kit, view, tab, inner)),
        );
    }
    panel = panel.child(if view.ui.list {
        list::table(state, view, kit, tab)
    } else {
        col()
            .w_full()
            .grow(1.)
            .min_h(0.)
            .fill(Color::srgb(0x16181a))
            .clip_rounded(4.)
            .border(1., edge())
            .px(3.)
            .py(3.)
            .child(listing(view, kit, tab, inner - 6.))
    });
    let jobs = &view.transfers;
    #[cfg(test)]
    let jobs = view.ui.preview_jobs.as_ref().unwrap_or(jobs);
    if !jobs.is_empty() {
        panel = panel.child(transfers::queue(view, kit, tab, jobs));
    }
    if !view.status.is_empty() {
        let status = view.status.clone();
        panel = panel.child(
            row()
                .key("sftp-status")
                .w_full()
                .h(22.)
                .center_y()
                .child(cell(status, inner)),
        );
    }
    panel
}
