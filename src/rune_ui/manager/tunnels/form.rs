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
            .ok_or("请选择已保存的 SSH 服务器。")?;
        if self.name.text.trim().is_empty() {
            return Err("请输入隧道名称。".into());
        }
        let kind = KINDS[self.kind];
        let bind = self.bind.text.trim();
        if kind == "dynamic"
            && !bind
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
        {
            return Err("动态代理只允许绑定本机回环地址。".into());
        }
        if !bind.is_empty() && !crate::config::validation::is_valid_hostname(bind) {
            return Err("监听地址无效。".into());
        }
        if kind != "dynamic"
            && !crate::config::validation::is_valid_hostname(self.target.text.trim())
        {
            return Err("目标主机无效。".into());
        }
        let draft = tunnel::TunnelDraft {
            kind: kind.into(),
            name: self.name.text.clone(),
            bind_addr: bind.into(),
            bind_port: self.port.text.clone(),
            host: self.target.text.clone(),
            host_port: self.target_port.text.clone(),
        };
        let f = tunnel::validate(&[draft])?.pop().ok_or("请填写端口。")?;
        let previous = self.original.as_ref().map(|r| r.index);
        if owner.forwards.iter().enumerate().any(|(i, rule)| {
            Some(i) != previous
                && (rule.kind == "remote") == (kind == "remote")
                && rule.bind_port == f.bind_port
                && (rule.bind_addr == f.bind_addr
                    || rule.bind_addr.is_empty() && f.bind_addr == "127.0.0.1")
        }) {
            return Err("此服务器已配置相同监听地址和端口。".into());
        }
        if let Some(old) = &self.original {
            if self.owner != old.owner || owner.forwards.get(old.index) != Some(&old.definition) {
                return Err("原规则已变更，请重新选择。".into());
            }
            if old.status(state).is_some_and(|t| t.active) {
                return Err("请先停止此转发。".into());
            }
            owner.forwards[old.index] = f;
        } else {
            owner.forwards.push(f);
        }
        store
            .upsert_and_save(owner)
            .map_err(|_| "无法保存隧道配置。".to_string())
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
        .label(placeholder)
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
        .child(text(format!("{title}：")).font(ui(12., 400.)).color(ink()))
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
        .placeholder(format!("请选择{label}"))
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

fn shortcuts(kit: &Kit) -> El {
    let make = |name: &'static str, kind: usize, port: &'static str, remote: &'static str| {
        Button::new(name)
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
        .child(text("快速填充").font(kit.ty.ui).color(quiet()))
        .child(
            row()
                .gap(6.)
                .child(make("动态代理 · SOCKS5 1080", 2, "1080", ""))
                .child(make("本地转发 · MySQL 3307", 1, "3307", "3306")),
        )
        .child(
            row()
                .gap(6.)
                .child(make("本地转发 · Web 8080", 1, "8080", "80"))
                .child(make("远程转发 · 9000 → 3000", 0, "9000", "3000")),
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
    let preferred_height = if d.kind == 2 { 536. } else { 588. };
    let short = height < preferred_height + TITLEBAR + 20.;
    let gap = if short { 8. } else { 20. };
    let top = if height < preferred_height + 2. * TITLEBAR {
        TITLEBAR
    } else {
        16.
    };
    let mut menus = Vec::new();
    let mut folders = vec![
        SelectOption::new("*", "全部分组"),
        SelectOption::new("default", "未分组"),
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
        "分组",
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
        " SSH 服务器",
        hosts,
        &d.owner,
        |d, id| d.owner = id.to_owned(),
    );
    let kind = SegmentedControl::new(&["远程转发", "本地转发", "动态代理 (SOCKS)"], Some(d.kind))
        .key("forward-kind")
        .width(None)
        .label("类型")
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
    let preview = format!(
        "本机 127.0.0.1:{}  ←  SOCKS5 代理",
        if port.is_empty() { "1080" } else { port }
    );
    let desc = match d.kind {
        0 => "服务器监听端口，转发到客户端能访问的目标。",
        1 => "本机监听端口，通过 SSH 转发到目标。",
        _ => &preview,
    };
    let title = match d.kind {
        0 => "远程转发",
        1 => "本地转发",
        _ => "动态代理（SOCKS5）",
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
        .child(line_field("分组", group, false))
        .child(line_field("类型", kind, true))
        .child(line_field(
            "名称",
            field(d, kit, "name", "隧道名称", |d| &mut d.name, &d.name),
            true,
        ))
        .child(line_field("服务器", server, true))
        .child(
            row()
                .w_full()
                .gap(12.)
                .child(el().grow(1.).min_w(0.).child(line_field(
                    if d.kind == 0 {
                        "远程监听地址"
                    } else {
                        "本地监听地址"
                    },
                    field(d, kit, "bind", "127.0.0.1", |d| &mut d.bind, &d.bind),
                    true,
                )))
                .child(el().w(if narrow { 120. } else { 145. }).child(line_field(
                    "端口",
                    field(d, kit, "port", "1080", |d| &mut d.port, &d.port),
                    true,
                ))),
        );
    if d.kind != 2 {
        body = body.child(
            row()
                .w_full()
                .gap(12.)
                .child(el().grow(1.).min_w(0.).child(line_field(
                    "目标地址",
                    field(d, kit, "target", "目标主机", |d| &mut d.target, &d.target),
                    true,
                )))
                .child(el().w(if narrow { 120. } else { 145. }).child(line_field(
                    "端口",
                    field(
                        d,
                        kit,
                        "target-port",
                        "端口",
                        |d| &mut d.target_port,
                        &d.target_port,
                    ),
                    true,
                ))),
        );
    }
    let mut left = col()
        .w(96.)
        .h_full()
        .child(right_rule().fill(Color::srgb(0x525252)))
        .child(
            row()
                .w_full()
                .h(36.)
                .center()
                .child(text("基本信息").font(kit.ty.ui_medium).color(accent()))
                .child(right_rule().w(1.6).fill(accent())),
        );
    if d.kind == 2 {
        left = left.child(el().grow(1.));
    }
    let label = if d.original.is_some() {
        "保存"
    } else {
        "创建"
    };
    let footer = row()
        .key("tunnel-actions")
        .w_full()
        .h(52.)
        .gap(6.)
        .items_center()
        .child(
            el().pin(Some(0.), Some(0.), Some(0.), None)
                .h(HAIRLINE)
                .fill(Color::srgb(0x454545)),
        )
        .child(
            text(d.error.as_deref().unwrap_or("保存的规则随 SSH 会话启动"))
                .font(kit.ty.ui)
                .color(if d.error.is_some() {
                    kit.c.danger.fg
                } else {
                    quiet()
                })
                .min_w(0.)
                .shrink()
                .wrap(),
        )
        .child(el().grow(1.))
        .child(
            Button::new("取消")
                .variant(ButtonVariant::Outline)
                .on_press(cancel)
                .build(kit)
                .size(60., 32.),
        )
        .child(
            action(label)
                .on_press(save)
                .build(kit)
                .size(60., 32.)
                .key("save-tunnel"),
        );
    let modal = col()
        .key("tunnel-editor")
        .role("dialog")
        .label("端口转发")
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
                    icon_button("关闭", &glyphs::CLOSE)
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
                                .pr(if narrow { 2. } else { 20. })
                                .pb(16.)
                                .child(body)
                                .child(shortcuts(kit)),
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
