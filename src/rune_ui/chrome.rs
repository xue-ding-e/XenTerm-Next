//! Window chrome shared by the connection manager and live workspaces.
use super::manager::{trigger, Popup};
use super::theme::*;
use super::*;
use rune::{icon, Icon};
use rune_kit::{glyphs, IconButton, IconButtonVariant};

pub(super) fn frame() -> rune::Titlebar {
    // Windows' standard 46 pt caption cells crowd the application actions.
    // Keep the native draggable frame, and draw the compact 32 pt controls.
    rune::Titlebar::new(TITLEBAR).controls(!cfg!(windows))
}

#[cfg(windows)]
fn window_buttons(kit: &Kit, maximized: bool) -> El {
    static RESTORE: Icon = Icon {
        name: "caption-restore",
        view: 16.,
        body: r#"<path d="M5.5 5.5V2.5H14V11H11M2 5.5H10.5V14H2Z" fill="none" stroke="currentColor"/>"#,
    };
    static MAXIMIZE: Icon = Icon {
        name: "caption-max",
        view: 16.,
        body: r#"<path d="M2.5 2.5H13.5V13.5H2.5Z" fill="none" stroke="currentColor"/>"#,
    };
    static MINIMIZE: Icon = Icon {
        name: "caption-min",
        view: 16.,
        body: r#"<path d="M2.5 8H13.5" stroke="currentColor"/>"#,
    };
    let button = |label: &str, glyph: &'static Icon| {
        IconButton::from_el(icon(glyph, 14.).color(ink()))
            .variant(IconButtonVariant::Ghost)
            .size_px(32., TITLEBAR)
            .label(label)
            .help(label)
    };
    row()
        .key("window-buttons")
        .h_full()
        .child(
            button("最小化", &MINIMIZE)
                .on_press(|_: &mut State, tx: &mut Tx| tx.minimize())
                .build(kit)
                .key("minimize")
                .radius(0.),
        )
        .child(
            button(
                if maximized { "还原" } else { "最大化" },
                if maximized { &RESTORE } else { &MAXIMIZE },
            )
            .on_press(|_: &mut State, tx: &mut Tx| tx.toggle_maximized())
            .build(kit)
            .key("maximize")
            .radius(0.),
        )
        .child(
            button("关闭窗口", &glyphs::CLOSE)
                .skin_with(|skin| skin.hover(Color::srgb(0xc42b1c)))
                .on_press(|_: &mut State, tx: &mut Tx| tx.close_window())
                .build(kit)
                .key("window-close")
                .radius(0.),
        )
}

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
    #[cfg(windows)]
    let controls = (!cx.is_full_screen()).then(|| window_buttons(kit, cx.is_maximized()));
    #[cfg(not(windows))]
    let controls: Option<El> = None;
    let reserved = if controls.is_some() {
        96.
    } else {
        insets.trailing
    };
    let on_manager = state.workspace == Workspace::Manager;
    let terminal = page_button(
        kit,
        "终端",
        &icons::TERMINAL,
        !on_manager && state.open_tabs.is_empty(),
    );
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
        icon_button("设置", &icons::PREFERENCES)
            .side(28.)
            .build(kit),
    ));
    let available = cx.window_width()
        - reserved
        - insets.leading
        - if cx.window_width() >= 740. {
            390.
        } else if cx.window_width() >= 570. {
            295.
        } else {
            210.
        };
    let tabs = (!state.open_tabs.is_empty() && available > 96.).then(|| {
        let mut chrome_kit = kit.clone();
        chrome_kit.c.pressed = Color::srgb(0x141414);
        let width = available.min(state.open_tabs.len() as f32 * 200.);
        col()
            .h_full()
            .pl(6.)
            .child(el().grow(1.))
            .child(tab_strip(state, &chrome_kit, width))
    });
    row()
        .key("window-toolbar")
        .w_full()
        .h(TITLEBAR)
        .fill(chrome())
        .window_drag()
        .pl(insets.leading + 8.)
        .pr(insets.trailing)
        .child(col().h_full().child(el().grow(1.)).child(left))
        .children(tabs)
        .child(col().h_full().pl(4.).child(el().grow(1.)).child(trigger(
            state,
            kit,
            Popup::Tabs,
            drop,
        )))
        .child(el().grow(1.))
        .child(col().h_full().center().pr(2.).child(right))
        .children(controls)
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
            .label_with(move |_, ink| {
                text(page.label())
                    .font(ui(12., if active { 470. } else { 400. }).lh(18.))
                    .color(ink)
            })
            .variant(ButtonVariant::Ghost)
            .skin_with(move |s| s.ink(color).hover(Color::WHITE.alpha(0.045)))
            .on_press(move |s: &mut State| s.set_protocol(page))
            .build(kit)
            .key(format!("protocol-{}", page.label()))
            .size(tab_width, PROTOCOL)
            .px(0.)
            .pt(4.8)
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
            compact_icon("列表设置", &icons::SETTINGS, 13.)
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
