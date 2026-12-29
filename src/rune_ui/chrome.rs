//! Window chrome shared by the connection manager and live workspaces.
use super::manager::{trigger, Popup};
use super::theme::*;
use super::*;
use rune::{icon, Icon};
use rune_kit::{glyphs, IconButton, IconButtonVariant};

fn page_button(kit: &Kit, label: &str, glyph: &'static Icon, active: bool) -> El {
    let color = if active {
        accent()
    } else {
        Color::srgb(0xe0e0e0)
    };
    let bg = if active {
        Color::BLACK
    } else {
        Color::TRANSPARENT
    };
    icon_button(label, glyph)
        .size_px(32., 34.)
        .skin_with(move |s| s.fill(bg).icon(color))
        .build(kit)
        .corners([7., 7., 0., 0.])
}

pub(super) fn titlebar(state: &State, kit: &Kit, cx: &mut Cx<State>) -> El {
    cx.titlebar_height(TITLEBAR);
    cx.caption_color(Color::srgb(0xe6e6e6));
    let insets = cx.chrome_insets();
    let on_manager = state.workspace == Workspace::Manager;
    let terminal = page_button(kit, "终端", &icons::TERMINAL, !on_manager);
    let terminal = if state.open_tabs.is_empty() {
        trigger(state, kit, Popup::Terminals, terminal)
    } else {
        terminal.key("show-terminal").on_press(State::show_terminal)
    };
    let mut left = row()
        .h(34.)
        .gap(8.)
        .child(
            page_button(kit, "连接中心", &icons::LINK, on_manager)
                .key("show-manager")
                .on_press(State::show_manager),
        )
        .child(terminal);
    if cx.window_width() >= 570. {
        left = left
            .child(trigger(
                state,
                kit,
                Popup::Commands,
                page_button(kit, "快捷命令", &icons::BOOK, false),
            ))
            .child(trigger(
                state,
                kit,
                Popup::Tools,
                page_button(kit, "工具", &icons::WRENCH, false),
            ));
    }
    let drop = icon_button("会话列表", &glyphs::CHEVRON_DOWN)
        .size_px(30., 32.)
        .skin_with(|s| s.fill(Color::srgb(0x4a4a4a)))
        .build(kit)
        .corners([5., 5., 0., 0.]);
    let mut right = row().gap(8.).items_center().child(
        icon_button("搜索连接", &glyphs::SEARCH)
            .side(27.)
            .on_press(manager::focus_search)
            .build(kit)
            .key("global-search"),
    );
    if cx.window_width() >= 740. {
        // Expose the actual local automation status in the badge slot.
        let enabled = state.store.borrow().mcp_enabled();
        let badge = Button::new("MCP")
            .variant(ButtonVariant::Ghost)
            .help(if enabled {
                "MCP 已启用"
            } else {
                "MCP 已关闭"
            })
            .leading(icon(&icons::TERMINAL, 12.).color(if enabled {
                accent()
            } else {
                Color::srgb(0xe2b367)
            }))
            .label_with(|_, _| {
                text("MCP")
                    .font(rune::TextStyle::new(10., 700.).lh(13.))
                    .color(ink())
            })
            .build(kit)
            .size(48., 16.)
            .gap(4.)
            .px(3.)
            .radius(5.)
            .fill(Color::srgb(0x080808));
        right = right
            .child(trigger(state, kit, Popup::Automation, badge))
            .child(trigger(
                state,
                kit,
                Popup::Profile,
                IconButton::from_el(
                    el().size(20., 20.)
                        .radius(10.)
                        .fill(Color::srgb(0xa4bcd6))
                        .center()
                        .child(icon(&icons::USER, 15.).color(Color::srgb(0x384e68))),
                )
                .label("本地配置")
                .help("本地配置")
                .variant(IconButtonVariant::Ghost)
                .side(28.)
                .build(kit),
            ));
    }
    right = right.child(trigger(
        state,
        kit,
        Popup::Settings,
        icon_button("设置", &icons::SETTINGS).side(28.).build(kit),
    ));
    row()
        .key("window-toolbar")
        .w_full()
        .h(TITLEBAR)
        .fill(chrome())
        .window_drag()
        .pl(insets.leading + 8.)
        .pr(insets.trailing + 6.)
        .child(col().h_full().child(el().grow(1.)).child(left))
        .child(col().h_full().pl(4.).child(el().grow(1.)).child(trigger(
            state,
            kit,
            Popup::Tabs,
            drop,
        )))
        .child(el().grow(1.))
        .child(col().h_full().center().child(right))
}

pub(super) fn protocols(state: &State, kit: &Kit, width: f32) -> El {
    let pages = [
        (ProtocolPage::Ssh, 50.),
        (ProtocolPage::Rdp, 50.),
        (ProtocolPage::Telnet, 60.),
        (ProtocolPage::Forward, 50.),
        (ProtocolPage::Vnc, 50.),
    ];
    let tabs = pages.into_iter().map(|(page, tab_width)| {
        let active = state.protocol_page == page;
        let color = if active {
            accent()
        } else {
            Color::srgb(0xcacaca)
        };
        let bar_width = if page == ProtocolPage::Telnet {
            40.
        } else {
            30.
        };
        let button = Button::new(page.label())
            .variant(ButtonVariant::Ghost)
            .skin_with(move |s| s.ink(color).hover(Color::WHITE.alpha(0.045)))
            .on_press(move |s: &mut State| s.set_protocol(page))
            .build(kit)
            .key(format!("protocol-{}", page.label()))
            .size(tab_width, PROTOCOL)
            .px(0.)
            .pt(6.4)
            .radius(0.);
        if active {
            button.child(
                el().key("active-underline")
                    .absolute((tab_width - bar_width) * 0.5, PROTOCOL - 1.6)
                    .w(bar_width)
                    .h(1.6)
                    .fill(accent())
                    .a11y_hidden(),
            )
        } else {
            button
        }
    });
    let mut bar = row()
        .key("protocol-bar")
        .w_full()
        .h(PROTOCOL)
        .gap(6.)
        .pr(16.)
        .fill(Color::BLACK)
        .items_center()
        .child(rule())
        .children(tabs)
        .child(trigger(
            state,
            kit,
            Popup::Protocol,
            icon_button("列表设置", &icons::SETTINGS)
                .size_px(44., 40.)
                .skin_with(|s| s.icon(quiet()))
                .build(kit)
                .pt(4.),
        ))
        .child(el().grow(1.));
    if width >= 570. {
        let import = tool("导入", &icons::IMPORT)
            .on_press(|s: &mut State| s.import_connections())
            .build(kit)
            .w(62.)
            .key("import-connections");
        let export = tool("导出连接配置", &icons::EXPORT)
            .on_press(|s: &mut State| s.manager.confirm_export = true)
            .build(kit)
            .w(108.)
            .key("export-connections");
        bar = bar.child(
            row()
                .items_center()
                .gap(8.)
                .pt(5.6)
                .child(import)
                .child(export),
        );
    }
    bar
}
