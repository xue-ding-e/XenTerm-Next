//! Deterministic, in-memory remote-desktop fixture support.
//!
//! This module is intentionally transport-free. It provides a session that
//! implements the production-neutral [`RemoteDesktopSession`] contract and
//! emits protocol-shaped outputs through an in-memory channel. It is useful
//! for offscreen tests of lifecycle, input routing, framebuffer ownership, and
//! resize handling before a real RDP or VNC adapter exists.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Mutex;

use super::protocol::{
    DesktopFrame, DesktopSize, KeyEvent, PixelFormat, PointerEvent, RemoteDesktopError,
    RemoteDesktopInfo, RemoteDesktopInput, RemoteDesktopOutput, RemoteDesktopProtocol,
    RemoteDesktopSession, SessionId,
};

/// A deterministic in-memory session and its output receiver.
pub struct FixtureDesktopSession {
    protocol: RemoteDesktopProtocol,
    session_id: SessionId,
    state: Mutex<FixtureState>,
    output: Sender<RemoteDesktopOutput>,
}

#[derive(Debug)]
struct FixtureState {
    size: DesktopSize,
    closed: bool,
    frame_seed: u8,
    inputs: Vec<RemoteDesktopInput>,
}

impl FixtureDesktopSession {
    /// Creates a session without binding a socket or starting a worker thread.
    ///
    /// The returned receiver contains a deterministic `Connected` event first.
    pub fn new(
        protocol: RemoteDesktopProtocol,
        session_id: impl Into<SessionId>,
        size: DesktopSize,
    ) -> (Self, Receiver<RemoteDesktopOutput>) {
        let (output, receiver) = mpsc::channel();
        let session_id = session_id.into();
        let session = Self {
            protocol,
            session_id: session_id.clone(),
            state: Mutex::new(FixtureState {
                size,
                closed: false,
                frame_seed: 0x10,
                inputs: Vec::new(),
            }),
            output,
        };
        session.emit(RemoteDesktopOutput::Connected(RemoteDesktopInfo {
            session_id,
            protocol,
            size,
        }));
        (session, receiver)
    }

    /// Returns a copy of all inputs accepted by the fixture in arrival order.
    pub fn accepted_inputs(&self) -> Vec<RemoteDesktopInput> {
        self.state
            .lock()
            .expect("fixture state mutex poisoned")
            .inputs
            .clone()
    }

    /// Builds the current deterministic framebuffer without mutating state.
    pub fn current_frame(&self) -> DesktopFrame {
        let state = self.state.lock().expect("fixture state mutex poisoned");
        frame_for(state.size, state.frame_seed)
    }

    fn emit(&self, output: RemoteDesktopOutput) {
        // The receiver may intentionally be dropped by a test. The fixture is
        // still valid in that case, so output delivery is best effort.
        let _ = self.output.send(output);
    }

    fn handle_input(&self, input: RemoteDesktopInput) -> Result<(), RemoteDesktopError> {
        let mut state = self.state.lock().expect("fixture state mutex poisoned");
        if state.closed {
            return Err(RemoteDesktopError::Closed);
        }

        state.inputs.push(input.clone());
        match input {
            RemoteDesktopInput::Resize(size) => {
                state.size = size;
                drop(state);
                self.emit(RemoteDesktopOutput::Resized(size));
            }
            RemoteDesktopInput::Refresh => {
                let frame = frame_for(state.size, state.frame_seed);
                drop(state);
                self.emit(RemoteDesktopOutput::Frame(frame));
            }
            RemoteDesktopInput::Clipboard(value) => {
                drop(state);
                self.emit(RemoteDesktopOutput::Clipboard(value));
            }
            RemoteDesktopInput::Key(KeyEvent { .. })
            | RemoteDesktopInput::Pointer(PointerEvent { .. })
            | RemoteDesktopInput::Authenticate(_) => {}
        }
        Ok(())
    }
}

impl RemoteDesktopSession for FixtureDesktopSession {
    fn protocol(&self) -> RemoteDesktopProtocol {
        self.protocol
    }

    fn session_id(&self) -> &SessionId {
        &self.session_id
    }

    fn send_input(&self, input: RemoteDesktopInput) -> Result<(), RemoteDesktopError> {
        self.handle_input(input)
    }

