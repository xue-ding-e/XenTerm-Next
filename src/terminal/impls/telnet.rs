//! Telnet session worker (issue #17).
//!
//! Like [`crate::terminal::serial`], this mirrors [`crate::ssh::spawn_session`]'s public
//! surface so the terminal UI is reused unchanged. Telnet is just a TCP byte
//! stream with in-band option negotiation (RFC 854/855), so the worker:
//!
//! * strips IAC command sequences out of the data stream before it reaches the
//!   terminal,
//! * answers option negotiation with a minimal, conservative policy (let the
//!   server echo and run in character mode; advertise our window size),
//! * doubles `0xFF` bytes in user input as the protocol requires,
//! * re-sends NAWS (window size) on every terminal resize.
//!
//! There is no SFTP and no resource monitor — a Telnet console is a raw pipe.

use anyhow::{Context, Result};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};

use crate::config::Session;
use crate::i18n::t;
use crate::session::protocol::{ProcessKillResult, SessionCommand, SessionEvent, SessionHandle};

// Telnet protocol bytes (RFC 854).
const IAC: u8 = 255;
const DONT: u8 = 254;
const DO: u8 = 253;
const WONT: u8 = 252;
const WILL: u8 = 251;
const SB: u8 = 250;
const SE: u8 = 240;

// Options we care about.
const OPT_ECHO: u8 = 1;
const OPT_SGA: u8 = 3; // suppress go-ahead → character-at-a-time mode
const OPT_NAWS: u8 = 31; // negotiate about window size

pub fn spawn_telnet_session(
    runtime: &tokio::runtime::Handle,
    tab_id: String,
    session: Session,
    initial_cols: u32,
    initial_rows: u32,
) -> (SessionHandle, UnboundedReceiver<SessionEvent>) {
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel::<SessionCommand>();
    let (evt_tx, evt_rx) = mpsc::unbounded_channel::<SessionEvent>();

    let evt_for_task = evt_tx.clone();
    let join = runtime.spawn(async move {
        if let Err(err) = run_telnet(
            session,
            cmd_rx,
            evt_for_task.clone(),
            initial_cols,
            initial_rows,
        )
        .await
        {
            let _ = evt_for_task.send(SessionEvent::Closed(format!("{err:#}")));
        }
    });

    (
        SessionHandle {
            tab_id,
            commands: cmd_tx,
            join,
        },
        evt_rx,
    )
}

/// Incoming-byte parser state for stripping IAC sequences.
enum TnState {
    Data,
    Iac,
    Opt(u8), // saw IAC <DO/DONT/WILL/WONT>, awaiting option byte
    /// Inside subnegotiation, awaiting IAC; the payload length is counted so
    /// a server that never sends IAC SE cannot swallow output forever.
    Sub(usize),
    /// Inside subnegotiation, saw IAC (awaiting SE), still carrying the
    /// payload length seen so far.
    SubIac(usize),
}

/// A subnegotiation longer than this is a broken or hostile server: give up
/// waiting for its terminator and go back to treating bytes as data, instead of
/// discarding the session's output indefinitely (audit L-14).
const MAX_SUBNEGOTIATION: usize = 64 * 1024;

fn naws_subneg(cols: u32, rows: u32) -> Vec<u8> {
    let w = (cols.clamp(1, u16::MAX as u32)) as u16;
    let h = (rows.clamp(1, u16::MAX as u32)) as u16;
    let mut v = vec![IAC, SB, OPT_NAWS];
    // Width / height are 16-bit; any 255 byte inside must be doubled.
    for b in [
        (w >> 8) as u8,
        (w & 0xff) as u8,
        (h >> 8) as u8,
        (h & 0xff) as u8,
    ] {
        v.push(b);
        if b == IAC {
            v.push(IAC);
        }
    }
    v.extend_from_slice(&[IAC, SE]);
    v
}

/// Open the transport without negotiating a terminal or sending any data.
pub(crate) async fn connect_telnet(
    session: &Session,
    events: &UnboundedSender<SessionEvent>,
) -> Result<TcpStream> {
    let host = session.host.trim().to_string();
    let port = if session.port == 0 { 23 } else { session.port };
    let addr = format!("{host}:{port}");

    let _ = events.send(SessionEvent::Status(format!(
        "{} {} ...",
        t("Telnet 连接中", "Telnet connecting"),
        addr
    )));

    // Direct, or tunnel through a SOCKS5 / HTTP proxy (reuses issue #7 plumbing).
    let stream = match crate::ssh::proxy::resolve(&session.proxy)? {
        Some(p) => {
            let _ = events.send(SessionEvent::Status(format!(
                "{} {} → {}",
                t("经代理连接", "via proxy"),
                crate::ssh::proxy::describe(&p),
                addr
            )));
            crate::ssh::proxy::connect(&p, &host, port)
                .await
                .with_context(|| format!("proxy connect to {addr} failed"))?
        }
        None => TcpStream::connect((host.as_str(), port))
            .await
            .with_context(|| format!("connect {addr} failed"))?,
    };
    let _ = stream.set_nodelay(true);
    Ok(stream)
}

