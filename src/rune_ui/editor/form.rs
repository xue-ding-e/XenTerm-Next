use super::*;
use rune_kit::{ScrollBar, TextArea};

const FIELD: f32 = 32.;
const STEP: f32 = 24.;
const SURFACE: u32 = 0x242424;
const EDIT: u32 = 0x151515;
const EDGE: u32 = 0x444444;

pub(super) fn input(
    kit: &Kit,
    key: impl Into<String>,
    name: &str,
    placeholder: &str,
    access: impl Fn(&mut Editor) -> &mut TextEdit + Copy + 'static,
    current: &TextEdit,
    secure: bool,
) -> El {
    let mut field = TextInput::new(current)
        .plain()
        .height(FIELD)
        .width(None)
        .label(name)
        .text_style(kit.ty.ui)
        .placeholder(placeholder)
        .on_edit(move |s: &mut State| access(&mut s.editor));
    if secure {
        field = field.secure();
    }
    let c = if current.focused {
        accent()
    } else {
        Color::srgb(EDGE)
    };
    field
        .build(kit)
        .key(key.into())
        .fill(Color::srgb(EDIT))
        .border(1., c)
        .radius(5.)
}

pub(super) fn labelled(name: &str, required: bool, width: f32, field: El) -> El {
    let width = if is_en() { 94. } else { width };
    row()
        .w_full()
        .items_center()
        .child(
            row()
                .w(width)
                .items_center()
                .pr(5.)
                .child(el().grow(1.))
                .children(
                    required.then(|| text("* ").font(ui(12., 400.)).color(Color::srgb(0xeb5b59))),
                )
                .child(
                    text(format!("{name}{}", t("：", ":")))
                        .font(ui(12., 400.).lh(18.))
                        .color(Color::srgb(0xdcdcdc)),
                ),
        )
        .child(col().grow(1.).min_w(0.).child(field))
}

pub(super) fn choice(
    state: &State,
    kit: &Kit,
    layer: &mut Vec<El>,
    key: impl Into<String>,
    label: &str,
    options: &[SelectOption],
    current: Option<&str>,
    update: impl Fn(&mut Editor, &str) + Clone + 'static,
) -> El {
    let key = key.into();
    let toggle = key.clone();
    let open = state.editor.choice.as_ref() == Some(&key);
    let mut select = Select::options(key, options);
    let navigation = toggle == "section";
    if navigation {
        let pages = state.editor.pages();
        select = select
            .icon(state.editor.page.glyph())
            .option_leading(move |option| {
                pages
                    .iter()
                    .find(|page| page.id() == option.id)
                    .map(|page| icon(page.glyph(), 14.).color(quiet()).a11y_hidden())
            });
    }
    select
        .appearance(SelectAppearance::Field)
        .fill()
        .label(label)
        .placeholder(if is_en() {
            format!("Select {label}")
        } else {
            format!("请选择{label}")
        })
        .current(current)
        .open(open)
        .max_height(240.)
        .on_toggle(move |s: &mut State| s.editor.choice = (!open).then(|| toggle.clone()))
        .on_close(|s: &mut State| s.editor.choice = None)
        .on_choose(move |s: &mut State, value, tx| {
            s.editor.choice = None;
            update(&mut s.editor, value);
            if navigation && s.editor.kind == SessionKind::Ssh {
                tx.scroll_key_to(ssh::anchor(s.editor.page), 0.);
            }
        })
        .build(kit, layer)
        .h(FIELD)
        .radius(5.)
        .fill(Color::srgb(EDIT))
        .border(1., if open { accent() } else { Color::srgb(EDGE) })
}

