//! Read-only SSH monitor. History belongs to the tab, never to a render pass.
use super::{
    icons,
    theme::{self, accent, icon_button, ink, quiet, ui},
    State,
};
use crate::i18n::{is_en, t};
use crate::session::protocol::SessionEvent;
use rune::{col, el, icon, row, text, Color, El, Icon, ScrollSpec, Shape, Tx};
use rune_kit::{glyphs, Kit, LineChart, Progress, ProgressCircle, ScrollBar};
use std::collections::VecDeque;

fn waiting() -> &'static str {
    t("待采样", "Pending")
}

const HISTORY: usize = 60;

#[derive(Default)]
pub(super) struct MonitorData {
    hostname: String,
    user: String,
    cpu: VecDeque<f32>,
    net: VecDeque<(u64, u64)>,
    memory: Option<(u64, u64)>,
    swap: Option<(u64, u64)>,
    interfaces: Vec<(String, u64, u64)>,
    mounts: Vec<(String, u64, u64)>,
    show_interfaces: bool,
    show_mounts: bool,
    local: Option<(u64, u64)>,
}

fn push<T>(samples: &mut VecDeque<T>, sample: T) {
    if samples.len() == HISTORY {
        samples.pop_front();
    }
    samples.push_back(sample);
}

fn present(s: &str) -> Option<&str> {
    let s = s.trim();
    (!s.is_empty() && s != "-").then_some(s)
}

impl MonitorData {
    /// Expand existing fixture samples without introducing a second data source.
    #[cfg(test)]
    pub(super) fn preview_details(&mut self) {
        self.show_interfaces = true;
        self.show_mounts = true;
    }

    pub(super) fn observe(&mut self, event: &SessionEvent) {
        let SessionEvent::ResourceStats {
            cpu_sampled,
            cpu_percent,
            mem_used_kib,
            mem_total_kib,
            swap_used_kib,
            swap_total_kib,
            net,
            disks,
            local_storage,
            current_user,
            sys,
            ..
        } = event
        else {
            return;
        };
        if let Some(user) = present(current_user) {
            self.user = user.to_owned();
        }
        // The delayed details probe has its own counter baselines.
        if let Some(details) = sys {
            self.hostname = details
                .overview
                .iter()
                .find(|(label, _)| matches!(label.as_str(), "主机名称" | "Hostname"))
                .map(|(_, v)| v.clone())
                .unwrap_or_default();
            return;
        }
        if *cpu_sampled && (0.0..=1.0).contains(cpu_percent) {
            push(&mut self.cpu, *cpu_percent);
        } else {
            self.cpu.clear();
        }

        self.interfaces.clone_from(net);
        if net.is_empty() {
            self.net.clear();
        } else {
            let rates = net.iter().fold((0u64, 0u64), |(rx, tx), (_, down, up)| {
                (rx.saturating_add(*down), tx.saturating_add(*up))
            });
            push(&mut self.net, rates);
        }
        self.memory = (*mem_total_kib > 0 && mem_used_kib <= mem_total_kib)
            .then_some((*mem_used_kib, *mem_total_kib));
        self.swap = (*swap_total_kib > 0 && swap_used_kib <= swap_total_kib)
            .then_some((*swap_used_kib, *swap_total_kib));
        self.mounts.clear();
        self.mounts.extend(
            disks
                .iter()
                .filter(|(_, free, total)| *total > 0 && free <= total)
                .map(|(path, free, total)| (path.clone(), total - free, *total)),
        );
        self.local = local_storage
            .filter(|(free, total)| *total > 0 && free <= total)
            .map(|(free, total)| (total - free, total));
    }
}

static RAM: Icon = Icon {
    name: "xenterm-monitor-ram",
    view: 16.,
    body: r#"<path fill="none" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round" d="M1 4h14v7H1z M4 6v3 M8 6v3 M12 6v3 M3 11v2 M6 11v2 M10 11v2 M13 11v2"/>"#,
};
static DRIVE: Icon = Icon {
    name: "xenterm-monitor-drive",
    view: 16.,
    body: r#"<path fill="none" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round" d="M1 9l3-6h8l3 6v4H1z M1 9h14 M10 11h1 M12 11h1"/>"#,
};

