use super::{RdpInputEvent, Request};
use ironrdp_pdu::input::{
    fast_path::{FastPathInputEvent as Event, KeyboardFlags},
    mouse::{MousePdu, PointerFlags},
};
use smallvec::{SmallVec, smallvec};

#[derive(Default)]
pub(super) struct Keyboard {
    ctrl: bool,
    alt: bool,
    meta: bool,
    left_down: bool,
}

impl Keyboard {
    pub(super) fn map(&mut self, request: Request) -> Option<RdpInputEvent> {
        let events = match request {
            Request::Resize { width, height } => {
                return Some(RdpInputEvent::Resize {
                    width,
                    height,
                    scale_factor: 100,
                    physical_size: None,
                });
            }
            Request::Key { code, pressed } => self.translate_key(code, pressed),
            Request::Mouse {
                x,
                y,
                button,
                pressed,
                wheel,
            } => {
                let flags = if wheel != 0 {
                    PointerFlags::VERTICAL_WHEEL
                } else {
                    let mut flags = match button {
                        1 if self.left_down == pressed => PointerFlags::MOVE,
                        1 => {
                            self.left_down = pressed;
                            PointerFlags::LEFT_BUTTON
                        }
                        2 => PointerFlags::MIDDLE_BUTTON_OR_WHEEL,
                        3 => PointerFlags::RIGHT_BUTTON,
                        _ => PointerFlags::MOVE,
                    };
                    if flags != PointerFlags::MOVE && pressed {
                        flags |= PointerFlags::DOWN;
                    }
                    flags
                };
                smallvec![Event::MouseEvent(MousePdu {
                    flags,
                    x_position: x,
                    y_position: y,
                    number_of_wheel_rotation_units: wheel,
                })]
            }
            _ => return None,
        };
        (!events.is_empty()).then_some(RdpInputEvent::FastPath(events))
    }

    fn translate_key(&mut self, code: u32, pressed: bool) -> SmallVec<[Event; 2]> {
        let mut flags = if pressed {
            KeyboardFlags::empty()
        } else {
            KeyboardFlags::RELEASE
        };
        let scan = match code {
            0xff1b => 0x01,
            0xff08 => 0x0e,
            0xff09 => 0x0f,
            0xff0d => 0x1c,
            0xffe1 => 0x2a,
            0xffe3 => {
                self.ctrl = pressed;
                0x1d
            }
            0xffe9 => {
                self.alt = pressed;
                0x38
            }
            0xffeb => {
                self.meta = pressed;
                flags |= KeyboardFlags::EXTENDED;
                0x5b
            }
            0xffbe..=0xffc7 => 0x3b + (code - 0xffbe) as u8,
            0xffc8 => 0x57,
            0xffc9 => 0x58,
            0xff50..=0xff57 | 0xff63 | 0xffff => {
                flags |= KeyboardFlags::EXTENDED;
                match code {
                    0xff50 => 0x47,
                    0xff51 => 0x4b,
                    0xff52 => 0x48,
                    0xff53 => 0x4d,
                    0xff54 => 0x50,
                    0xff55 => 0x49,
                    0xff56 => 0x51,
                    0xff57 => 0x4f,
                    0xff63 => 0x52,
                    _ => 0x53,
                }
            }
            _ => {
                let point = if code & 0xff00_0000 == 0x0100_0000 {
                    code & 0x00ff_ffff
                } else {
                    code
                };
                let Some(ch) = char::from_u32(point) else {
                    return SmallVec::new();
                };
                // Ctrl/Alt shortcuts require physical keys. Plain text takes
                // the Unicode path independent of the server keyboard layout.
                if self.ctrl || self.alt || self.meta {
                    for (first, row) in [
                        (0x02, "1234567890-="),
                        (0x10, "qwertyuiop[]"),
                        (0x1e, "asdfghjkl;'"),
                        (0x2c, "zxcvbnm,./"),
                    ] {
                        if let Some(i) = row.find(ch.to_ascii_lowercase()) {
                            return smallvec![Event::KeyboardEvent(flags, first + i as u8)];
                        }
                    }
                }
                let mut units = [0u16; 2];
                return ch
                    .encode_utf16(&mut units)
                    .iter()
                    .map(|c| Event::UnicodeKeyboardEvent(flags, *c))
                    .collect();
            }
        };
        smallvec![Event::KeyboardEvent(flags, scan)]
    }
}
