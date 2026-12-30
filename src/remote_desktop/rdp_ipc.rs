//! Private, versioned pipe protocol used only between XenTerm and its RDP
//! companion. No listener, log file or command-line connection arguments.
//! UI input is length-prefixed JSON. Screen patches use a fixed binary header.
use serde::{Deserialize, Serialize};

pub const VERSION: u8 = 1;
pub const MAX_REQUEST: usize = 128 * 1024;
pub const READY: u8 = 1;
pub const EXTENT: u8 = 2;
pub const PATCH: u8 = 3;
pub const ERROR: u8 = 4;
pub const CLOSED: u8 = 5;
pub const HELLO: u8 = 6;
pub const MAX_PIXELS: usize = 8192 * 4320;

#[derive(Serialize, Deserialize)]
pub struct Start {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
    pub width: u16,
    pub height: u16,
    pub scale: u32,
    pub read_only: bool,
}

// Cover early errors too, including an unavailable worker or an incompatible
// pipe version before the first request can be sent.
impl Drop for Start {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.password.zeroize();
    }
}

#[derive(Serialize, Deserialize)]
pub enum Request {
    Start(Start),
    Key {
        code: u32,
        pressed: bool,
    },
    Mouse {
        x: u16,
        y: u16,
        button: u8,
        pressed: bool,
        wheel: i16,
    },
    ReadOnly(bool),
    Resize {
        width: u16,
        height: u16,
    },
    Close,
}

pub fn dimensions(w: u16, h: u16) -> Option<usize> {
    let count = usize::from(w).checked_mul(usize::from(h))?;
    (count > 0 && count <= MAX_PIXELS).then_some(count)
}