fn label(value: &str, color: Color) -> El {
    text(value.to_owned())
        .font(ui(12., 400.))
        .color(color)
        .shrink()
        .min_w(0.)
        .truncate()
}

fn pair(name: &str, value: &str) -> El {
    row()
        .w_full()
        .center_y()
        .gap(6.)
        .child(label(name, quiet()))
        .child(el().grow(1.))
        .child(label(value, ink()))
}

fn tag(value: &str) -> El {
    row()
        .max_w(174.)
        .shrink()
        .h(20.)
        .pl(6.)
        .pr(6.)
        .center_y()
        .radius(4.)
        .fill(Color::srgb(0x183425))
        .border(1., Color::srgb(0x28583c))
        .child(
            text(value.to_owned())
                .font(ui(11., 500.))
                .color(Color::srgb(0x77d799))
                .shrink()
                .min_w(0.)
                .truncate(),
        )
}

fn card(title: &'static str, en: &'static str, glyph: &'static Icon, right: El) -> El {
    col()
        .key(title)
        .w_full()
        .padding(10.)
        .gap(6.)
        .radius(4.)
        .fill(Color::srgb(0x1f1f1f))
        .border(1., Color::srgb(0x505050))
        .child(
            row()
                .key("heading")
                .w_full()
                .center_y()
                .gap(6.)
                .child(icon(glyph, 16.).color(accent()))
                .child(text(t(title, en)).font(ui(13., 600.)).color(ink()))
                .child(el().grow(1.))
                .child(right.key("summary").min_w(0.).shrink()),
        )
}

// Reserve the lower edge for the horizontal thumb, leaving adjacent values fixed.
fn scroll_name(key: &str, name: &str, color: Color, kit: &Kit) -> El {
    row()
        .key(key.to_owned())
        .min_w(0.)
        .shrink()
        .h(21.)
        .scroll_x()
        .scroll_x_wheel(true)
        .child(
            text(name.to_owned())
                .font(ui(12., 400.))
                .color(color)
                .pb(5.)
                .single_line(),
        )
        .scroll_bar_styled(theme::scroll_style(kit).horizontal())
}

fn system_row(name: &'static str, en: &'static str, value: &str, kit: &Kit) -> El {
    row()
        .w_full()
        .center_y()
        .gap(5.)
        .child(text(t(name, en)).font(ui(12., 400.)).color(quiet()))
        .child(el().grow(1.))
        .child(scroll_name(name, value, ink(), kit))
}

fn system(state: &State, data: &MonitorData, kit: &Kit) -> El {
    let session = state.selected_session();
    let os = state
        .active_aux()
        .and_then(|a| a.system.as_deref())
        .and_then(present);
    let os = row()
        .max_w(174.)
        .shrink()
        .min_w(0.)
        .px(6.)
        .radius(4.)
        .fill(Color::srgb(0x183425))
        .border(theme::HAIRLINE, Color::srgb(0x28583c))
        .child(scroll_name(
            "os",
            os.unwrap_or(waiting()),
            Color::srgb(0x77d799),
            kit,
        ));
    let mut body = card("系统", "System", &icons::MONITOR, os);
    if state.manager.hide_addresses {
        return body
            .child(pair(t("地址", "Address"), "••••••••"))
            .child(pair(t("主机名称", "Hostname"), "••••••••"))
            .child(pair(t("登录用户", "User"), "••••••••"));
    }
    if let Some(addr) = session.and_then(|s| present(&s.address)) {
        let id = state.selected.clone();
        let kind = if addr.parse::<std::net::IpAddr>().is_ok() {
            "IP"
        } else {
            t("地址", "Address")
        };
        body = body.child(
            row()
                .w_full()
                .center_y()
                .gap(4.)
                .child(text(kind).font(ui(12., 400.)).color(quiet()))
                .child(el().grow(1.))
                .child(scroll_name("address", addr, ink(), kit))
                .child(
                    icon_button(t("复制地址", "Copy address"), &glyphs::COPY)
                        .side(20.)
                        .skin_with(|s| s.icon(accent()))
                        .on_press(move |state: &mut State, tx: &mut Tx| {
                            if !state.manager.hide_addresses && state.selected == id {
                                if let Some(addr) =
                                    state.selected_session().and_then(|s| present(&s.address))
                                {
                                    tx.copy(addr.to_owned());
                                }
                            }
                        })
                        .build(kit)
                        .key("copy-address"),
                ),
        );
    } else {
        body = body.child(pair("IP", waiting()));
    }
    body.child(system_row(
        "主机名称",
        "Hostname",
        present(&data.hostname).unwrap_or(waiting()),
        kit,
    ))
    .child(match present(&data.user) {
        Some(user) => system_row("登录用户", "User", user, kit),
        None => match session.and_then(|s| present(&s.login)) {
            Some(login) => system_row("配置用户", "Saved user", login, kit),
            None => pair(t("登录用户", "User"), waiting()),
        },
    })
}

