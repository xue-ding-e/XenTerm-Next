use super::*;
use rune_kit::{ScrollBar, TextArea};

const FIELD: f32 = 32.;
const STEP: f32 = 24.;
const SURFACE: u32 = 0x242424;
const EDIT: u32 = 0x292929;
const EDGE: u32 = 0x505050;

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
                    text(format!("{name}："))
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
    Select::options(key, options)
        .appearance(SelectAppearance::Field)
        .fill()
        .label(label)
        .placeholder(format!("请选择{label}"))
        .current(current)
        .open(open)
        .max_height(240.)
        .on_toggle(move |s: &mut State| s.editor.choice = (!open).then(|| toggle.clone()))
        .on_close(|s: &mut State| s.editor.choice = None)
        .on_choose(move |s: &mut State, value, _| {
            s.editor.choice = None;
            update(&mut s.editor, value);
        })
        .build(kit, layer)
        .h(FIELD)
        .radius(5.)
        .fill(Color::srgb(EDIT))
        .border(1., if open { accent() } else { Color::srgb(EDGE) })
}

fn basic(state: &State, kit: &Kit, layer: &mut Vec<El>, narrow: bool) -> El {
    let d = &state.editor;
    let mut groups = vec![SelectOption::new("default", "未分组")];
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
        "分组",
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
        "名称",
        "我的服务器",
        |e| &mut e.name,
        &d.name,
        false,
    );
    let host = input(
        kit,
        "connection-host",
        "地址",
        "IP 地址或域名",
        |e| &mut e.host,
        &d.host,
        false,
    );
    let port = input(
        kit,
        "connection-port",
        "端口",
        "端口",
        |e| &mut e.port,
        &d.port,
        false,
    );
    let endpoint = if narrow {
        col()
            .w_full()
            .gap(STEP)
            .child(labelled("地址", true, 66., host))
            .child(labelled("端口", true, 66., port))
    } else {
        row()
            .w_full()
            .gap(12.)
            .items_center()
            .child(
                el().grow(1.)
                    .min_w(0.)
                    .child(labelled("地址", true, 46., host)),
            )
            .child(el().w(146.).child(labelled("端口", true, 56., port)))
    };
    let label_width = if narrow { 66. } else { 46. };
    let mut body = col()
        .key("basic-fields")
        .w_full()
        .gap(STEP)
        .child(labelled("分组", false, label_width, group))
        .child(labelled("名称", true, label_width, name))
        .child(endpoint);
    let ssh = d.kind == SessionKind::Ssh;
    let vnc = d.kind == SessionKind::Vnc;
    if ssh {
        let auth = match d.auth {
            Authentication::Password => 0,
            Authentication::Key => 1,
            Authentication::Interactive => 2,
            Authentication::Prompt => 3,
        };
        let mut section_kit = kit.clone();
        section_kit.metrics.segmented = Some(rune_kit::SegmentedMetrics {
            height: FIELD,
            padding_x: 7.,
            radius: 5.,
            inset: 2.,
            gap: 1.,
        });
        section_kit.segments_fit_labels = true;
        section_kit.c.bg_base = Color::srgb(0x393939);
        let mut ways = SegmentedControl::new(&["密码", "密钥", "交互认证", "每次询问"], Some(auth))
            .key("auth-mode")
            .label("验证方式")
            .flat()
            .width(Some(304.))
            .segment_active_tint(auth, Color::srgb(0x393939), ink())
            .on_pick(|s: &mut State, i, _| {
                let d = &mut s.editor;
                d.auth = match i {
                    1 => Authentication::Key,
                    2 => Authentication::Interactive,
                    3 => Authentication::Prompt,
                    _ => Authentication::Password,
                };
                d.secret = TextEdit::default();
                d.reveal = false;
            })
            .build(&section_kit)
            .h(FIELD)
            .max_w(305.)
            .radius(5.)
            .fill(Color::srgb(0x151515));
        if narrow {
            ways = ways.w_full();
        }
        body = body.child(labelled("验证方式", true, 71., ways));
    }
    if !vnc {
        let user = input(
            kit,
            "connection-user",
            "登录用户",
            "用户名",
            |e| &mut e.username,
            &d.username,
            false,
        );
        body = body.child(labelled(
            "登录用户",
            ssh || d.kind == SessionKind::Rdp,
            71.,
            user,
        ));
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
                .child(text("保留已保存的私钥").font(kit.ty.ui).color(ink()))
                .child(el().grow(1.))
                .child(
                    Button::new("更换")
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
                    "私钥",
                    "选择私钥文件",
                    |e| &mut e.key_path,
                    &d.key_path,
                    false,
                )))
                .child(
                    icon_tool("浏览文件", &glyphs::FOLDER)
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
        body = body.child(labelled("私钥文件", true, 71., path));
    }
    if matches!(d.auth, Authentication::Key | Authentication::Password) {
        let title = if d.auth == Authentication::Key {
            "密钥口令"
        } else {
            "登录密码"
        };
        let placeholder = if d.id.is_some() {
            "留空保留已保存凭据"
        } else {
            title
        };
        let eye = icon_button(
            if d.reveal {
                "隐藏本次输入"
            } else {
                "显示本次输入"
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
        body = body.child(labelled(title, false, 71., secret));
    }
    let mut note_kit = kit.clone();
    note_kit.metrics.text_area_min_height = Some(72.);
    let note = TextArea::new(&d.note)
        .plain()
        .width(None)
        .rows(3)
        .return_inserts_newline(true)
        .label("主机备注")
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
    body.child(
        row()
            .w_full()
            .child(
                el().w(71.).pt(8.).pl(9.).child(
                    text("主机备注：")
                        .font(kit.ty.ui)
                        .color(Color::srgb(0xdcdcdc)),
                ),
            )
            .child(el().grow(1.).min_w(0.).child(note)),
    )
}

fn picker(state: &State, kit: &Kit, layer: &mut Vec<El>, horizontal: bool) -> El {
    if horizontal {
        let pages = state.editor.pages();
        let options = pages
            .iter()
            .map(|p| SelectOption::new(p.label(), p.label()))
            .collect::<Vec<_>>();
        return choice(
            state,
            kit,
            layer,
            "section",
            "设置项",
            &options,
            Some(state.editor.page.label()),
            move |e, id| {
                if let Some(&page) = pages.iter().find(|p| p.label() == id) {
                    e.page = page;
                }
            },
        );
    }
    col()
        .key("editor-navigation")
        .h_full()
        .w(96.)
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
                .variant(ButtonVariant::Ghost)
                .skin_with(move |s| s.ink(color))
                .on_press(move |s: &mut State| {
                    s.editor.page = page;
                    s.editor.choice = None;
                })
                .build(kit)
                .key(format!("editor-{}", page.label()))
                .w_full()
                .h(36.)
                .children(active.then(|| right_rule().w(1.6).fill(accent())))
        }))
}

