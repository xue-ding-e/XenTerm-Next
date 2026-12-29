//! Isolated desktop transport process. Only the parent app owns windows.
#![forbid(unsafe_code)]

mod transport;
#[path = "../../../src/remote_desktop/rdp_ipc.rs"]
mod wire;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    if std::env::args_os().nth(1).as_deref() != Some(std::ffi::OsStr::new("--stdio")) {
        eprintln!("This helper is started by the XenTerm desktop application.");
        std::process::exit(2);
    }
    if tokio::task::LocalSet::new()
        .run_until(transport::run())
        .await
        .is_err()
    {
        std::process::exit(1);
    }
}
