use crate::wire::{self, Request};
use ironrdp_client::{
    config::{Config, ConfigBuilder, Destination},
    output_channel,
    rdp::{RdpClient, RdpInputEvent, RdpOutputEvent},
};
use ironrdp_pdu::rdp::capability_sets::MajorPlatformType;
use ironrdp_tls::CertificateValidation;
use std::{
    io::{self, Read},
    time::Duration,
};
use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;
use zeroize::Zeroizing;

mod input;
#[cfg(test)]
mod tests;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid RDP pipe message")
}

fn requests() -> mpsc::Receiver<Request> {
    let (sender, receiver) = mpsc::channel(128);
    // Keep the blocking pipe read off the session executor. A reader blocked
    // on stdin must not hold up shutdown after the server closes.
    std::thread::spawn(move || {
        let mut pipe = io::stdin().lock();
        loop {
            let mut len = [0u8; 4];
            if pipe.read_exact(&mut len).is_err() {
                break;
            }
            let n = u32::from_le_bytes(len) as usize;
            if n == 0 || n > wire::MAX_REQUEST {
                break;
            }
            let mut bytes = Zeroizing::new(vec![0u8; n]);
            if pipe.read_exact(&mut bytes).is_err() {
                break;
            }
            let Ok(request) = serde_json::from_slice::<Request>(&bytes) else {
                break;
            };
            if sender.blocking_send(request).is_err() {
                break;
            }
        }
    });
    receiver
}

async fn frame(
    pipe: &mut (impl AsyncWrite + Unpin),
    dims: [u16; 6],
    buffer: Vec<u32>,
) -> io::Result<()> {
    let [w, h, x, y, rw, rh] = dims;
    if wire::dimensions(w, h).is_none()
        || wire::dimensions(rw, rh) != Some(buffer.len())
        || x.checked_add(rw).is_none_or(|v| v > w)
        || y.checked_add(rh).is_none_or(|v| v > h)
    {
        return Err(invalid());
    }
    let mut data = Vec::with_capacity(13 + buffer.len() * 4);
    data.push(wire::PATCH);
    for d in dims {
        data.extend_from_slice(&d.to_le_bytes());
    }
    for color in buffer {
        // IronRDP's desktop buffer contains 0x00RRGGBB per pixel.
        let [_, r, g, b] = color.to_be_bytes();
        data.extend_from_slice(&[r, g, b, 255]);
    }
    pipe.write_all(&data).await
}

fn session_config(open: &mut wire::Start) -> io::Result<Config> {
    if open.port == 0
        || open.host.is_empty()
        || open.user.trim().is_empty()
        || wire::dimensions(open.width, open.height).is_none()
    {
        return Err(invalid());
    }
    let platform = if cfg!(windows) {
        MajorPlatformType::WINDOWS
    } else if cfg!(target_os = "macos") {
        MajorPlatformType::OSX
    } else {
        MajorPlatformType::UNIX
    };
    let endpoint = Destination::from_parts(open.host.clone(), open.port);
    let (domain, user) = open.user.split_once('\\').unwrap_or(("", &open.user));
    let mut config = ConfigBuilder::new()
        .with_destination(endpoint)
        .with_platform(platform)
        .with_username(user)
        .with_password(std::mem::take(&mut open.password))
        .with_client_name("XenTerm")
        .with_client_build(1)
        .with_client_dir("C:\\")
        .with_desktop_width(open.width)
        .with_desktop_height(open.height)
        .with_desktop_scale_factor(open.scale.clamp(100, 500))
        .with_connection_timeout(Duration::from_secs(45))
        // 'tls' here is IronRDP's legacy graphical sign-in protocol switch.
        // Require NLA over TLS and platform certificate/name verification.
        .with_tls(false)
        .with_credssp(true)
        .with_certificate_validation(CertificateValidation::Strict);
    if !domain.is_empty() {
        config = config.with_domain(domain);
    }
    config.build().map_err(|_| invalid())
}

pub(super) async fn run() -> io::Result<()> {
    let mut pipe = tokio::io::stdout();
    pipe.write_all(&[wire::HELLO, wire::VERSION]).await?;
    pipe.flush().await?;
    let mut commands = requests();
    let Some(Request::Start(mut open)) = commands.recv().await else {
        return Err(invalid());
    };
    let cfg = session_config(&mut open)?;
    let (sink, mut output) = output_channel::output_channel(8);
    let client = RdpClient::new(cfg, sink).with_desktop_updates();
    let input = client.input_sender();
    let task = tokio::task::spawn_local(client.run());
    let mut read_only = open.read_only;
    let mut ready = false;
    let mut keys = input::Keyboard::default();
    loop {
        tokio::select! {
            command=commands.recv()=>{
                let Some(command)=command else{break};
                match command{
                    Request::Start(_)|Request::Close=>break,
                    Request::ReadOnly(value)=>{read_only=value;continue;}
                    _ if read_only||!ready=>continue,
                    _=>{}
                }
                let Some(event)=keys.map(command)else{continue};
                if input.try_send(event).is_err(){
                    pipe.write_u8(wire::ERROR).await?;
                    break;
                }
            }
            event=output.recv()=>{
                let Some(event)=event else{break};
                match event{
                    RdpOutputEvent::Connected if !ready=>{
                        ready=true;
                        pipe.write_u8(wire::READY).await?;
                    }
                    RdpOutputEvent::DesktopSize(size)=>{
                        if wire::dimensions(size.width,size.height).is_none(){return Err(invalid());}
                        pipe.write_u8(wire::EXTENT).await?;
                        pipe.write_u16_le(size.width).await?;
                        pipe.write_u16_le(size.height).await?;
                    }
                    RdpOutputEvent::Image{buffer,width,height}=>{
                        let (w,h)=(width.get(),height.get());
                        frame(&mut pipe,[w,h,0,0,w,h],buffer).await?;
                    }
                    RdpOutputEvent::DesktopUpdate(update)=>{
                        let (data,w,h,r)=update.into_parts();
                        let width=r.right.checked_sub(r.left).and_then(|n|n.checked_add(1)).ok_or_else(invalid)?;
                        let height=r.bottom.checked_sub(r.top).and_then(|n|n.checked_add(1)).ok_or_else(invalid)?;
                        frame(&mut pipe,[w.get(),h.get(),r.left,r.top,width,height],data).await?;
                    }
                    RdpOutputEvent::ConnectionFailure(_)=>{
                        // Do not echo connector diagnostics. They may contain host or account data.
                        pipe.write_u8(wire::ERROR).await?;
                        break;
                    }
                    _=>continue,
                }
                pipe.flush().await?;
            }
        }
    }
    input.request_close();
    pipe.write_u8(wire::CLOSED).await?;
    pipe.flush().await?;
    let _ = tokio::time::timeout(Duration::from_secs(2), task).await;
    Ok(())
}
