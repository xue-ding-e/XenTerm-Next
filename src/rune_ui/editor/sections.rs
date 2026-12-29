use super::form::{choice, input, labelled};
use super::*;

fn hint(kit: &Kit, value: &str) -> El {
    text(value)
        .font(kit.ty.ui)
        .color(kit.c.text_muted)
        .w_full()
        .wrap()
}

fn header(kit: &Kit, title: &str) -> El {
    row()
        .w_full()
        .h(32.)
        .items_center()
        .child(text(title).font(kit.ty.body_medium).color(ink()))
}

fn control(kit: &Kit, title: &str, enabled: bool, flip: impl Fn(&mut Editor) + 'static) -> El {
    row()
        .w_full()
        .items_center()
        .h(32.)
        .child(text(title).font(kit.ty.ui).color(ink()))
        .child(el().grow(1.))
        .child(
            Switch::new(enabled)
                .flat()
                .label(title)
                .hide_label()
                .track_on_color(green())
                .on_toggle(move |s: &mut State| flip(&mut s.editor))
                .build(kit),
        )
}

fn transport(state: &State, kit: &Kit, layer: &mut Vec<El>) -> El {
    let d = &state.editor;
    let mut values = vec![
        "UTF-8",
        "GBK",
        "GB18030",
        "Big5",
        "Shift_JIS",
        "EUC-KR",
        "windows-1252",
    ];
    if !values.contains(&d.encoding.as_str()) && !d.encoding.is_empty() {
        values.push(&d.encoding);
    }
    let options = values
        .into_iter()
        .map(|label| SelectOption::new(label, label))
        .collect::<Vec<_>>();
    let encoding = choice(
        state,
        kit,
        layer,
        "encoding",
        "字符编码",
        &options,
        Some(&d.encoding),
        |e, id| e.encoding = id.to_string(),
    );
    col()
        .w_full()
        .gap(16.)
        .child(labelled("字符编码", false, 76., encoding))
        .child(hint(kit, "字符编码用于终端输入和输出，下次连接时生效。"))
        .child(control(kit, "VT100 线条绘制", d.vt100, |e| {
            e.vt100 = !e.vt100
        }))
}

fn hops(state: &State, kit: &Kit, layer: &mut Vec<El>) -> El {
    let d = &state.editor;
    let mut body = col()
        .w_full()
        .gap(8.)
        .child(header(kit, "跳板机"))
        .child(hint(
            kit,
            "按从外到内的顺序添加跳板机，每一跳使用各自保存的凭据。",
        ));
    let available = state
        .groups
        .iter()
        .flat_map(|g| &g.sessions)
        .filter(|r| r.kind == SessionKind::Ssh && d.id.as_ref() != Some(&r.id))
        .collect::<Vec<_>>();
    if d.legacy_hop && !d.hops_changed {
        body = body.child(hint(
            kit,
            "当前沿用原连接的跳板设置。编辑列表后使用这里指定的顺序。",
        ));
    }
    for (index, hop) in d.hops.iter().enumerate() {
        let options = available
            .iter()
            .filter(|item| &item.id == hop || !d.hops.contains(&item.id))
            .map(|r| SelectOption::new(&r.id, &r.name))
            .collect::<Vec<_>>();
        let selector = choice(
            state,
            kit,
            layer,
            format!("hop-{index}"),
            "跳板机",
            &options,
            (!hop.is_empty()).then_some(hop.as_str()),
            move |e, id| {
                e.hops[index] = id.to_owned();
                e.hops_changed = true;
            },
        );
        let selector = match available.iter().find(|item| &item.id == hop) {
            Some(item) => selector.help_when_descendant_truncated("value", &item.name, None),
            None => selector,
        };
        let arrows = |up: bool| {
            icon_button(
                if up { "上移" } else { "下移" },
                if up {
                    &glyphs::CHEVRON_UP
                } else {
                    &glyphs::CHEVRON_DOWN
                },
            )
            .disabled(if up {
                index == 0
            } else {
                index + 1 >= d.hops.len()
            })
            .on_press(move |s: &mut State| {
                let target = if up {
                    index.saturating_sub(1)
                } else {
                    index + 1
                };
                if index < s.editor.hops.len() && target < s.editor.hops.len() {
                    s.editor.hops.swap(index, target);
                    s.editor.hops_changed = true;
                }
            })
            .build(kit)
        };
        body = body.child(
            row()
                .key(format!("hop-row-{index}"))
                .w_full()
                .items_center()
                .gap(4.)
                .child(
                    text(format!("{:02}", index + 1))
                        .font(kit.ty.ui_medium)
                        .color(accent()),
                )
                .child(el().grow(1.).min_w(0.).child(selector))
                .child(arrows(true))
                .child(arrows(false))
                .child(
                    icon_button("移除跳板", &icons::TRASH)
                        .on_press(move |s: &mut State| {
                            if index < s.editor.hops.len() {
                                s.editor.hops.remove(index);
                                s.editor.hops_changed = true;
                            }
                        })
                        .build(kit),
                ),
        );
    }
    if available.is_empty() {
        body = body.child(hint(kit, "请先保存一台可用作跳板的 SSH 主机。"));
    }
    body.child(
        row().w_full().child(
            tool("添加跳板", &glyphs::PLUS)
                .disabled(d.hops.len() >= available.len().min(16))
                .on_press(|s: &mut State| {
                    s.editor.hops.push(String::new());
                    s.editor.hops_changed = true;
                })
                .build(kit)
                .h(32.),
        ),
    )
}