async fn run_telnet(
    session: Session,
    mut commands: UnboundedReceiver<SessionCommand>,
    events: UnboundedSender<SessionEvent>,
    initial_cols: u32,
    initial_rows: u32,
) -> Result<()> {
    let stream = connect_telnet(&session, &events).await?;
    let addr = format!(
        "{}:{}",
        session.host.trim(),
        if session.port == 0 { 23 } else { session.port }
    );

    let _ = events.send(SessionEvent::Connected);
    let _ = events.send(SessionEvent::Status(format!(
        "{} {}",
        t("已连接", "Connected"),
        addr
    )));

    let (mut rd, mut wr) = tokio::io::split(stream);

    // Proactively advertise the options we support: we will suppress go-ahead
    // and report our window size. Most gear replies DO and starts echoing.
    let mut hello = vec![IAC, WILL, OPT_SGA, IAC, WILL, OPT_NAWS];
    hello.extend_from_slice(&naws_subneg(initial_cols, initial_rows));
    wr.write_all(&hello).await.context("telnet write hello")?;
    wr.flush().await.ok();

    let mut state = TnState::Data;
    let mut buf = [0u8; 4096];
    // Strip the protocol bytes before character decoding. A multibyte
    // character may be split around a negotiation or across TCP reads.
    let mut codec = crate::terminal::TerminalEncoding::new(&session.encoding);

    loop {
        tokio::select! {
            cmd = commands.recv() => {
                match cmd {
                    Some(SessionCommand::RawInput(bytes)) => {
                        // Never log keystroke bytes — they can be passwords (#15).
                        tracing::debug!("telnet write len={} bytes", bytes.len());
                        // Escape IAC (0xFF) in user data per RFC 854.
                        let encoded = codec.encode(&bytes);
                        let mut out = Vec::with_capacity(encoded.len());
                        for b in encoded {
                            out.push(b);
                            if b == IAC { out.push(IAC); }
                        }
                        if wr.write_all(&out).await.is_err() {
                            let _ = events.send(SessionEvent::Closed(
                                t("写入失败", "write failed").into()));
                            break;
                        }
                        let _ = wr.flush().await;
                    }
                    Some(SessionCommand::Resize(cols, rows)) => {
                        let _ = wr.write_all(&naws_subneg(cols, rows)).await;
                        let _ = wr.flush().await;
                    }
                    Some(SessionCommand::AddTunnel { .. })
                    | Some(SessionCommand::StopTunnel(_))
                    | Some(SessionCommand::SetResourceMonitoring(_)) => {}
                    Some(SessionCommand::KillProcess { reply, .. }) => {
                        let _ = reply.send(ProcessKillResult {
                            success: false,
                            message: t("Telnet 不支持远程进程操作", "Remote process control is unavailable for Telnet sessions").into(),
                        });
                    }
                    Some(SessionCommand::Close) | None => break,
                }
            }
            r = rd.read(&mut buf) => {
                match r {
                    Ok(0) => break, // peer closed
                    Ok(n) => {
                        let mut data = Vec::with_capacity(n);
                        let mut replies: Vec<u8> = Vec::new();
                        process_incoming(&buf[..n], &mut state, &mut data, &mut replies);
                        if !replies.is_empty() {
                            let _ = wr.write_all(&replies).await;
                            let _ = wr.flush().await;
                        }
                        if !data.is_empty() {
                            let text = codec.decode(&data);
                            if !text.is_empty() {
                                let _ = events.send(SessionEvent::Output(text));
                            }
                        }
                    }
                    Err(e) => {
                        let _ = events.send(SessionEvent::Closed(format!(
                            "{}: {e}", t("读取错误", "read error"))));
                        break;
                    }
                }
            }
        }
    }

    let _ = events.send(SessionEvent::Closed(
        t("连接已关闭", "connection closed").into(),
    ));
    Ok(())
}