pub(super) fn mode_choice(
    state: &State,
    kit: &Kit,
    layer: &mut Vec<El>,
    key: &str,
    label: &str,
    labels: &[&str],
    active: Option<usize>,
    pick: impl Fn(&mut Editor, usize) + Clone + 'static,
) -> El {
    let options = labels
        .iter()
        .enumerate()
        .map(|(index, value)| SelectOption::new(index.to_string(), *value))
        .collect::<Vec<_>>();
    let current = active.map(|index| index.to_string());
    let count = labels.len();
    choice(
        state,
        kit,
        layer,
        key,
        label,
        &options,
        current.as_deref(),
        move |editor, id| {
            if let Some(index) = id.parse::<usize>().ok().filter(|i| *i < count) {
                pick(editor, index);
            }
        },
    )
}

pub(super) fn basic(state: &State, kit: &Kit, layer: &mut Vec<El>, narrow: bool) -> El {
    let d = &state.editor;
    let ssh = d.kind == SessionKind::Ssh;
    let stacked = narrow && is_en();
    let labelled = |name: &str, required: bool, width: f32, field: El| {
        if ssh {
            return ssh::field(name, required, "", field);
        }
        if !stacked {
            return self::labelled(name, required, width, field);
        }
        col()
            .w_full()
            .gap(4.)
            .child(
                row()
                    .items_center()
                    .children(required.then(|| text("* ").font(kit.ty.ui).color(kit.c.danger.fg)))
                    .child(text(name).font(kit.ty.ui).color(ink())),
            )
            .child(field)
    };
    let mut groups = vec![SelectOption::new("default", t("未分组", "Ungrouped"))];
    for g in &state.groups {
        if !crate::config::is_reserved_session_group(&g.name) {
            groups.push(SelectOption::new(g.name.clone(), g.name.clone()));
        }
    }
    let group = choice(
        state,
        kit,
        layer,
        "choose-group",
        t("分组", "Group"),
        &groups,
        (!d.group.is_empty()).then_some(d.group.as_str()),
        |e, name| {
            e.group = if name == "default" {
                String::new()
            } else {
                name.to_owned()
            }
        },
    );
    let name = input(
        kit,
        "connection-name",
        t("名称", "Name"),
        t("我的服务器", "My server"),
        |e| &mut e.name,
        &d.name,
        false,
    );
    let host = input(
        kit,
        "connection-host",
        t("地址", "Host"),
        t("IP 地址或域名", "IP or hostname"),
        |e| &mut e.host,
        &d.host,
        false,
    );
    let port = input(
        kit,
        "connection-port",
        t("端口", "Port"),
        t("端口", "Port"),
        |e| &mut e.port,
        &d.port,
        false,
    );
    let endpoint = if ssh {
        row()
            .w_full()
            .gap(8.)
            .child(el().grow(1.).min_w(0.).child(host))
            .child(el().w(80.).child(port))
    } else if narrow {
        col()
            .w_full()
            .gap(STEP)
            .child(labelled(t("地址", "Host"), true, 66., host))
            .child(labelled(t("端口", "Port"), true, 66., port))
    } else {
        row()
            .w_full()
            .gap(12.)
            .items_center()
            .child(
                el().grow(1.)
                    .min_w(0.)
                    .child(labelled(t("地址", "Host"), true, 46., host)),
            )
            .child(el().w(if is_en() { 164. } else { 146. }).child(labelled(
                t("端口", "Port"),
                true,
                56.,
                port,
            )))
    };
    let label_width = if narrow { 66. } else { 46. };
    let mut body = if ssh {
        ssh::card()
            .child(ssh::field(t("名称", "Name"), true, "", name))
            .child(ssh::field(t("分组", "Group"), false, "", group).min_h(60.))
            .child(
                ssh::field(
                    t("地址", "Host"),
                    true,
                    t("填写目标 SSH 地址和端口。", "SSH host and port"),
                    endpoint,
                )
                .min_h(65.),
            )
    } else {
        col()
            .key("basic-fields")
            .w_full()
            .gap(STEP)
            .child(labelled(t("分组", "Group"), false, label_width, group))
            .child(labelled(t("名称", "Name"), true, label_width, name))
            .child(endpoint)
    };
    let mut cards = col().key("basic-fields").w_full().gap(14.);
    let vnc = d.kind == SessionKind::Vnc;
    if ssh {
        let auth = match d.auth {
            Authentication::Password => 0,
            Authentication::Key => 1,
            Authentication::Interactive => 2,
            Authentication::Prompt => 3,
        };
        let labels = [
            t("密码", "Password"),
            t("密钥", "Key"),
            t("交互认证", "Interactive"),
            t("每次询问", "Ask each time"),
        ];
        let pick = |d: &mut Editor, i: usize| {
            d.auth = match i {
                1 => Authentication::Key,
                2 => Authentication::Interactive,
                3 => Authentication::Prompt,
                _ => Authentication::Password,
            };
            d.secret = TextEdit::default();
            d.reveal = false;
        };
        let ways = mode_choice(
            state,
            kit,
            layer,
            "auth-mode",
            t("验证方式", "Sign in with"),
            &labels,
            Some(auth),
            pick,
        );
        cards = cards.child(body);
        let help = match d.auth {
            Authentication::Password => t(
                "使用登录用户和密码完成认证。",
                "Sign in with your username and password.",
            ),
            Authentication::Key => t("使用 SSH 私钥登录。", "Use an SSH private key."),
            Authentication::Interactive => {
                t("根据服务器提示完成认证。", "Follow the server’s prompts.")
            }
            Authentication::Prompt => {
                t("每次连接时输入凭据。", "Enter credentials when connecting.")
            }
        };
        body = ssh::card()
            .child(ssh::field(t("验证方式", "Sign in with"), true, help, ways).min_h(84.));
    }
    let mut paired_user = None;
    if !vnc {
        let user = input(
            kit,
            "connection-user",
            t("登录用户", "Username"),
            t("用户名", "Username"),
            |e| &mut e.username,
            &d.username,
            false,
        );
        if ssh && d.auth == Authentication::Password {
            paired_user = Some(user);
        } else {
            body = body.child(labelled(
                t("登录用户", "Username"),
                ssh || d.kind == SessionKind::Rdp,
                71.,
                user,
            ));
        }
    }
    if ssh && d.auth == Authentication::Key {
        let keep = d.saved_inline && !d.replace_key;
        let path = if keep {
            row()
                .w_full()
                .items_center()
                .h(FIELD)
                .gap(8.)
                .child(icon(&icons::KEY, 16.).color(quiet()))
                .child(
                    text(t("保留已保存的私钥", "Keep saved key"))
                        .font(kit.ty.ui)
                        .color(ink()),
                )
                .child(el().grow(1.))
                .child(
                    Button::new(t("更换", "Replace"))
                        .variant(ButtonVariant::Outline)
                        .on_press(|s: &mut State| s.editor.replace_key = true)
                        .build(kit),
                )
        } else {
            row()
                .w_full()
                .gap(6.)
                .items_center()
                .child(el().grow(1.).min_w(0.).child(input(
                    kit,
                    "key-file",
                    t("私钥", "Private key"),
                    t("选择私钥文件", "Select key file"),
                    |e| &mut e.key_path,
                    &d.key_path,
                    false,
                )))
                .child(
                    icon_tool(t("浏览文件", "Browse files"), &glyphs::FOLDER)
                        .side(FIELD)
                        .on_press(|s: &mut State| {
                            if let Some(path) = rfd::FileDialog::new().pick_file() {
                                s.editor
                                    .key_path
                                    .replace_text(path.to_string_lossy().into_owned());
                            }
                        })
                        .build(kit),
                )
        };
        body = body.child(labelled(t("私钥文件", "Key file"), true, 71., path));
    }
    if matches!(d.auth, Authentication::Key | Authentication::Password) {
        let title = if d.auth == Authentication::Key {
            t("密钥口令", "Passphrase")
        } else {
            t("登录密码", "Password")
        };
        let placeholder = if d.id.is_some() {
            t("留空保留已保存凭据", "Blank keeps saved value")
        } else {
            title
        };
        let eye = icon_button(
            if d.reveal {
                t("隐藏本次输入", "Hide entry")
            } else {
                t("显示本次输入", "Show entry")
            },
            if d.reveal {
                &glyphs::EYE
            } else {
                &glyphs::EYE_OFF
            },
        )
        .skin_with(|s| s.icon(quiet()))
        .on_press(|s: &mut State| s.editor.reveal = !s.editor.reveal)
        .build(kit);
        let mut field = TextInput::new(&d.secret)
            .plain()
            .height(FIELD)
            .width(None)
            .text_style(kit.ty.ui)
            .label(title)
            .placeholder(placeholder)
            .trailing(eye)
            .on_edit(|s: &mut State| &mut s.editor.secret);
        if !d.reveal {
            field = field.secure();
        }
        let secret = field
            .build(kit)
            .radius(5.)
            .key("connection-secret")
            .border(
                1.,
                if d.secret.focused {
                    accent()
                } else {
                    Color::srgb(EDGE)
                },
            )
            .fill(Color::srgb(EDIT));
        body = if let Some(user) = paired_user {
            let pair = row()
                .w_full()
                .gap(8.)
                .child(el().grow(1.).min_w(0.).child(user))
                .child(el().grow(1.).min_w(0.).child(secret));
            body.child(ssh::field(
                t("登录用户 / 登录密码", "User / password"),
                true,
                if d.id.is_some() { placeholder } else { "" },
                pair,
            ))
        } else {
            body.child(labelled(title, false, 71., secret))
        };
    }
    let mut note_kit = kit.clone();
    note_kit.metrics.text_area_min_height = Some(72.);
    let note = TextArea::new(&d.note)
        .plain()
        .width(None)
        .rows(3)
        .return_inserts_newline(true)
        .label(t("主机备注", "Notes"))
        .on_edit(|s: &mut State| &mut s.editor.note)
        .build(&note_kit)
        .key("connection-note")
        .h(72.)
        .radius(5.)
        .fill(Color::srgb(EDIT))
        .border(
            1.,
            if d.note.focused {
                accent()
            } else {
                Color::srgb(EDGE)
            },
        );
    if ssh {
        return cards.child(body).child(
            ssh::card().child(ssh::field(t("主机备注", "Notes"), false, "", note).min_h(99.)),
        );
    }
    if stacked {
        return body.child(labelled(t("主机备注", "Notes"), false, 71., note));
    }
    body.child(
        row()
            .w_full()
            .child(
                el().w(if is_en() { 94. } else { 71. }).pt(8.).pl(9.).child(
                    text(t("主机备注：", "Notes:"))
                        .font(kit.ty.ui)
                        .color(Color::srgb(0xdcdcdc)),
                ),
            )
            .child(el().grow(1.).min_w(0.).child(note)),
    )
}

