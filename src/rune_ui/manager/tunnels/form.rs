use super::*;
use rune::ScrollSpec;
use rune_kit::{SegmentedControl, Select, SelectAppearance, SelectOption};

pub(super) struct Draft {
    original: Option<Rule>,
    pub(super) owner: String,
    pub(super) group: String,
    kind: usize,
    name: TextEdit,
    bind: TextEdit,
    port: TextEdit,
    target: TextEdit,
    target_port: TextEdit,
    picker: Option<&'static str>,
    error: Option<String>,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            original: None,
            owner: String::new(),
            group: String::new(),
            kind: 2,
            name: TextEdit::default(),
            bind: TextEdit::new("127.0.0.1"),
            port: TextEdit::default(),
            target: TextEdit::new("127.0.0.1"),
            target_port: TextEdit::default(),
            picker: None,
            error: None,
        }
    }
}

const KINDS: [&str; 3] = ["remote", "local", "dynamic"];

impl Draft {
    pub(super) fn from_rule(rule: Rule, state: &State) -> Self {
        let f = &rule.definition;
        let group = state
            .store
            .borrow()
            .get(&rule.owner)
            .map(|s| s.group.clone())
            .unwrap_or_default();
        Self {
            group,
            owner: rule.owner.clone(),
            kind: KINDS.iter().position(|k| *k == f.kind).unwrap_or(1),
            name: TextEdit::new(&f.name),
            bind: TextEdit::new(if f.bind_addr.is_empty() {
                "127.0.0.1"
            } else {
                &f.bind_addr
            }),
            port: TextEdit::new(&f.bind_port.to_string()),
            target: TextEdit::new(&f.host),
            target_port: TextEdit::new(&f.host_port.to_string()),
            original: Some(rule),
            picker: None,
            error: None,
        }
    }

    fn persist(&self, state: &State) -> Result<(), String> {
        let mut store = state.store.borrow_mut();
        let mut owner = store
            .get(&self.owner)
            .filter(|s| s.kind == SessionKind::Ssh)
            .cloned()
            .ok_or(t(
                "请选择已保存的 SSH 服务器。",
                "Select a saved SSH server.",
            ))?;
        if self.name.text.trim().is_empty() {
            return Err(t("请输入隧道名称。", "Enter a tunnel name.").into());
        }
        let kind = KINDS[self.kind];
        let bind = self.bind.text.trim();
        if kind == "dynamic"
            && !bind
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
        {
            return Err(t(
                "动态代理只允许绑定本机回环地址。",
                "Dynamic proxies require a loopback address.",
            )
            .into());
        }
        if !bind.is_empty() && !crate::config::validation::is_valid_hostname(bind) {
            return Err(t("监听地址无效。", "Invalid listen address.").into());
        }
        if kind != "dynamic"
            && !crate::config::validation::is_valid_hostname(self.target.text.trim())
        {
            return Err(t("目标主机无效。", "Invalid target host.").into());
        }
        let draft = tunnel::TunnelDraft {
            kind: kind.into(),
            name: self.name.text.clone(),
            bind_addr: bind.into(),
            bind_port: self.port.text.clone(),
            host: self.target.text.clone(),
            host_port: self.target_port.text.clone(),
        };
        let f = tunnel::validate(&[draft])?
            .pop()
            .ok_or(t("请填写端口。", "Enter a port."))?;
        let previous = self.original.as_ref().map(|r| r.index);
        if owner.forwards.iter().enumerate().any(|(i, rule)| {
            Some(i) != previous
                && (rule.kind == "remote") == (kind == "remote")
                && rule.bind_port == f.bind_port
                && (rule.bind_addr == f.bind_addr
                    || rule.bind_addr.is_empty() && f.bind_addr == "127.0.0.1")
        }) {
            return Err(t(
                "此服务器已配置相同监听地址和端口。",
                "This server already uses that listen address and port.",
            )
            .into());
        }
        if let Some(old) = &self.original {
            if self.owner != old.owner || owner.forwards.get(old.index) != Some(&old.definition) {
                return Err(t(
                    "原规则已变更，请重新选择。",
                    "Rule changed. Select it again.",
                )
                .into());
            }
            if old.status(state).is_some_and(|t| t.active) {
                return Err(t("请先停止此转发。", "Stop forwarding first.").into());
            }
            owner.forwards[old.index] = f;
        } else {
            owner.forwards.push(f);
        }
        store
            .upsert_and_save(owner)
            .map_err(|_| t("无法保存隧道配置。", "Could not save tunnel settings.").to_string())
    }
}

