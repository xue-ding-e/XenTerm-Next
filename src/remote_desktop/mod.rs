//! Framework-neutral remote desktop session contracts.
//!
//! This module deliberately contains no transport, renderer, windowing, or
//! async-runtime dependency. Protocol adapters such as IronRDP and vnc-rs can
//! implement these contracts without making the UI depend on a protocol crate.

pub mod fixture;
#[cfg(feature = "remote-desktop")]
pub mod rdp;
#[cfg(feature = "remote-desktop")]
mod rdp_ipc;
#[cfg(feature = "remote-desktop")]
pub mod vnc;
mod protocol;

pub use protocol::{
    AuthRequest, DesktopFrame, DesktopSize, KeyEvent, KeyModifiers, PixelFormat, PointerButton,
    PointerEvent, RemoteDesktopError, RemoteDesktopInfo, RemoteDesktopInput, RemoteDesktopOutput,
    RemoteDesktopProtocol, RemoteDesktopSession, SessionId,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_reexports_protocol_contracts() {
        let session_id = SessionId::new("test-session");
        let input = RemoteDesktopInput::Resize(DesktopSize::new(1280, 720));

        assert_eq!(session_id.as_str(), "test-session");
        assert_eq!(
            input,
            RemoteDesktopInput::Resize(DesktopSize::new(1280, 720))
        );
    }

    #[test]
    fn protocol_is_explicit_and_displayable() {
        assert_eq!(RemoteDesktopProtocol::Rdp.as_str(), "rdp");
        assert_eq!(RemoteDesktopProtocol::Vnc.as_str(), "vnc");
        assert_eq!(RemoteDesktopProtocol::Rdp.to_string(), "RDP");
        assert_eq!(RemoteDesktopProtocol::Vnc.to_string(), "VNC");
    }
}