/// Feed `input` through the IAC state machine: plain bytes accumulate into
/// `data`, and any negotiation responses we owe go into `replies`.
fn process_incoming(input: &[u8], state: &mut TnState, data: &mut Vec<u8>, replies: &mut Vec<u8>) {
    for &b in input {
        match *state {
            TnState::Data => {
                if b == IAC {
                    *state = TnState::Iac;
                } else {
                    data.push(b);
                }
            }
            TnState::Iac => match b {
                IAC => {
                    // Escaped 0xFF literal in the data stream.
                    data.push(IAC);
                    *state = TnState::Data;
                }
                DO | DONT | WILL | WONT => *state = TnState::Opt(b),
                SB => *state = TnState::Sub(0),
                // Standalone commands (GA, NOP, DM, …) — ignore.
                _ => *state = TnState::Data,
            },
            TnState::Opt(cmd) => {
                respond_negotiation(cmd, b, replies);
                *state = TnState::Data;
            }
            TnState::Sub(seen) => {
                // Skip subnegotiation payload until IAC SE.
                if b == IAC {
                    *state = TnState::SubIac(seen);
                } else if seen >= MAX_SUBNEGOTIATION {
                    tracing::warn!(
                        "telnet sub-negotiation exceeded {MAX_SUBNEGOTIATION} bytes without \
                         IAC SE; treating the stream as data again"
                    );
                    *state = TnState::Data;
                } else {
                    *state = TnState::Sub(seen + 1);
                }
            }
            TnState::SubIac(seen) => {
                // IAC SE ends the block; IAC IAC is an escaped data byte we drop
                // (we don't interpret any subnegotiation payloads).
                if b == SE {
                    *state = TnState::Data;
                } else {
                    *state = TnState::Sub(seen + 1);
                }
            }
        }
    }
}

/// Conservative negotiation policy. Returns nothing; appends a 3-byte reply.
fn respond_negotiation(cmd: u8, opt: u8, replies: &mut Vec<u8>) {
    match cmd {
        // Server asks us to enable an option.
        DO => {
            let accept = matches!(opt, OPT_SGA | OPT_NAWS);
            replies.extend_from_slice(&[IAC, if accept { WILL } else { WONT }, opt]);
        }
        // Server tells us to disable — always agree.
        DONT => replies.extend_from_slice(&[IAC, WONT, opt]),
        // Server offers to enable an option on its side.
        WILL => {
            // Let the server echo and run in character mode; refuse the rest.
            let accept = matches!(opt, OPT_ECHO | OPT_SGA);
            replies.extend_from_slice(&[IAC, if accept { DO } else { DONT }, opt]);
        }
        // Server says it won't — acknowledge.
        WONT => replies.extend_from_slice(&[IAC, DONT, opt]),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feed `input` starting from `Data`, returning what reached the screen.
    fn drain(input: &[u8]) -> (TnState, Vec<u8>) {
        let mut state = TnState::Data;
        let mut data = Vec::new();
        let mut replies = Vec::new();
        process_incoming(input, &mut state, &mut data, &mut replies);
        (state, data)
    }

    #[test]
    fn a_subnegotiation_ends_normally_on_iac_se() {
        // IAC SB <opt> payload IAC SE, then text.
        let input = [IAC, SB, 24, 1, 2, 3, IAC, SE, b'x'];
        let (state, data) = drain(&input);
        assert!(matches!(state, TnState::Data));
        assert_eq!(data, b"x");
    }

    #[test]
    fn telnet_keeps_characters_split_across_negotiation_and_reads() {
        for label in ["GBK", "UTF-8"] {
            let mut codec = crate::terminal::TerminalEncoding::new(label);
            let encoded = codec.encode("中文".as_bytes());
            let mut state = TnState::Data;
            let mut replies = Vec::new();
            let mut output = String::new();
            for byte in [encoded[0], IAC, WILL, OPT_ECHO].into_iter()
                .chain(encoded[1..].iter().copied())
            {
                let mut data = Vec::new();
                process_incoming(&[byte], &mut state, &mut data, &mut replies);
                output.push_str(&codec.decode(&data));
            }
            assert_eq!(output, "中文");
            assert_eq!(replies, [IAC, DO, OPT_ECHO]);
        }
    }

    #[test]
    fn an_ended_subnegotiation_stops_swallowing_output() {
        // A server that opens SB and never sends IAC SE must not be able to
        // swallow output forever: past the cap the stream is data again.
        let mut input = vec![IAC, SB, 42];
        input.extend(std::iter::repeat(b'p').take(MAX_SUBNEGOTIATION + 16));
        input.extend_from_slice(b"after");
        let (state, data) = drain(&input);
        assert!(matches!(state, TnState::Data));
        assert!(
            data.ends_with(b"after"),
            "the tail must reach the screen, got {:?}",
            String::from_utf8_lossy(&data)
        );
    }
}
