//! No network, SSH module, profile or external RFB server required.
use super::*;
use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio::sync::oneshot;
use tokio::time::timeout;

const LIMIT: Duration = Duration::from_secs(3);

#[tokio::test]
async fn close_cancels_pending_route_before_rfb_authentication() {
    let (started, ready) = oneshot::channel();
    let (guard, dropped) = oneshot::channel::<()>();
    let connect = async move {
        started.send(()).unwrap();
        let stream = std::future::pending::<DuplexStream>().await;
        Ok((stream, guard))
    };
    let (session, mut outputs) = spawn_vnc_with_transport(
        &Handle::current(),
        "pending",
        connect,
        async { panic!("unexpected RFB credentials request") },
        VncOptions::default(),
    );
    timeout(LIMIT, ready).await.unwrap().unwrap();
    session.close().unwrap();
    assert!(timeout(LIMIT, dropped).await.unwrap().is_err());
    assert!(matches!(
        timeout(LIMIT, outputs.recv()).await.unwrap(),
        Some(RemoteDesktopOutput::Disconnected)
    ));
    assert!(timeout(LIMIT, outputs.recv()).await.unwrap().is_none());
}

#[tokio::test]
async fn route_error_fails_closed_without_rfb() {
    let (_session, mut outputs) = spawn_vnc_with_transport(
        &Handle::current(),
        "failed",
        async { Err::<(DuplexStream, ()), _>(RemoteDesktopError::Transport("blocked".into())) },
        async { panic!("unexpected RFB credentials request") },
        VncOptions::default(),
    );
    assert!(matches!(
        timeout(LIMIT, outputs.recv()).await.unwrap(),
        Some(RemoteDesktopOutput::Error(RemoteDesktopError::Transport(reason))) if reason == "blocked"
    ));
    assert!(matches!(
        timeout(LIMIT, outputs.recv()).await.unwrap(),
        Some(RemoteDesktopOutput::Disconnected)
    ));
}

#[tokio::test]
async fn route_guard_survives_rfb_handshake_until_output_is_dropped() {
    timeout(LIMIT, async {
        let (stream, mut server) = duplex(4096);
        let (guard, mut dropped) = oneshot::channel::<()>();
        let (_session, mut outputs) = spawn_vnc_with_transport(
            &Handle::current(),
            "stream",
            async move { Ok((stream, guard)) },
            async { panic!("no authentication negotiated") },
            VncOptions::default(),
        );
        server.write_all(b"RFB 003.008\n").await.unwrap();
        server.read_exact(&mut [0; 12]).await.unwrap();
        server.write_all(&[1, 1]).await.unwrap();
        assert_eq!(server.read_u8().await.unwrap(), 1);
        server.write_u32(0).await.unwrap();
        assert_eq!(server.read_u8().await.unwrap(), 1);
        server
            .write_all(&[
                0, 2, 0, 1, // size
                32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0, 0, 0, 0, 1, b'x',
            ])
            .await
            .unwrap();
        assert!(matches!(
            outputs.recv().await,
            Some(RemoteDesktopOutput::Connected(_))
        ));
        assert!(matches!(
            dropped.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        ));
        drop(outputs);
        assert!(dropped.await.is_err());
    })
    .await
    .unwrap();
}