fn cancel(s: &mut State) {
    s.manager.tunnels.editor = None;
}
fn save(s: &mut State) {
    let Some(d) = s.manager.tunnels.editor.take() else {
        return;
    };
    if let Err(error) = d.persist(s) {
        s.manager.tunnels.editor = Some(Draft {
            error: Some(error),
            ..d
        });
        return;
    }
    s.refresh();
    if s.workspace == Workspace::Manager {
        s.set_scope(BrowseScope::All);
    }
}

fn field(
    d: &Draft,
    kit: &Kit,
    name: &'static str,
    placeholder: &str,
    access: fn(&mut Draft) -> &mut TextEdit,
    value: &TextEdit,
) -> El {
    let locked = name == "bind" && d.kind == 2;
    TextInput::new(value)
        .height(32.)
        .plain()
        .width(None)
        .text_style(kit.ty.ui)
        .label(match name {
            "bind" if d.kind == 0 => t("远程监听地址", "Remote bind"),
            "bind" => t("本地监听地址", "Local bind"),
            "port" => t("监听端口", "Listen port"),
            "target-port" => t("目标端口", "Target port"),
            _ => placeholder,
        })
        .placeholder(placeholder)
        .read_only(locked)
        .on_edit_opt(move |s: &mut State| Some(access(s.manager.tunnels.editor.as_mut()?)))
        .build(kit)
        .key(format!("tunnel-{name}"))
        .fill(Color::srgb(if locked { 0x212121 } else { 0x292929 }))
        .radius(5.)
        .border(
            1.,
            if value.focused {
                accent()
            } else {
                Color::srgb(0x505050)
            },
        )
}

fn line_field(title: &str, control: El, required: bool) -> El {
    row()
        .w_full()
        .gap(4.)
        .items_center()
        .children(required.then(|| text("*").color(Color::srgb(0xd95651)).font(ui(11., 500.))))
        .child(
            text(format!("{title}{}", t("：", ":")))
                .font(ui(12., 400.))
                .color(ink()),
        )
        .child(el().grow(1.).min_w(0.).child(control))
}

fn select(
    d: &Draft,
    kit: &Kit,
    layers: &mut Vec<El>,
    key: &'static str,
    label: &str,
    items: Vec<SelectOption>,
    value: &str,
    update: fn(&mut Draft, &str),
) -> El {
    let open = d.picker == Some(key);
    Select::options(key, &items)
        .label(label)
        .placeholder(if is_en() {
            format!("Select {label}")
        } else {
            format!("请选择{label}")
        })
        .appearance(SelectAppearance::Field)
        .current((!value.is_empty()).then_some(value))
        .fill()
        .open(open)
        .max_height(220.)
        .on_toggle(move |s: &mut State| {
            if let Some(d) = s.manager.tunnels.editor.as_mut() {
                d.picker = (!open).then_some(key)
            }
        })
        .on_close(|s: &mut State| {
            if let Some(d) = s.manager.tunnels.editor.as_mut() {
                d.picker = None
            }
        })
        .on_choose(move |s: &mut State, value, _| {
            if let Some(d) = s.manager.tunnels.editor.as_mut() {
                d.picker = None;
                update(d, value)
            }
        })
        .build(kit, layers)
        .h(32.)
        .radius(5.)
        .fill(Color::srgb(0x292929))
        .border(1., Color::srgb(0x505050))
        .disabled(d.original.is_some())
}

