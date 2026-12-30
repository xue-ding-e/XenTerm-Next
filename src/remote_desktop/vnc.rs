//! VNC transport adapter built on top of `vnc-rs`.
//!
//! The adapter owns the protocol engine and exposes only the framework-neutral
//! remote-desktop contract to callers. Rune, GPUI and desktop rendering stay
//! outside this module. A caller receives an output stream and can route its
//! events to a tab-specific framebuffer.

use std::future::Future;
use std::time::Duration;

use futures::FutureExt;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::runtime::Handle;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use vnc::{
    ClientKeyEvent, ClientMouseEvent, PixelFormat, Rect, VncConnector, VncEncoding, VncEvent,
    X11Event,
};

use super::protocol::{
    DesktopFrame, DesktopSize, KeyEvent, PointerButton, PointerEvent, RemoteDesktopError,
    RemoteDesktopInfo, RemoteDesktopInput, RemoteDesktopOutput, RemoteDesktopProtocol,
    RemoteDesktopSession, SessionId,
};

/// Preferred framebuffer encoding advertised during connection setup.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum VncEncodingPreference {
    #[default]
    Auto,
    Tight,
    Zrle,
    Raw,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VncOptions {
    pub shared: bool,
    pub read_only: bool,
    pub encoding: VncEncodingPreference,
}

impl Default for VncOptions {
    fn default() -> Self {
        Self {
            shared: true,
            read_only: false,
            encoding: VncEncodingPreference::Auto,
        }
    }
}

enum VncCommand {
    SetReadOnly(bool),
    Input(RemoteDesktopInput),
}
/// A live VNC session handle. The protocol worker runs on the supplied Tokio
/// runtime, while this handle remains usable by synchronous UI callbacks.
pub struct VncSession {
    session_id: SessionId,
    commands: UnboundedSender<VncCommand>,
    cancel: tokio::sync::watch::Sender<()>,
}

/// Starts a VNC worker and returns its synchronous input handle plus an output
/// stream. Connection and authentication failures are reported through the
/// output stream and never panic the caller.
pub fn spawn_vnc(
    runtime: &Handle,
    session_id: impl Into<SessionId>,
    host: impl Into<String>,
    port: u16,
    password: Option<String>,
) -> (VncSession, UnboundedReceiver<RemoteDesktopOutput>) {
    spawn_vnc_with_options(
        runtime,
        session_id,
        host,
        port,
        password,
        VncOptions::default(),
    )
}

/// Starts a VNC worker with per-session connection and input options.
pub fn spawn_vnc_with_options(
    runtime: &Handle,
    session_id: impl Into<SessionId>,
    host: impl Into<String>,
    port: u16,
    password: Option<String>,
    options: VncOptions,
) -> (VncSession, UnboundedReceiver<RemoteDesktopOutput>) {
    spawn_vnc_with_auth_and_proxy(
        runtime,
        session_id,
        host,
        port,
        String::new(),
        async move { password },
        options,
    )
}

/// The callback is polled only when the server negotiates VNC authentication.
/// Dropping it cancels a pending credential prompt for this connection.
pub(crate) fn spawn_vnc_with_auth(
    runtime: &Handle,
    session_id: impl Into<SessionId>,
    host: impl Into<String>,
    port: u16,
    auth: impl std::future::Future<Output = Option<String>> + Send + Sync + 'static,
    options: VncOptions,
) -> (VncSession, UnboundedReceiver<RemoteDesktopOutput>) {
    spawn_vnc_with_auth_and_proxy(runtime, session_id, host, port, String::new(), auth, options)
}

pub(crate) fn spawn_vnc_with_auth_and_proxy(
    runtime: &Handle,
    session_id: impl Into<SessionId>,
    host: impl Into<String>,
    port: u16,
    proxy: String,
    auth: impl std::future::Future<Output = Option<String>> + Send + Sync + 'static,
    options: VncOptions,
) -> (VncSession, UnboundedReceiver<RemoteDesktopOutput>) {
    let host = host.into();
    let connect = async move {
        let stream = tokio::time::timeout(Duration::from_secs(15), async {
            if proxy.trim().is_empty() {
                TcpStream::connect((host.as_str(), port))
                    .await
                    .map_err(anyhow::Error::from)
            } else {
                connect_vnc_via_proxy(proxy.trim(), &host, port).await
            }
        })
        .await
        .map_err(|_| RemoteDesktopError::Transport("VNC connection timed out".into()))?
        .map_err(|error| RemoteDesktopError::Transport(error.to_string()))?;
        Ok((stream, ()))
    };
    spawn_vnc_with_transport(runtime, session_id, connect, auth, options)
}

