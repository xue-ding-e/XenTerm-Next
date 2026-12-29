//! Protocol-neutral data types for interactive remote desktop sessions.
//!
//! The types in this file describe the boundary between a protocol worker and
//! a host application. They intentionally avoid Rune, GPUI, Tokio, image
//! crates, and protocol-specific types. A future IronRDP or vnc-rs adapter can
//! translate its native events into these values.

use std::fmt;

/// The remote desktop protocol used by a session.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum RemoteDesktopProtocol {
    Rdp,
    Vnc,
}

impl RemoteDesktopProtocol {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rdp => "rdp",
            Self::Vnc => "vnc",
        }
    }
}

impl fmt::Display for RemoteDesktopProtocol {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Rdp => "RDP",
            Self::Vnc => "VNC",
        })
    }
}

/// A stable identifier for an opened remote desktop session.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct SessionId(String);

impl SessionId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<String> for SessionId {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

impl From<&str> for SessionId {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

/// A remote desktop size in physical pixels.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DesktopSize {
    pub width: u32,
    pub height: u32,
}

impl DesktopSize {
    pub const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }
}

/// Keyboard input expressed as a protocol-neutral key event.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct KeyEvent {
    /// HID usage or another host-defined stable key code.
    pub code: u32,
    pub pressed: bool,
    pub modifiers: KeyModifiers,
}

impl KeyEvent {
    pub const fn new(code: u32, pressed: bool, modifiers: KeyModifiers) -> Self {
        Self {
            code,
            pressed,
            modifiers,
        }
    }
}

/// Modifier state accompanying a key event.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct KeyModifiers {
    pub shift: bool,
    pub control: bool,
    pub alt: bool,
    pub meta: bool,
}

/// Mouse or pointing-device input.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PointerEvent {
    pub x: u32,
    pub y: u32,
    pub button: Option<PointerButton>,
    pub pressed: bool,
    pub wheel_delta: i32,
}

impl PointerEvent {
    pub const fn move_to(x: u32, y: u32) -> Self {
        Self {
            x,
            y,
            button: None,
            pressed: false,
            wheel_delta: 0,
        }
    }
}

/// A physical pointer button.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PointerButton {
    Left,
    Middle,
    Right,
    Back,
    Forward,
}

/// A decoded framebuffer format. The frame bytes remain owned by the caller.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PixelFormat {
    Rgba8,
    Bgra8,
    Rgb8,
}

/// A decoded remote framebuffer update.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopFrame {
    pub size: DesktopSize,
    pub format: PixelFormat,
    pub pixels: Vec<u8>,
}

impl DesktopFrame {
    pub fn new(size: DesktopSize, format: PixelFormat, pixels: Vec<u8>) -> Self {
        Self {
            size,
            format,
            pixels,
        }
    }
}

/// Metadata emitted after a session has connected.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteDesktopInfo {
    pub session_id: SessionId,
    pub protocol: RemoteDesktopProtocol,
    pub size: DesktopSize,
}

/// A protocol-neutral authentication prompt.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AuthRequest {
    pub prompt: String,
    pub secret: bool,
}

impl AuthRequest {
    pub fn new(prompt: impl Into<String>, secret: bool) -> Self {
        Self {
            prompt: prompt.into(),
            secret,
        }
    }
}

/// Input sent from the host application to a remote desktop worker.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RemoteDesktopInput {
    Key(KeyEvent),
    Pointer(PointerEvent),
    Clipboard(String),
    Authenticate(String),
    Resize(DesktopSize),
    Refresh,
}

/// Output emitted by a remote desktop worker.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RemoteDesktopOutput {
    Connected(RemoteDesktopInfo),
    Frame(DesktopFrame),
    Cursor { visible: bool, x: u32, y: u32 },
    Clipboard(String),
    AuthenticationRequired(AuthRequest),
    Resized(DesktopSize),
    Error(RemoteDesktopError),
    Disconnected,
}