fn bar(kit: &Kit, fraction: f32) -> El {
    Progress::new(Some(fraction))
        .height(6.)
        .color(accent())
        .track_color(Color::srgb(0x393939))
        .build(kit)
}

fn core_count(n: u32, english: bool) -> String {
    match (english, n) {
        (false, _) => format!("{n} 核"),
        (true, 1) => "1 core".into(),
        (true, _) => format!("{n} cores"),
    }
}

fn cpu(data: &MonitorData, cores: Option<u32>, kit: &Kit) -> El {
    let mut head = row().center_y().gap(8.);
    let Some(&usage) = data.cpu.back() else {
        return card("CPU", "CPU", &icons::ACTIVITY, tag(waiting()));
    };
    if data.cpu.len() > 1 {
        let dx = 94. / (data.cpu.len() - 1) as f32;
        let points: Vec<_> = data
            .cpu
            .iter()
            .enumerate()
            .map(|(i, v)| [1. + i as f32 * dx, 21. - 20. * v])
            .collect();
        head = head.child(
            el().key("sparkline")
                .size(96., 22.)
                .shape(Shape::new().stroke(points, 1.5, accent())),
        );
    }
    let info = cores
        .filter(|n| *n > 0)
        .map(|n| core_count(n, is_en()))
        .unwrap_or_else(|| t("核心数待采样", "Pending").into());
    card(
        "CPU",
        "CPU",
        &icons::ACTIVITY,
        head.child(tag(&format!("{:.1}%", usage * 100.)).key("percent")),
    )
    .child(pair(t("处理器", "Processor"), &info).key("cores"))
    .child(bar(kit, usage).key("load"))
}

fn bytes(mut n: f64) -> String {
    if n < 1024. {
        return format!("{n:.0} B");
    }
    for unit in ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"] {
        n /= 1024.;
        if n < 1024. {
            return format!("{n:.1} {unit}");
        }
    }
    format!("{n:.1} EiB")
}

fn memory(data: &MonitorData, kit: &Kit) -> El {
    let kib = |n: u64| bytes(n as f64 * 1024.);
    let mut body = if let Some((used, total)) = data.memory {
        let ratio = used as f32 / total as f32;
        card(
            "内存",
            "Memory",
            &RAM,
            tag(&format!("{:.1}%", ratio * 100.)),
        )
        .child(
            row()
                .key("memory-usage")
                .w_full()
                .center_y()
                .gap(if is_en() { 10. } else { 18. })
                .child(
                    ProgressCircle::new(ratio)
                        .size(64.)
                        .thickness(6.)
                        .label(t("内存占用", "Memory usage"))
                        .color(accent())
                        .track_color(Color::srgb(0x393939))
                        .build(kit),
                )
                .child(
                    col()
                        .grow(1.)
                        .min_w(0.)
                        .gap(6.)
                        .child(pair(t("已用", "Used"), &kib(used)))
                        .child(pair(t("可用", "Available"), &kib(total - used)))
                        .child(pair(t("总计", "Total"), &kib(total))),
                ),
        )
    } else {
        card("内存", "Memory", &RAM, tag(waiting()))
    };
    if let Some((used, total)) = data.swap {
        body = body
            .child(divider())
            .child(pair(
                t("交换分区", "Swap"),
                &format!("{} / {}", kib(used), kib(total)),
            ))
            .child(bar(kit, used as f32 / total as f32));
    }
    body
}

fn divider() -> El {
    el().w_full().h(1.).fill(Color::srgb(0x484848))
}