impl Section {
    pub(super) fn glyph(self) -> &'static rune::Icon {
        match self {
            Section::Basic => &icons::SERVER,
            Section::Display => &icons::MONITOR,
            Section::Transport => &icons::TERMINAL,
            Section::Init => &icons::SEND,
            Section::Hops => &icons::NETWORK,
            Section::Proxy => &icons::LINK,
            Section::Advanced => &icons::TUNNEL,
            Section::Other => &icons::SETTINGS,
        }
    }
}

pub(super) fn picker(state: &State, kit: &Kit, layer: &mut Vec<El>, horizontal: bool) -> El {
    if horizontal {
        let pages = state.editor.pages();
        let options = pages
            .iter()
            .map(|p| {
                SelectOption::new(
                    p.id(),
                    if state.editor.kind == SessionKind::Ssh {
                        ssh::label(*p)
                    } else {
                        p.label()
                    },
                )
            })
            .collect::<Vec<_>>();
        return choice(
            state,
            kit,
            layer,
            "section",
            t("设置项", "Settings"),
            &options,
            Some(state.editor.page.id()),
            move |e, id| {
                if let Some(&page) = pages.iter().find(|p| p.id() == id) {
                    e.page = page;
                }
            },
        );
    }
    col()
        .key("editor-navigation")
        .h_full()
        .w(if is_en() { 134. } else { 96. })
        .gap(16.)
        .child(right_rule().fill(Color::srgb(0x515151)))
        .children(state.editor.pages().iter().copied().map(|page| {
            let active = state.editor.page == page;
            let color = if active {
                accent()
            } else {
                Color::srgb(0xdcdcdc)
            };
            Button::new(page.label())
                .icon(page.glyph())
                .pressed(active)
                .variant(ButtonVariant::Ghost)
                .skin_with(move |s| s.ink(color))
                .on_press(move |s: &mut State| {
                    s.editor.page = page;
                    s.editor.choice = None;
                })
                .build(kit)
                .key(format!("editor-{}", page.id()))
                .px(4.)
                .w_full()
                .h(36.)
                .children(active.then(|| right_rule().w(1.6).fill(accent())))
        }))
}

