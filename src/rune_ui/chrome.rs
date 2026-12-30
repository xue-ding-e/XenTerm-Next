//! Window chrome shared by the connection manager and live workspaces.
use super::manager::{trigger, Popup};
use super::theme::*;
use super::*;
use crate::i18n::{is_en, t};
use rune::{icon, Icon};
use rune_kit::{glyphs, IconButton, IconButtonVariant};

pub(super) fn frame() -> rune::Titlebar {
    // The X11 client-decorated window has no system buttons. Reuse our
    // compact 32 pt Windows controls and keep native macOS traffic lights.
    rune::Titlebar::new(TITLEBAR).controls(!cfg!(any(windows, target_os = "linux")))
}

#[cfg(any(windows, target_os = "linux"))]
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
            button(t("最小化", "Minimize"), &MINIMIZE)
                .on_press(|_: &mut State, tx: &mut Tx| tx.minimize())
                .build(kit)
                .key("minimize")
                .radius(0.),
        )
        .child(
            button(
                if maximized {
                    t("还原", "Restore")
                } else {
                    t("最大化", "Maximize")
                },
                if maximized { &RESTORE } else { &MAXIMIZE },
            )
            .on_press(|_: &mut State, tx: &mut Tx| tx.toggle_maximized())
            .build(kit)
            .key("maximize")
            .radius(0.),
        )
        .child(
            button(t("关闭窗口", "Close window"), &glyphs::CLOSE)
                .skin_with(|skin| skin.hover(Color::srgb(0xc42b1c)))
                .on_press(|_: &mut State, tx: &mut Tx| tx.close_window())
                .build(kit)
                .key("window-close")
                .radius(0.),
        )
}

const NAV_HEIGHT: f32 = 34.4;

fn navigation_icon(label: &'static str, glyph: &'static Icon) -> IconButton {
    IconButton::from_el_with(move |color| icon(glyph, 14.4).color(color))
        .label(label)
        .variant(IconButtonVariant::Ghost)
}

fn nav_hint(button: El, key: &'static str, label: &'static str) -> El {
    button
        .hover_delays(Duration::from_millis(320), Duration::ZERO)
        .on_hover_change(move |s: &mut State, inside, _| {
            if inside {
                s.nav_hint = Some((key, label));
            } else if s.nav_hint.is_some_and(|(anchor, _)| anchor == key) {
                s.nav_hint = None;
            }
        })
}

/// Unlike a text label this overlay does not affect the hit area, the
/// protocol strip or the draggable portion of the title bar.
pub(super) fn tooltip(state: &State, kit: &Kit, layers: &mut Vec<El>) {
    let Some((anchor, label)) = state.nav_hint else {
        return;
    };
    let color = Color::srgb(0x424242);
    let style = rune_kit::TooltipStyle::from_kit(kit, rune_kit::TooltipAppearance::Standard)
        .fill(color)
        .border(0., color)
        .ink(ink())
        .font(ui(12., 470.).lh(18.))
        .radius(6.)
        .padding(8., 7.)
        .shadows(vec![]);
    rune_kit::Tooltip::new("nav-tip")
        .anchor_key(anchor)
        .open(true)
        .gutter(11.2)
        .child(
            // A pinned plain element stacks its children at the origin.
            // Use a flex row so the pointer follows the centre in either locale.
            row().pin(Some(0.), Some(-7.2), Some(0.), None)
                .child(el().grow(1.))
                .child(icon(&icons::TOOLTIP_ARROW, 12.8).key("nav-tip-pointer").color(color))
                .child(el().grow(1.))
                .a11y_hidden(),
        )
        .label(label)
        .render_overlay(&style, layers);
}

fn page_button(
    kit: &Kit,
    label: &'static str,
    glyph: &'static Icon,
    active: bool,
    key: &'static str,
) -> El {
    let button = navigation_icon(label, glyph)
        .size_px(32., NAV_HEIGHT)
        .skin_with(move |s| {
            if active {
                s.fill(Color::BLACK)
                    .icon(accent())
                    .hover(Color::TRANSPARENT)
            } else {
                s.fill(Color::TRANSPARENT)
                    .icon(ink())
                    .hover(Color::srgb(0x454545))
                    .icon_hover(Color::WHITE)
            }
        })
        .build(kit)
        .corners([7.2, 7.2, 0., 0.]);
    nav_hint(button, key, label)
}

