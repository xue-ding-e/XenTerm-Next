use super::*;
use crate::i18n::{is_en, t};
use rune::ScrollSpec;
use rune_kit::glyphs;

// Return to the terminal only after the last blocking question. Leaving a
// fading scrim over the live PTY dims the caret as the next input arrives.
fn resume_input(s: &State, tx: &mut Tx) {
    if s.prompts.is_empty() {
        tx.instant();
        if s.workspace == Workspace::Terminal {
            tx.focus("terminal-surface", false);
        }
    }
}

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
        Field::Username { .. } => (
            "credential-user",
            t("登录用户", "Username"),
            t("请输入用户名", "Enter username"),
            false,
        ),
        Field::Secret => (
            "credential-secret",
            t("登录密码", "Password"),
            t("仅用于本次连接", "For this connection only"),
            true,
        ),
        Field::Code { echo } => (
            "mfa-input",
            t("验证信息", "Response"),
            t("请输入验证信息", "Enter your response"),
            !echo,
        ),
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
                resume_input(s, tx);
            }
            true
        });
    if secure {
        field = field.secure();
    }
    login_field(title, field.build(kit).key(key), value.focused, kit)
}

pub(in crate::rune_ui) fn login_field(title: &str, field: El, focused: bool, kit: &Kit) -> El {
    let label = text(title).font(kit.ty.ui).color(ink());
    row()
        .w_full()
        .items_center()
        .gap(8.)
        .child(if is_en() {
            label.w(80.).single_line()
        } else {
            label.w(54.)
        })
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
    let english = is_en();
    let margin = if height < 520. { TITLEBAR } else { 16. };
    let compact = if english {
        width - 2. * margin < 420.
    } else {
        width < 400.
    };
    let mut content = col().w_full().gap(if height < 400. { 8. } else { 14. });
    let mut footer = row().key("prompt-actions").w_full().items_center().gap(6.);
    if state.prompts.len() > 1 && width > 490. {
        footer = footer.child(
            text(if english {
                format!("{} pending", state.prompts.len() - 1)
            } else {
                format!("另有 {} 项等待处理", state.prompts.len() - 1)
            })
            .font(kit.ty.ui)
            .color(quiet())
            .min_w(0.)
            .shrink()
            .truncate(),
        );
    }
    footer = footer.child(el().grow(1.));
    let is_key = matches!(prompt.body, Body::HostKey { .. });
    let dismiss_width = match (english, compact && is_key) {
        (true, true) => 68.,
        (true, false) => 88.,
        (false, true) => 50.,
        (false, false) => 60.,
    };
    footer = footer.child(
        Button::new(if is_key {
            t("拒绝", "Reject")
        } else {
            t("取消", "Cancel")
        })
        .variant(ButtonVariant::Outline)
        .on_press(move |s: &mut State, tx: &mut Tx| {
            s.dismiss_prompt(id);
            resume_input(s, tx);
        })
        .build(kit)
        .size(dismiss_width, 32.)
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
                        t(
                            "主机密钥与上次记录不同。请通过可信渠道核对指纹，无法确认时请拒绝连接。",
                            "The host key has changed. Verify the fingerprint through a trusted channel. If you cannot verify it, reject the connection.",
                        )
                    } else {
                        t(
                            "首次连接这台主机，请与管理员提供的指纹核对。",
                            "This is your first connection to this host. Check the fingerprint against the one provided by your administrator.",
                        )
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
                                    text(format!("{}  ·  {algorithm}", t("主机指纹", "Host fingerprint")))
                                        .font(kit.ty.ui_medium)
                                        .color(ink())
                                        .min_w(0.)
                                        .shrink()
                                        .wrap_anywhere(),
                                )
                                .child(el().grow(1.))
                                .child(
                                    icon_button(t("复制指纹", "Copy fingerprint"), &glyphs::COPY)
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
                        .label(t(
                            "我已核对并确认新的指纹",
                            "I verified the new fingerprint",
                        ))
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
                    Button::new(if compact {
                        t("仅本次", "Once")
                    } else {
                        t("仅此一次", "Trust once")
                    })
                    .variant(ButtonVariant::Outline)
                    .on_press(move |s: &mut State, tx: &mut Tx| {
                        s.answer_prompt(id, true);
                        resume_input(s, tx);
                    })
                    .build(kit)
                    .h(32.)
                    .key("trust-once"),
                );
            }
            (
                "host-key-overlay",
                if *changed {
                    t("主机密钥已更改", "Host key changed")
                } else {
                    t("确认主机身份", "Verify host identity")
                },
                if *changed {
                    t("替换记录", "Replace key")
                } else if compact {
                    t("记住", "Save")
                } else {
                    t("接受并记住", "Trust and save")
                },
                520.,
            )
        }
        Body::Login {
            owner,
            host,
            need_user,
            need_secret,
            user,
            secret,
            ..
        } => {
            // A single desktop tab may request an SSH hop credential first,
            // then a distinct VNC secret. Label the actual credential owner.
            let jump = owner != &prompt.tab;
            let vnc = !jump
                && state
                    .store
                    .borrow()
                    .get(&prompt.tab)
                    .is_some_and(|s| s.kind == SessionKind::Vnc);
            let endpoint = if state.manager.hide_addresses {
                "••••••••".to_owned()
            } else if vnc || *need_user {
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
            (
                "credential-overlay",
                if vnc {
                    t("VNC 登录", "VNC sign-in")
                } else if jump {
                    t("SSH 跳板登录", "SSH jump host sign-in")
                } else {
                    t("SSH 登录", "SSH sign-in")
                },
                t("连接", "Connect"),
                456.,
            )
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
            (
                "mfa-overlay",
                t("交互认证", "Interactive authentication"),
                t("提交", "Submit"),
                456.,
            )
        }
        Body::Paste { preview, count, .. } => {
            let location = if name.is_empty() {
                t("当前终端", "Current terminal")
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
            let stats = paste_stats(*count, english);
            content = content
                .child(target(location, &stats, kit))
                .child(warning(
                    t(
                        "粘贴的内容可能会立即执行，请先核对目标会话和命令。",
                        "Pasted commands may run immediately. Check the session and commands first.",
                    ),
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
            (
                "paste-overlay",
                t("确认粘贴", "Confirm paste"),
                t("粘贴", "Paste"),
                584.,
            )
        }
    };
    let replacing = matches!(prompt.body, Body::HostKey { changed: true, .. });
    let mut accept = action(confirm).disabled(!prompt.can_continue());
    if replacing {
        accept = accept.skin_with(|b| primary(b).fill(Color::srgb(0xb73537)));
    }
    footer = footer.child(
        accept
            .on_press(move |s: &mut State, tx: &mut Tx| {
                s.answer_prompt(id, false);
                resume_input(s, tx);
            })
            .build(kit)
            .key("prompt-accept")
            .min_w(if english && !is_key { 88. } else { 60. })
            .h(32.),
    );
    Dialog::new(format!("question-{id}"), title)
        .content_key(key)
        .open(true)
        .width(w)
        .fit()
        .layer_margin(margin)
        .body_padded(true)
        .body_scrollable(true)
        .click_outside(false)
        .on_close_tx(move |s: &mut State, tx: &mut Tx| {
            s.dismiss_prompt(id);
            resume_input(s, tx);
        })
        .child(content)
        .footer(footer)
        .build(kit, layers);
}

fn paste_stats(count: usize, english: bool) -> String {
    match (english, count) {
        (true, 1) => "1 character".into(),
        (true, 4001..) => format!("{count} characters, showing the first 4000"),
        (true, _) => format!("{count} characters"),
        (false, 4001..) => format!("共 {count} 个字符，仅预览前 4000 个"),
        (false, _) => format!("共 {count} 个字符"),
    }
}

#[cfg(test)]
mod tests {
    use super::paste_stats;

    #[test]
    fn paste_summary_marks_only_truncated_previews() {
        assert_eq!(paste_stats(1, true), "1 character");
        assert_eq!(paste_stats(4000, true), "4000 characters");
        assert_eq!(
            paste_stats(4001, true),
            "4001 characters, showing the first 4000"
        );
        assert_eq!(paste_stats(4000, false), "共 4000 个字符");
        assert_eq!(paste_stats(4001, false), "共 4001 个字符，仅预览前 4000 个");
    }
}
