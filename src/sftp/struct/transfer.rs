use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use tokio::sync::mpsc::UnboundedSender;
use tokio::task::JoinHandle;

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

/// Commands sent to the SFTP worker task from the UI thread.
#[derive(Debug)]
pub enum SftpCommand {
    /// List the contents of a remote directory.
    ListDir(String),
    /// Refresh button: re-list the directory *and* re-sync the whole expanded
    /// left tree, so external/own changes (deleted/created dirs) show up without
    /// a reconnect (#189). Plain navigation uses `ListDir` to avoid the extra
    /// per-click tree round-trips.
    RefreshDir(String),
    /// Toggle a directory node in the tree (expand if collapsed, collapse if expanded).
    ToggleTreeNode(String),
    /// Download a remote file to a local directory.
    Download {
        /// Existing clients leave this unset. A queued file uses its own
        /// per-attempt ID for progress updates and cancellation.
        transfer_id: Option<String>,
        remote: String,
        local_dir: String,
        conflict: DownloadConflict,
    },
    /// Multi-select download (#100): tar the named entries under `remote_dir`
    /// into one archive on the remote, download it, then delete the temp.
    DownloadArchive {
        remote_dir: String,
        names: Vec<String>,
        local_dir: String,
    },
    /// Cancel an in-progress transfer by its id (#100). The partial local file
    /// (and any remote temp archive) are cleaned up.
    CancelTransfer(String),
    /// Upload a local file into a remote directory.
    Upload {
        local: PathBuf,
        remote_dir: String,
        cleanup_after: Option<PathBuf>,
    },
    /// Files dropped onto a captured remote directory. Unlike the legacy picker
    /// and editor paths, this never recurses, follows a local link or overwrites.
    UploadDropped {
        locals: Vec<PathBuf>,
        remote_dir: String,
    },
    /// One item in a UI-owned queue. Always use the exclusive-create path.
    UploadQueued {
        transfer_id: String,
        local: PathBuf,
        remote_dir: String,
    },
    /// Re-upload an externally edited temp file to its exact original path.
    /// The local name may include a host prefix, so deriving the remote name
    /// from it would overwrite the wrong file (#318).
    UploadEdited { local: PathBuf, remote: String },
    /// Copy remote entries from this session into another SFTP session.
    CopyTo {
        remotes: Vec<String>,
        target: UnboundedSender<SftpCommand>,
        target_dir: String,
    },
    /// Delete a remote file (falls back to removing an empty directory).
    Delete(String),
    /// Download a file to a temp dir and open it with the OS default app
    /// ("Open/Edit externally", #81). When `edit` is set, watch the temp copy
    /// and re-upload on every change.
    OpenTemp { remote: String, edit: bool },
    /// Rename / move a remote file or directory (#69).
    Rename { from: String, to: String },
    /// Change a remote path's permission bits (POSIX mode, e.g. 0o755) (#69).
    Chmod { path: String, mode: u32 },
    /// Create an empty remote directory (#69).
    MkDir(String),
    /// Create an empty remote file (#69).
    TouchFile(String),
    /// Read a remote file's text for the built-in viewer/editor (#70).
    ReadText { remote: String, edit: bool },
    /// Overwrite a remote file with text from the built-in editor (#70).
    WriteText { remote: String, content: String },
    /// Built-in editor write with a request-owned completion channel. A queued
    /// command is not a saved file; acknowledge only after WRITE/flush/CLOSE.
    WriteTextWithReply {
        remote: String,
        content: String,
        completion: tokio::sync::oneshot::Sender<Result<(), String>>,
    },
    /// A non-interactive mutation requested by the shared CLI/MCP automation
    /// layer. The completion channel is acknowledged only after the remote
    /// SFTP operation has returned, so a successful response never means that
    /// the request was merely queued.
    Automation {
        operation: SftpAutomationOperation,
        completion: tokio::sync::oneshot::Sender<Result<String, String>>,
    },
    /// Gracefully shut down the SFTP worker.
    Close,
}

#[derive(Debug)]
pub enum SftpAutomationOperation {
    Delete(String),
    Rename { from: String, to: String },
    Chmod { path: String, mode: u32 },
    MkDir(String),
    TouchFile(String),
    WriteText { remote: String, content: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadConflict {
    Replace,
    KeepBoth,
}

/// Handle retained by the UI to drive a running SFTP worker.
pub struct SftpHandle {
    pub commands: UnboundedSender<SftpCommand>,
    #[allow(dead_code)]
    pub join: JoinHandle<()>,
}

pub(crate) type SftpHandles = Arc<Mutex<HashMap<String, SftpHandle>>>;

/// Last terminal cwd followed by each SFTP panel.
pub(crate) type SftpLastCwd = Arc<Mutex<HashMap<String, String>>>;
