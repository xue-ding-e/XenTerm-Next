use super::super::SftpTransferView;
use super::*;
use std::collections::HashMap;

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
            "无法写入目标目录，请检查目录权限后重试。",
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

fn detail(t: &SftpTransferView, kit: &Kit) -> El {
    let (phase, color) = match t.state {
        0 => ("中", theme::accent()),
        1 => ("已完成", theme::quiet()),
        2 => ("失败", kit.c.danger.fg),
        _ => ("等待", theme::quiet()),
    };
    let (direction, glyph) = if t.is_upload {
        ("上传", &icons::UPLOAD)
    } else {
        ("下载", &icons::DOWNLOAD)
    };
    let progress = (t.total > 0).then(|| (t.transferred as f64 / t.total as f64).min(1.));
    let bytes = match progress {
        Some(value) => format!(
            "{} / {}  ·  {}%",
            format_size(t.transferred),
            format_size(t.total),
            (value * 100.).floor() as u32
        ),
        None => format!("已传输 {}", format_size(t.transferred)),
    };
    let mut item = col()
        .w_full()
        .gap(4.)
        .py(6.)
        .px(8.)
        .radius(4.)
        .fill(Color::srgb(0x202020))
        .child(
            row()
                .w_full()
                .center_y()
                .gap(5.)
                .child(icon(glyph, 14.).color(color))
                .child(
                    text(format!("{direction}{phase}"))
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
                ),
        )
        .child(
            text(t.name.clone())
                .w_full()
                .wrap_anywhere()
                .font(kit.ty.ui)
                .color(theme::ink()),
        );
    if t.state == 0 {
        item = item.child(bar(progress.map(|v| v as f32), kit));
    }
    if !t.msg.is_empty() {
        item = item.child(
            text(t.msg.clone())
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
    let active = jobs.values().filter(|t| t.state == 0).count();
    let failed = jobs.values().filter(|t| t.state == 2).count();
    let summary = format!("传输队列 ({})", jobs.len());
    let mut header = row()
        .w_full()
        .h(TREE_ROW)
        .gap(6.)
        .px(6.)
        .center_y()
        .fill(Color::srgb(0x212121))
        .hover_fill(kit.c.hover)
        .role("button")
        .label(if expanded {
            "收起传输队列"
        } else {
            "展开传输队列"
        })
        .focusable(true)
        .focus_ring(1., -1., theme::accent())
        .child(arrow(expanded))
        .child(
            text(summary)
                .font(kit.ty.ui_medium)
                .color(theme::ink())
                .min_w(0.)
                .shrink()
                .truncate(),
        )
        .child(el().grow(1.))
        .on_press(|s: &mut State| {
            if let Some(v) = s.active_sftp_view_mut() {
                v.ui.transfers_expanded = !v.ui.transfers_expanded;
            }
        });
    if active > 0 {
        header = header.child(
            text(format!("{active} 进行中"))
                .font(kit.ty.ui)
                .color(theme::accent()),
        );
    }
    if failed > 0 {
        header = header.child(
            text(format!("{failed} 失败"))
                .font(kit.ty.ui)
                .color(kit.c.danger.fg),
        );
    } else if active == 0 && jobs.values().all(|t| t.state == 1) {
        header = header.child(text("全部完成").font(kit.ty.ui).color(theme::quiet()));
    }
    let mut panel = col()
        .key("sftp-transfers")
        .w_full()
        .min_h(TREE_ROW)
        .shrink()
        .child(header);
    if expanded {
        let mut ordered: Vec<_> = jobs.iter().collect();
        ordered.sort_by_key(|(id, t)| {
            (
                match t.state {
                    0 => 0,
                    2 => 1,
                    _ => 2,
                },
                *id,
            )
        });
        let mut body = col().w_full().gap(4.).py(4.).pr(8.);
        for (id, job) in ordered {
            body = body.child(detail(job, kit).key(format!("sftp-transfer-{id}")));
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
        let running = jobs.values().filter(|t| t.state == 0);
        let progress = if running.clone().all(|t| t.total > 0) {
            let (done, total) = running.fold((0f64, 0f64), |(done, total), t| {
                (
                    done + t.transferred.min(t.total) as f64,
                    total + t.total as f64,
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