// Below 510 px the dialog padding, labels and port leave too little room for a host.
fn port_column(width: f32) -> Option<f32> {
    if width < 510. {
        None
    } else if width < 650. {
        Some(120.)
    } else {
        Some(145.)
    }
}

fn endpoint(address: El, port: El, port_width: Option<f32>) -> El {
    let Some(width) = port_width else {
        return col().w_full().gap(8.).child(address).child(port);
    };
    row()
        .w_full()
        .gap(12.)
        .child(el().grow(1.).min_w(0.).child(address))
        .child(el().w(width).child(port))
}

fn shortcuts(kit: &Kit, stacked: bool) -> El {
    let make = |english: &'static str,
                name: &'static str,
                kind: usize,
                port: &'static str,
                remote: &'static str| {
        Button::new(t(name, english))
            .variant(ButtonVariant::Outline)
            .on_press(move |s: &mut State| {
                if let Some(d) = s.manager.tunnels.editor.as_mut() {
                    d.kind = kind;
                    d.name.replace_text(name);
                    d.bind.replace_text("127.0.0.1");
                    d.port.replace_text(port);
                    d.target.replace_text("127.0.0.1");
                    d.target_port.replace_text(remote);
                    d.error = None;
                }
            })
            .build(kit)
            .key(format!("tunnel-preset-{port}"))
            .h(24.)
            .px(6.)
    };
    col()
        .w_full()
        .gap(5.)
        .child(
            text(t("快速填充", "Presets"))
                .font(kit.ty.ui)
                .color(quiet()),
        )
        .child(
            (if stacked { col() } else { row() })
                .gap(6.)
                .child(make(
                    "SOCKS5 · 1080",
                    "动态代理 · SOCKS5 1080",
                    2,
                    "1080",
                    "",
                ))
                .child(make(
                    "Local · MySQL 3307",
                    "本地转发 · MySQL 3307",
                    1,
                    "3307",
                    "3306",
                )),
        )
        .child(
            (if stacked { col() } else { row() })
                .gap(6.)
                .child(make(
                    "Local · Web 8080",
                    "本地转发 · Web 8080",
                    1,
                    "8080",
                    "80",
                ))
                .child(make(
                    "Remote · 9000 → 3000",
                    "远程转发 · 9000 → 3000",
                    0,
                    "9000",
                    "3000",
                )),
        )
}

