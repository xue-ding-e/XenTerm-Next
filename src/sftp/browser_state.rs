//! Pure state and command helpers for a Rune-friendly SFTP browser.
//!
//! This module deliberately does not perform I/O.  The UI can use
//! [`SftpBrowserState`] to model navigation, filtering, selection and transfer
//! lifecycle, then hand a queued request to the existing SFTP worker through
//! [`TransferRequest::to_worker_command`].

use std::collections::BTreeSet;
use std::path::PathBuf;

use crate::session::protocol::RemoteEntry;

use super::transfer::{DownloadConflict, SftpCommand};

/// Normalize an absolute-looking POSIX remote path without touching the
/// remote server.
///
/// Empty components and `.` are removed, `..` never climbs above `/`, and
/// relative input is anchored at `/`.  This is lexical normalization only. It
/// intentionally does not resolve symlinks or expand `~`.
pub fn normalize_remote_path(path: &str) -> String {
    let mut components = Vec::new();

    for component in path.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                components.pop();
            }
            component => components.push(component),
        }
    }

    if components.is_empty() {
        "/".to_string()
    } else {
        format!("/{}", components.join("/"))
    }
}

/// A logical transfer request owned by the browser queue.
///
/// The request is data only.  Calling [`Self::to_worker_command`] creates the
/// existing worker message and still leaves execution to the caller.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransferRequest {
    Upload {
        local: PathBuf,
        remote_dir: String,
    },
    Download {
        remote: String,
        local_dir: PathBuf,
        conflict: DownloadConflict,
    },
}

impl TransferRequest {
    pub fn upload(local: impl Into<PathBuf>, remote_dir: &str) -> Self {
        Self::Upload {
            local: local.into(),
            remote_dir: normalize_remote_path(remote_dir),
        }
    }

    pub fn download(
        remote: &str,
        local_dir: impl Into<PathBuf>,
        conflict: DownloadConflict,
    ) -> Self {
        Self::Download {
            remote: normalize_remote_path(remote),
            local_dir: local_dir.into(),
            conflict,
        }
    }

    /// Convert this pure request into the already existing worker command.
    pub fn to_worker_command(&self) -> SftpCommand {
        match self {
            Self::Upload { local, remote_dir } => SftpCommand::Upload {
                local: local.clone(),
                remote_dir: remote_dir.clone(),
                cleanup_after: None,
            },
            Self::Download {
                remote,
                local_dir,
                conflict,
            } => SftpCommand::Download {
                transfer_id: None,
                remote: remote.clone(),
                local_dir: local_dir.to_string_lossy().into_owned(),
                conflict: *conflict,
            },
        }
    }
}

/// Lifecycle state for one queued transfer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferState {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

/// A transfer row suitable for a Rune queue/table projection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferJob {
    pub id: String,
    pub request: TransferRequest,
    pub state: TransferState,
    /// Number of worker attempts, including the current or last attempt.
    pub attempts: u32,
    /// Number of times a failed job has been explicitly put back in the queue.
    pub retry_count: u32,
    /// The latest failure reason, retained until the next successful attempt.
    pub last_error: Option<String>,
}

impl TransferJob {
    /// A retry keeps the UI row but cannot consume an old worker's final
    /// update, or have its cancellation token removed by the previous task.
    pub fn attempt_id(&self) -> String {
        format!("{}:{}", self.id, self.attempts)
    }

    pub fn queued_command(&self) -> SftpCommand {
        match &self.request {
            TransferRequest::Upload { local, remote_dir } => SftpCommand::UploadQueued {
                transfer_id: self.attempt_id(),
                local: local.clone(),
                remote_dir: remote_dir.clone(),
            },
            TransferRequest::Download { remote, local_dir, conflict } => SftpCommand::Download {
                transfer_id: Some(self.attempt_id()),
                remote: remote.clone(),
                local_dir: local_dir.to_string_lossy().into_owned(),
                conflict: *conflict,
            },
        }
    }

    pub fn can_retry(&self) -> bool {
        self.state == TransferState::Failed
    }

    pub fn is_finished(&self) -> bool {
        matches!(
            self.state,
            TransferState::Succeeded | TransferState::Cancelled
        )
    }
}

/// Errors for invalid queue state transitions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransferTransitionError {
    NotFound(String),
    InvalidState {
        id: String,
        state: TransferState,
        action: &'static str,
    },
}

/// In-memory transfer queue. It is intentionally independent from Tokio and
/// from the network worker, which makes queue rendering and retry behavior
/// deterministic and straightforward to test.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TransferQueue {
    jobs: Vec<TransferJob>,
    next_id: u64,
}

