use super::State;
use crate::updates::{Check, Download, Update};
use crate::version::{Channel, VersionInfo};
use std::path::PathBuf;

pub(super) struct Panel {
    pub(super) status: Status,
    generation: u64,
}

pub(super) enum Status {
    Idle,
    Development,
    Unavailable,
    Checking,
    Current,
    CheckFailed,
    Available(Box<Update>),
    Downloading(f32),
    DownloadFailed(Box<Update>),
    Saved(PathBuf),
    #[cfg(windows)]
    InstallerStarted,
    #[cfg(windows)]
    RestartReady,
    Restarting,
    #[cfg(windows)]
    RestartFailed,
    #[cfg(not(windows))]
    RestartUnsupported,
}

impl Status {
    pub(super) fn can_check(&self) -> bool {
        matches!(
            self,
            Self::Idle
                | Self::Current
                | Self::CheckFailed
                | Self::Available(_)
                | Self::DownloadFailed(_)
                | Self::Saved(_)
        )
    }

    pub(super) fn offer(&self) -> Option<&Update> {
        match self {
            Self::Available(offer) | Self::DownloadFailed(offer) => Some(offer),
            _ => None,
        }
    }

    pub(super) fn can_restart(&self) -> bool {
        #[cfg(windows)]
        return matches!(self, Self::RestartReady | Self::RestartFailed);
        #[cfg(not(windows))]
        false
    }

    pub(super) fn progress(&self) -> Option<f32> {
        match self {
            Self::Downloading(p) => Some(*p),
            _ => None,
        }
    }

    pub(super) fn message(&self, english: bool) -> String {
        let tr = |zh: &'static str, en: &'static str| if english { en } else { zh };
        match self {
            Self::Idle => tr("尚未检查更新", "No update check yet."),
            Self::Development => tr(
                "开发版没有可用的更新渠道。",
                "Development builds have no update channel.",
            ),
            Self::Unavailable => tr(
                "当前版本或平台没有可用的更新渠道。",
                "No update channel is available for this build or platform.",
            ),
            Self::Checking => tr("正在检查更新…", "Checking for updates…"),
            Self::Current => tr("当前已是最新版本。", "XenTerm is up to date."),
            Self::CheckFailed => tr(
                "检查更新失败，请重试。",
                "Update check failed. Please try again.",
            ),
            Self::Available(offer) => {
                return format!(
                    "{} {}",
                    tr("发现新版本", "Update available:"),
                    offer.version
                )
            }
            Self::Downloading(p) if *p >= 1.0 => tr(
                "下载完成，正在处理更新包…",
                "Download complete. Processing the update…",
            ),
            Self::Downloading(_) => tr("正在下载更新…", "Downloading update…"),
            Self::DownloadFailed(_) => tr(
                "更新包下载或处理失败，请重试。",
                "Could not download or process the update. Please try again.",
            ),
            Self::Saved(path) => {
                return format!(
                    "{} {}",
                    tr("更新包已校验并保存到", "Update verified and saved to"),
                    path.display()
                )
            }
            #[cfg(windows)]
            Self::InstallerStarted => tr("安装程序已启动。", "Installer started."),
            #[cfg(windows)]
            Self::RestartReady => tr(
                "更新已就绪，请重启 XenTerm。",
                "Restart XenTerm to apply the update.",
            ),
            Self::Restarting => tr("正在重启 XenTerm…", "Restarting XenTerm…"),
            #[cfg(windows)]
            Self::RestartFailed => tr(
                "自动重启失败，请重试或手动重启 XenTerm。",
                "Automatic restart failed. Try again or restart XenTerm manually.",
            ),
            #[cfg(not(windows))]
            Self::RestartUnsupported => tr(
                "当前平台不支持一键重启。",
                "Automatic restart is unavailable on this platform.",
            ),
        }
        .to_owned()
    }
}

impl Panel {
    pub(super) fn new(version: &str) -> Self {
        // Only beta builds are eligible in updates::check_latest.
        let status = match VersionInfo::parse(version).map(|v| v.channel) {
            Some(Channel::Beta) => Status::Idle,
            Some(Channel::Dev) => Status::Development,
            _ => Status::Unavailable,
        };
        Self {
            status,
            generation: 0,
        }
    }

    fn begin_check(&mut self) -> Option<u64> {
        if !self.status.can_check() {
            return None;
        }
        self.generation += 1;
        self.status = Status::Checking;
        Some(self.generation)
    }

    fn finish_check(&mut self, id: u64, result: anyhow::Result<Check>) -> bool {
        if id != self.generation || !matches!(self.status, Status::Checking) {
            return false;
        }
        self.status = match result {
            Ok(Check::Available(offer)) => Status::Available(offer),
            Ok(Check::Current) => Status::Current,
            Ok(Check::Unavailable) => Status::Unavailable,
            Err(error) => {
                tracing::warn!("Rune update check failed: {error:#}");
                Status::CheckFailed
            }
        };
        true
    }

    fn begin_download(&mut self) -> Option<(u64, Box<Update>)> {
        let previous = std::mem::replace(&mut self.status, Status::Downloading(0.0));
        let offer = match previous {
            Status::Available(offer) | Status::DownloadFailed(offer) => offer,
            other => {
                self.status = other;
                return None;
            }
        };
        self.generation += 1;
        Some((self.generation, offer))
    }

