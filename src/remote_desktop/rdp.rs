//! Pipe adapter for the independently resolved IronRDP client. The child
//! has no listening socket and receives its connection details over stdin.
use super::rdp_ipc::{self as wire, Request, Start};
use super::{
    DesktopFrame, DesktopSize, PixelFormat, PointerButton, RemoteDesktopError as Error,
    RemoteDesktopInfo, RemoteDesktopInput as Input, RemoteDesktopOutput as Output,
    RemoteDesktopProtocol as Protocol, RemoteDesktopSession, SessionId,
};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::process::Command;
use tokio::runtime::Handle;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use zeroize::{Zeroize, Zeroizing};

pub struct RdpSession {
    id: SessionId,
    tx: UnboundedSender<Request>,
}
impl RemoteDesktopSession for RdpSession {
    fn protocol(&self) -> Protocol {
        Protocol::Rdp
    }
    fn session_id(&self) -> &SessionId {
        &self.id
    }
    fn close(&self) -> Result<(), Error> {
        self.tx.send(Request::Close).map_err(|_| Error::Closed)
    }
    fn set_read_only(&self, value: bool) -> Result<(), Error> {
        self.tx
            .send(Request::ReadOnly(value))
            .map_err(|_| Error::Closed)
    }
    fn send_input(&self, input: Input) -> Result<(), Error> {
        let req = match input {
            Input::Key(key) => Request::Key {
                code: key.code,
                pressed: key.pressed,
            },
            Input::Pointer(p) => Request::Mouse {
                x: p.x.min(u32::from(u16::MAX)) as u16,
                y: p.y.min(u32::from(u16::MAX)) as u16,
                button: match p.button {
                    Some(PointerButton::Left) => 1,
                    Some(PointerButton::Middle) => 2,
                    Some(PointerButton::Right) => 3,
                    _ => 0,
                },
                pressed: p.pressed,
                wheel: (p.wheel_delta.signum() * 120) as i16,
            },
            Input::Resize(size) => Request::Resize {
                width: size.width.clamp(200, 8192) as u16,
                height: size.height.clamp(200, 4320) as u16,
            },
            _ => return Err(Error::Unsupported("RDP input".into())),
        };
        self.tx.send(req).map_err(|_| Error::Closed)
    }
}

pub fn spawn_rdp(
    runtime: &Handle,
    id: impl Into<SessionId>,
    session: crate::config::Session,
) -> (RdpSession, UnboundedReceiver<Output>) {
    let id = id.into();
    let (tx, rx) = unbounded_channel();
    let (events, outputs) = unbounded_channel();
    let worker = id.clone();
    runtime.spawn(async move {
        if let Err(error) = run(worker, session, rx, &events).await {
            let _ = events.send(Output::Error(error));
        }
        let _ = events.send(Output::Disconnected);
    });
    (RdpSession { id, tx }, outputs)
}

fn stopped(_: std::io::Error) -> Error {
    Error::Transport("RDP 引擎的通信通道已关闭".into())
}
fn invalid() -> Error {
    Error::Protocol("RDP 画面数据格式不正确".into())
}

async fn send(pipe: &mut (impl AsyncWrite + Unpin), mut request: Request) -> Result<(), Error> {
    let bytes = Zeroizing::new(serde_json::to_vec(&request).map_err(|_| invalid())?);
    if let Request::Start(start) = &mut request {
        start.password.zeroize();
    }
    if bytes.len() > wire::MAX_REQUEST {
        return Err(invalid());
    }
    pipe.write_u32_le(bytes.len() as u32)
        .await
        .map_err(stopped)?;
    pipe.write_all(&bytes).await.map_err(stopped)?;
    pipe.flush().await.map_err(stopped)
}