/// A route supplies exactly one transport. Keep its owner outside vnc-rs so
/// cancellation can tear down the route even if a protocol task stalls.
pub(crate) fn spawn_vnc_with_transport<S, G>(
    runtime: &Handle,
    session_id: impl Into<SessionId>,
    connect: impl Future<Output = Result<(S, G), RemoteDesktopError>> + Send + 'static,
    auth: impl Future<Output = Option<String>> + Send + Sync + 'static,
    options: VncOptions,
) -> (VncSession, UnboundedReceiver<RemoteDesktopOutput>)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + Sync + 'static,
    G: Send + 'static,
{
    let session_id = session_id.into();
    let (commands, command_rx) = unbounded_channel();
    let (outputs, output_rx) = unbounded_channel();
    let (cancel, mut cancelled) = tokio::sync::watch::channel(());
    let worker_id = session_id.clone();
    runtime.spawn(async move {
        // Close must also interrupt blocked input/refresh writes, independently
        // of the input queue. Dropping the last session handle cancels too.
        tokio::select! {
            biased;
            _ = cancelled.changed() => {}
            _ = outputs.closed() => return,
            result = std::panic::AssertUnwindSafe(run_vnc(
                worker_id, connect, auth, options, command_rx, outputs.clone(),
            )).catch_unwind() => {
                if result.is_err() {
                    emit_error(&outputs, RemoteDesktopError::Protocol(
                        "VNC worker panicked while processing the protocol stream".into(),
                    ));
                }
            }
        }
        let _ = outputs.send(RemoteDesktopOutput::Disconnected);
    });
    (
        VncSession {
            session_id,
            commands,
            cancel,
        },
        output_rx,
    )
}

impl VncSession {
    /// Queues a session-only change in the same order as input commands.
    pub fn set_read_only(&self, value: bool) -> Result<(), RemoteDesktopError> {
        self.commands
            .send(VncCommand::SetReadOnly(value))
            .map_err(|_| RemoteDesktopError::Closed)
    }
}

impl RemoteDesktopSession for VncSession {
    fn set_read_only(&self, value: bool) -> Result<(), RemoteDesktopError> {
        VncSession::set_read_only(self, value)
    }

    fn protocol(&self) -> RemoteDesktopProtocol {
        RemoteDesktopProtocol::Vnc
    }

    fn session_id(&self) -> &SessionId {
        &self.session_id
    }

    fn send_input(&self, input: RemoteDesktopInput) -> Result<(), RemoteDesktopError> {
        self.commands
            .send(VncCommand::Input(input))
            .map_err(|_| RemoteDesktopError::Closed)
    }

    fn close(&self) -> Result<(), RemoteDesktopError> {
        self.cancel.send(()).map_err(|_| RemoteDesktopError::Closed)
    }
}

