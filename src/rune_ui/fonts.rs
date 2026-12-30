//! Terminal font settings dialog: font family and font size.
//!
//! The values live in the same `ConfigStore` fields the legacy GPUI settings
//! page writes (`font_family`, `font_size`), so both shells share one config.
use super::theme::*;
use super::*;
use crate::i18n::t;
use rune_kit::Dialog;

#[derive(Default)]
pub(super) struct FontSettings {
    open: bool,
    family: TextEdit,
    size: TextEdit,
    error: Option<String>,
}

impl State {
    pub(super) fn open_font_settings(&mut self) {
        self.manager.popup = None;
        {
            let store = self.store.borrow();
            let size = TerminalMetrics::configured_size(&store);
            self.fonts.family = TextEdit::new(store.font_family());
            self.fonts.size = TextEdit::new(&size.to_string());
        }
        self.fonts.error = None;
        self.fonts.open = true;
        self.layout.terminal_focus = false;
    }

    pub(super) fn close_font_settings(&mut self) {
        self.fonts.open = false;
        self.fonts.error = None;
    }

    pub(super) fn save_font_settings(&mut self, tx: &mut Tx) {
        let family = self.fonts.family.text.trim().to_string();
        let size_text = self.fonts.size.text.trim();
        let size = size_text
            .parse::<u32>()
            .ok()
            .filter(|n| (8..=32).contains(n));
        let Some(size) = size else {
            self.fonts.error = Some(
                t(
                    "字号需为 8–32 的数字。",
                    "Font size must be a number from 8 to 32.",
                )
                .to_string(),
            );
            return;
        };
        {
            let mut store = self.store.borrow_mut();
            let previous_family = store.font_family().to_string();
            let previous_size = store.cache.font_size;
            store.set_font_family(family);
            store.set_font_size(size);
            if let Err(error) = store.save() {
                store.set_font_family(previous_family);
                // Restore the raw value: set_font_size clamps 0 to 8, which
                // would turn "unset" into an explicit 8px choice.
                store.cache.font_size = previous_size;
                self.fonts.error = Some(format!(
                    "{} {error}",
                    t("无法保存字体设置。", "Could not save font settings.")
                ));
                return;
            }
        }
        self.fonts.open = false;
        self.fonts.error = None;
        // Adopt the saved size as this window's base (per-tab zoom overrides
        // survive, as with the legacy settings page).
        self.zoom.set_base(size as i32);
        // Font metrics changed: re-render and let the PTY measure element
        // resize the terminal to the new cell grid.
        tx.instant();
    }
}

pub(super) fn overlay(state: &State, kit: &Kit, layers: &mut Vec<El>) -> bool {
    if !state.fonts.open {
        return false;
    }
    let d = &state.fonts;
    let frame = |input: El, focused: bool| {
        input.radius(5.).fill(Color::srgb(0x292929)).border(
            1.,
            if focused {
                accent()
            } else {
                Color::srgb(0x505050)
            },
        )
    };
    let field = |title: &'static str, control: El| {
        col()
            .w_full()
            .gap(5.)
            .child(text(title).font(kit.ty.ui).color(ink()))
            .child(control)
    };
    let family = TextInput::new(&d.family)
        .plain()
        .width(None)
        .height(32.)
        .label(t("字体族", "Font family"))
        .placeholder(t(
            "留空使用默认等宽字体",
            "Empty uses the default monospace stack",
        ))
        .text_style(kit.ty.ui)
        .on_edit(|s: &mut State| &mut s.fonts.family)
        .build(kit)
        .key("font-family");
    let size = TextInput::new(&d.size)
        .plain()
        .width(None)
        .height(32.)
        .label(t("字号", "Font size"))
        .placeholder(t("8–32", "8-32"))
        .text_style(kit.ty.ui)
        .on_edit(|s: &mut State| &mut s.fonts.size)
        .build(kit)
        .key("font-size-input");
    let mut body = col()
        .w_full()
        .gap(12.)
        .child(field(
            t("字体族", "Font family"),
            frame(family, d.family.focused),
        ))
        .child(field(
            t("字号", "Font size"),
            frame(size, d.size.focused),
        ));
    if let Some(error) = &d.error {
        body = body.child(
            text(error.clone())
                .role("alert")
                .w_full()
                .wrap_anywhere()
                .font(kit.ty.ui)
                .color(kit.c.danger.fg),
        );
    }
    let footer = row()
        .w_full()
        .items_center()
        .gap(6.)
        .child(el().grow(1.))
        .child(
            Button::new(t("取消", "Cancel"))
                .variant(ButtonVariant::Ghost)
                .on_press(State::close_font_settings)
                .build(kit),
        )
        .child(
            action(t("保存", "Save"))
                .on_press(|s: &mut State, tx: &mut Tx| s.save_font_settings(tx))
                .build(kit)
                .key("font-save"),
        );
    Dialog::new("font-settings", t("终端字体", "Terminal font"))
        .open(true)
        .fit()
        .width(440.)
        .body_padded(true)
        .on_close(State::close_font_settings)
        .child(body)
        .footer(footer)
        .build(kit, layers);
    true
}