async fn run(
    id: SessionId,
    session: crate::config::Session,
    mut input: UnboundedReceiver<Request>,
    events: &UnboundedSender<Output>,
) -> Result<(), Error> {
    if !session.proxy.trim().is_empty()
        || !session.jump_session_id.trim().is_empty()
        || !session.jump_session_ids.is_empty()
    {
        return Err(Error::Unsupported("无法通过此路由连接 RDP".into()));
    }
    let exe = std::env::current_exe()
        .map_err(stopped)?
        .with_file_name(format!("xenterm-rdp{}", std::env::consts::EXE_SUFFIX));
    // Never search PATH or the working directory for a credential recipient.
    if !exe.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return Err(Error::Transport(
            "请将配套的 xenterm-rdp 程序放在 XenTerm 同一目录".into(),
        ));
    }
    let mut cmd = Command::new(exe);
    cmd.arg("--stdio")
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    let mut child = cmd
        .spawn()
        .map_err(|_| Error::Transport("无法启动 RDP 引擎".into()))?;
    let mut pipe = child.stdin.take().ok_or_else(invalid)?;
    let mut output = child.stdout.take().ok_or_else(invalid)?;
    let mut hello = [0u8; 2];
    tokio::time::timeout(Duration::from_secs(8), output.read_exact(&mut hello))
        .await
        .map_err(|_| Error::Transport("RDP 引擎启动超时".into()))?
        .map_err(stopped)?;
    if hello != [wire::HELLO, wire::VERSION] {
        return Err(Error::Protocol("RDP 引擎版本不匹配".into()));
    }
    let prefs = session.remote_display;
    let first = Request::Start(Start {
        host: session.host,
        port: session.port,
        user: session.user,
        password: session.password.as_str().to_owned(),
        width: prefs.width,
        height: prefs.height,
        scale: prefs.scale.into(),
        read_only: prefs.read_only,
    });
    send(&mut pipe, first).await?;
    let mut stream = Box::pin(read_frames(id, output, events));
    let result = loop {
        tokio::select! {
            result=&mut stream=>break result,
            _=events.closed()=>break Ok(()),
            next=input.recv()=>{
                if matches!(next,None|Some(Request::Close)){
                    let _=send(&mut pipe,Request::Close).await;
                    break Ok(());
                }
                if let Some(request)=next{
                    send(&mut pipe,request).await?;
                }
            }
        }
    };
    drop(pipe);
    drop(stream);
    if tokio::time::timeout(Duration::from_secs(3), child.wait())
        .await
        .is_err()
    {
        let _ = child.kill().await;
    }
    result
}

async fn read_frames(
    id: SessionId,
    mut pipe: impl AsyncRead + Unpin,
    events: &UnboundedSender<Output>,
) -> Result<(), Error> {
    let mut size = DesktopSize::new(0, 0);
    let mut pixels = Vec::new();
    let mut activated = false;
    loop {
        match pipe.read_u8().await.map_err(stopped)? {
            wire::READY if !activated => {
                activated = true;
                events
                    .send(Output::Connected(RemoteDesktopInfo {
                        session_id: id.clone(),
                        protocol: Protocol::Rdp,
                        size,
                    }))
                    .map_err(|_| Error::Closed)?;
            }
            wire::EXTENT => {
                let w = pipe.read_u16_le().await.map_err(stopped)?;
                let h = pipe.read_u16_le().await.map_err(stopped)?;
                wire::dimensions(w, h).ok_or_else(invalid)?;
                let next = DesktopSize::new(w.into(), h.into());
                if next != size {
                    pixels.clear();
                    size = next;
                }
                events
                    .send(Output::Resized(size))
                    .map_err(|_| Error::Closed)?;
            }
            wire::PATCH => {
                let mut dims = [0u16; 6];
                for d in &mut dims {
                    *d = pipe.read_u16_le().await.map_err(stopped)?;
                }
                let [w, h, x, y, rw, rh] = dims;
                let n = wire::dimensions(w, h).ok_or_else(invalid)?;
                let count = wire::dimensions(rw, rh).ok_or_else(invalid)?;
                if x.checked_add(rw).is_none_or(|v| v > w)
                    || y.checked_add(rh).is_none_or(|v| v > h)
                {
                    return Err(invalid());
                }
                let next = DesktopSize::new(w.into(), h.into());
                if size != next || pixels.len() != 4 * n {
                    size = next;
                    pixels = vec![0; 4 * n];
                }
                let mut patch = vec![0; 4 * count];
                pipe.read_exact(&mut patch).await.map_err(stopped)?;
                let pitch = 4 * usize::from(w);
                for (i, row) in patch.chunks_exact(4 * usize::from(rw)).enumerate() {
                    let start = pitch * (usize::from(y) + i) + 4 * usize::from(x);
                    pixels[start..start + row.len()].copy_from_slice(row);
                }
                events
                    .send(Output::Frame(DesktopFrame::new(
                        size,
                        PixelFormat::Rgba8,
                        pixels.clone(),
                    )))
                    .map_err(|_| Error::Closed)?;
            }
            wire::ERROR => {
                return Err(Error::Transport(
                    "RDP 连接失败，请核对地址、系统信任的证书和登录信息".into(),
                ))
            }
            wire::CLOSED if activated => return Ok(()),
            wire::CLOSED => return Err(Error::Transport("RDP 连接在激活桌面之前关闭".into())),
            _ => return Err(invalid()),
        }
    }
}