fn proxy(state: &State, kit: &Kit) -> El {
    let d = &state.editor;
    let stored = d.id.as_ref().is_some_and(|id| {
        state
            .store
            .borrow()
            .get(id)
            .is_some_and(|s| !s.proxy.is_empty())
    });
    let mut modes = vec![ProxyMode::Inherit, ProxyMode::Replace];
    let mut labels = vec!["跟随环境", "自定义"];
    if stored {
        modes.push(ProxyMode::Keep);
        labels.push("保留原代理");
    }
    let active = modes.iter().position(|mode| *mode == d.proxy_mode);
    let mut style = kit.clone();
    style.metrics.segmented = Some(rune_kit::SegmentedMetrics {
        height: 32.,
        padding_x: 9.,
        radius: 5.,
        inset: 2.,
        gap: 1.,
    });
    style.c.bg_base = Color::srgb(0x393939);
    let width = if stored { 252. } else { 152. };
    let mut selector = SegmentedControl::new(&labels, active)
        .key("connection-proxy-mode")
        .label("代理方式")
        .flat()
        .width(Some(width))
        .scrolls(true)
        .on_pick(move |s: &mut State, i, _| s.editor.proxy_mode = modes[i]);
    if let Some(i) = active {
        selector = selector.segment_active_tint(i, Color::srgb(0x393939), ink());
    }
    let mut body = col().w_full().gap(16.).child(labelled(
        "代理方式",
        false,
        76.,
        selector
            .build(&style)
            .h(32.)
            .w_full()
            .max_w(width)
            .radius(5.)
            .fill(Color::srgb(0x151515)),
    ));
    let note = match d.proxy_mode {
        ProxyMode::Replace => {
            body = body.child(labelled(
                "代理地址",
                true,
                76.,
                input(
                    kit,
                    "connection-proxy",
                    "代理地址",
                    "socks5://127.0.0.1:1080",
                    |e| &mut e.proxy,
                    &d.proxy,
                    true,
                ),
            ));
            "支持 SOCKS5、SOCKS5H 和 HTTP CONNECT。代理地址及认证信息会隐藏。"
        }
        ProxyMode::Keep => "沿用已保存的代理地址和认证信息。选择自定义可替换原代理。",
        ProxyMode::Inherit => "优先读取 ALL_PROXY，其次读取 all_proxy。两者都未设置时直连。",
    };
    body = body.child(
        col()
            .w_full()
            .padding(10.)
            .radius(5.)
            .fill(Color::srgb(0x2d2d2d))
            .child(hint(kit, note)),
    );
    if stored && d.proxy_mode == ProxyMode::Inherit {
        body = body.child(crate::rune_ui::prompts::view::warning(
            "保存后将清除这条连接原有的代理设置。",
            false,
            kit,
        ));
    }
    body
}

