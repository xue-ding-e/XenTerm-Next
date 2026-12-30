//! Measurements use logical points. At 125% a 24 pt tool occupies 30 pixels,
//! a 32 pt connection action 40 pixels and a 52 pt row 65 pixels.
use rune::{el, Color, El, Icon, TextStyle};
use rune_kit::{
    Button, ButtonMetrics, ButtonSkin, ButtonVariant, BySize, ControlSize, FieldMetrics,
    FocusRingMetrics, IconButton, IconButtonVariant, Kit,
};

pub(super) const TITLEBAR: f32 = 43.2;
pub(super) const PROTOCOL: f32 = 48.;
pub(super) const TOOLBAR: f32 = 46.4;
pub(super) const SIDEBAR: f32 = 339.2;
pub(super) const TOOL: f32 = 24.;
pub(super) const TREE_ROW: f32 = 28.;
pub(super) const HEADER: f32 = 45.6;
pub(super) const ROW: f32 = 52.;
pub(super) const ACTION_WIDTH: f32 = 49.6;
pub(super) const ACTION_HEIGHT: f32 = 32.;
pub(super) const HAIRLINE: f32 = 0.8;

/// Overlay the scroll indicator on a reserved edge. Overflowing lists keep
/// the same content width before and after a resize.
pub(super) fn scroll_style(kit: &Kit) -> rune_kit::ScrollBarStyle {
    rune_kit::ScrollBarStyle::from_kit(kit)
        .inside()
        .always_visible()
        .width(4.)
        .hover_width(6.)
        .thumb(Color::srgb(0x555555))
        .thumb_hover(Color::srgb(0x888888))
}

pub(super) fn green() -> Color {
    Color::srgb(0x37a563)
}
pub(super) fn accent() -> Color {
    Color::srgb(0x3cba6f)
}
pub(super) fn selected() -> Color {
    Color::srgb(0x204730)
}
/// The green navigation marker identifies the current entry. The table
/// uses a neutral background for the corresponding row, with separate
/// checkboxes for bulk operations.
pub(super) fn focused_row() -> Color {
    Color::srgb(0x1c2228)
}
pub(super) fn line() -> Color {
    Color::srgb(0x323438)
}
/// Pane boundaries are stronger than grid lines. This keeps the file and
/// monitor docks distinct from a terminal with a near-black background.
pub(super) fn boundary() -> Color {
    Color::srgb(0x45474b)
}
pub(super) fn ink() -> Color {
    Color::srgb(0xf5f5f5)
}
pub(super) fn chrome() -> Color {
    Color::srgb(0x313131)
}
pub(super) fn quiet() -> Color {
    Color::srgb(0xadadad)
}
pub(super) fn rule() -> El {
    el().pin(Some(0.), None, Some(0.), Some(0.))
        .h(HAIRLINE)
        .fill(line())
        .a11y_hidden()
}
pub(super) fn right_rule() -> El {
    el().pin(None, Some(0.), Some(0.), Some(0.))
        .w(HAIRLINE)
        .fill(line())
        .a11y_hidden()
}

pub(super) fn ui(size: f32, weight: f32) -> TextStyle {
    let style = TextStyle::new(size, weight);
    #[cfg(target_os = "windows")]
    let style = style.family(rune::Family::Named(
        // Prefer the variable face for the intermediate weights used in
        // dense lists. Windows installations without it use system faces.
        "Noto Sans SC, Segoe UI, Microsoft YaHei UI, Microsoft YaHei",
    ));
    style
}