fn disclosure(
    state: &State,
    kit: &Kit,
    name: &'static str,
    en: &'static str,
    open: bool,
    field: fn(&mut MonitorData) -> &mut bool,
) -> El {
    let (Some(id), Some(aux)) = (state.selected.clone(), state.active_aux()) else {
        return el();
    };
    let generation = aux.generation;
    let (action, glyph) = if open {
        (t("收起", "Collapse"), &glyphs::CHEVRON_UP)
    } else {
        (t("展开", "Expand"), &glyphs::CHEVRON_DOWN)
    };
    let help = if is_en() {
        format!("{action} {en} details")
    } else {
        format!("{action}{name}明细")
    };
    icon_button(help, glyph)
        .side(22.)
        .on_press(move |state: &mut State, _: &mut Tx| {
            if state.selected.as_ref() != Some(&id) {
                return;
            }
            if let Some(aux) = state
                .session_aux
                .get_mut(&id)
                .filter(|a| a.generation == generation)
            {
                let expanded = field(&mut aux.monitor);
                *expanded = !*expanded;
            }
        })
        .build(kit)
        .key(format!("{generation}-{name}"))
}

fn interface_count(n: usize, english: bool) -> String {
    match (english, n) {
        (false, _) => format!("{n} 个接口合计"),
        (true, 1) => "1 interface".into(),
        (true, _) => format!("{n} interfaces"),
    }
}

// Hidden rows keep their original Chinese key even when the visible alias changes.
fn detail_name<'a>(
    raw: &'a str,
    index: usize,
    hidden: bool,
    zh: &str,
    localized: &str,
) -> (std::borrow::Cow<'a, str>, std::borrow::Cow<'a, str>) {
    if hidden {
        let number = index + 1;
        (
            format!("{zh} {number}").into(),
            format!("{localized} {number}").into(),
        )
    } else {
        (raw.into(), raw.into())
    }
}

fn network(state: &State, data: &MonitorData, kit: &Kit) -> El {
    let Some(&(rx, tx)) = data.net.back() else {
        return card("网络", "Network", &icons::NETWORK, tag(waiting()));
    };
    let head = row()
        .center_y()
        .gap(4.)
        .child(tag(&interface_count(data.interfaces.len(), is_en())))
        .child(disclosure(
            state,
            kit,
            "网卡",
            "interface",
            data.show_interfaces,
            |d| &mut d.show_interfaces,
        ));
    let body = card("网络", "Network", &icons::NETWORK, head);
    let down = format!("{} {}/s", t("下载", "Down"), bytes(rx as f64));
    let up = format!("{} {}/s", t("上传", "Up"), bytes(tx as f64));
    let blue = Color::srgb(0x72b7fb);
    let mut body = if data.net.len() == 1 {
        body.child(
            row()
                .key("initial-rates")
                .center_y()
                .gap(12.)
                .child(label(&down, accent()))
                .child(label(&up, blue)),
        )
        .child(label(t("趋势待采样", "Waiting for trend data"), quiet()).key("waiting"))
    } else {
        let series = |i: fn(&(u64, u64)) -> f32| data.net.iter().map(i).collect::<Vec<_>>();
        body.child(
            LineChart::new(format!(
                "network-rates-{}",
                state.selected.as_deref().unwrap_or_default()
            ))
            .max_x_labels(0)
            .height(72.)
            .line_width(1.5)
            .series_colored(down, series(|v| v.0 as f32), accent())
            .series_colored(up, series(|v| v.1 as f32), blue)
            .format(|v| bytes(v as f64))
            .build(kit),
        )
    };
    if data.show_interfaces {
        for (index, (name, rx, tx)) in data.interfaces.iter().enumerate() {
            let (key, name) = detail_name(
                name,
                index,
                state.manager.hide_addresses,
                "网卡",
                t("网卡", "Interface"),
            );
            body = body.child(
                col()
                    .key(format!("interface-{index}-{key}"))
                    .w_full()
                    .gap(3.)
                    .child(divider())
                    .child(scroll_name("interface", &name, ink(), kit))
                    .child(
                        row()
                            .w_full()
                            .center_y()
                            .gap(6.)
                            .child(label(
                                &format!("{} {}/s", t("下载", "Down"), bytes(*rx as f64)),
                                accent(),
                            ))
                            .child(el().grow(1.))
                            .child(label(
                                &format!("{} {}/s", t("上传", "Up"), bytes(*tx as f64)),
                                blue,
                            )),
                    ),
            );
        }
    }
    body
}