fn rule_line() -> El {
    rule().fill(Color::srgb(0x404040))
}

fn rule_switch(kit: &Kit, label: &str, on: bool, toggle: impl Fn(&mut Editor) + 'static) -> El {
    Switch::new(on)
        .flat()
        .label(label)
        .track_on_color(green())
        .on_toggle(move |s: &mut State| toggle(&mut s.editor))
        .build(kit)
}

fn init(state: &State, kit: &Kit) -> El {
    let d = &state.editor;
    let mut body = col()
        .w_full()
        .gap(10.)
        .child(header(kit, "初始化规则"))
        .child(hint(
            kit,
            "终端输出匹配时自动发送响应。请仅为可信主机配置规则。",
        ));
    for (i, rule) in d.rules.iter().enumerate() {
        let expect = input(
            kit,
            format!("expect-{i}"),
            "匹配文本",
            "等待出现的文本",
            move |e| &mut e.rules[i].expect,
            &rule.expect,
            false,
        );
        let reply = input(
            kit,
            format!("reply-{i}"),
            "响应内容",
            if rule.original.is_some() {
                "留空保留原响应"
            } else {
                "输入响应内容"
            },
            move |e| &mut e.rules[i].reply,
            &rule.reply,
            true,
        );
        body = body.child(
            col()
                .key(format!("init-{i}"))
                .w_full()
                .gap(8.)
                .pb(10.)
                .child(rule_line())
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .child(
                            text(format!("规则 {}", i + 1))
                                .font(kit.ty.ui_medium)
                                .color(ink()),
                        )
                        .child(el().grow(1.))
                        .child(
                            icon_button("移除规则", &icons::TRASH)
                                .on_press(move |s: &mut State| {
                                    s.editor.rules.remove(i);
                                })
                                .build(kit),
                        ),
                )
                .child(labelled("匹配文本", true, 74., expect))
                .child(labelled("响应内容", rule.original.is_none(), 74., reply))
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .gap(12.)
                        .h(24.)
                        .child(rule_switch(kit, "发送回车", rule.enter, move |e| {
                            e.rules[i].enter = !e.rules[i].enter
                        }))
                        .child(rule_switch(kit, "重复匹配", rule.repeat, move |e| {
                            e.rules[i].repeat = !e.rules[i].repeat
                        })),
                ),
        );
    }
    body.child(
        row().child(
            tool("添加规则", &glyphs::PLUS)
                .on_press(|s: &mut State| {
                    s.editor.rules.push(LoginRule {
                        enter: true,
                        ..Default::default()
                    });
                })
                .build(kit)
                .h(32.),
        ),
    )
}