async fn run_vnc<S, G>(
    session_id: SessionId,
    connect: impl Future<Output = Result<(S, G), RemoteDesktopError>>,
    auth: impl std::future::Future<Output = Option<String>> + Send + Sync + 'static,
    options: VncOptions,
    mut commands: UnboundedReceiver<VncCommand>,
    outputs: UnboundedSender<RemoteDesktopOutput>,
) where
    S: AsyncRead + AsyncWrite + Unpin + Send + Sync + 'static,
{
    let mut read_only = options.read_only;
    let handshake = async move {
        let (stream, guard) = connect.await?;
        let mut connector = VncConnector::new(stream)
            .set_auth_method(async move { auth.await.ok_or(vnc::VncError::ClientNotRunning) })
            .allow_shared(options.shared)
            .set_pixel_format(PixelFormat::bgra());
        // vnc-rs advertises encodings in insertion order. Always include Raw once.
        let encodings: &[VncEncoding] = match options.encoding {
            VncEncodingPreference::Auto => &[
                VncEncoding::Tight,
                VncEncoding::Zrle,
                VncEncoding::CopyRect,
                VncEncoding::Raw,
            ],
            VncEncodingPreference::Tight => {
                &[VncEncoding::Tight, VncEncoding::CopyRect, VncEncoding::Raw]
            }
            VncEncodingPreference::Zrle => {
                &[VncEncoding::Zrle, VncEncoding::CopyRect, VncEncoding::Raw]
            }
            VncEncodingPreference::Raw => &[VncEncoding::Raw, VncEncoding::CopyRect],
        };
        for &encoding in encodings {
            connector = connector.add_encoding(encoding);
        }
        let connector = connector
            .add_encoding(VncEncoding::DesktopSizePseudo)
            .add_encoding(VncEncoding::CursorPseudo);
        let state = connector
            .build()
            .map_err(|error| RemoteDesktopError::Protocol(error.to_string()))?;
        let state = state.try_start().await.map_err(|error| match error {
            vnc::VncError::ClientNotRunning => RemoteDesktopError::Closed,
            error => RemoteDesktopError::Authentication(error.to_string()),
        })?;
        state
            .finish()
            .map(|client| (client, guard))
            .map_err(|error| RemoteDesktopError::Authentication(error.to_string()))
    };
    tokio::pin!(handshake);
    // A closed tab must stop pending TCP, RFB and interactive login work.
    // Never buffer user keystrokes to be replayed after authentication.
    let (client, _guard) = loop {
        tokio::select! {
            command = commands.recv() => match command {
                None => return,
                Some(VncCommand::SetReadOnly(value)) => read_only = value,
                Some(VncCommand::Input(_)) => {}
            },
            result = &mut handshake => match result {
                Ok(client) => break client,
                Err(error) => {
                    if !matches!(error, RemoteDesktopError::Closed) {
                        emit_error(&outputs, error);
                    }
                    return;
                }
            }
        }
    };
    let mut size = DesktopSize::new(0, 0);
    let mut framebuffer = Vec::new();
    let _ = outputs.send(RemoteDesktopOutput::Connected(RemoteDesktopInfo {
        session_id,
        protocol: RemoteDesktopProtocol::Vnc,
        size,
    }));

    // vnc-rs requests the initial image only. A normal RFB server waits for
    // another incremental request before sending changes (even after a click).
    // Coalesce rectangles to avoid cloning an entire desktop for every tile.
    let mut request_next = false;
    let mut dirty = false;
    let mut next_frame = tokio::time::Instant::now();
    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(next_frame), if request_next => {
                if dirty {
                    emit_frame(&outputs, size, &framebuffer);
                    dirty = false;
                }
                request_next = false;
                next_frame = tokio::time::Instant::now() + Duration::from_millis(16);
                if let Err(error) = client.input(X11Event::Refresh).await {
                    emit_error(&outputs, RemoteDesktopError::Transport(error.to_string()));
                    break;
                }
            }
            command = commands.recv() => {
                match command {
                    Some(VncCommand::SetReadOnly(value)) => read_only = value,
                    Some(VncCommand::Input(input)) => {
                        if read_only && matches!(
                            input,
                            RemoteDesktopInput::Key(_)
                                | RemoteDesktopInput::Pointer(_)
                                | RemoteDesktopInput::Clipboard(_)
                                | RemoteDesktopInput::Resize(_)
                        ) {
                            continue;
                        }
                        if let Err(error) = apply_input(&client, input, size).await {
                            emit_error(&outputs, error);
                        }
                    }
                    None => break,
                }
            }
            event = client.recv_event() => {
                match event {
                    Ok(event) => {
                        let pixels = matches!(&event,
                            VncEvent::RawImage(..) | VncEvent::JpegImage(..) | VncEvent::Copy(..)
                        );
                        let update = pixels || matches!(&event,
                            VncEvent::DesktopUpdate(_) | VncEvent::SetCursor(..)
                        );
                        let prior = size;
                        if let Err(error) = handle_event(event, &outputs, &mut size, &mut framebuffer) {
                            emit_error(&outputs,error);
                            break;
                        }
                        if prior != size {
                            dirty = false;
                        }
                        dirty |= pixels;
                        request_next |= update || (prior.width > 0 && prior != size);
                    }
                    Err(error) => {
                        emit_error(&outputs, RemoteDesktopError::Protocol(error.to_string()));
                        break;
                    }
                }
            }
        }
    }
    let _ = client.close().await;
}

async fn apply_input(
    client: &vnc::VncClient,
    input: RemoteDesktopInput,
    size: DesktopSize,
) -> Result<(), RemoteDesktopError> {
    let _ = size;
    let event = match input {
        RemoteDesktopInput::Key(KeyEvent { code, pressed, .. }) => {
            X11Event::KeyEvent(ClientKeyEvent::from((code, pressed)))
        }
        RemoteDesktopInput::Pointer(pointer) => X11Event::PointerEvent(ClientMouseEvent::from((
            pointer.x.min(u32::from(u16::MAX)) as u16,
            pointer.y.min(u32::from(u16::MAX)) as u16,
            pointer_buttons(pointer),
        ))),
        RemoteDesktopInput::Clipboard(value) => X11Event::CopyText(value),
        RemoteDesktopInput::Refresh => X11Event::FullRefresh,
        RemoteDesktopInput::Resize(new_size) => {
            #[cfg(not(target_arch = "wasm32"))]
            {
                client
                    .resize_desktop(
                        new_size.width.min(u32::from(u16::MAX)) as u16,
                        new_size.height.min(u32::from(u16::MAX)) as u16,
                    )
                    .await
                    .map_err(|error| RemoteDesktopError::Protocol(error.to_string()))?;
                return Ok(());
            }
            #[cfg(target_arch = "wasm32")]
            {
                let _ = (new_size, size);
                return Err(RemoteDesktopError::Unsupported(
                    "VNC desktop resize is unavailable on wasm".to_string(),
                ));
            }
        }
        RemoteDesktopInput::Authenticate(_) => {
            return Err(RemoteDesktopError::Unsupported(
                "VNC authentication is supplied when the session starts".to_string(),
            ));
        }
    };
    client
        .input(event)
        .await
        .map_err(|error| RemoteDesktopError::Protocol(error.to_string()))
}