fn volume(name: &str, used: u64, total: u64, kit: &Kit) -> El {
    col()
        .w_full()
        .gap(3.)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(5.)
                .child(scroll_name("mount", name, quiet(), kit))
                .child(el().grow(1.))
                .child(
                    text(format!("{} / {}", bytes(used as f64), bytes(total as f64)))
                        .font(ui(12., 400.))
                        .color(ink()),
                ),
        )
        .child(bar(kit, used as f32 / total as f32))
}

fn disk(state: &State, data: &MonitorData, kit: &Kit) -> El {
    // Without a verified aggregate, show one actual mount. Overlapping filesystems cannot be summed.
    let (title, used, total, primary) = if let Some((used, total)) = data.local {
        (t("本地挂载", "Local mounts"), used, total, None)
    } else if let Some((i, (path, used, total))) = data
        .mounts
        .iter()
        .enumerate()
        .min_by_key(|(_, (path, _, _))| path != "/")
    {
        (
            if state.manager.hide_addresses {
                t("单个挂载点", "Single mount")
            } else {
                path.as_str()
            },
            *used,
            *total,
            Some(i),
        )
    } else {
        return card("磁盘", "Disk", &DRIVE, tag(waiting()));
    };
    let mut head = row()
        .center_y()
        .gap(4.)
        .child(tag(&format!("{:.1}%", 100. * used as f64 / total as f64)));
    if data.mounts.len() > usize::from(primary.is_some()) {
        head = head.child(disclosure(
            state,
            kit,
            "挂载点",
            "mount",
            data.show_mounts,
            |d| &mut d.show_mounts,
        ));
    }
    let mut body = card("磁盘", "Disk", &DRIVE, head)
        .child(volume(title, used, total, kit).key("primary-volume"));
    if data.show_mounts {
        for (i, (path, used, total)) in data.mounts.iter().enumerate() {
            if Some(i) == primary {
                continue;
            }
            let (key, path) = detail_name(
                path,
                i,
                state.manager.hide_addresses,
                "挂载点",
                t("挂载点", "Mount"),
            );
            body = body
                .child(divider().key(format!("divider-{i}")))
                .child(volume(&path, *used, *total, kit).key(format!("volume-{i}-{key}")));
        }
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_details_keep_private_names_out_of_keys_and_labels() {
        for (zh, en) in [("网卡", "Interface"), ("挂载点", "Mount")] {
            let (key, label) = detail_name("fixture", 2, true, zh, en);
            assert_eq!(key, format!("{zh} 3"));
            assert_eq!(label, format!("{en} 3"));
            assert_eq!(key, detail_name("fixture", 2, true, zh, zh).0);
            let (key, label) = detail_name("fixture", 2, false, zh, en);
            assert_eq!(key, "fixture");
            assert_eq!(label, "fixture");
        }
    }

    #[test]
    fn localized_counts_keep_units_and_plural_forms() {
        assert_eq!(core_count(8, false), "8 核");
        assert_eq!(core_count(1, true), "1 core");
        assert_eq!(core_count(16, true), "16 cores");
        assert_eq!(interface_count(2, false), "2 个接口合计");
        assert_eq!(interface_count(0, true), "0 interfaces");
        assert_eq!(interface_count(1, true), "1 interface");
    }
}

pub(super) fn panel(state: &State, kit: &Kit) -> El {
    let aux = state.active_aux();
    let empty = MonitorData::default();
    let data = aux.map(|a| &a.monitor).unwrap_or(&empty);
    col()
        .key(format!(
            "ssh-monitor-{}-{:?}",
            state.selected.as_deref().unwrap_or_default(),
            aux.map(|a| a.generation)
        ))
        .w_full()
        .h_full()
        .min_h(0.)
        .fill(Color::srgb(0x121212))
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(
            col()
                .w_full()
                .padding(6.)
                .gap(6.)
                .child(system(state, data, kit))
                .child(cpu(data, aux.and_then(|a| a.cores), kit))
                .child(memory(data, kit))
                .child(network(state, data, kit))
                .child(disk(state, data, kit)),
        )
        .scroll_bar_styled(theme::scroll_style(kit))
}
