use super::*;
use crate::sftp::browser_state::{TransferRequest, TransferState};

impl SftpTabState {
    /// Ignore replies from older attempts. A completion can refresh the
    /// destination only while this exact tab is still browsing it.
    pub(in crate::rune_ui) fn receive_transfer(
        &mut self,
        worker: String,
        mut update: SftpTransferView,
    ) -> bool {
        let Some((id, _)) = worker.rsplit_once(':') else {
            self.transfers.insert(worker, update);
            return false;
        };
        let queue = self.browser.transfer_queue_mut();
        let Some(job) = queue.job(id) else {
            return false;
        };
        if job.attempt_id() != worker || job.state != TransferState::Running {
            return false;
        }
        let current_folder = matches!(
            &job.request,
            TransferRequest::Upload { remote_dir, .. } if remote_dir == &self.path
        );
        let refresh = update.state == 1 && current_folder;
        match update.state {
            1 => {
                let _ = queue.succeed(id);
                if refresh {
                    // The worker message suggests a manual refresh. This
                    // view refreshes the matching destination automatically.
                    update.msg.clear();
                }
            }
            2 => {
                let _ = queue.fail(id, &update.msg);
                if current_folder && self.entries.iter().any(|e| e.name == update.name) {
                    update.msg = t(
                        "同名文件未覆盖。请修改文件名后上传。",
                        "An existing file was kept. Rename the local file before uploading.",
                    )
                    .to_owned();
                }
                self.ui.transfers_expanded = true;
            }
            4 => {
                let _ = queue.cancel(id);
            }
            _ => {}
        }
        self.transfers.insert(id.to_owned(), update);
        refresh
    }
}

impl State {
    pub(in crate::rune_ui) fn upload_sftp_files(&mut self, paths: &[std::path::PathBuf]) {
        let Some(tab) = self.selected.clone() else {
            return;
        };
        let Some(view) = self.sftp_views.get_mut(&tab) else {
            return;
        };
        if !view.path.starts_with('/') || !self.sftp_handles.contains_key(&tab) {
            view.status = t(
                "请等待远程目录加载。",
                "Wait for the remote directory to load.",
            )
            .into();
            return;
        }
        if paths.len() > crate::sftp::MAX_QUEUED_UPLOADS {
            view.status = t(
                "一次最多上传 128 个文件。",
                "Upload at most 128 files at a time.",
            )
            .into();
            return;
        }
        let remote_dir = view.path.clone();
        for file in paths {
            self.begin_file_transfer(&tab, TransferRequest::upload(file, &remote_dir));
        }
    }

    pub(in crate::rune_ui::files) fn files_download(&mut self, path: &str) {
        let Some(tab) = self.selected.clone() else {
            return;
        };
        let local = local_download_dir(&self.store.borrow());
        self.begin_file_transfer(
            &tab,
            TransferRequest::download(path, local, DownloadConflict::KeepBoth),
        );
    }

    fn begin_file_transfer(&mut self, tab: &str, request: TransferRequest) {
        let Some(view) = self.sftp_views.get_mut(tab) else {
            return;
        };
        let id = view.browser.transfer_queue_mut().enqueue(request);
        self.dispatch_file_transfer(tab, &id, false);
    }

    pub(super) fn dispatch_file_transfer(&mut self, tab: &str, id: &str, retry: bool) {
        if self.selected.as_deref() != Some(tab) {
            return;
        }
        let Some(view) = self.sftp_views.get_mut(tab) else {
            return;
        };
        let queue = view.browser.transfer_queue_mut();
        if retry && queue.retry(id).is_err() {
            return;
        }
        if queue.start(id).is_err() {
            return;
        }
        let Some(job) = queue.job(id) else { return };
        let (name, upload) = match &job.request {
            TransferRequest::Upload { local, .. } => (
                local
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                true,
            ),
            TransferRequest::Download { remote, .. } => (
                remote.rsplit('/').next().unwrap_or(remote).to_owned(),
                false,
            ),
        };
        let sent = self
            .sftp_handles
            .get(tab)
            .is_some_and(|h| h.commands.send(job.queued_command()).is_ok());
        let update = SftpTransferView {
            name,
            is_upload: upload,
            state: if sent { 0 } else { 2 },
            msg: if sent {
                String::new()
            } else {
                t(
                    "SFTP 已断开，请重新连接。",
                    "SFTP disconnected. Reconnect to continue.",
                )
                .into()
            },
            ..Default::default()
        };
        let attempt = job.attempt_id();
        view.receive_transfer(attempt, update);
    }

    pub(super) fn cancel_file_transfer(&mut self, tab: &str, id: &str) {
        if self.selected.as_deref() != Some(tab) {
            return;
        }
        let Some(view) = self.sftp_views.get(tab) else {
            return;
        };
        let Some(job) = view.browser.transfer_queue().job(id) else {
            return;
        };
        if job.state == TransferState::Running {
            if let Some(handle) = self.sftp_handles.get(tab) {
                // The worker acknowledges cancellation after closing the file.
                handle.cancel_transfer(job.attempt_id());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_preserves_destination_but_rejects_old_progress() {
        let mut view = SftpTabState::default();
        view.path = "/first".to_owned();
        let queue = view.browser.transfer_queue_mut();
        let id = queue.enqueue_upload("file.bin", "/first");
        queue.start(&id).unwrap();
        let first = queue.job(&id).unwrap().attempt_id();
        let update = |state| SftpTransferView {
            name: "file.bin".into(),
            is_upload: true,
            state,
            ..Default::default()
        };
        assert!(!view.receive_transfer(first.clone(), update(2)));
        let queue = view.browser.transfer_queue_mut();
        queue.retry(&id).unwrap();
        queue.start(&id).unwrap();
        let retry = queue.job(&id).unwrap().attempt_id();
        assert_ne!(first, retry);
        assert!(!view.receive_transfer(first, update(1)));
        assert_eq!(view.transfers[&id].state, 2);
        view.path = "/other".to_owned();
        assert!(!view.receive_transfer(retry, update(1)));
        assert_eq!(
            view.browser.transfer_queue().job(&id).unwrap().state,
            TransferState::Succeeded
        );
        assert_eq!(view.transfers.len(), 1);
    }
}