pub(super) fn show(
    s: &State,
    d: &Draft,
    kit: &Kit,
    layers: &mut Vec<El>,
    (width, height): (f32, f32),
) {
    let narrow = width < 650.;
    let port_width = port_column(width);
    let stacked = port_width.is_none();
    let preferred_height = if d.kind == 2 { 536. } else { 588. };
    let short = height < preferred_height + TITLEBAR + 20.;
    let gap = if short || stacked { 8. } else { 20. };
    let top = if height < preferred_height + 2. * TITLEBAR {
        TITLEBAR
    } else {
        16.
    };
    let mut menus = Vec::new();
    let mut folders = vec![
        SelectOption::new("*", t("全部分组", "All groups")),
        SelectOption::new("default", t("未分组", "Ungrouped")),
    ];
    folders.extend(
        s.groups
            .iter()
            .filter(|g| !crate::config::is_reserved_session_group(&g.name))
            .map(|g| SelectOption::new(&g.name, &g.name)),
    );
    let group = select(
        d,
        kit,
        &mut menus,
        "tunnel-group",
        t("分组", "Group"),
        folders,
        &d.group,
        |d, name| {
            d.group = if name == "*" {
                String::new()
            } else {
                name.to_string()
            };
            d.owner.clear();
        },
    );
    let hosts = s
        .groups
        .iter()
        .filter(|g| d.group.is_empty() || g.name == d.group)
        .flat_map(|g| &g.sessions)
        .filter(|item| item.kind == SessionKind::Ssh)
        .map(|item| SelectOption::new(&item.id, &item.name))
        .collect::<Vec<_>>();
    let server = select(
        d,
        kit,
        &mut menus,
        "tunnel-host",
        t(" SSH 服务器", "SSH server"),
        hosts,
        &d.owner,
        |d, id| d.owner = id.to_owned(),
    );
    let kinds = if stacked || is_en() {
        [t("远程", "Remote"), t("本地", "Local"), "SOCKS"]
    } else {
        [
            t("远程转发", "Remote forwarding"),
            t("本地转发", "Local forwarding"),
            "动态代理 (SOCKS)",
        ]
    };
    let kind = SegmentedControl::new(&kinds, Some(d.kind))
        .key("forward-kind")
        .width(None)
        .label(t("类型", "Type"))
        .flat()
        .segment_active_tint(d.kind, Color::srgb(0x424242), ink())
        .on_pick(|s: &mut State, i, _| {
            if let Some(d) = &mut s.manager.tunnels.editor {
                d.kind = i;
                if i == 2 {
                    d.bind.replace_text("127.0.0.1");
                }
            }
        })
        .build(kit)
        .h(32.);
    let port = d.port.text.trim();
    let port = if port.is_empty() { "1080" } else { port };
    let preview = if is_en() {
        format!("Local 127.0.0.1:{port}  ←  SOCKS5 proxy")
    } else {
        format!("本机 127.0.0.1:{port}  ←  SOCKS5 代理")
    };
    let desc = match d.kind {
        0 => t(
            "服务器监听端口，转发到客户端能访问的目标。",
            "The server listens and forwards to a target reachable from this client.",
        ),
        1 => t(
            "本机监听端口，通过 SSH 转发到目标。",
            "This client listens and forwards to the target over SSH.",
        ),
        _ => &preview,
    };
    let title = match d.kind {
        0 => t("远程转发", "Remote forwarding"),
        1 => t("本地转发", "Local forwarding"),
        _ => t("动态代理（SOCKS5）", "Dynamic proxy (SOCKS5)"),
    };
    let mut body = col()
        .w_full()
        .gap(gap)
        .child(
            col()
                .w_full()
                .gap(3.)
                .child(text(title).font(kit.ty.ui_medium).color(ink()))
                .child(text(desc).font(kit.ty.ui).color(quiet()).wrap()),
        )
        .child(line_field(t("分组", "Group"), group, false))
        .child(if stacked {
            col()
                .w_full()
                .gap(4.)
                .child(text(t("* 类型", "* Type")).font(ui(12., 400.)).color(ink()))
                .child(kind)
        } else {
            line_field(t("类型", "Type"), kind, true)
        })
        .child(line_field(
            t("名称", "Name"),
            field(
                d,
                kit,
                "name",
                t("隧道名称", "Tunnel name"),
                |d| &mut d.name,
                &d.name,
            ),
            true,
        ))
        .child(line_field(t("服务器", "Server"), server, true))
        .child(endpoint(
            line_field(
                if d.kind == 0 {
                    t("远程监听地址", "Remote bind")
                } else {
                    t("本地监听地址", "Local bind")
                },
                field(d, kit, "bind", "127.0.0.1", |d| &mut d.bind, &d.bind),
                true,
            ),
            line_field(
                t("端口", "Port"),
                field(d, kit, "port", "1080", |d| &mut d.port, &d.port),
                true,
            ),
            port_width,
        ));
    if d.kind != 2 {
        body = body.child(endpoint(
            line_field(
                t("目标地址", "Target"),
                field(
                    d,
                    kit,
                    "target",
                    t("目标主机", "Target host"),
                    |d| &mut d.target,
                    &d.target,
                ),
                true,
            ),
            line_field(
                t("端口", "Port"),
                field(
                    d,
                    kit,
                    "target-port",
                    t("端口", "Port"),
                    |d| &mut d.target_port,
                    &d.target_port,
                ),
                true,
            ),
            port_width,
        ));
    }
    let mut left = col()
        .w(96.)
        .h_full()
        .child(right_rule().w(1.).fill(Color::srgb(0x606368)))
        .child(
            row()
                .w_full()
                .h(36.)
                .center()
                .child(
                    text(t("基本信息", "Basics"))
                        .font(kit.ty.ui_medium)
                        .color(accent()),
                )
                .child(right_rule().w(1.6).fill(accent())),
        );
    if d.kind == 2 {
        left = left.child(el().grow(1.));
    }
    let label = if d.original.is_some() {
        t("保存", "Save")
    } else {
        t("创建", "Create")
    };
    let message = text(d.error.as_deref().unwrap_or(t(
        "保存的规则随 SSH 会话启动",
        "Saved rules start with SSH.",
    )))
    .font(kit.ty.ui)
    .color(if d.error.is_some() {
        kit.c.danger.fg
    } else {
        quiet()
    })
    .min_w(0.)
    .wrap();
    let button_width = if is_en() { 76. } else { 60. };
    let buttons = row()
        .gap(6.)
        .items_center()
        .child(
            Button::new(t("取消", "Cancel"))
                .variant(ButtonVariant::Outline)
                .on_press(cancel)
                .build(kit)
                .size(button_width, 32.),
        )
        .child(
            action(label)
                .on_press(save)
                .build(kit)
                .size(button_width, 32.)
                .key("save-tunnel"),
        );
    let footer = if stacked {
        col()
            .gap(6.)
            .pt(8.)
            .pb(8.)
            .child(message.w_full())
            .child(row().w_full().child(el().grow(1.)).child(buttons))
    } else {
        row()
            .h(52.)
            .gap(6.)
            .items_center()
            .child(message.shrink())
            .child(el().grow(1.))
            .child(buttons)
    }
    .key("tunnel-actions")
    .w_full()
    .child(
        el().pin(Some(0.), Some(0.), Some(0.), None)
            .h(1.)
            .fill(Color::srgb(0x606368)),
    );
    let modal = col()
        .key("tunnel-editor")
        .role("dialog")
        .label(t("端口转发", "Port forwarding"))
        .modal(true, cancel)
        .w_full()
        .max_w(650.)
        .h_full()
        .max_h(preferred_height)
        .px(16.)
        .radius(14.)
        .fill(Color::srgb(0x242424))
        .child(
            row()
                .w_full()
                .h(if short { 32. } else { 45. })
                .pt(6.)
                .child(el().grow(1.))
                .child(
                    icon_button(t("关闭", "Close"), &glyphs::CLOSE)
                        .on_press(cancel)
                        .build(kit),
                ),
        )
        .child(
            row()
                .grow(1.)
                .min_h(0.)
                .w_full()
                .gap(if narrow { 0. } else { 24. })
                .children((!narrow).then_some(left))
                .child(
                    col()
                        .h_full()
                        .grow(1.)
                        .min_w(0.)
                        .scroll(ScrollSpec {
                            stick_bottom: false,
                        })
                        .child(
                            col()
                                .w_full()
                                .gap(gap)
                                .pr(if narrow { 10. } else { 20. })
                                .pb(16.)
                                .child(body)
                                .child(shortcuts(kit, stacked)),
                        ),
                ),
        )
        .child(el().h(if short { 6. } else { 14. }))
        .child(footer);
    layers.push(
        el().pin(Some(0.), Some(0.), Some(0.), Some(0.))
            .center()
            .padding(16.)
            .pt(top)
            .pb(if short { 10. } else { 16. })
            .fill(Color::BLACK.alpha(0.56))
            .child(modal),
    );
    layers.extend(menus);
}

#[cfg(test)]
mod tests {
    use super::port_column;

    #[test]
    fn narrow_endpoints_give_each_input_its_own_row() {
        for width in [320., 375., 480., 509.] {
            assert_eq!(port_column(width), None);
        }
        assert_eq!(port_column(510.), Some(120.));
        assert_eq!(port_column(649.), Some(120.));
        assert_eq!(port_column(650.), Some(145.));
    }
}
