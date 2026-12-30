use super::super::SftpTransferView;
use super::*;
use std::collections::HashMap;

mod lifecycle;

type Jobs = HashMap<String, SftpTransferView>;

#[cfg(test)]
pub(super) fn preview() -> Jobs {
    [
        (
            "projects-archive-2026-12-27.tar.gz",
            true,
            3_145_728,
            8_388_608,
            0,
            "",
        ),
        ("server.log", false, 4096, 0, 0, ""),
        (
            "README.md",
            false,
            0,
            8192,
            2,
            t(
                "无法写入目标目录，请检查目录权限后重试。",
                "Cannot write to the destination. Check directory permissions and try again.",
            ),
        ),
        ("config.toml", true, 1024, 1024, 1, ""),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (name, is_upload, transferred, total, state, msg))| {
        (
            i.to_string(),
            SftpTransferView {
                name: name.into(),
                is_upload,
                transferred,
                total,
                state,
                msg: msg.into(),
            },
        )
    })
    .collect()
}

fn bar(value: Option<f32>, kit: &Kit) -> El {
    Progress::new(value)
        .height(4.)
        .color(theme::green())
        .track_color(Color::srgb(0x353535))
        .build(kit)
}

fn detail(job: &SftpTransferView, kit: &Kit, tab: &str, id: &str, tracked: bool) -> El {
    let phase = match (job.is_upload, job.state) {
        (_, 4) => t("已取消", "Cancelled"),
        (true, 0) => t("上传中", "Uploading"),
        (true, 1) => t("上传已完成", "Uploaded"),
        (true, 2) => t("上传失败", "Upload failed"),
        (true, _) => t("等待上传", "Upload queued"),
        (false, 0) => t("下载中", "Downloading"),
        (false, 1) => t("下载已完成", "Downloaded"),
        (false, 2) => t("下载失败", "Download failed"),
        (false, _) => t("等待下载", "Download queued"),
    };
    let color = match job.state {
        0 => theme::accent(),
        2 => kit.c.danger.fg,
        _ => theme::quiet(),
    };
    let glyph = if job.is_upload {
        &icons::UPLOAD
    } else {
        &icons::DOWNLOAD
    };
    let progress = (job.total > 0).then(|| (job.transferred as f64 / job.total as f64).min(1.));
    let bytes = match progress {
        Some(value) => format!(
            "{} / {}  ·  {}%",
            format_size(job.transferred),
            format_size(job.total),
            (value * 100.).floor() as u32
        ),
        None => format!(
            "{} {}",
            t("已传输", "Transferred"),
            format_size(job.transferred)
        ),
    };
    let control = (tracked && matches!(job.state, 0 | 2)).then(|| {
        let retry = job.state == 2;
        let (label, glyph, command) = if retry {
            (t("重试", "Retry"), &icons::REFRESH, "retry")
        } else {
            (t("取消传输", "Cancel transfer"), &glyphs::CLOSE, "cancel")
        };
        let key = format!("sftp-{command}-{id}");
        let (tab, id) = (tab.to_owned(), id.to_owned());
        theme::icon_button(label, glyph)
            .on_press(move |s: &mut State| {
                if retry {
                    s.dispatch_file_transfer(&tab, &id, true);
                } else {
                    s.cancel_file_transfer(&tab, &id);
                }
            })
            .build(kit)
            .key(key)
    });
    let mut item = col()
        .w_full()
        .gap(4.)
        .py(6.)
        .px(8.)
        .radius(4.)
        .fill(Color::srgb(0x16181a))
        .child(
            row()
                .w_full()
                .center_y()
                .gap(5.)
                .child(icon(glyph, 14.).color(color))
                .child(
                    text(phase)
                        .min_w(0.)
                        .shrink()
                        .truncate()
                        .help_when_truncated(phase)
                        .color(color)
                        .font(kit.ty.ui),
                )
                .child(el().grow(1.))
                .child(
                    text(bytes.clone())
                        .font(theme::ui(11., 400.))
                        .color(theme::quiet())
                        .min_w(0.)
                        .shrink()
                        .truncate()
                        .help_when_truncated(bytes),
                )
                .children(control),
        )
        .child(
            text(job.name.clone())
                .w_full()
                .wrap_anywhere()
                .font(kit.ty.ui)
                .color(theme::ink()),
        );
    if job.state == 0 {
        item = item.child(bar(progress.map(|v| v as f32), kit).key("progress"));
    }
    if !job.msg.is_empty() {
        item = item.child(
            text(job.msg.clone())
                .key("message")
                .w_full()
                .wrap_anywhere()
                .font(theme::ui(11., 400.))
                .color(color),
        );
    }
    item
}