fn footer(state: &State, kit: &Kit, compact: bool) -> El {
    let editing = state.editor.id.is_some();
    let testing = state.editor.probe.is_some();
    let can_test = matches!(state.editor.kind, SessionKind::Ssh | SessionKind::Telnet);
    let verify = Button::new(if testing {
        "停止测试"
    } else if can_test {
        "测试连接"
    } else {
        "检查配置"
    })
    .variant(ButtonVariant::Outline)
    .on_press(State::check_draft)
    .build(kit)
    .key("editor-test")
    .size(80., FIELD);
    let cancel = Button::new("取 消")
        .variant(ButtonVariant::Outline)
        .on_press(State::close_editor)
        .build(kit)
        .key("editor-cancel")
        .size(60., FIELD);
    let submit = action(if editing { "保 存" } else { "创 建" })
        .disabled(testing)
        .on_press(State::save_connection)
        .build(kit)
        .key("editor-save")
        .size(60., FIELD);
    row()
        .key("editor-actions")
        .w_full()
        .h(53.)
        .items_center()
        .pl(if compact { 0. } else { 104. })
        .pr(8.)
        .gap(6.)
        .child(
            el().pin(Some(0.), Some(0.), Some(0.), None)
                .h(HAIRLINE)
                .fill(Color::srgb(0x454545)),
        )
        .child(verify)
        .child(el().grow(1.))
        .child(cancel)
        .child(submit)
}

pub(in crate::rune_ui) fn overlay(
    state: &State,
    kit: &Kit,
    size: (f32, f32),
    layers: &mut Vec<El>,
) {
    let (width, height) = size;
    let w = (width - 30.).clamp(270., 640.);
    let preferred = if state.editor.page == Section::Basic && state.editor.kind == SessionKind::Ssh
    {
        548.
    } else {
        464.
    };
    let h = (height - TITLEBAR - 20.).clamp(160., preferred);
    let compact = w < 570. || h < 462. || state.editor.message.is_some() && h < 500.;
    let mut menus = Vec::new();
    let d = &state.editor;
    let left = picker(state, kit, &mut menus, compact);
    let form = match d.page {
        Section::Basic => basic(state, kit, &mut menus, w < 445.),
        _ => sections::content(state, kit, &mut menus),
    };
    let feedback = d.message.as_ref().map(|(ok, msg)| {
        row().key("editor-feedback").w_full().py(4.).px(8.).child(
            text(msg).w_full().wrap().font(kit.ty.ui).color(if *ok {
                accent()
            } else {
                kit.c.danger.fg
            }),
        )
    });
    let scroller = col()
        .key(format!("editor-body-{}", d.page.label()))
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
    let close = icon_button("关闭", &glyphs::CLOSE)
        .side(26.)
        .on_press(State::close_editor)
        .build(kit);
    let title = format!(
        "{}{}连接",
        if d.id.is_some() { "编辑" } else { "新建" },
        d.kind.as_str().to_ascii_uppercase()
    );
    let dialog = col()
        .key("connection-editor-overlay")
        .role("dialog")
        .label(title)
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
