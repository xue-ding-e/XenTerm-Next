//! File requests and edit buffers live in the originating SFTP tab.
//! A failed read can display an error, but must never become a writable file.
use super::*;
use crate::sftp::{SftpAutomationOperation as Operation, SftpCommand};
use rune_kit::{Button, ButtonVariant, Dialog, TextArea};
use uuid::Uuid;

#[derive(Copy, Clone, PartialEq, Eq)]
pub(super) enum FileAction {
    NewFile,
    NewFolder,
    Rename,
    Permissions,
    Delete,
    Read,
    Edit,
}

impl FileAction {
    fn title(self) -> &'static str {
        match self {
            Self::NewFile => t("新建文件", "New file"),
            Self::NewFolder => t("新建文件夹", "New folder"),
            Self::Rename => t("重命名", "Rename"),
            Self::Permissions => t("修改权限", "Change permissions"),
            Self::Delete => t("删除远程条目", "Delete remote item"),
            Self::Read => t("查看文件", "View file"),
            Self::Edit => t("在线编辑", "Edit remote file"),
        }
    }
}

pub(super) struct FileDialog {
    kind: FileAction,
    path: String,
    name: String,
    value: TextEdit,
    original: String,
    failure: Option<String>,
    operation: Option<Uuid>,
    discard: bool,
}

impl FileDialog {
    pub(super) fn new(kind: FileAction, path: String, name: String, initial: String) -> Self {
        Self {
            kind,
            path,
            name,
            value: TextEdit::new(&initial),
            original: initial,
            failure: None,
            operation: None,
            discard: false,
        }
    }

    fn to_operation(&self, view: &SftpTabState) -> Result<Operation, &'static str> {
        let path = &self.path;
        if path.is_empty() || path.contains('\0') {
            return Err(t("目标路径不可用。", "The target path is unavailable."));
        }
        if !matches!(self.kind, FileAction::NewFile | FileAction::NewFolder)
            && (path == "/" || !view.entries.iter().any(|e| e.full_path == *path))
        {
            return Err(t(
                "目录已变化，请刷新后重试。",
                "The directory changed. Refresh and try again.",
            ));
        }
        let input = self.value.text.trim();
        match self.kind {
            FileAction::Read => Err(t("当前文件为只读预览。", "This preview is read-only.")),
            FileAction::Edit => Ok(Operation::WriteText {
                remote: path.clone(),
                content: self.value.text.clone(),
            }),
            FileAction::Delete => Ok(Operation::Delete(path.clone())),
            FileAction::Permissions => {
                if !(3..=4).contains(&input.len())
                    || !input.bytes().all(|n| (b'0'..=b'7').contains(&n))
                {
                    return Err(t(
                        "请输入 3 或 4 位八进制权限，例如 0644。",
                        "Enter 3 or 4 octal digits, such as 0644.",
                    ));
                }
                let mode = u32::from_str_radix(input, 8)
                    .map_err(|_| t("权限格式无效。", "Invalid permission mode."))?;
                Ok(Operation::Chmod {
                    path: path.clone(),
                    mode,
                })
            }
            FileAction::NewFile | FileAction::NewFolder | FileAction::Rename => {
                if matches!(input, "" | "." | "..")
                    || input.contains(['/', '\\'])
                    || input.chars().any(char::is_control)
                {
                    return Err(t(
                        "名称不能为空，也不能包含路径分隔符或控制字符。",
                        "Enter a valid name without path separators or control characters.",
                    ));
                }
                let parent = if self.kind == FileAction::Rename {
                    parent_remote_path(path)
                } else {
                    path.clone()
                };
                if parent != view.directory() {
                    return Err(t(
                        "当前目录已变化，请重新选择。",
                        "The directory changed. Select the item again.",
                    ));
                }
                let dest = format!("{}/{input}", parent.trim_end_matches('/'));
                if view.entries.iter().any(|e| e.full_path == dest) {
                    return Err(t(
                        "已存在同名条目。",
                        "An item with this name already exists.",
                    ));
                }
                match self.kind {
                    FileAction::NewFolder => Ok(Operation::MkDir(dest)),
                    FileAction::NewFile => Ok(Operation::TouchFile(dest)),
                    _ => Ok(Operation::Rename {
                        from: self.path.clone(),
                        to: dest,
                    }),
                }
            }
        }
    }
}

impl SftpTabState {
    pub(in crate::rune_ui) fn receive_file(
        &mut self,
        path: String,
        name: String,
        content: String,
        error: String,
        edit: bool,
    ) {
        if !matches!(&self.ui.pending_read,Some((key,want_edit)) if key==&path && edit==*want_edit)
        {
            return;
        }
        self.ui.pending_read = None;
        if !error.is_empty() {
            self.status = error;
            return;
        }
        self.status.clear();
        if self.ui.dialog.is_none() {
            self.ui.dialog = Some(FileDialog::new(
                if edit {
                    FileAction::Edit
                } else {
                    FileAction::Read
                },
                path,
                name,
                content,
            ));
        }
    }
}