pub(super) fn footer(state: &State, kit: &Kit, compact: bool) -> El {
    let ssh = state.editor.kind == SessionKind::Ssh;
    let editing = state.editor.id.is_some();
    let testing = state.editor.probe.is_some();
    let can_test = matches!(state.editor.kind, SessionKind::Ssh | SessionKind::Telnet);
    let (test_width, action_width) = if ssh {
        (88., 88.)
    } else if is_en() {
        (68., 72.)
    } else {
        (80., 60.)
    };
    let verify = Button::new(if testing {
        t("停止测试", "Stop")
    } else if can_test {
        t("测试连接", "Test")
    } else {
        t("检查配置", "Check")
    })
    .variant(ButtonVariant::Outline)
    .on_press(State::check_draft)
    .build(kit)
    .key("editor-test")
    .size(test_width, FIELD);
    let cancel = Button::new(t(if ssh { "取消" } else { "取 消" }, "Cancel"))
        .variant(ButtonVariant::Outline)
        .on_press(State::close_editor)
        .build(kit)
        .key("editor-cancel")
        .size(action_width, FIELD);
    let submit = action(if editing {
        t(if ssh { "保存" } else { "保 存" }, "Save")
    } else {
        t(if ssh { "创建" } else { "创 建" }, "Create")
    })
    .disabled(testing)
    .on_press(State::save_connection)
    .build(kit)
    .key("editor-save")
    .size(action_width, FIELD);
    row()
        .key("editor-actions")
        .w_full()
        .h(if ssh { 61. } else { 53. })
        .pb(if ssh { 3. } else { 0. })
        .items_center()
        .pl(if ssh {
            16.
        } else if compact {
            0.
        } else if is_en() {
            142.
        } else {
            104.
        })
        .pr(if ssh { 17. } else { 8. })
        .gap(if ssh { 8. } else { 6. })
        .child(
            el().pin(Some(0.), Some(0.), Some(0.), None)
                .h(HAIRLINE)
                .fill(Color::srgb(0x606060)),
        )
        .child(if ssh {
            verify.fill(Color::srgb(0x060606))
        } else {
            verify
        })
        .child(el().grow(1.))
        .child(if ssh {
            cancel.fill(Color::srgb(0x060606))
        } else {
            cancel
        })
        .child(submit)
}

