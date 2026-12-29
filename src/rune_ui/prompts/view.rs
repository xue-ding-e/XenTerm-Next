use super::*;
use rune::ScrollSpec;
use rune_kit::glyphs;

pub(in crate::rune_ui) fn target(title: &str, endpoint: &str, kit: &Kit) -> El {
    let mut summary = row().w_full().gap(8.).items_center();
    if !title.is_empty() && title != endpoint {
        summary = summary
            .child(
                text(title)
                    .min_w(0.)
                    .shrink()
                    .truncate()
                    .max_w(144.)
                    .font(kit.ty.ui_medium)
                    .color(ink())
                    .help_when_truncated(title.to_owned()),
            )
            .child(el().w(HAIRLINE).h(12.).fill(kit.c.border_muted));
    }
    summary.child(
        text(endpoint)
            .min_w(0.)
            .grow(1.)
            .wrap_anywhere()
            .font(kit.ty.ui)
            .color(kit.c.text_muted)
            .selectable(true),
    )
}

pub(in crate::rune_ui) fn warning(message: &str, danger: bool, kit: &Kit) -> El {
    let color = Color::srgb(if danger { 0xff8984 } else { 0xe7bb67 });
    row()
        .w_full()
        .radius(5.)
        .border(HAIRLINE, color.alpha(0.4))
        .fill(color.alpha(0.07))
        .px(10.)
        .py(8.)
        .child(text(message).w_full().font(kit.ty.ui).color(color).wrap())
}

#[derive(Copy, Clone)]
enum Field {
    Username { has_secret: bool },
    Secret,
    Code { echo: bool },
}

fn input(id: Uuid, kind: Field, value: &TextEdit, kit: &Kit) -> El {
    let (key, title, hint, secure) = match kind {
        Field::Username { .. } => ("credential-user", "登录用户", "请输入用户名", false),
        Field::Secret => ("credential-secret", "登录密码", "仅用于本次连接", true),
        Field::Code { echo } => ("mfa-input", "验证信息", "请输入验证信息", !echo),
    };
    let mut field = TextInput::new(value)
        .plain()
        .width(None)
        .height(32.)
        .text_style(kit.ty.ui)
        .label(title)
        .placeholder(hint)
        .on_edit_opt(move |s: &mut State| match (kind, s.current_prompt(id)?) {
            (Field::Username { .. }, Body::Login { user, .. }) => Some(user),
            (Field::Secret, Body::Login { secret, .. }) => Some(secret),
            (Field::Code { .. }, Body::Challenge { answer, .. }) => Some(answer),
            _ => None,
        })
        .on_key_preview(move |s: &mut State, event, tx| {
            if event.key != Key::Enter {
                return false;
            }
            if matches!(kind, Field::Username { has_secret: true }) {
                tx.focus_in("credential-secret", "input", true);
            } else {
                s.answer_prompt(id, false);
            }
            true
        });
    if secure {
        field = field.secure();
    }
    login_field(title, field.build(kit).key(key), value.focused, kit)
}

pub(in crate::rune_ui) fn login_field(title: &str, field: El, focused: bool, kit: &Kit) -> El {
    row()
        .w_full()
        .items_center()
        .gap(8.)
        .child(text(title).font(kit.ty.ui).color(ink()).w(54.))
        .child(
            el().grow(1.)
                .min_w(0.)
                .child(field.radius(5.).fill(Color::srgb(0x292929)).border(
                    1.,
                    if focused {
                        accent()
                    } else {
                        Color::srgb(0x505050)
                    },
                )),
        )
}