pub(super) fn workbench_kit() -> Kit {
    let mut k = Kit::neutral(true);
    let c = &mut k.c;
    c.page = Color::BLACK;
    c.bg_base = Color::BLACK;
    c.bg_deep = Color::BLACK;
    c.layer_01 = Color::srgb(0x080808);
    c.layer_02 = Color::srgb(0x161616);
    c.layer_03 = Color::srgb(0x1d1d1d);
    c.layer_04 = Color::srgb(0x292929);
    c.surface_base = c.page;
    c.surface_weak = c.layer_01;
    c.surface_raised = c.layer_03;
    c.surface_float = c.layer_03;
    c.bg_button_neutral = c.layer_03;
    c.bg_accent = green();
    c.bg_contrast = green();
    c.text_contrast = Color::WHITE;
    c.text_base = ink();
    c.text_muted = Color::srgb(0xbdbdbd);
    c.text_faint = Color::srgb(0x898989);
    c.text_accent = accent();
    c.icon_accent = accent();
    c.icon_base = c.text_base;
    c.icon_muted = quiet();
    c.icon_faint = c.text_faint;
    c.border_muted = Color::srgb(0x404040);
    c.border_weak = line();
    c.border_base = boundary();
    c.border_strong = Color::srgb(0x60636a);
    c.border_focus = accent();
    c.hover = Color::WHITE.alpha(0.09);
    c.pressed = Color::WHITE.alpha(0.145);
    c.success.fg = accent();
    k.ty.ui = ui(12., 400.).lh(18.);
    k.ty.ui_medium = ui(12., 460.).lh(18.);
    k.ty.text_small = k.ty.ui;
    k.ty.body = ui(13., 400.).lh(20.);
    k.ty.body_medium = ui(13., 550.).lh(20.);
    k.ty.text_small_medium = k.ty.ui_medium;
    k.radius.sm = 4.;
    k.radius.md = 5.;
    k.metrics.focus_ring = Some(FocusRingMetrics::inset(1.));
    k.metrics.checkbox = Some(rune_kit::CheckboxColors {
        fill: green(),
        border: green(),
        mark: Color::WHITE,
        unchecked_border: Some(Color::srgb(0x868686)),
        border_width: 1.,
        ..rune_kit::CheckboxColors::kit(&k)
    });
    k.metrics.dialog = Some(rune_kit::DialogMetrics {
        radius: 14.,
        padding: 16.,
        title: Some(ui(14., 540.).lh(22.)),
        fill: Some(Color::srgb(0x242424)),
        ..rune_kit::DialogMetrics::kit(&k)
    });
    k.metrics.field = Some(FieldMetrics {
        height: 28.,
        radius: 5.,
        focus_width: 1.,
        ..FieldMetrics::kit(&k)
    });
    let button = |height, padding_x, icon| ButtonMetrics {
        height,
        padding_x,
        radius: 4.,
        icon,
    };
    k.metrics.button = Some(BySize {
        mini: button(18., 4., 10.),
        small: button(20., 5., 12.),
        regular: button(TOOL, 8., 12.),
        large: button(28., 10., 14.),
        extra_large: button(ACTION_HEIGHT, 12., 16.),
    });
    k
}

/// Use opaque sRGB fills. The contrast variant's default gloss changes both
/// the button colour and the perceived height on a black background.
pub(super) fn primary(skin: ButtonSkin) -> ButtonSkin {
    skin.fill(green())
        .ink(Color::WHITE)
        .icon(Color::WHITE)
        .sheen(None)
        .shadows(vec![])
        .ring(None)
        .hover(Color::WHITE.alpha(0.12))
        .pressed(Color::BLACK.alpha(0.16))
}

pub(super) fn action(label: impl Into<String>) -> Button {
    Button::new(label)
        .control_size(ControlSize::ExtraLarge)
        .variant(ButtonVariant::Contrast)
        .skin_with(primary)
}

pub(super) fn tool(label: impl Into<String>, glyph: &'static Icon) -> Button {
    Button::new(label)
        .icon(glyph)
        .variant(ButtonVariant::Outline)
        .skin_with(|b| b.ring(Some((HAIRLINE, boundary()))))
}

pub(super) fn icon_button(label: impl Into<String>, glyph: &'static Icon) -> IconButton {
    let label = label.into();
    IconButton::new(glyph)
        .label(label.clone())
        .help(label)
        .side(TOOL)
        .variant(IconButtonVariant::Ghost)
}

/// Keep the pointer target independent of the glyph's optical size.
pub(super) fn compact_icon(label: &'static str, glyph: &'static Icon, points: f32) -> IconButton {
    IconButton::from_el_with(move |color| rune::icon(glyph, points).color(color))
        .label(label)
        .help(label)
        .side(TOOL)
        .variant(IconButtonVariant::Ghost)
}

pub(super) fn icon_tool(label: impl Into<String>, glyph: &'static Icon) -> IconButton {
    icon_button(label, glyph)
        .variant(IconButtonVariant::Outline)
        .skin_with(|b| {
            b.icon(quiet())
                .ring(Some((HAIRLINE, boundary())))
        })
}