/// Errors that can be reported without exposing a protocol implementation's
/// concrete error type to the host application.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RemoteDesktopError {
    Transport(String),
    Authentication(String),
    Protocol(String),
    Unsupported(String),
    Closed,
}

impl fmt::Display for RemoteDesktopError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Transport(message) => write!(formatter, "transport error: {message}"),
            Self::Authentication(message) => write!(formatter, "authentication error: {message}"),
            Self::Protocol(message) => write!(formatter, "protocol error: {message}"),
            Self::Unsupported(message) => write!(formatter, "unsupported operation: {message}"),
            Self::Closed => formatter.write_str("remote desktop session is closed"),
        }
    }
}

impl std::error::Error for RemoteDesktopError {}

/// The minimal lifecycle and input contract implemented by a protocol worker.
///
/// Connection establishment is intentionally outside this trait. An adapter
/// may expose an async constructor, while the resulting live session remains
/// usable by any host runtime through this small synchronous command boundary.
pub trait RemoteDesktopSession: Send + Sync {
    fn protocol(&self) -> RemoteDesktopProtocol;

    fn session_id(&self) -> &SessionId;

    fn send_input(&self, input: RemoteDesktopInput) -> Result<(), RemoteDesktopError>;

    fn set_read_only(&self, _value: bool) -> Result<(), RemoteDesktopError> {
        Err(RemoteDesktopError::Unsupported("read-only control".into()))
    }

    fn close(&self) -> Result<(), RemoteDesktopError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeSession {
        id: SessionId,
        closed: bool,
    }

    impl RemoteDesktopSession for FakeSession {
        fn protocol(&self) -> RemoteDesktopProtocol {
            RemoteDesktopProtocol::Vnc
        }

        fn session_id(&self) -> &SessionId {
            &self.id
        }

        fn send_input(&self, input: RemoteDesktopInput) -> Result<(), RemoteDesktopError> {
            if matches!(input, RemoteDesktopInput::Refresh) {
                Ok(())
            } else {
                Err(RemoteDesktopError::Unsupported("fake input".into()))
            }
        }

        fn close(&self) -> Result<(), RemoteDesktopError> {
            if self.closed {
                Err(RemoteDesktopError::Closed)
            } else {
                Ok(())
            }
        }
    }

    #[test]
    fn input_and_output_preserve_remote_desktop_data() {
        let size = DesktopSize::new(1920, 1080);
        let frame = DesktopFrame::new(size, PixelFormat::Bgra8, vec![0, 1, 2, 3]);
        let output = RemoteDesktopOutput::Frame(frame.clone());
        let input = RemoteDesktopInput::Pointer(PointerEvent::move_to(12, 34));

        assert_eq!(output, RemoteDesktopOutput::Frame(frame));
        assert_eq!(
            input,
            RemoteDesktopInput::Pointer(PointerEvent::move_to(12, 34))
        );
    }

    #[test]
    fn auth_request_keeps_secret_flag_without_exposing_secret_value() {
        let request = AuthRequest::new("Password", true);
        assert_eq!(request.prompt, "Password");
        assert!(request.secret);
    }

    #[test]
    fn error_display_is_stable_for_diagnostics() {
        assert_eq!(
            RemoteDesktopError::Transport("timeout".into()).to_string(),
            "transport error: timeout"
        );
        assert_eq!(
            RemoteDesktopError::Closed.to_string(),
            "remote desktop session is closed"
        );
    }

    #[test]
    fn session_trait_is_implementable_without_a_runtime() {
        let session = FakeSession {
            id: SessionId::new("fake-vnc"),
            closed: false,
        };

        assert_eq!(session.protocol(), RemoteDesktopProtocol::Vnc);
        assert_eq!(session.session_id().as_str(), "fake-vnc");
        assert!(session.send_input(RemoteDesktopInput::Refresh).is_ok());
        assert!(session.close().is_ok());
    }
}