impl TransferQueue {
    pub fn jobs(&self) -> &[TransferJob] {
        &self.jobs
    }

    pub fn job(&self, id: &str) -> Option<&TransferJob> {
        self.jobs.iter().find(|job| job.id == id)
    }

    pub fn enqueue(&mut self, request: TransferRequest) -> String {
        self.next_id += 1;
        let id = format!("transfer-{}", self.next_id);
        self.jobs.push(TransferJob {
            id: id.clone(),
            request,
            state: TransferState::Queued,
            attempts: 0,
            retry_count: 0,
            last_error: None,
        });
        id
    }

    pub fn enqueue_upload(&mut self, local: impl Into<PathBuf>, remote_dir: &str) -> String {
        self.enqueue(TransferRequest::upload(local, remote_dir))
    }

    pub fn enqueue_download(
        &mut self,
        remote: &str,
        local_dir: impl Into<PathBuf>,
        conflict: DownloadConflict,
    ) -> String {
        self.enqueue(TransferRequest::download(remote, local_dir, conflict))
    }

    pub fn start(&mut self, id: &str) -> Result<(), TransferTransitionError> {
        let job = self.find_mut(id)?;
        if job.state != TransferState::Queued {
            return Err(TransferTransitionError::InvalidState {
                id: id.to_string(),
                state: job.state,
                action: "start",
            });
        }
        job.state = TransferState::Running;
        job.attempts += 1;
        Ok(())
    }

    pub fn succeed(&mut self, id: &str) -> Result<(), TransferTransitionError> {
        let job = self.find_mut(id)?;
        if job.state != TransferState::Running {
            return Err(TransferTransitionError::InvalidState {
                id: id.to_string(),
                state: job.state,
                action: "succeed",
            });
        }
        job.state = TransferState::Succeeded;
        job.last_error = None;
        Ok(())
    }

    pub fn fail(
        &mut self,
        id: &str,
        error: impl Into<String>,
    ) -> Result<(), TransferTransitionError> {
        let job = self.find_mut(id)?;
        if job.state != TransferState::Running {
            return Err(TransferTransitionError::InvalidState {
                id: id.to_string(),
                state: job.state,
                action: "fail",
            });
        }
        job.state = TransferState::Failed;
        job.last_error = Some(error.into());
        Ok(())
    }

    pub fn retry(&mut self, id: &str) -> Result<(), TransferTransitionError> {
        let job = self.find_mut(id)?;
        if job.state != TransferState::Failed {
            return Err(TransferTransitionError::InvalidState {
                id: id.to_string(),
                state: job.state,
                action: "retry",
            });
        }
        job.state = TransferState::Queued;
        job.retry_count += 1;
        Ok(())
    }

    pub fn cancel(&mut self, id: &str) -> Result<(), TransferTransitionError> {
        let job = self.find_mut(id)?;
        match job.state {
            TransferState::Queued | TransferState::Running | TransferState::Failed => {
                job.state = TransferState::Cancelled;
                Ok(())
            }
            state => Err(TransferTransitionError::InvalidState {
                id: id.to_string(),
                state,
                action: "cancel",
            }),
        }
    }

    pub fn pending(&self) -> impl Iterator<Item = &TransferJob> {
        self.jobs
            .iter()
            .filter(|job| matches!(job.state, TransferState::Queued | TransferState::Running))
    }

    pub fn clear_finished(&mut self) {
        self.jobs.retain(|job| !job.is_finished());
    }

    fn find_mut(&mut self, id: &str) -> Result<&mut TransferJob, TransferTransitionError> {
        self.jobs
            .iter_mut()
            .find(|job| job.id == id)
            .ok_or_else(|| TransferTransitionError::NotFound(id.to_string()))
    }
}

/// Pure SFTP browser state for one session tab.
#[derive(Clone, Debug)]
pub struct SftpBrowserState {
    current_path: String,
    history: Vec<String>,
    history_index: usize,
    entries: Vec<RemoteEntry>,
    search_query: String,
    selected: BTreeSet<String>,
    transfer_queue: TransferQueue,
}

impl Default for SftpBrowserState {
    fn default() -> Self {
        Self::new("/")
    }
}

impl SftpBrowserState {
    pub fn new(path: &str) -> Self {
        let current_path = normalize_remote_path(path);
        Self {
            history: vec![current_path.clone()],
            current_path,
            history_index: 0,
            entries: Vec::new(),
            search_query: String::new(),
            selected: BTreeSet::new(),
            transfer_queue: TransferQueue::default(),
        }
    }