impl State {
    pub(super) fn request_file_action(&mut self, kind: FileAction, entry: Option<&RemoteEntry>) {
        let Some(view) = self.active_sftp_view_mut() else {
            return;
        };
        if view.path.is_empty() || view.ui.dialog.is_some() {
            return;
        }
        let target = entry
            .map(|r| r.full_path.clone())
            .unwrap_or_else(|| view.directory().to_owned());
        let name = entry.map(|r| r.name.clone()).unwrap_or_default();
        let initial = match kind {
            FileAction::Rename => name.clone(),
            FileAction::Permissions => entry
                .filter(|r| r.mode != 0)
                .map(|r| format!("{:04o}", r.mode & 0o7777))
                .unwrap_or_default(),
            _ => String::new(),
        };
        view.ui.pending_read = None;
        view.ui.dialog = Some(FileDialog::new(kind, target, name, initial));
    }

    fn close_file_dialog(&mut self) {
        let Some(v) = self.active_sftp_view_mut() else {
            return;
        };
        let Some(dialog) = v.ui.dialog.as_mut() else {
            return;
        };
        if dialog.operation.is_some() {
            return;
        }
        if dialog.kind == FileAction::Edit
            && dialog.value.text != dialog.original
            && !dialog.discard
        {
            dialog.discard = true;
            return;
        }
        if dialog.discard {
            dialog.discard = false;
        } else {
            v.ui.dialog = None;
        }
    }

    fn finish_file_action(&mut self) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        let Some(view) = self.sftp_views.get_mut(&id) else {
            return;
        };
        let Some(dialog) = view.ui.dialog.as_ref() else {
            return;
        };
        if dialog.operation.is_some() {
            return;
        }
        if dialog.discard {
            view.ui.dialog = None;
            return;
        }
        if dialog.kind == FileAction::Read {
            if let Some(dialog) = &mut view.ui.dialog {
                dialog.kind = FileAction::Edit;
            }
            return;
        }
        let operation = dialog.to_operation(view);
        let Some(dialog) = &mut view.ui.dialog else {
            return;
        };
        let operation = match operation {
            Ok(op) => op,
            Err(error) => {
                dialog.failure = Some(error.to_owned());
                return;
            }
        };
        let Some((handle, app)) = self.sftp_handles.get(&id).zip(self.app_handle.clone()) else {
            dialog.failure = Some(
                t(
                    "连接已断开，未提交更改。",
                    "Disconnected. Changes were not submitted.",
                )
                .into(),
            );
            return;
        };
        let (reply, response) = tokio::sync::oneshot::channel();
        if handle
            .commands
            .send(SftpCommand::Automation {
                operation,
                completion: reply,
            })
            .is_err()
        {
            dialog.failure = Some(
                t(
                    "文件服务已关闭，未提交更改。",
                    "The file service stopped. Changes were not submitted.",
                )
                .into(),
            );
            return;
        }
        let request = Uuid::new_v4();
        dialog.operation = Some(request);
        dialog.failure = None;
        self.runtime.spawn(async move {
            let result = response.await;
            app.update(move |s: &mut State, _| {
                let Some(view) = s.sftp_views.get_mut(&id) else {
                    return;
                };
                let Some(d) = view
                    .ui
                    .dialog
                    .as_mut()
                    .filter(|d| d.operation == Some(request))
                else {
                    return;
                };
                d.operation = None;
                match result {
                    Ok(Ok(_)) => {
                        view.status = if d.kind == FileAction::Edit {
                            t("文件已保存", "File saved").into()
                        } else {
                            t("操作已完成", "Operation complete").into()
                        };
                        view.ui.dialog = None;
                        view.ui.selected = None;
                        if let Some(handle) = s.sftp_handles.get(&id) {
                            handle.refresh_dir(view.path.clone());
                        }
                    }
                    Ok(Err(error)) => d.failure = Some(error),
                    Err(_) => d.failure = Some(
                        t(
                            "连接中断，操作结果未知。请先核对远程文件。",
                            "Connection lost. The result is unknown. Check the remote file first.",
                        )
                        .into(),
                    ),
                }
            });
        });
    }
}