fn pointer_buttons(pointer: PointerEvent) -> u8 {
    let mut buttons = match pointer.button {
        Some(PointerButton::Left) if pointer.pressed => 1,
        Some(PointerButton::Middle) if pointer.pressed => 2,
        Some(PointerButton::Right) if pointer.pressed => 4,
        Some(PointerButton::Back) if pointer.pressed => 8,
        Some(PointerButton::Forward) if pointer.pressed => 16,
        _ => 0,
    };
    if pointer.wheel_delta > 0 {
        buttons |= 1 << 3;
    } else if pointer.wheel_delta < 0 {
        buttons |= 1 << 4;
    }
    buttons
}

#[cfg(not(test))]
async fn connect_vnc_via_proxy(
    proxy: &str,
    host: &str,
    port: u16,
) -> anyhow::Result<TcpStream> {
    let config = crate::ssh::proxy::resolve(proxy)?
        .ok_or_else(|| anyhow::anyhow!("VNC proxy must be explicit"))?;
    crate::ssh::proxy::connect(&config, host, port).await
}

#[cfg(test)]
async fn connect_vnc_via_proxy(
    _proxy: &str,
    _host: &str,
    _port: u16,
) -> anyhow::Result<TcpStream> {
    Err(anyhow::anyhow!("VNC proxy unavailable in standalone protocol test"))
}

fn handle_event(
    event: VncEvent,
    outputs: &UnboundedSender<RemoteDesktopOutput>,
    size: &mut DesktopSize,
    framebuffer: &mut Vec<u8>,
) -> Result<(), RemoteDesktopError> {
    match event {
        VncEvent::SetResolution(screen) => {
            *size = DesktopSize::new(u32::from(screen.width), u32::from(screen.height));
            if frame_len(*size) == 0 || frame_len(*size) > 8192 * 4320 * 4 {
                return Err(RemoteDesktopError::Protocol(
                    "unsupported VNC framebuffer size".into(),
                ));
            }
            *framebuffer = vec![0; frame_len(*size)];
            let _ = outputs.send(RemoteDesktopOutput::Resized(*size));
        }
        VncEvent::RawImage(rect, data) => {
            check_region(*size, rect)?;
            copy_rect(*size, framebuffer, rect, &data);
        }
        VncEvent::JpegImage(rect, data) => {
            check_region(*size, rect)?;
            let mut reader = image::ImageReader::with_format(
                std::io::Cursor::new(data),
                image::ImageFormat::Jpeg,
            );
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(u32::from(rect.width));
            limits.max_image_height = Some(u32::from(rect.height));
            limits.max_alloc = Some(160 * 1024 * 1024);
            reader.limits(limits);
            let image = reader
                .decode()
                .map_err(|_| RemoteDesktopError::Protocol("invalid Tight image".into()))?;
            if image.width() != u32::from(rect.width) || image.height() != u32::from(rect.height) {
                return Err(RemoteDesktopError::Protocol(
                    "unexpected Tight image dimensions".into(),
                ));
            }
            let mut pixels = image.into_rgba8().into_raw();
            for pixel in pixels.chunks_exact_mut(4) {
                pixel.swap(0, 2);
            }
            copy_rect(*size, framebuffer, rect, &pixels);
        }
        VncEvent::Copy(destination, source) => {
            check_region(*size, source)?;
            check_region(*size, destination)?;
            copy_framebuffer_rect(*size, framebuffer, destination, source);
        }
        VncEvent::SetCursor(rect, _) => {
            let _ = outputs.send(RemoteDesktopOutput::Cursor {
                visible: rect.width != 0 && rect.height != 0,
                x: u32::from(rect.x),
                y: u32::from(rect.y),
            });
        }
        VncEvent::Text(value) => {
            let _ = outputs.send(RemoteDesktopOutput::Clipboard(value));
        }
        VncEvent::Error(message) => return Err(RemoteDesktopError::Protocol(message)),
        VncEvent::SetPixelFormat(_) | VncEvent::Bell => {}
        VncEvent::DesktopUpdate(_) => {}
        _ => {}
    }
    Ok(())
}