pub(super) fn titlebar(state: &State, kit: &Kit, cx: &mut Cx<State>) -> El {
    cx.titlebar_height(TITLEBAR);
    cx.caption_color(Color::srgb(0xe6e6e6));
    let insets = cx.chrome_insets();
    #[cfg(any(windows, target_os = "linux"))]
    let controls = (!cx.is_full_screen()).then(|| window_buttons(kit, cx.is_maximized()));
    #[cfg(not(any(windows, target_os = "linux")))]
    let controls: Option<El> = None;
    let reserved = if controls.is_some() {
        96.
    } else {
        insets.trailing
    };
    let on_manager = state.workspace == Workspace::Manager;
    let terminal = page_button(
        kit,
        t("控制台", "Console"),
        &icons::NAV_CONSOLE,
        !on_manager && state.open_tabs.is_empty(),
        if state.open_tabs.is_empty() {
            "menu-terminals-trigger"
        } else {
            "show-terminal"
        },
    );
    let terminal = if state.open_tabs.is_empty() {
        trigger(state, kit, Popup::Terminals, terminal)
    } else {
        terminal
            .key("show-terminal")
            .on_press(|s: &mut State, tx: &mut Tx| {
                s.show_terminal();
                tx.instant();
                tx.focus("terminal-surface", false);
            })
    };
    let mut left = row()
        .h(NAV_HEIGHT)
        .gap(8.)
        .child(
            page_button(
                kit,
                t("连接中心", "Connections"),
                &icons::NAV_LINK,
                on_manager,
                "show-manager",
            )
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
                page_button(
                    kit,
                    t("快捷命令", "Quick commands"),
                    &icons::NAV_COMMANDS,
                    false,
                    "menu-commands-trigger",
                ),
            ))
            .child(trigger(
                state,
                kit,
                Popup::Tools,
                page_button(
                    kit,
                    t("工具", "Tools"),
                    &icons::WRENCH,
                    false,
                    "menu-tools-trigger",
                ),
            ));
    }
    let drop = navigation_icon(t("会话列表", "Sessions"), &icons::NAV_SESSIONS)
        .size_px(30.4, 30.4)
        .skin_with(|s| {
            s.fill(Color::srgb(0x4a4a4a))
                .hover(Color::srgb(0x595959))
                .icon(ink())
        })
        .build(kit)
        .corners([5.6, 5.6, 0., 0.]);
    let drop = nav_hint(drop, "menu-tabs-trigger", t("会话列表", "Sessions"));
    let mut right = row().gap(8.).items_center().child(
        icon_button(
            t("全局搜索  Ctrl+Shift+F", "Global search  Ctrl+Shift+F"),
            &glyphs::SEARCH,
        )
        .side(27.)
        .on_press(State::open_search)
        .build(kit)
        .key("global-search"),
    );
    let show_profile = cx.window_width() >= RUNE_MIN_WINDOW_SIZE.0;
    if show_profile {
        // Expose the actual local automation status in the badge slot.
        let enabled = state.store.borrow().mcp_enabled();
        let badge = Button::new("MCP")
            .variant(ButtonVariant::Ghost)
            .help(if enabled {
                t("MCP 已启用", "MCP enabled")
            } else {
                t("MCP 已关闭", "MCP disabled")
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
                .label(t("本地配置", "Local profile"))
                .help(t("本地配置", "Local profile"))
                .variant(IconButtonVariant::Ghost)
                .side(28.)
                .build(kit),
            ));
    }
    right = right.child(trigger(
        state,
        kit,
        Popup::Settings,
        icon_button(t("设置", "Settings"), &icons::PREFERENCES)
            .side(28.)
            .build(kit),
    ));
    let available = cx.window_width()
        - reserved
        - insets.leading
        - if show_profile {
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
            .key("chrome-tabs")
            .h_full()
            .pl(6.)
            .child(el().grow(1.))
            .child(tab_strip(state, &chrome_kit, width))
    });
    row()
        .key("window-toolbar")
        .instant_changes()
        .w_full()
        .h(TITLEBAR)
        .fill(chrome())
        .window_drag()
        .pl(insets.leading + 10.4)
        .pr(insets.trailing)
        .child(
            col()
                .key("chrome-nav")
                .h_full()
                .child(el().grow(1.))
                .child(left),
        )
        .children(tabs)
        .child(
            col()
                .key("chrome-session-list")
                .h_full()
                .pl(4.)
                .pb(2.4)
                .child(el().grow(1.))
                .child(trigger(state, kit, Popup::Tabs, drop)),
        )
        .child(el().grow(1.))
        .child(
            col()
                .key("chrome-actions")
                .h_full()
                .center()
                .pr(2.)
                .child(right),
        )
        .children(controls)
}