    fn advance(&mut self, id: u64, done: u64, total: u64) -> bool {
        let Status::Downloading(progress) = &mut self.status else {
            return false;
        };
        if id != self.generation || total == 0 {
            return false;
        }
        let next = (done.min(total) as f64 / total as f64) as f32;
        if next <= *progress {
            return false;
        }
        *progress = next;
        true
    }

    fn finish_download(&mut self, id: u64, result: Result<Download, Box<Update>>) -> bool {
        if id != self.generation || !matches!(self.status, Status::Downloading(_)) {
            return false;
        }
        self.status = match result {
            Ok(Download::Saved(path)) => Status::Saved(path),
            #[cfg(windows)]
            Ok(Download::InstallerStarted) => Status::InstallerStarted,
            #[cfg(windows)]
            Ok(Download::RestartToApply) => Status::RestartReady,
            Err(offer) => Status::DownloadFailed(offer),
        };
        true
    }

    pub(super) fn begin_restart(&mut self) -> bool {
        if !self.status.can_restart() {
            return false;
        }
        self.status = Status::Restarting;
        true
    }
}

impl State {
    pub(super) fn check_updates(&mut self) {
        let Some(app) = self.app_handle.clone() else {
            return;
        };
        let Some(id) = self.update.begin_check() else {
            return;
        };
        self.runtime.spawn_blocking(move || {
            let result = crate::updates::check();
            app.update_if(move |state, tx| {
                let changed = state.update.finish_check(id, result);
                if changed {
                    tx.instant();
                }
                changed
            });
        });
    }

    pub(super) fn download_update(&mut self) {
        let Some(app) = self.app_handle.clone() else {
            return;
        };
        let Some((id, offer)) = self.update.begin_download() else {
            return;
        };
        let progress_app = app.clone();
        self.runtime.spawn_blocking(move || {
            let result = offer
                .download_with_progress(None, move |done, total| {
                    progress_app.update_if(move |state, tx| {
                        let changed = state.update.advance(id, done, total);
                        if changed {
                            tx.instant();
                        }
                        changed
                    });
                })
                .map_err(|error| {
                    tracing::warn!("Rune update download failed: {error:#}");
                    offer
                });
            app.update_if(move |state, tx| {
                let changed = state.update.finish_download(id, result);
                if changed {
                    tx.instant();
                }
                changed
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BETA: &str = "xt-beta-1a2b3c4-T1760000000";

    #[test]
    fn development_has_no_actions_in_either_language() {
        let mut panel = Panel::new("xt-dev-1a2b3c4-T1760000000");
        assert!(panel.status.message(false).contains("开发版"));
        assert!(panel.status.message(true).contains("Development"));
        assert!(panel.begin_check().is_none());
        assert!(panel.begin_download().is_none());
        assert!(!panel.begin_restart());
        assert!(matches!(panel.status, Status::Development));
    }

    #[test]
    fn only_current_check_can_complete() {
        let mut panel = Panel::new(BETA);
        let first = panel.begin_check().unwrap();
        assert!(panel.begin_check().is_none());
        assert!(panel.begin_download().is_none());
        assert!(panel.finish_check(first, Err(anyhow::anyhow!("offline"))));
        assert!(matches!(panel.status, Status::CheckFailed));
        let second = panel.begin_check().unwrap();
        assert!(!panel.finish_check(first, Ok(Check::Unavailable)));
        assert!(panel.finish_check(second, Ok(Check::Current)));
        assert!(!panel.finish_check(second, Ok(Check::Unavailable)));
        assert!(matches!(panel.status, Status::Current));
    }

    #[test]
    fn progress_is_monotonic_and_scoped_to_one_download() {
        let mut panel = Panel {
            status: Status::Downloading(0.0),
            generation: 2,
        };
        assert!(panel.begin_check().is_none());
        assert!(panel.begin_download().is_none());
        assert!(!panel.advance(1, 9, 10));
        assert!(!panel.advance(2, 1, 0));
        assert!(panel.advance(2, 1, 2));
        assert!(!panel.advance(2, 1, 4));
        assert!(panel.status.message(false).contains("正在下载"));
        assert!(panel.status.message(true).contains("Downloading"));
        assert_eq!(panel.status.progress(), Some(0.5));
        assert!(panel.advance(2, 12, 10));
        assert_eq!(panel.status.progress(), Some(1.0));
        assert!(!panel.status.can_restart());
        let saved = || Ok(Download::Saved("demo.zip".into()));
        assert!(!panel.finish_download(1, saved()));
        assert!(panel.finish_download(2, saved()));
        assert!(!panel.advance(2, 1, 2));
        assert!(!panel.finish_download(2, saved()));
        assert_eq!(panel.status.progress(), None);
        assert!(panel.status.message(false).contains("已校验"));
        assert!(panel
            .status
            .message(true)
            .contains("verified and saved to demo.zip"));
    }

    #[cfg(windows)]
    #[test]
    fn restart_requires_backend_confirmation_and_blocks_rechecks() {
        let mut panel = Panel {
            status: Status::Downloading(1.0),
            generation: 1,
        };
        assert!(!panel.begin_restart());
        assert!(panel.finish_download(1, Ok(Download::RestartToApply)));
        assert!(panel.begin_check().is_none());
        assert!(panel.begin_restart());
        assert!(!panel.begin_restart());
        panel.status = Status::RestartFailed;
        assert!(panel.begin_restart());
    }
}
