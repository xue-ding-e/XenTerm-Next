//! Pure SFTP browser-state tests.
//!
//! The application is a binary crate, so this test includes the independent
//! browser module with the two small existing-protocol shapes it consumes.
//! No worker, socket, profile, or UI is started.

mod session {
    pub mod protocol {
        #[derive(Clone, Debug)]
        pub struct RemoteEntry {
            pub name: String,
            pub full_path: String,
            pub is_dir: bool,
            pub size: u64,
            pub modified: u32,
            pub mode: u32,
        }
    }
}

mod transfer {
    use std::path::PathBuf;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum DownloadConflict {
        Replace,
        KeepBoth,
    }

    #[derive(Debug)]
    pub enum SftpCommand {
        Upload {
            local: PathBuf,
            remote_dir: String,
            cleanup_after: Option<PathBuf>,
        },
        UploadQueued {
            transfer_id: String,
            local: PathBuf,
            remote_dir: String,
        },
        Download {
            transfer_id: Option<String>,
            remote: String,
            local_dir: String,
            conflict: DownloadConflict,
        },
    }
}

#[path = "../src/sftp/browser_state.rs"]
mod browser_state;

#[test]
fn retries_generate_distinct_worker_ids_in_both_directions() {
    use browser_state::{TransferJob, TransferRequest, TransferState};
    use transfer::{DownloadConflict, SftpCommand};
    for request in [
        TransferRequest::upload("local.txt", "/home/demo"),
        TransferRequest::download("/home/demo/remote.txt", "out", DownloadConflict::KeepBoth),
    ] {
        let mut job = TransferJob {
            id: "row".into(),
            request,
            state: TransferState::Running,
            attempts: 1,
            retry_count: 0,
            last_error: None,
        };
        for attempt in [1, 2] {
            job.attempts = attempt;
            match job.queued_command() {
                SftpCommand::UploadQueued { transfer_id, .. }
                | SftpCommand::Download {
                    transfer_id: Some(transfer_id),
                    ..
                } => {
                    assert_eq!(transfer_id, format!("row:{attempt}"));
                }
                _ => panic!("queued transfer lost its attempt ID"),
            }
        }
    }
}