const UNDERLINE_WIDTH: f32 = 30.4;
const UNDERLINE_HEIGHT: f32 = 1.6;

fn protocol_width(page: ProtocolPage, english: bool) -> f32 {
    match page {
        ProtocolPage::Telnet => 60.,
        ProtocolPage::Forward if english => 60.,
        _ => 51.2,
    }
}

pub(super) fn protocols(state: &State, kit: &Kit, width: f32) -> El {
    let english = is_en();
    let tabs = state.visible_protocols().map(|page| {
        let tab_width = protocol_width(page, english);
        // Keep the original automation key even if the shared label is translated.
        let (key, label) = match page {
            ProtocolPage::Forward => ("隧道", t("隧道", "Tunnels")),
            _ => (page.label(), page.label()),
        };
        let active = state.protocol_page == page;
        let color = if active {
            accent()
        } else {
            Color::srgb(0xe0e0e0)
        };
        let button = Button::new(label)
            .label_with(move |_, ink| {
                text(label)
                    .font(ui(12., if active { 470. } else { 400. }).lh(18.))
                    .color(ink)
            })
            .variant(ButtonVariant::Ghost)
            .skin_with(move |s| s.ink(color).hover(Color::WHITE.alpha(0.045)))
            .on_press(move |s: &mut State| s.set_protocol(page))
            .build(kit)
            .key(format!("protocol-{key}"))
            .size(tab_width, PROTOCOL)
            .px(0.)
            .pt(4.8)
            .radius(0.);
        if active {
            button.child(
                el().key("active-underline")
                    .absolute(
                        (tab_width - UNDERLINE_WIDTH) * 0.5,
                        PROTOCOL - UNDERLINE_HEIGHT,
                    )
                    .size(UNDERLINE_WIDTH, UNDERLINE_HEIGHT)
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
        .gap(5.6)
        .pr(16.)
        .fill(Color::BLACK)
        .items_center()
        .child(rule().fill(Color::srgb(0x363636)))
        .children(tabs)
        .child(
            compact_icon(t("管理协议", "Manage protocols"), &icons::SETTINGS, 13.6)
                .size_px(44., 40.)
                .skin_with(|s| s.icon(Color::srgb(0xbdbdbd)).icon_hover(Color::WHITE))
                .on_press(State::open_protocols)
                .build(kit)
                .key("manage-protocols")
                .pt(4.8),
        )
        .child(el().grow(1.));
    if width >= 570. {
        let import = tool(t("导入", "Import"), &icons::IMPORT)
            .help(t("导入连接配置", "Import connections"))
            .on_press(|s: &mut State| s.import_connections())
            .build(kit)
            .w(if english { 80. } else { 62. })
            .key("import-connections");
        let export = tool(t("导出连接配置", "Export"), &icons::EXPORT)
            .help(t("导出连接配置", "Export connection settings"))
            .on_press(|s: &mut State| s.manager.confirm_export = true)
            .build(kit)
            .w(if english { 80. } else { 108. })
            .key("export-connections");
        bar = bar.child(
            row()
                .items_center()
                .gap(8.)
                .pt(4.8)
                .child(import)
                .child(export),
        );
    }
    bar
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_chrome_at_125_percent() {
        let px = |points: f32| (points * 1.25).round() as i32;
        assert_eq!(px(TITLEBAR), 54);
        assert_eq!(px(TITLEBAR - NAV_HEIGHT), 11);
        assert_eq!(px(PROTOCOL), 60);
        let left = (protocol_width(ProtocolPage::Ssh, false) - UNDERLINE_WIDTH) * 0.5;
        assert_eq!(px(left), 13);
        assert_eq!(px(TITLEBAR + PROTOCOL - UNDERLINE_HEIGHT), 112);
        assert_eq!((px(UNDERLINE_WIDTH), px(UNDERLINE_HEIGHT)), (38, 2));
    }

    #[test]
    fn only_tunnels_need_extra_space_in_english() {
        use ProtocolPage::*;
        for page in [Ssh, Rdp, Telnet, Vnc] {
            assert_eq!(protocol_width(page, false), protocol_width(page, true));
        }
        assert!(protocol_width(Forward, true) > protocol_width(Forward, false));
    }
}
