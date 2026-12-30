//! SSH uses one scroll viewport. Keep section keys stable across locale and draft changes.
use super::*;
use rune_kit::ScrollBar;

const GAP: f32 = 14.;
const BORDER: u32 = 0x303030;

pub(super) fn anchor(page: Section) -> String {
    format!("ssh-section-{}", page.id())
}

pub(super) fn label(page: Section) -> &'static str {
    match page {
        Section::Basic => t("基本信息", "General"),
        Section::Transport => t("连接设置", "Connection"),
        Section::Advanced => t("端口转发", "Forwarding"),
        _ => page.label(),
    }
}

pub(super) fn card() -> El {
    col()
        .w_full()
        .px(16.)
        .fill(Color::srgb(0x0f0f0f))
        .border(1., Color::srgb(BORDER))
        .radius(8.)
}

pub(super) fn field(title: &str, required: bool, help: &str, control: El) -> El {
    row()
        .w_full()
        .items_center()
        .min_h(58.)
        .py(8.)
        .gap(12.)
        .child(
            col()
                .grow(1.)
                .min_w(0.)
                .gap(2.)
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .children(
                            required.then(|| {
                                text("* ").font(ui(12., 400.)).color(Color::srgb(0xeb5b59))
                            }),
                        )
                        .child(
                            text(title)
                                .min_w(0.)
                                .shrink()
                                .wrap()
                                .font(ui(12.5, 600.).lh(18.))
                                .color(ink()),
                        ),
                )
                .children((!help.is_empty()).then(|| {
                    text(help)
                        .w_full()
                        .wrap()
                        .font(ui(11., 400.).lh(15.))
                        .color(Color::srgb(0xa6a6a6))
                })),
        )
        .child(col().w(248.).min_w(0.).child(control))
        .child(rule().fill(Color::srgb(BORDER)))
}

fn navigation(state: &State, kit: &Kit) -> El {
    col()
        .key("editor-navigation")
        .pt(5.)
        .w(134.)
        .h_full()
        .children(state.editor.pages().iter().copied().map(|page| {
            let active = state.editor.page == page;
            let button = Button::new(label(page))
                .icon(page.glyph())
                .pressed(active)
                .variant(ButtonVariant::Ghost)
                .skin_with(move |s| s.ink(if active { ink() } else { Color::srgb(0xcdcdcd) }))
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    s.editor.choice = None;
                    s.editor.page = page;
                    tx.scroll_key_to(anchor(page), 0.);
                })
                .build(kit)
                .key(format!("editor-{}", page.id()))
                .pl(12.)
                .gap(10.)
                .pr(4.)
                .justify_start()
                .w_full()
                .h(40.)
                .radius(6.);
            if active {
                button.fill(Color::srgb(0x1f1f1f))
            } else {
                button
            }
        }))
}

fn scroller(state: &State, kit: &Kit, menus: &mut Vec<El>, compact: bool) -> El {
    let d = &state.editor;
    let initial_page = d.page;
    let mut list = col().w_full().pr(if compact { 10. } else { 17. });
    for &page in d.pages() {
        let content = match page {
            Section::Basic => form::basic(state, kit, menus, false),
            Section::Transport | Section::Other | Section::Proxy => {
                card().child(sections::content(state, kit, menus, page))
            }
            _ => card()
                .py(12.)
                .child(sections::content(state, kit, menus, page)),
        };
        // Include the gap in the preceding section so there is always a single
        // owner of the viewport's top edge, including during reverse scrolling.
        let mut section = col().key(anchor(page)).w_full().child(content);
        if page == Section::Advanced {
            // Even an empty final card must be able to land at the top.
            section = section.min_h(d.ssh_viewport.map_or(0., |r| r[3]));
        } else {
            section = section.pb(GAP);
        }
        list = list.child(section.on_layout_tx(move |s: &mut State, rect, tx| {
            if let Some(view) = s.editor.ssh_viewport {
                let at = view[1] + 1.;
                if rect[1] <= at && at < rect[1] + rect[3] && s.editor.page != page {
                    s.editor.page = page;
                    return;
                }
            }
            tx.live_only();
        }));
    }
    col()
        .key("editor-body-基本信息")
        .min_w(0.)
        .min_h(0.)
        .grow(1.)
        .h_full()
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .on_layout_tx(move |s: &mut State, rect, tx| {
            if s.editor.ssh_viewport.replace(rect).is_none() {
                tx.scroll_key_to(anchor(initial_page), 0.);
            }
        })
        .child(list)
        .scroll_bar_styled(scroll_style(kit))
}

pub(super) fn overlay(state: &State, kit: &Kit, (width, height): (f32, f32), layers: &mut Vec<El>) {
    let w = (width - 16.).clamp(1., 820.);
    let h = (height - 16.).clamp(1., 657.);
    let compact = w < 640. || h < 420. || (state.editor.message.is_some() && h < 480.);
    let mut menus = Vec::new();
    let panels = if compact {
        col()
            .gap(8.)
            .child(form::picker(state, kit, &mut menus, true))
            .child(
                col()
                    .w_full()
                    .grow(1.)
                    .min_h(0.)
                    .child(scroller(state, kit, &mut menus, true)),
            )
    } else {
        row()
            .gap(26.)
            .child(navigation(state, kit))
            .child(scroller(state, kit, &mut menus, false))
    };
    let title = if state.editor.id.is_some() {
        t("编辑 SSH 连接", "Edit SSH connection")
    } else {
        t("新建 SSH 连接", "New SSH connection")
    };
    let close = icon_button(t("关闭", "Close"), &glyphs::CLOSE)
        .side(28.)
        .on_press(State::close_editor)
        .build(kit)
        .key("editor-close");
    let dialog = col()
        .key("connection-editor-overlay")
        .role("dialog")
        .label(title)
        .modal(true, State::close_editor)
        .size(w, h)
        .radius(10.)
        .fill(Color::srgb(0x242424))
        .child(
            row()
                .w_full()
                .key("editor-title")
                .h(44.)
                .center()
                .fill(Color::srgb(0x0c0c0c))
                .child(text(title).font(ui(14., 700.)).color(ink()))
                .child(el().pin(None, Some(8.), Some(10.), None).child(close)),
        )
        .child(
            panels
                .w_full()
                .px(16.)
                .pt(17.)
                .pb(13.)
                .grow(1.)
                .min_h(0.)
                .disabled(state.editor.probe.is_some()),
        )
        .children(form::feedback(state, kit))
        .child(form::footer(state, kit, compact));
    layers.push(
        el().key("connection-scrim")
            .pin(Some(0.), Some(0.), Some(0.), Some(0.))
            .fill(Color::BLACK.alpha(0.56))
            .center()
            .child(dialog),
    );
    layers.extend(menus);
    if let Some(prompt) = test_login::prompt(state, kit) {
        layers.push(prompt);
    }
}