    pub fn current_path(&self) -> &str {
        &self.current_path
    }

    pub fn history(&self) -> &[String] {
        &self.history
    }

    pub fn can_go_back(&self) -> bool {
        self.history_index > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.history_index + 1 < self.history.len()
    }

    /// Visit a new directory and clear stale listing/search/selection state.
    /// Returns `false` when the normalized path is already current.
    pub fn navigate_to(&mut self, path: &str) -> bool {
        let path = normalize_remote_path(path);
        if path == self.current_path {
            return false;
        }

        self.history.truncate(self.history_index + 1);
        self.history.push(path.clone());
        self.history_index = self.history.len() - 1;
        self.current_path = path;
        self.reset_listing_state();
        true
    }

    pub fn go_back(&mut self) -> Option<String> {
        if !self.can_go_back() {
            return None;
        }
        self.history_index -= 1;
        self.current_path = self.history[self.history_index].clone();
        self.reset_listing_state();
        Some(self.current_path.clone())
    }

    pub fn go_forward(&mut self) -> Option<String> {
        if !self.can_go_forward() {
            return None;
        }
        self.history_index += 1;
        self.current_path = self.history[self.history_index].clone();
        self.reset_listing_state();
        Some(self.current_path.clone())
    }

    /// Install a listing only when it belongs to the current directory.
    /// Returning `false` protects the UI from an out-of-order network response.
    pub fn set_entries(&mut self, path: &str, entries: Vec<RemoteEntry>) -> bool {
        if normalize_remote_path(path) != self.current_path {
            return false;
        }
        self.entries = entries;
        self.selected.clear();
        true
    }

    pub fn entries(&self) -> &[RemoteEntry] {
        &self.entries
    }

    pub fn set_search_query(&mut self, query: impl Into<String>) {
        self.search_query = query.into();
    }

    pub fn search_query(&self) -> &str {
        &self.search_query
    }

    /// Return rows matching the query by name or full remote path.
    pub fn filtered_entries(&self) -> Vec<&RemoteEntry> {
        let query = self.search_query.to_lowercase();
        if query.is_empty() {
            return self.entries.iter().collect();
        }
        self.entries
            .iter()
            .filter(|entry| {
                entry.name.to_lowercase().contains(&query)
                    || entry.full_path.to_lowercase().contains(&query)
            })
            .collect()
    }

    pub fn is_selected(&self, full_path: &str) -> bool {
        self.selected.contains(full_path)
    }

    /// Toggle a current listing entry. Returns `None` for a stale or unknown
    /// row path and otherwise returns the new selected value.
    pub fn toggle_selected(&mut self, full_path: &str) -> Option<bool> {
        if !self
            .entries
            .iter()
            .any(|entry| entry.full_path == full_path)
        {
            return None;
        }
        if self.selected.remove(full_path) {
            Some(false)
        } else {
            self.selected.insert(full_path.to_string());
            Some(true)
        }
    }

    pub fn clear_selection(&mut self) {
        self.selected.clear();
    }

    pub fn selected_paths(&self) -> Vec<String> {
        self.entries
            .iter()
            .filter(|entry| self.selected.contains(&entry.full_path))
            .map(|entry| entry.full_path.clone())
            .collect()
    }

    pub fn selected_entries(&self) -> Vec<&RemoteEntry> {
        self.entries
            .iter()
            .filter(|entry| self.selected.contains(&entry.full_path))
            .collect()
    }

    pub fn transfer_queue(&self) -> &TransferQueue {
        &self.transfer_queue
    }

    pub fn transfer_queue_mut(&mut self) -> &mut TransferQueue {
        &mut self.transfer_queue
    }

    fn reset_listing_state(&mut self) {
        self.entries.clear();
        self.search_query.clear();
        self.selected.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, full_path: &str, is_dir: bool) -> RemoteEntry {
        RemoteEntry {
            name: name.to_string(),
            full_path: full_path.to_string(),
            is_dir,
            size: 12,
            modified: 0,
            mode: if is_dir { 0o755 } else { 0o644 },
        }
    }

    #[test]
    fn normalizes_components_without_server_io() {
        assert_eq!(normalize_remote_path("//var/./log/../tmp/"), "/var/tmp");
        assert_eq!(normalize_remote_path("../etc"), "/etc");
        assert_eq!(normalize_remote_path(""), "/");
        assert_eq!(normalize_remote_path("/../../"), "/");
    }

