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
        .child(toggle(kit, title, enabled, flip))
}

fn toggle(kit: &Kit, title: &str, enabled: bool, flip: impl Fn(&mut Editor) + 'static) -> El {
    Switch::new(enabled)
        .flat()
        .label(title)
        .hide_label()
        .track_on_color(green())
        .on_toggle(move |s: &mut State| flip(&mut s.editor))
        .build(kit)
}

fn ssh_switch(
    kit: &Kit,
    title: &str,
    help: &str,
    enabled: bool,
    flip: impl Fn(&mut Editor) + 'static,
) -> El {
    ssh::field(
        title,
        false,
        help,
        row()
            .w_full()
            .child(el().grow(1.))
            .child(toggle(kit, title, enabled, flip)),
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
        t("字符编码", "Encoding"),
        &options,
        Some(&d.encoding),
        |e, id| e.encoding = id.to_string(),
    );
    if d.kind == SessionKind::Ssh {
        return col()
            .w_full()
            .child(options::timeouts(state, kit))
            .child(ssh::field(
                t("终端显示编码", "Terminal encoding"),
                false,
                t(
                    "下次连接时用于终端输入和输出",
                    "Applies to input and output on the next connection",
                ),
                encoding,
            ))
            .child(ssh_switch(
                kit,
                t("VT100 线条绘制", "VT100 line drawing"),
                "",
                d.vt100,
                |e| e.vt100 = !e.vt100,
            ));
    }
    col()
        .w_full()
        .gap(16.)
        .child(labelled(t("字符编码", "Encoding"), false, 76., encoding))
        .child(hint(
            kit,
            t(
                "字符编码用于终端输入和输出，下次连接时生效。",
                "Terminal input and output will use this encoding on the next connection.",
            ),
        ))
        .child(control(
            kit,
            t("VT100 线条绘制", "VT100 line drawing"),
            d.vt100,
            |e| e.vt100 = !e.vt100,
        ))
}

