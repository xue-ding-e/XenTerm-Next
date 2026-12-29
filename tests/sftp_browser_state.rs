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
        Download {
            remote: String,
            local_dir: String,
            conflict: DownloadConflict,
        },
    }
}

#[path = "../src/sftp/browser_state.rs"]
mod browser_state;