pub(super) fn forwards(state: &State, kit: &Kit, layer: &mut Vec<El>) -> El {
    let d = &state.editor;
    let mut body = col()
        .key("forward-list")
        .w_full()
        .gap(10.)
        .child(header(kit, "端口转发"))
        .child(hint(
            kit,
            "规则随 SSH 连接启动。动态转发仅监听本机回环地址。",
        ));
    for (i, f) in d.forwards.iter().enumerate() {
        let kind = choice(
            state,
            kit,
            layer,
            format!("tunnel-mode-{i}"),
            "转发类型",
            &[
                SelectOption::new("local", "本地转发"),
                SelectOption::new("remote", "远程转发"),
                SelectOption::new("dynamic", "动态 SOCKS5"),
            ],
            Some(&f.kind),
            move |e, id| {
                e.forwards_changed = true;
                e.forwards[i].kind = id.to_string();
                if id == "dynamic" {
                    e.forwards[i].bind.replace_text("127.0.0.1");
                }
            },
        );
        let field = |id: &str,
                     name: &str,
                     property: fn(&mut Forward) -> &mut TextEdit,
                     current: &TextEdit| {
            input(
                kit,
                format!("rule-{i}-{id}"),
                name,
                name,
                move |e| {
                    e.forwards_changed = true;
                    property(&mut e.forwards[i])
                },
                current,
                false,
            )
        };
        let mut card = col()
            .w_full()
            .key(format!("tunnel-{i}"))
            .gap(8.)
            .pb(10.)
            .child(rule_line())
            .child(
                row()
                    .w_full()
                    .gap(6.)
                    .items_center()
                    .child(el().w(124.).child(kind))
                    .child(el().grow(1.).min_w(0.).child(field(
                        "name",
                        "名称",
                        |f| &mut f.name,
                        &f.name,
                    )))
                    .child(
                        icon_button("移除转发", &icons::TRASH)
                            .on_press(move |s: &mut State| {
                                s.editor.forwards.remove(i);
                                s.editor.forwards_changed = true;
                            })
                            .build(kit),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .gap(6.)
                    .child(el().grow(1.).min_w(0.).child(if f.kind == "dynamic" {
                        row()
                            .w_full()
                            .px(9.)
                            .radius(5.)
                            .fill(Color::srgb(0x202020))
                            .border(1., Color::srgb(0x404040))
                            .h(32.)
                            .items_center()
                            .child(text("127.0.0.1").font(kit.ty.ui).color(quiet()))
                    } else {
                        field("bind", "监听地址", |f| &mut f.bind, &f.bind)
                    }))
                    .child(
                        el().w(88.)
                            .child(field("port", "监听端口", |f| &mut f.port, &f.port)),
                    ),
            );
        if f.kind != "dynamic" {
            card = card.child(
                row()
                    .w_full()
                    .gap(6.)
                    .child(el().grow(1.).min_w(0.).child(field(
                        "destination",
                        "目标地址",
                        |f| &mut f.destination,
                        &f.destination,
                    )))
                    .child(el().w(88.).child(field(
                        "target-port",
                        "目标端口",
                        |f| &mut f.destination_port,
                        &f.destination_port,
                    ))),
            );
        }
        body = body.child(card);
    }
    body.child(
        row().child(
            tool("添加转发", &glyphs::PLUS)
                .on_press(|s: &mut State| {
                    s.editor.forwards.push(tunnel::blank_draft().into());
                    s.editor.forwards_changed = true;
                })
                .build(kit)
                .h(32.),
        ),
    )
}

fn display(state: &State, kit: &Kit, layer: &mut Vec<El>) -> El {
    use crate::config::{DesktopEncoding, DisplayMode};
    let d = &state.editor;
    let mode = match d.display.mode {
        DisplayMode::Fit => "fit",
        DisplayMode::Original => "original",
        DisplayMode::Crop => "crop",
    };
    let select = choice(
        state,
        kit,
        layer,
        "view-mode",
        "显示模式",
        &[
            SelectOption::new("fit", "适应窗口"),
            SelectOption::new("original", "原始比例"),
            SelectOption::new("crop", "填充裁剪"),
        ],
        Some(mode),
        |e, id| {
            e.display.mode = match id {
                "original" => DisplayMode::Original,
                "crop" => DisplayMode::Crop,
                _ => DisplayMode::Fit,
            }
        },
    );
    let mut body = col()
        .w_full()
        .gap(20.)
        .child(labelled("显示模式", false, 78., select))
        .child(control(kit, "只读模式", d.display.read_only, |e| {
            e.display.read_only = !e.display.read_only
        }));
    if d.kind == SessionKind::Rdp {
        let resolution = format!("{}×{}", d.display.width, d.display.height);
        let modes = [
            "1024×768",
            "1280×800",
            "1366×768",
            "1600×900",
            "1920×1080",
            "2560×1440",
            "3840×2160",
        ];
        let choices = modes
            .into_iter()
            .map(|t| SelectOption::new(t, t))
            .collect::<Vec<_>>();
        let select = choice(
            state,
            kit,
            layer,
            "rdp-resolution",
            "桌面分辨率",
            &choices,
            Some(&resolution),
            |e, id| {
                if let Some((w, h)) = id.split_once('×') {
                    if let (Ok(w), Ok(h)) = (w.parse(), h.parse()) {
                        e.display.width = w;
                        e.display.height = h;
                    }
                }
            },
        );
        let scale = d.display.scale.to_string();
        let choices = [100, 125, 150, 175, 200]
            .into_iter()
            .map(|n| SelectOption::new(n.to_string(), format!("{n}%")))
            .collect::<Vec<_>>();
        let choose_scale = choice(
            state,
            kit,
            layer,
            "rdp-scale",
            "远程缩放",
            &choices,
            Some(&scale),
            |e, id| {
                if let Ok(value) = id.parse() {
                    e.display.scale = value;
                }
            },
        );
        body=body.child(labelled("分辨率",false,78.,select)).child(labelled("远程缩放",false,78.,choose_scale))
            .child(hint(kit,"使用网络级身份验证。请输入与服务器证书匹配的主机名，登录用户可使用“域名\\用户名”。"));
    }
    if d.kind == SessionKind::Vnc {
        let encoding = match d.display.encoding {
            DesktopEncoding::Auto => "auto",
            DesktopEncoding::Tight => "tight",
            DesktopEncoding::Zrle => "zrle",
            DesktopEncoding::Raw => "raw",
        };
        let select = choice(
            state,
            kit,
            layer,
            "vnc-encoding",
            "编码偏好",
            &[
                SelectOption::new("auto", "自动协商"),
                SelectOption::new("tight", "Tight"),
                SelectOption::new("zrle", "ZRLE"),
                SelectOption::new("raw", "Raw"),
            ],
            Some(encoding),
            |e, id| {
                e.display.encoding = match id {
                    "tight" => DesktopEncoding::Tight,
                    "zrle" => DesktopEncoding::Zrle,
                    "raw" => DesktopEncoding::Raw,
                    _ => DesktopEncoding::Auto,
                }
            },
        );
        body = body
            .child(control(kit, "共享连接", d.display.shared, |e| {
                e.display.shared = !e.display.shared
            }))
            .child(labelled("编码偏好", false, 78., select))
            .child(hint(
                kit,
                "共享连接允许其他客户端同时访问桌面。关闭后，服务器可能断开其他客户端。",
            ));
    }
    body.child(hint(
        kit,
        "只读模式会阻止向远程桌面发送键盘、鼠标和剪贴板内容。",
    ))
}

pub(super) fn content(state: &State, kit: &Kit, layer: &mut Vec<El>) -> El {
    match state.editor.page {
        Section::Basic => unreachable!(),
        Section::Display => display(state, kit, layer),
        Section::Transport => transport(state, kit, layer),
        Section::Hops => hops(state, kit, layer),
        Section::Proxy => proxy(state, kit),
        Section::Init => init(state, kit),
        Section::Advanced => forwards(state, kit, layer),
        Section::Other => col()
            .w_full()
            .gap(14.)
            .child(control(
                kit,
                "启用 Shell 集成",
                state.editor.integration,
                |e| e.integration = !e.integration,
            ))
            .child(hint(
                kit,
                "支持的 Shell 可提供工作目录等提示。若服务器限制初始化命令，可禁用此项。",
            )),
    }
}