pub(super) fn show(state: &State, kit: &Kit, layer: &mut Vec<El>) -> bool {
    let Some(d) = state.active_sftp_view().and_then(|v| v.ui.dialog.as_ref()) else {
        return false;
    };
    let busy = d.operation.is_some();
    let document = matches!(d.kind, FileAction::Edit | FileAction::Read) && !d.discard;
    let title = if document {
        let dirty = d.kind == FileAction::Edit && d.value.text != d.original;
        let marker = if dirty {
            t("  • 未保存", "  • Unsaved")
        } else {
            ""
        };
        if d.name.chars().count() <= 24 && !d.name.chars().any(char::is_control) {
            format!("{} · {}{marker}", d.kind.title(), d.name)
        } else {
            format!("{}{marker}", d.kind.title())
        }
    } else if d.discard {
        t("放弃未保存的更改？", "Discard unsaved changes?").to_string()
    } else {
        d.kind.title().to_string()
    };
    let mut path = row().w_full().min_w(0.).center_y().gap(6.);
    if document {
        path = path.child(document_icon(&d.name));
    }
    let mut body = col().w_full().min_w(0.).gap(10.).pb(8.).child(
        path.child(
            text(d.path.clone())
                .font(kit.ty.ui)
                .color(kit.c.text_muted)
                .min_w(0.)
                .shrink()
                .truncate()
                .help_when_truncated(d.path.clone()),
        ),
    );
    let id = state.selected.clone().unwrap_or_default();
    if d.discard {
        body = body.child(
            text(t(
                "未保存的内容会丢失。",
                "You will lose your unsaved changes.",
            ))
            .w_full()
            .wrap()
            .font(kit.ty.ui)
            .color(theme::ink()),
        );
    } else if d.kind == FileAction::Delete {
        body = body.child(
            text(t("将从远程服务器删除该条目。删除目录会同时删除其中的内容，无法撤销。", "This will delete the remote item and any directory contents. You cannot undo this action."))
                .font(kit.ty.ui)
                .w_full()
                .wrap()
                .color(kit.c.danger.fg),
        );
    } else if document {
        let mut code = kit.clone();
        code.metrics.text_area = Some(rune_kit::TextAreaMetrics {
            style: kit.ty.mono,
            padding: 10.,
        });
        let editor = TextArea::new(&d.value)
            .plain()
            .label(t("文件内容", "File contents"))
            .rows(20)
            .max_height(380.)
            .scroll_bar(true)
            .width(None)
            .return_inserts_newline(true)
            .read_only(d.kind == FileAction::Read || busy)
            .on_edit_opt(move |s: &mut State| {
                Some(&mut s.sftp_views.get_mut(&id)?.ui.dialog.as_mut()?.value)
            })
            .build(&code)
            .key("file-edit-text")
            .radius(4.)
            .fill(Color::srgb(0x101218))
            .border(
                1.,
                field_border(d.value.focused && d.kind == FileAction::Edit),
            );
        body = body.child(editor);
    } else {
        let label = if d.kind == FileAction::Permissions {
            t("权限模式", "Permission mode")
        } else if d.kind == FileAction::Rename {
            t("新名称", "New name")
        } else {
            t("名称", "Name")
        };
        let field = TextInput::new(&d.value)
            .plain()
            .height(32.)
            .label(label)
            .width(None)
            .placeholder(if d.kind == FileAction::Permissions {
                "0644"
            } else {
                t("请输入名称", "Enter a name")
            })
            .on_edit_opt(move |s: &mut State| {
                Some(&mut s.sftp_views.get_mut(&id)?.ui.dialog.as_mut()?.value)
            })
            .on_key_preview(|s: &mut State, event, _| {
                if event.key == Key::Enter {
                    s.finish_file_action();
                    true
                } else {
                    false
                }
            })
            .build(kit)
            .key("remote-file-value")
            .radius(4.)
            .fill(Color::srgb(0x101218))
            .border(1., field_border(d.value.focused))
            .disabled(busy);
        body = body
            .child(text(label).font(kit.ty.ui).color(theme::ink()))
            .child(field);
    }
    if let Some(error) = &d.failure {
        body = body.child(
            text(error)
                .w_full()
                .min_w(0.)
                .wrap_anywhere()
                .font(kit.ty.ui)
                .color(kit.c.danger.fg),
        );
    }
    let label = if busy {
        t("处理中…", "Working…")
    } else if d.discard {
        t("放弃更改", "Discard changes")
    } else {
        match d.kind {
            FileAction::NewFile | FileAction::NewFolder => t("创建", "Create"),
            FileAction::Delete => t("删除", "Delete"),
            FileAction::Rename => t("重命名", "Rename"),
            FileAction::Read => t("编辑", "Edit"),
            FileAction::Edit | FileAction::Permissions => t("保存", "Save"),
        }
    };
    let mut ok = theme::action(label);
    if d.kind == FileAction::Delete || d.discard {
        ok = ok.skin_with(|s| theme::primary(s).fill(Color::srgb(0xb53939)));
    }
    let footer = row()
        .w_full()
        .gap(6.)
        .items_center()
        .child(el().grow(1.))
        .child(
            Button::new(if d.discard {
                t("继续编辑", "Keep editing")
            } else {
                t("取消", "Cancel")
            })
            .variant(ButtonVariant::Outline)
            .disabled(busy)
            .on_press(State::close_file_dialog)
            .build(kit)
            .min_w(60.)
            .h(32.),
        )
        .child(
            ok.disabled(busy)
                .on_press(State::finish_file_action)
                .build(kit)
                .min_w(60.)
                .h(32.)
                .key("file-action-submit"),
        );
    Dialog::new("remote-file", title)
        .open(true)
        .width(if document { 840. } else { 442. })
        .fit()
        .layer_margin(if document { theme::TITLEBAR } else { 16. })
        .body_scrollable(true)
        .body_padded(true)
        .click_outside(false)
        .on_close(State::close_file_dialog)
        .close_disabled(busy)
        .child(body)
        .footer(footer)
        .build(kit, layer);
    true
}