    #[test]
    fn navigation_truncates_forward_history_and_resets_listing_state() {
        let mut browser = SftpBrowserState::new("/home");
        browser.set_entries("/home", vec![entry("notes.txt", "/home/notes.txt", false)]);
        browser.toggle_selected("/home/notes.txt");
        browser.set_search_query("notes");

        assert!(browser.navigate_to("/home/project/../tmp"));
        assert_eq!(browser.current_path(), "/home/tmp");
        assert!(browser.entries().is_empty());
        assert!(browser.search_query().is_empty());
        assert!(browser.selected_paths().is_empty());

        assert_eq!(browser.go_back().as_deref(), Some("/home"));
        assert_eq!(browser.go_forward().as_deref(), Some("/home/tmp"));
        browser.go_back();
        browser.navigate_to("/home/archive");
        assert!(!browser.can_go_forward());
        assert_eq!(browser.history(), &["/home", "/home/archive"]);
    }

    #[test]
    fn stale_listing_response_is_rejected() {
        let mut browser = SftpBrowserState::new("/home");
        browser.navigate_to("/var");
        assert!(!browser.set_entries("/home", vec![entry("old", "/home/old", false)],));
        assert!(browser.entries().is_empty());
        assert!(browser.set_entries("/var/./", vec![entry("log", "/var/log", true)],));
    }

    #[test]
    fn search_and_selection_are_scoped_to_current_entries() {
        let mut browser = SftpBrowserState::default();
        browser.set_entries(
            "/",
            vec![
                entry("Build.LOG", "/Build.LOG", false),
                entry("src", "/src", true),
                entry("readme.md", "/readme.md", false),
            ],
        );
        browser.set_search_query("log");
        assert_eq!(browser.filtered_entries().len(), 1);
        assert_eq!(browser.filtered_entries()[0].name, "Build.LOG");
        assert_eq!(browser.toggle_selected("/Build.LOG"), Some(true));
        assert_eq!(browser.toggle_selected("/missing"), None);
        assert_eq!(browser.selected_paths(), vec!["/Build.LOG"]);
        browser.clear_selection();
        assert!(browser.selected_entries().is_empty());
    }

    #[test]
    fn transfer_queue_tracks_attempts_failure_and_retry_metadata() {
        let mut queue = TransferQueue::default();
        let id = queue.enqueue_download(
            "/tmp/report.txt",
            "C:\\downloads",
            DownloadConflict::KeepBoth,
        );
        assert_eq!(queue.job(&id).unwrap().state, TransferState::Queued);
        assert_eq!(queue.job(&id).unwrap().attempts, 0);

        queue.start(&id).unwrap();
        queue.fail(&id, "连接超时").unwrap();
        let failed = queue.job(&id).unwrap();
        assert_eq!(failed.state, TransferState::Failed);
        assert_eq!(failed.attempts, 1);
        assert_eq!(failed.retry_count, 0);
        assert_eq!(failed.last_error.as_deref(), Some("连接超时"));
        assert!(failed.can_retry());

        queue.retry(&id).unwrap();
        assert_eq!(queue.job(&id).unwrap().state, TransferState::Queued);
        assert_eq!(queue.job(&id).unwrap().retry_count, 1);
        queue.start(&id).unwrap();
        queue.succeed(&id).unwrap();
        let done = queue.job(&id).unwrap();
        assert_eq!(done.state, TransferState::Succeeded);
        assert_eq!(done.attempts, 2);
        assert_eq!(done.last_error, None);
        assert!(done.is_finished());
    }

    #[test]
    fn transfer_request_maps_to_existing_worker_command() {
        let upload = TransferRequest::upload("C:\\a.txt", "/var/../tmp");
        match upload.to_worker_command() {
            SftpCommand::Upload {
                local,
                remote_dir,
                cleanup_after,
            } => {
                assert_eq!(local, PathBuf::from("C:\\a.txt"));
                assert_eq!(remote_dir, "/tmp");
                assert_eq!(cleanup_after, None);
            }
            _ => panic!("upload request produced the wrong worker command"),
        }

        let download =
            TransferRequest::download("/tmp/../var/a", "C:\\downloads", DownloadConflict::Replace);
        match download.to_worker_command() {
            SftpCommand::Download {
                transfer_id: None,
                remote,
                local_dir,
                conflict,
            } => {
                assert_eq!(remote, "/var/a");
                assert_eq!(local_dir, "C:\\downloads");
                assert_eq!(conflict, DownloadConflict::Replace);
            }
            _ => panic!("download request produced the wrong worker command"),
        }
    }
}
