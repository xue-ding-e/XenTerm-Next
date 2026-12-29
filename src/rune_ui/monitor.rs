//! Read-only SSH monitor. History belongs to the tab, never to a render pass.
use super::{
    icons,
    theme::{self, accent, icon_button, ink, quiet, ui},
    State,
};
use crate::session::protocol::SessionEvent;
use rune::{col, el, icon, row, text, Color, El, Icon, ScrollSpec, Shape, Tx};
use rune_kit::{glyphs, Kit, LineChart, Progress, ProgressCircle, ScrollBar};
use std::collections::VecDeque;

const WAIT: &str = "待采样";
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

fn card(title: &'static str, glyph: &'static Icon, right: El) -> El {
    col()
        .key(title)
        .w_full()
        .padding(10.)
        .gap(6.)
        .radius(4.)
        .fill(Color::srgb(0x1f1f1f))
        .border(theme::HAIRLINE, Color::srgb(0x393939))
        .child(
            row()
                .w_full()
                .center_y()
                .gap(6.)
                .child(icon(glyph, 16.).color(accent()))
                .child(text(title).font(ui(13., 600.)).color(ink()))
                .child(el().grow(1.))
                .child(right),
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

fn system_row(name: &str, value: &str, kit: &Kit) -> El {
    row()
        .w_full()
        .center_y()
        .gap(5.)
        .child(text(name.to_owned()).font(ui(12., 400.)).color(quiet()))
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
            os.unwrap_or(WAIT),
            Color::srgb(0x77d799),
            kit,
        ));
    let mut body = card("系统", &icons::MONITOR, os);
    if state.manager.hide_addresses {
        return body
            .child(pair("地址", "••••••••"))
            .child(pair("主机名称", "••••••••"))
            .child(pair("登录用户", "••••••••"));
    }
    if let Some(addr) = session.and_then(|s| present(&s.address)) {
        let id = state.selected.clone();
        let kind = if addr.parse::<std::net::IpAddr>().is_ok() {
            "IP"
        } else {
            "地址"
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
                    icon_button("复制地址", &glyphs::COPY)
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
        body = body.child(pair("IP", WAIT));
    }
    body.child(system_row(
        "主机名称",
        present(&data.hostname).unwrap_or(WAIT),
        kit,
    ))
    .child(match present(&data.user) {
        Some(user) => system_row("登录用户", user, kit),
        None => match session.and_then(|s| present(&s.login)) {
            Some(login) => system_row("配置用户", login, kit),
            None => pair("登录用户", WAIT),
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

fn cpu(data: &MonitorData, cores: Option<u32>, kit: &Kit) -> El {
    let mut head = row().center_y().gap(8.);
    let Some(&usage) = data.cpu.back() else {
        return card("CPU", &icons::ACTIVITY, tag(WAIT));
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
            el().size(96., 22.)
                .shape(Shape::new().stroke(points, 1.5, accent())),
        );
    }
    let info = cores
        .filter(|n| *n > 0)
        .map(|n| format!("{n} 核"))
        .unwrap_or_else(|| "核心数待采样".into());
    card(
        "CPU",
        &icons::ACTIVITY,
        head.child(tag(&format!("{:.1}%", usage * 100.))),
    )
    .child(pair("处理器", &info))
    .child(bar(kit, usage))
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
        card("内存", &RAM, tag(&format!("{:.1}%", ratio * 100.))).child(
            row()
                .w_full()
                .center_y()
                .gap(18.)
                .child(
                    ProgressCircle::new(ratio)
                        .size(64.)
                        .thickness(6.)
                        .label("内存占用")
                        .color(accent())
                        .track_color(Color::srgb(0x393939))
                        .build(kit),
                )
                .child(
                    col()
                        .grow(1.)
                        .min_w(0.)
                        .gap(6.)
                        .child(pair("已用", &kib(used)))
                        .child(pair("可用", &kib(total - used)))
                        .child(pair("总计", &kib(total))),
                ),
        )
    } else {
        card("内存", &RAM, tag(WAIT))
    };
    if let Some((used, total)) = data.swap {
        body = body
            .child(divider())
            .child(pair("交换分区", &format!("{} / {}", kib(used), kib(total))))
            .child(bar(kit, used as f32 / total as f32));
    }
    body
}

fn divider() -> El {
    el().w_full().h(theme::HAIRLINE).fill(Color::srgb(0x393939))
}

fn disclosure(
    state: &State,
    kit: &Kit,
    name: &'static str,
    open: bool,
    field: fn(&mut MonitorData) -> &mut bool,
) -> El {
    let (Some(id), Some(aux)) = (state.selected.clone(), state.active_aux()) else {
        return el();
    };
    let generation = aux.generation;
    let (action, glyph) = if open {
        ("收起", &glyphs::CHEVRON_UP)
    } else {
        ("展开", &glyphs::CHEVRON_DOWN)
    };
    icon_button(format!("{action}{name}明细"), glyph)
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

fn network(state: &State, data: &MonitorData, kit: &Kit) -> El {
    let Some(&(rx, tx)) = data.net.back() else {
        return card("网络", &icons::NETWORK, tag(WAIT));
    };
    let head = row()
        .center_y()
        .gap(4.)
        .child(tag(&format!("{} 个接口合计", data.interfaces.len())))
        .child(disclosure(
            state,
            kit,
            "网卡",
            data.show_interfaces,
            |d| &mut d.show_interfaces,
        ));
    let body = card("网络", &icons::NETWORK, head);
    let down = format!("下载 {}/s", bytes(rx as f64));
    let up = format!("上传 {}/s", bytes(tx as f64));
    let blue = Color::srgb(0x72b7fb);
    let mut body = if data.net.len() == 1 {
        body.child(
            row()
                .center_y()
                .gap(12.)
                .child(label(&down, accent()))
                .child(label(&up, blue)),
        )
        .child(label("趋势待采样", quiet()))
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
            let alias = format!("网卡 {}", index + 1);
            let name = if state.manager.hide_addresses {
                &alias
            } else {
                name
            };
            body = body.child(
                col()
                    .key(format!("interface-{index}-{name}"))
                    .w_full()
                    .gap(3.)
                    .child(divider())
                    .child(scroll_name("interface", name, ink(), kit))
                    .child(
                        row()
                            .w_full()
                            .center_y()
                            .gap(6.)
                            .child(label(&format!("下载 {}/s", bytes(*rx as f64)), accent()))
                            .child(el().grow(1.))
                            .child(label(&format!("上传 {}/s", bytes(*tx as f64)), blue)),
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
        ("本地挂载", used, total, None)
    } else if let Some((i, (path, used, total))) = data
        .mounts
        .iter()
        .enumerate()
        .min_by_key(|(_, (path, _, _))| path != "/")
    {
        (
            if state.manager.hide_addresses {
                "单个挂载点"
            } else {
                path.as_str()
            },
            *used,
            *total,
            Some(i),
        )
    } else {
        return card("磁盘", &DRIVE, tag(WAIT));
    };
    let mut head = row()
        .center_y()
        .gap(4.)
        .child(tag(&format!("{:.1}%", 100. * used as f64 / total as f64)));
    if data.mounts.len() > usize::from(primary.is_some()) {
        head = head.child(disclosure(state, kit, "挂载点", data.show_mounts, |d| {
            &mut d.show_mounts
        }));
    }
    let mut body = card("磁盘", &DRIVE, head).child(volume(title, used, total, kit));
    if data.show_mounts {
        for (i, (path, used, total)) in data.mounts.iter().enumerate() {
            if Some(i) == primary {
                continue;
            }
            let alias = format!("挂载点 {}", i + 1);
            let path = if state.manager.hide_addresses {
                &alias
            } else {
                path
            };
            body = body
                .child(divider())
                .child(volume(path, *used, *total, kit).key(format!("volume-{i}-{path}")));
        }
    }
    body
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
        .fill(Color::srgb(0x151515))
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