pub(super) fn show(
    state: &State,
    prompt: &Prompt,
    kit: &Kit,
    (width, height): (f32, f32),
    layers: &mut Vec<El>,
) {
    let id = prompt.id;
    let name = state
        .groups
        .iter()
        .flat_map(|group| &group.sessions)
        .find(|item| item.id == prompt.tab)
        .map(|item| item.name.as_str())
        .unwrap_or_default();
    let mut content = col().w_full().gap(if height < 400. { 8. } else { 14. });
    let mut footer = row().key("prompt-actions").w_full().items_center().gap(6.);
    if state.prompts.len() > 1 && width > 490. {
        footer = footer.child(
            text(format!("另有 {} 项等待处理", state.prompts.len() - 1))
                .font(kit.ty.ui)
                .color(quiet())
                .min_w(0.)
                .shrink()
                .truncate(),
        );
    }
    footer = footer.child(el().grow(1.));
    let is_key = matches!(prompt.body, Body::HostKey { .. });
    footer = footer.child(
        Button::new(if is_key { "拒绝" } else { "取消" })
            .variant(ButtonVariant::Outline)
            .on_press(move |s: &mut State| s.dismiss_prompt(id))
            .build(kit)
            .size(if width < 400. && is_key { 50. } else { 60. }, 32.)
            .key("prompt-dismiss"),
    );
    let (key, title, confirm, w) = match &prompt.body {
        Body::HostKey {
            endpoint,
            algorithm,
            fingerprint,
            changed,
            verified,
            ..
        } => {
            content = content
                .child(target(name, endpoint, kit))
                .child(warning(
                    if *changed {
                        "主机密钥与上次记录不同。请通过可信渠道核对指纹，无法确认时请拒绝连接。"
                    } else {
                        "首次连接这台主机，请与管理员提供的指纹核对。"
                    },
                    *changed,
                    kit,
                ))
                .child(
                    col()
                        .w_full()
                        .gap(6.)
                        .child(
                            row()
                                .w_full()
                                .items_center()
                                .gap(8.)
                                .child(
                                    text(format!("主机指纹  ·  {algorithm}"))
                                        .font(kit.ty.ui_medium)
                                        .color(ink())
                                        .min_w(0.)
                                        .shrink()
                                        .wrap_anywhere(),
                                )
                                .child(el().grow(1.))
                                .child(
                                    icon_button("复制指纹", &glyphs::COPY)
                                        .on_press(move |s: &mut State, tx: &mut Tx| {
                                            if let Some(Body::HostKey { fingerprint, .. }) =
                                                s.current_prompt(id)
                                            {
                                                tx.copy(fingerprint.clone())
                                            }
                                        })
                                        .build(kit),
                                ),
                        )
                        .child(
                            col()
                                .w_full()
                                .radius(5.)
                                .fill(Color::srgb(0x161616))
                                .padding(10.)
                                .child(
                                    text(fingerprint)
                                        .key("host-fingerprint")
                                        .font(kit.ty.mono)
                                        .w_full()
                                        .selectable(true)
                                        .wrap_anywhere()
                                        .color(ink()),
                                ),
                        ),
                );
            if *changed {
                content = content.child(
                    Checkbox::new(*verified)
                        .label("我已核对并确认新的指纹")
                        .on_toggle(move |s: &mut State| {
                            if let Some(Body::HostKey { verified, .. }) = s.current_prompt(id) {
                                *verified = !*verified;
                            }
                        })
                        .build(kit)
                        .key("verify-change"),
                );
            } else {
                footer = footer.child(
                    Button::new(if width < 400. {
                        "仅本次"
                    } else {
                        "仅此一次"
                    })
                    .variant(ButtonVariant::Outline)
                    .on_press(move |s: &mut State| s.answer_prompt(id, true))
                    .build(kit)
                    .h(32.)
                    .key("trust-once"),
                );
            }
            (
                "host-key-overlay",
                if *changed {
                    "主机密钥已更改"
                } else {
                    "确认主机身份"
                },
                if *changed {
                    "替换记录"
                } else if width < 400. {
                    "记住"
                } else {
                    "接受并记住"
                },
                520.,
            )
        }
        Body::Login {
            host,
            need_user,
            need_secret,
            user,
            secret,
            ..
        } => {
            let endpoint = if *need_user {
                host.clone()
            } else {
                format!("{}@{host}", user.text)
            };
            content = content.child(target(name, &endpoint, kit));
            if *need_user {
                content = content.child(input(
                    id,
                    Field::Username {
                        has_secret: *need_secret,
                    },
                    user,
                    kit,
                ));
            }
            if *need_secret {
                content = content.child(input(id, Field::Secret, secret, kit));
            }
            ("credential-overlay", "SSH 登录", "连接", 456.)
        }
        Body::Challenge {
            host,
            message,
            echo,
            answer,
            ..
        } => {
            content = content
                .child(target(name, host, kit))
                .child(
                    text(message)
                        .w_full()
                        .wrap_anywhere()
                        .font(kit.ty.ui)
                        .color(ink()),
                )
                .child(input(id, Field::Code { echo: *echo }, answer, kit));
            ("mfa-overlay", "交互认证", "提交", 456.)
        }
        Body::Paste { preview, count, .. } => {
            let location = if name.is_empty() {
                "当前终端"
            } else {
                name
            };
            // Show complete text lines at rest. The preview has an independent
            // scroll area so the action band never covers the last visible line.
            let line_height = 18.;
            let pad = if height < 400. { 8. } else { 12. };
            let lines = ((height - 295. - pad * 2.) / line_height)
                .floor()
                .clamp(2., 13.);
            let stats = if *count > 4000 {
                format!("共 {count} 个字符，仅预览前 4000 个")
            } else {
                format!("共 {count} 个字符")
            };
            content = content
                .child(target(location, &stats, kit))
                .child(warning(
                    "粘贴的内容可能会立即执行，请先核对目标会话和命令。",
                    false,
                    kit,
                ))
                .child(
                    col()
                        .key("paste-preview")
                        .w_full()
                        .padding(pad)
                        .fill(Color::srgb(0x131417))
                        .radius(5.)
                        .child(
                            col()
                                .w_full()
                                .min_h(0.)
                                .max_h(lines * line_height)
                                .scroll(ScrollSpec {
                                    stick_bottom: false,
                                })
                                .child(
                                    text(preview)
                                        .w_full()
                                        .wrap_anywhere()
                                        .selectable(true)
                                        .font(kit.ty.mono.lh(line_height))
                                        .color(ink()),
                                ),
                        ),
                );
            ("paste-overlay", "确认粘贴", "粘贴", 584.)
        }
    };
    let replacing = matches!(prompt.body, Body::HostKey { changed: true, .. });
    let mut accept = action(confirm).disabled(!prompt.can_continue());
    if replacing {
        accept = accept.skin_with(|b| primary(b).fill(Color::srgb(0xb73537)));
    }
    footer = footer.child(
        accept
            .on_press(move |s: &mut State| s.answer_prompt(id, false))
            .build(kit)
            .key("prompt-accept")
            .min_w(60.)
            .h(32.),
    );
    Dialog::new(format!("question-{id}"), title)
        .content_key(key)
        .open(true)
        .width(w)
        .fit()
        .layer_margin(if height < 520. { TITLEBAR } else { 16. })
        .body_padded(true)
        .body_scrollable(true)
        .click_outside(false)
        .on_close(move |s: &mut State| s.dismiss_prompt(id))
        .child(content)
        .footer(footer)
        .build(kit, layers);
}