fn hops(state: &State, kit: &Kit, layer: &mut Vec<El>) -> El {
    let d = &state.editor;
    let mut body = col()
        .w_full()
        .gap(8.)
        .child(header(kit, t("跳板机", "Jump hosts")))
        .child(hint(
            kit,
            t("按从外到内的顺序添加跳板机，每一跳使用各自保存的凭据。", "Add jump hosts in connection order, starting with the first host you reach. Each uses its own saved credentials."),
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
            t("当前沿用原连接的跳板设置。编辑列表后使用这里指定的顺序。", "The saved jump host settings are in use. Editing this list replaces them with the order shown here."),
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
            t("跳板机", "Jump host"),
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
                if up {
                    t("上移", "Move up")
                } else {
                    t("下移", "Move down")
                },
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
                .min_h(if d.kind == SessionKind::Ssh { 58. } else { 32. })
                .children((d.kind == SessionKind::Ssh).then(rule_line))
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
                    icon_button(t("移除跳板", "Remove jump host"), &icons::TRASH)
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
        body = body.child(hint(
            kit,
            t(
                "请先保存一台可用作跳板的 SSH 主机。",
                "Save an SSH connection first to use it as a jump host.",
            ),
        ));
    }
    body.child(
        row().w_full().child(
            tool(t("添加跳板", "Add jump host"), &glyphs::PLUS)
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

fn proxy(state: &State, kit: &Kit, layer: &mut Vec<El>) -> El {
    let d = &state.editor;
    let stored = d.id.as_ref().is_some_and(|id| {
        state
            .store
            .borrow()
            .get(id)
            .is_some_and(|s| !s.proxy.is_empty())
    });
    let vnc = d.kind == SessionKind::Vnc;
    let direct = d.kind == SessionKind::Ssh && d.ssh_settings.direct;
    let disable_proxy = || {
        let label = t("禁用代理", "Disable proxy");
        let explicit = d.proxy_mode != ProxyMode::Inherit && !direct;
        let note = if explicit {
            t(
                "已选择显式代理。要禁用代理，请先选择“跟随环境”。",
                "Choose Environment before disabling proxies for this connection.",
            )
        } else {
            t(
                "忽略系统代理环境变量，保留跳板链。",
                "Ignore environment proxies. Keep the jump chain.",
            )
        };
        ssh::field(
            label,
            false,
            note,
            row().w_full().child(el().grow(1.)).child(
                Switch::new(direct)
                    .flat()
                    .label(label)
                    .hide_label()
                    .disabled(explicit)
                    .track_on_color(green())
                    .on_toggle(|s: &mut State| {
                        s.editor.ssh_settings.direct = !s.editor.ssh_settings.direct;
                        s.editor.choice = None;
                    })
                    .build(kit)
                    .key("ssh-disable-proxy"),
            ),
        )
    };
    if direct {
        let mut body = col().w_full().child(disable_proxy());
        if stored {
            body = body.child(crate::rune_ui::prompts::view::warning(
                t(
                    "保存会移除这条连接原有的代理地址和凭据。取消编辑可保留原设置。",
                    "Saving removes this connection’s saved proxy and credentials. Cancel the edit to keep them.",
                ),
                false, kit,
            ));
        }
        return body;
    }
    let mut modes = vec![ProxyMode::Inherit, ProxyMode::Replace];
    let mut labels = if vnc {
        vec![t("直连", "Direct"), t("自定义", "Custom")]
    } else {
        vec![t("跟随环境", "Environment"), t("自定义", "Custom")]
    };
    if stored {
        modes.push(ProxyMode::Keep);
        labels.push(t("保留原代理", "Keep saved"));
    }
    let active = modes.iter().position(|mode| *mode == d.proxy_mode);
    let pick = move |editor: &mut Editor, index: usize| editor.proxy_mode = modes[index];
    let ssh = d.kind == SessionKind::Ssh;
    let selector = if is_en() || ssh {
        super::form::mode_choice(
            state,
            kit,
            layer,
            "connection-proxy-mode",
            t("代理方式", "Proxy mode"),
            &labels,
            active,
            pick,
        )
    } else {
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
            .label(t("代理方式", "Proxy mode"))
            .flat()
            .width(Some(width))
            .scrolls(true)
            .on_pick(move |s: &mut State, i, _| pick(&mut s.editor, i));
        if let Some(i) = active {
            selector = selector.segment_active_tint(i, Color::srgb(0x393939), ink());
        }
        selector
            .build(&style)
            .h(32.)
            .w_full()
            .max_w(width)
            .radius(5.)
            .fill(Color::srgb(0x151515))
    };
    let note = match d.proxy_mode {
        ProxyMode::Replace => {
            t("支持 SOCKS5、SOCKS5H 和 HTTP CONNECT。代理地址及认证信息会隐藏。", "Supports SOCKS5, SOCKS5H and HTTP CONNECT. The proxy address and credentials are hidden.")
        }
        ProxyMode::Keep => t(
            "沿用已保存的代理地址和认证信息。选择自定义可替换原代理。",
            "Use the saved proxy address and credentials. Choose Custom to replace them.",
        ),
        ProxyMode::Inherit if vnc => t(
            "VNC 直连，不读取 ALL_PROXY 或 all_proxy。选择自定义后才使用显式代理。",
            "Connects VNC directly without reading ALL_PROXY or all_proxy. Choose Custom to use an explicit proxy.",
        ),
        ProxyMode::Inherit => t(
            "优先读取 ALL_PROXY，其次读取 all_proxy。两者都未设置时直连。",
            "Uses ALL_PROXY first, then all_proxy. Connects directly if neither is set.",
        ),
    };
    let mut body = if ssh {
        col().w_full().child(ssh::field(
            t("代理方式", "Proxy mode"),
            false,
            note,
            selector,
        ))
    } else {
        col()
            .w_full()
            .gap(16.)
            .child(labelled(t("代理方式", "Proxy mode"), false, 76., selector))
    };
    if d.proxy_mode == ProxyMode::Replace {
        let url = input(
            kit,
            "connection-proxy",
            t("代理地址", "Proxy URL"),
            "socks5://127.0.0.1:1080",
            |e| &mut e.proxy,
            &d.proxy,
            true,
        );
        let name = t("代理地址", "Proxy URL");
        body = body.child(if ssh {
            ssh::field(name, true, "", url)
        } else {
            labelled(name, true, 76., url)
        });
    }
    if ssh {
        body = body.child(disable_proxy());
    } else {
        body = body.child(
            col()
                .w_full()
                .padding(10.)
                .radius(5.)
                .fill(Color::srgb(0x2d2d2d))
                .child(hint(kit, note)),
        );
    }
    if stored && d.proxy_mode == ProxyMode::Inherit {
        body = body.child(crate::rune_ui::prompts::view::warning(
            t(
                "保存后将清除这条连接原有的代理设置。",
                "Saving will clear the saved proxy settings for this connection.",
            ),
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
        .child(header(kit, t("初始化规则", "Startup rules")))
        .child(hint(
            kit,
            t("终端输出匹配时自动发送响应。请仅为可信主机配置规则。", "Send a response automatically when terminal output matches. Only set up rules for trusted hosts."),
        ));
    let ssh = d.kind == SessionKind::Ssh;
    let rule_field = |title: &str, required: bool, field: El| {
        if ssh {
            ssh::field(title, required, "", field)
        } else {
            labelled(title, required, 74., field)
        }
    };
    for (i, rule) in d.rules.iter().enumerate() {
        let expect = input(
            kit,
            format!("expect-{i}"),
            t("匹配文本", "Match"),
            t("等待出现的文本", "Text to wait for"),
            move |e| &mut e.rules[i].expect,
            &rule.expect,
            false,
        );
        let reply = input(
            kit,
            format!("reply-{i}"),
            t("响应内容", "Response"),
            if rule.original.is_some() {
                t("留空保留原响应", "Blank keeps reply")
            } else {
                t("输入响应内容", "Enter response")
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
                            text(format!("{} {}", t("规则", "Rule"), i + 1))
                                .font(kit.ty.ui_medium)
                                .color(ink()),
                        )
                        .child(el().grow(1.))
                        .child(
                            icon_button(t("移除规则", "Remove rule"), &icons::TRASH)
                                .on_press(move |s: &mut State| {
                                    s.editor.rules.remove(i);
                                })
                                .build(kit),
                        ),
                )
                .child(rule_field(t("匹配文本", "Match"), true, expect))
                .child(rule_field(
                    t("响应内容", "Response"),
                    rule.original.is_none(),
                    reply,
                ))
                .child(
                    (if is_en() {
                        col().w_full().gap(8.)
                    } else {
                        row().w_full().items_center().gap(12.).h(24.)
                    })
                    .child(rule_switch(
                        kit,
                        t("发送回车", "Send Enter"),
                        rule.enter,
                        move |e| e.rules[i].enter = !e.rules[i].enter,
                    ))
                    .child(rule_switch(
                        kit,
                        t("重复匹配", "Repeat"),
                        rule.repeat,
                        move |e| e.rules[i].repeat = !e.rules[i].repeat,
                    )),
                ),
        );
    }
    body.child(
        row().child(
            tool(t("添加规则", "Add rule"), &glyphs::PLUS)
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
        .child(header(kit, t("端口转发", "Port forwarding")))
        .child(hint(
            kit,
            t("规则随 SSH 连接启动。动态转发仅监听本机回环地址。", "Rules start with the SSH connection. Dynamic forwarding listens only on the local loopback interface."),
        ));
    for (i, f) in d.forwards.iter().enumerate() {
        let kind = choice(
            state,
            kit,
            layer,
            format!("tunnel-mode-{i}"),
            t("转发类型", "Forwarding type"),
            &[
                SelectOption::new("local", t("本地转发", "Local")),
                SelectOption::new("remote", t("远程转发", "Remote")),
                SelectOption::new("dynamic", t("动态 SOCKS5", "SOCKS5")),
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
            .pb(10.)
            .child(
                row()
                    .w_full()
                    .min_h(58.)
                    .items_center()
                    .child(rule_line())
                    .gap(6.)
                    .child(el().w(if is_en() { 104. } else { 124. }).child(kind))
                    .child(el().grow(1.).min_w(0.).child(field(
                        "name",
                        t("名称", "Name"),
                        |f| &mut f.name,
                        &f.name,
                    )))
                    .child(
                        icon_button(t("移除转发", "Remove forwarding rule"), &icons::TRASH)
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
                    .min_h(58.)
                    .items_center()
                    .child(rule_line())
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
                        field(
                            "bind",
                            t("监听地址", "Bind address"),
                            |f| &mut f.bind,
                            &f.bind,
                        )
                    }))
                    .child(el().w(if is_en() { 98. } else { 88. }).child(field(
                        "port",
                        t("监听端口", "Bind port"),
                        |f| &mut f.port,
                        &f.port,
                    ))),
            );
        if f.kind != "dynamic" {
            card = card.child(
                row()
                    .w_full()
                    .min_h(58.)
                    .items_center()
                    .child(rule_line())
                    .gap(6.)
                    .child(el().grow(1.).min_w(0.).child(field(
                        "destination",
                        t("目标地址", "Target host"),
                        |f| &mut f.destination,
                        &f.destination,
                    )))
                    .child(el().w(if is_en() { 98. } else { 88. }).child(field(
                        "target-port",
                        t("目标端口", "Target port"),
                        |f| &mut f.destination_port,
                        &f.destination_port,
                    ))),
            );
        }
        body = body.child(card);
    }
    body.child(
        row().child(
            tool(t("添加转发", "Add forwarding rule"), &glyphs::PLUS)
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
        t("显示模式", "View mode"),
        &[
            SelectOption::new("fit", t("适应窗口", "Fit to window")),
            SelectOption::new("original", t("原始比例", "Actual size")),
            SelectOption::new("crop", t("填充裁剪", "Fill and crop")),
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
        .child(labelled(t("显示模式", "View mode"), false, 78., select))
        .child(control(
            kit,
            t("只读模式", "Read only"),
            d.display.read_only,
            |e| e.display.read_only = !e.display.read_only,
        ));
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
            t("桌面分辨率", "Desktop resolution"),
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
            t("远程缩放", "Scale"),
            &choices,
            Some(&scale),
            |e, id| {
                if let Ok(value) = id.parse() {
                    e.display.scale = value;
                }
            },
        );
        body=body.child(labelled(t("分辨率", "Resolution"),false,78.,select)).child(labelled(t("远程缩放", "Scale"),false,78.,choose_scale))
            .child(hint(kit,t("使用网络级身份验证。请输入与服务器证书匹配的主机名，登录用户可使用“域名\\用户名”。", "Network Level Authentication is enabled. Enter a hostname that matches the server certificate. You can sign in as DOMAIN\\username.")));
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
            t("编码偏好", "Encoding"),
            &[
                SelectOption::new("auto", t("自动协商", "Automatic")),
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
            .child(control(kit, t("共享连接", "Shared session"), d.display.shared, |e| {
                e.display.shared = !e.display.shared
            }))
            .child(labelled(t("编码偏好", "Encoding"), false, 78., select))
            .child(hint(
                kit,
                t("共享连接允许其他客户端同时访问桌面。关闭后，服务器可能断开其他客户端。", "Allow other clients to access the desktop at the same time. Turning this off may disconnect them."),
            ));
    }
    body.child(hint(
        kit,
        t(
            "只读模式会阻止向远程桌面发送键盘、鼠标和剪贴板内容。",
            "Read-only mode blocks keyboard, mouse and clipboard input to the remote desktop.",
        ),
    ))
}

pub(super) fn content(state: &State, kit: &Kit, layer: &mut Vec<El>, page: Section) -> El {
    match page {
        Section::Basic => unreachable!(),
        Section::Display => display(state, kit, layer),
        Section::Transport => transport(state, kit, layer),
        Section::Hops => hops(state, kit, layer),
        Section::Proxy => proxy(state, kit, layer),
        Section::Init => init(state, kit),
        Section::Advanced => forwards(state, kit, layer),
        Section::Other if state.editor.kind == SessionKind::Ssh => col()
            .w_full()
            .child(options::terminal(state, kit, layer))
            .child(ssh_switch(
                kit,
                t("启用 Shell 集成", "Shell integration"),
                t(
                    "显示当前工作目录等信息。若服务器限制初始化命令，可关闭此项。",
                    "Show the working directory. Turn off if the server restricts startup commands.",
                ),
                state.editor.integration,
                |e| e.integration = !e.integration,
            )),
        Section::Other => col()
            .w_full()
            .gap(14.)
            .child(control(
                kit,
                t("启用 Shell 集成", "Shell integration"),
                state.editor.integration,
                |e| e.integration = !e.integration,
            ))
            .child(hint(
                kit,
                t("支持的 Shell 可提供工作目录等提示。若服务器限制初始化命令，可禁用此项。", "Supported shells can report the working directory. Turn this off if the server restricts startup commands."),
            )),
    }
}