fn check_region(size: DesktopSize, rect: Rect) -> Result<(), RemoteDesktopError> {
    if u32::from(rect.x) + u32::from(rect.width) > size.width
        || u32::from(rect.y) + u32::from(rect.height) > size.height
    {
        return Err(RemoteDesktopError::Protocol(
            "VNC update exceeds the current viewport".into(),
        ));
    }
    Ok(())
}

fn frame_len(size: DesktopSize) -> usize {
    (size.width as usize)
        .saturating_mul(size.height as usize)
        .saturating_mul(4)
}

fn copy_rect(size: DesktopSize, framebuffer: &mut [u8], rect: Rect, data: &[u8]) {
    let width = size.width as usize;
    let height = size.height as usize;
    for row in 0..usize::from(rect.height) {
        let y = usize::from(rect.y).saturating_add(row);
        if y >= height {
            break;
        }
        let src_start = row
            .saturating_mul(usize::from(rect.width))
            .saturating_mul(4);
        let row_bytes = usize::from(rect.width).saturating_mul(4);
        let dst_start =
            (y.saturating_mul(width).saturating_add(usize::from(rect.x))).saturating_mul(4);
        if src_start >= data.len() || dst_start >= framebuffer.len() {
            continue;
        }
        let count = row_bytes
            .min(data.len() - src_start)
            .min(framebuffer.len() - dst_start);
        framebuffer[dst_start..dst_start + count]
            .copy_from_slice(&data[src_start..src_start + count]);
    }
}

fn copy_framebuffer_rect(
    size: DesktopSize,
    framebuffer: &mut [u8],
    destination: Rect,
    source: Rect,
) {
    let width = size.width as usize;
    let height = size.height as usize;
    let mut copy = vec![
        0;
        usize::from(source.width)
            .saturating_mul(usize::from(source.height))
            .saturating_mul(4)
    ];
    for row in 0..usize::from(source.height) {
        let y = usize::from(source.y).saturating_add(row);
        if y >= height {
            continue;
        }
        let start = (y
            .saturating_mul(width)
            .saturating_add(usize::from(source.x)))
        .saturating_mul(4);
        let dst = row
            .saturating_mul(usize::from(source.width))
            .saturating_mul(4);
        let count = (usize::from(source.width).saturating_mul(4))
            .min(framebuffer.len().saturating_sub(start))
            .min(copy.len().saturating_sub(dst));
        if count > 0 {
            copy[dst..dst + count].copy_from_slice(&framebuffer[start..start + count]);
        }
    }
    copy_rect(size, framebuffer, destination, &copy);
}

fn emit_frame(
    outputs: &UnboundedSender<RemoteDesktopOutput>,
    size: DesktopSize,
    framebuffer: &[u8],
) {
    let _ = outputs.send(RemoteDesktopOutput::Frame(DesktopFrame::new(
        size,
        super::protocol::PixelFormat::Bgra8,
        framebuffer.to_vec(),
    )));
}

fn emit_error(outputs: &UnboundedSender<RemoteDesktopOutput>, error: RemoteDesktopError) {
    let _ = outputs.send(RemoteDesktopOutput::Error(error));
}

#[cfg(test)]
#[path = "vnc/transport_tests.rs"]
mod transport_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_button_mask_preserves_button_and_wheel_bits() {
        assert_eq!(
            pointer_buttons(PointerEvent {
                x: 0,
                y: 0,
                button: Some(PointerButton::Left),
                pressed: true,
                wheel_delta: 0,
            }),
            1
        );
        assert_eq!(
            pointer_buttons(PointerEvent {
                x: 0,
                y: 0,
                button: None,
                pressed: false,
                wheel_delta: 1,
            }),
            8
        );
    }

    #[test]
    fn raw_rect_updates_are_copied_into_the_full_framebuffer() {
        let size = DesktopSize::new(3, 2);
        let mut framebuffer = vec![0; frame_len(size)];
        copy_rect(
            size,
            &mut framebuffer,
            Rect {
                x: 1,
                y: 1,
                width: 2,
                height: 1,
            },
            &[1, 2, 3, 4, 5, 6, 7, 8],
        );
        assert_eq!(&framebuffer[0..16], &[0; 16]);
        assert_eq!(&framebuffer[16..24], &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(framebuffer.len(), 24);
    }
}