pub(super) fn queue(view: &SftpTabState, kit: &Kit, tab: &str, jobs: &Jobs) -> El {
    let expanded = view.ui.transfers_expanded;
    let active = jobs.values().filter(|job| job.state == 0).count();
    let failed = jobs.values().filter(|job| job.state == 2).count();
    let summary = format!("{} ({})", t("传输队列", "Transfers"), jobs.len());
    let mut header = row()
        .key("sftp-transfers-toggle")
        .w_full()
        .h(TREE_ROW)
        .gap(6.)
        .px(6.)
        .center_y()
        .fill(Color::srgb(0x2b2e31))
        .hover_fill(kit.c.hover)
        .role("button")
        .label(if expanded {
            t("收起传输队列", "Collapse transfer queue")
        } else {
            t("展开传输队列", "Expand transfer queue")
        })
        .focusable(true)
        .focus_ring(1., -1., theme::accent())
        .child(arrow(expanded))
        .child(
            text(summary.clone())
                .font(kit.ty.ui_medium)
                .color(theme::ink())
                .min_w(0.)
                .shrink()
                .truncate()
                .help_when_truncated(summary),
        )
        .child(el().grow(1.))
        .on_press(|s: &mut State| {
            if let Some(v) = s.active_sftp_view_mut() {
                v.ui.transfers_expanded = !v.ui.transfers_expanded;
            }
        });
    if active > 0 {
        header = header.child(
            text(format!("{active} {}", t("进行中", "active")))
                .font(kit.ty.ui)
                .color(theme::accent()),
        );
    }
    if failed > 0 {
        header = header.child(
            text(format!("{failed} {}", t("失败", "failed")))
                .font(kit.ty.ui)
                .color(kit.c.danger.fg),
        );
    } else if active == 0 && jobs.values().all(|job| job.state == 1) {
        header = header.child(
            text(t("全部完成", "All done"))
                .font(kit.ty.ui)
                .color(theme::quiet()),
        );
    }
    let mut panel = col()
        .key("sftp-transfers")
        .w_full()
        .min_h(TREE_ROW)
        .shrink()
        .child(header);
    if expanded {
        let mut ordered: Vec<_> = jobs.iter().collect();
        ordered.sort_by_key(|(id, job)| {
            (
                match job.state {
                    0 => 0,
                    2 => 1,
                    _ => 2,
                },
                *id,
            )
        });
        let mut body = col().w_full().gap(4.).py(4.).pr(8.);
        for (id, job) in ordered {
            let tracked = view.browser.transfer_queue().job(id).is_some();
            body =
                body.child(detail(job, kit, tab, id, tracked).key(format!("sftp-transfer-{id}")));
        }
        if view.transfers.values().any(|j| matches!(j.state, 1 | 4)) {
            body = body.child(
                rune_kit::Button::new(t("清除已结束任务", "Clear finished"))
                    .variant(rune_kit::ButtonVariant::Ghost)
                    .on_press(|s: &mut State| {
                        if let Some(view) = s.active_sftp_view_mut() {
                            view.browser.transfer_queue_mut().clear_finished();
                            view.transfers.retain(|_, j| !matches!(j.state, 1 | 4));
                        }
                    })
                    .build(kit)
                    .key("sftp-transfers-clear")
                    .h(26.),
            );
        }
        panel = panel.child(
            col()
                .key(format!("sftp-transfer-list-{tab}"))
                .w_full()
                .min_h(0.)
                .max_h(212.)
                .shrink()
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(body)
                .scroll_bar_styled(theme::scroll_style(kit)),
        );
    } else if active > 0 {
        let running = jobs.values().filter(|job| job.state == 0);
        let progress = if running.clone().all(|job| job.total > 0) {
            let (done, total) = running.fold((0f64, 0f64), |(done, total), job| {
                (
                    done + job.transferred.min(job.total) as f64,
                    total + job.total as f64,
                )
            });
            Some((done / total) as f32)
        } else {
            None
        };
        panel = panel.child(bar(progress, kit));
    }
    panel
}