    fn close(&self) -> Result<(), RemoteDesktopError> {
        let mut state = self.state.lock().expect("fixture state mutex poisoned");
        if state.closed {
            return Err(RemoteDesktopError::Closed);
        }
        state.closed = true;
        drop(state);
        self.emit(RemoteDesktopOutput::Disconnected);
        Ok(())
    }
}

fn frame_for(size: DesktopSize, seed: u8) -> DesktopFrame {
    let pixel_count = (size.width as usize).saturating_mul(size.height as usize);
    let mut pixels = Vec::with_capacity(pixel_count.saturating_mul(4));
    for index in 0..pixel_count {
        let x = (index as u32) % size.width.max(1);
        let y = (index as u32) / size.width.max(1);
        pixels.extend_from_slice(&[
            seed.wrapping_add((x % 31) as u8),
            seed.wrapping_add((y % 29) as u8),
            seed.wrapping_add(((x + y) % 17) as u8),
            0xff,
        ]);
    }
    DesktopFrame::new(size, PixelFormat::Rgba8, pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixture_is_protocol_neutral_and_emits_connected_first() {
        let (session, output) = FixtureDesktopSession::new(
            RemoteDesktopProtocol::Vnc,
            "fixture-vnc",
            DesktopSize::new(2, 1),
        );

        assert_eq!(session.protocol(), RemoteDesktopProtocol::Vnc);
        assert_eq!(session.session_id().as_str(), "fixture-vnc");
        assert_eq!(
            output.recv().expect("connected output"),
            RemoteDesktopOutput::Connected(RemoteDesktopInfo {
                session_id: SessionId::new("fixture-vnc"),
                protocol: RemoteDesktopProtocol::Vnc,
                size: DesktopSize::new(2, 1),
            })
        );
    }

    #[test]
    fn refresh_returns_a_deterministic_rgba_frame() {
        let (session, output) = FixtureDesktopSession::new(
            RemoteDesktopProtocol::Rdp,
            "fixture-rdp",
            DesktopSize::new(2, 2),
        );
        let _ = output.recv().expect("connected output");

        session
            .send_input(RemoteDesktopInput::Refresh)
            .expect("refresh accepted");
        let RemoteDesktopOutput::Frame(frame) = output.recv().expect("frame output") else {
            panic!("fixture refresh did not emit a frame");
        };
        assert_eq!(frame.size, DesktopSize::new(2, 2));
        assert_eq!(frame.format, PixelFormat::Rgba8);
        assert_eq!(frame.pixels.len(), 2 * 2 * 4);
        assert_eq!(frame.pixels, session.current_frame().pixels);
    }

    #[test]
    fn resize_and_input_recording_are_ordered() {
        let (session, output) = FixtureDesktopSession::new(
            RemoteDesktopProtocol::Vnc,
            "fixture-input",
            DesktopSize::new(1, 1),
        );
        let _ = output.recv().expect("connected output");
        let resize = RemoteDesktopInput::Resize(DesktopSize::new(3, 2));
        let pointer = RemoteDesktopInput::Pointer(PointerEvent::move_to(2, 1));

        session.send_input(resize.clone()).expect("resize accepted");
        session
            .send_input(pointer.clone())
            .expect("pointer accepted");

        assert_eq!(
            output.recv().expect("resize output"),
            RemoteDesktopOutput::Resized(DesktopSize::new(3, 2))
        );
        assert_eq!(session.accepted_inputs(), vec![resize, pointer]);
    }

    #[test]
    fn close_is_terminal_and_emits_disconnected_once() {
        let (session, output) = FixtureDesktopSession::new(
            RemoteDesktopProtocol::Vnc,
            "fixture-close",
            DesktopSize::new(1, 1),
        );
        let _ = output.recv().expect("connected output");

        session.close().expect("first close accepted");
        assert_eq!(
            output.recv().expect("disconnected output"),
            RemoteDesktopOutput::Disconnected
        );
        assert_eq!(session.close(), Err(RemoteDesktopError::Closed));
        assert_eq!(
            session.send_input(RemoteDesktopInput::Refresh),
            Err(RemoteDesktopError::Closed)
        );
    }
}