fn narrow_basic(width: f32, compact: bool, english: bool) -> bool {
    if !english {
        return width < 445.;
    }
    // Exclude dialog padding, navigation, panel gap and the scroll gutter.
    let available = width - 32. - if compact { 8. } else { 134. + 24. + 30. };
    available < 400.
}

pub(super) fn feedback(state: &State, kit: &Kit) -> Option<El> {
    state.editor.message.as_ref().map(|(ok, msg)| {
        row().key("editor-feedback").w_full().py(4.).px(8.).child(
            text(msg).w_full().wrap().font(kit.ty.ui).color(if *ok {
                accent()
            } else {
                kit.c.danger.fg
            }),
        )
    })
}

pub(in crate::rune_ui) fn overlay(
    state: &State,
    kit: &Kit,
    size: (f32, f32),
    layers: &mut Vec<El>,
) {
    let (width, height) = size;
    if state.editor.kind == SessionKind::Ssh {
        ssh::overlay(state, kit, size, layers);
        return;
    }
    let w = (width - 30.).clamp(270., 640.);
    let h = (height - TITLEBAR - 20.).clamp(160., 464.);
    let compact = w < 570. || h < 462. || state.editor.message.is_some() && h < 500.;
    let mut menus = Vec::new();
    let d = &state.editor;
    let left = picker(state, kit, &mut menus, compact);
    let form = match d.page {
        Section::Basic => basic(state, kit, &mut menus, narrow_basic(w, compact, is_en())),
        _ => sections::content(state, kit, &mut menus, d.page),
    };
    let feedback = feedback(state, kit);
    let scroller = col()
        .key(format!("editor-body-{}", d.page.id()))
        .min_w(0.)
        .min_h(0.)
        .grow(1.)
        .h_full()
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(
            col()
                .w_full()
                .pr(if compact { 8. } else { 30. })
                .pb(20.)
                .child(form),
        )
        .scroll_bar_styled(scroll_style(kit));
    let panels = if compact {
        col()
            .w_full()
            .min_h(0.)
            .grow(1.)
            .gap(12.)
            .child(left)
            .child(col().grow(1.).min_h(0.).w_full().child(scroller))
    } else {
        row()
            .w_full()
            .min_h(0.)
            .grow(1.)
            .gap(24.)
            .child(left)
            .child(scroller)
    };
    let close = icon_button(t("关闭", "Close"), &glyphs::CLOSE)
        .side(26.)
        .on_press(State::close_editor)
        .build(kit);
    let protocol = d.kind.as_str().to_ascii_uppercase();
    let verb = if d.id.is_some() {
        t("编辑", "Edit")
    } else {
        t("新建", "New")
    };
    let title = if is_en() {
        format!("{verb} {protocol} connection")
    } else {
        format!("{verb}{protocol}连接")
    };
    let dialog = col()
        .key("connection-editor-overlay")
        .role("dialog")
        .label(title.clone())
        .modal(true, State::close_editor)
        .size(w, h)
        .px(16.)
        .radius(14.)
        .fill(Color::srgb(SURFACE))
        .child(
            row()
                .w_full()
                .h(45.)
                .pt(6.)
                .child(text(title).font(kit.ty.ui_medium).color(ink()).pt(4.))
                .child(el().grow(1.))
                .child(close.offset(5., 0.)),
        )
        .child(panels.disabled(d.probe.is_some()))
        .children(feedback)
        .child(el().h(16.))
        .child(footer(state, kit, compact));
    let mut backdrop = el()
        .key("connection-scrim")
        .pin(Some(0.), Some(0.), Some(0.), Some(0.))
        .fill(Color::BLACK.alpha(0.56))
        .center();
    if height < h + TITLEBAR * 2. {
        backdrop = backdrop.pt(TITLEBAR);
    }
    layers.push(backdrop.child(dialog));
    layers.extend(menus);
    if let Some(prompt) = test_login::prompt(state, kit) {
        layers.push(prompt);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_fields_follow_available_width() {
        for compact in [true, false] {
            assert!(narrow_basic(444., compact, false));
            assert!(!narrow_basic(445., compact, false));
        }
        assert!(narrow_basic(270., true, true));
        assert!(!narrow_basic(440., true, true));
        assert!(narrow_basic(570., false, true));
        assert!(!narrow_basic(640., false, true));
    }

    #[test]
    fn navigation_ids_match_existing_widget_keys() {
        use Section::*;
        for (page, expected) in [
            (Basic, "基本信息"),
            (Display, "显示设置"),
            (Transport, "连接设置"),
            (Init, "初始化"),
            (Hops, "跳板机"),
            (Proxy, "代理设置"),
            (Advanced, "高级设置"),
            (Other, "其他设置"),
        ] {
            assert_eq!(page.id(), expected);
            assert!(!page.label().is_empty());
        }
    }
}
