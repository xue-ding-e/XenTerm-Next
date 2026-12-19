//! In-place reload for the running desktop. Reads use the same profile and
//! credential locks as a normal load; active terminals keep their shared store.
use super::*;

/// SQLite's data_version is comparable only on the same connection. It
/// includes WAL commits by older writers that never stamped a write_revision.
#[derive(Default)]
pub(crate) struct ProfileMonitor {
    connection: Option<rusqlite::Connection>,
    file: Option<(u64, std::time::SystemTime)>,
    version: Option<i64>,
    fingerprint: Option<[u8; 32]>,
}

impl ProfileMonitor {
    pub(crate) fn poll(&mut self, path: &Path) -> Result<Option<[u8; 32]>> {
        let metadata = match fs::metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                *self = Self::default();
                return Ok(None);
            }
            Err(error) => return Err(error.into()),
        };
        let file = (metadata.len(), metadata.modified()?);
        if self.file != Some(file) {
            self.connection = Some(rusqlite::Connection::open_with_flags(
                path,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )?);
            self.file = Some(file);
            self.version = None;
        }
        let conn = self.connection.as_mut().expect("opened above");
        let tx = conn.transaction()?;
        let version = tx.query_row("PRAGMA data_version", [], |row| row.get(0))?;
        if self.version == Some(version) {
            return Ok(self.fingerprint);
        }
        let fingerprint = ConfigStore::disk_fingerprint(&tx)?;
        tx.commit()?;
        self.version = Some(version);
        self.fingerprint = fingerprint;
        Ok(fingerprint)
    }
}

pub(crate) struct ProfileSnapshot {
    cache: ConfigFile,
    baseline: SavedState,
    previous: Option<[u8; 32]>,
    submitted: u64,
    discard: Option<SavedState>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ReloadResult {
    Applied,
    ReplayedPreferences,
    PendingEdits,
    Superseded,
}

/// Replay only independent UI changes from a rejected save. A cached
/// session, credential, access policy or unrelated edit must never become
/// a new write just because another process committed a newer profile.
fn replay_preferences(
    saved: &SavedState,
    plan: &SavePlan,
    local: &ConfigFile,
    latest: &mut ConfigFile,
) -> bool {
    if saved.error != Some(PersistenceError::Conflict)
        || plan.all_sessions
        || !plan.sessions.is_empty()
    {
        return false;
    }
    if plan.history && local.command_history != latest.command_history {
        if serde_json::to_string(&latest.command_history).ok().as_ref() != Some(&saved.history) {
            return false;
        }
        latest.command_history.clone_from(&local.command_history);
    }
    if !plan.settings {
        return true;
    }
    let Ok(mut base) = serde_json::from_str::<ConfigFile>(&saved.settings) else {
        return false;
    };

    // A fold is one bit per group, not a replacement of the entire list.
    // Ignore vanished names and preserve unrelated folds from the other window.
    if local.collapsed_session_groups != base.collapsed_session_groups {
        let before = base.collapsed_session_groups.as_deref().unwrap_or_default();
        let after = local
            .collapsed_session_groups
            .as_deref()
            .unwrap_or_default();
        let mut folded = latest.collapsed_session_groups.take().unwrap_or_default();
        folded.retain(|name| !before.contains(name) || after.contains(name));
        for name in after {
            if !before.contains(name)
                && (is_reserved_session_group(name)
                    || latest.groups.contains(name)
                    || latest.sessions.iter().any(|session| &session.group == name))
            {
                folded.push(name.clone());
            }
        }
        folded.sort();
        folded.dedup();
        latest.collapsed_session_groups = Some(folded);
        base.collapsed_session_groups
            .clone_from(&local.collapsed_session_groups);
    }

    // Layout changes can race an external import or a background save. A
    // conflicting value in the same field still needs a user's decision.
    macro_rules! layout {
        ($($field:ident),+ $(,)?) => {
            $(if local.$field != base.$field {
                if latest.$field != base.$field && latest.$field != local.$field {
                    return false;
                }
                latest.$field = local.$field;
                base.$field = local.$field;
            })+
        };
    }
    layout!(
        sidebar_collapsed,
        sidebar_width,
        sessions_sidebar_width,
        quick_panel_height,
        quick_panel_width,
        quick_panel_collapsed,
        quick_panel_open,
        sftp_panel_height,
        sftp_panel_width,
        sftp_tree_width,
        welcome_collapsed,
        welcome_sidebar_width,
        navigation_icon_gap,
        window_width,
        window_height,
    );
    // Verify the allowlist accounts for the entire local settings diff.
    settings_blob(&base) == settings_blob(local)
}

impl ConfigStore {
    pub(crate) fn has_pending_edits(&self) -> bool {
        let saved = self.saved_state.lock().unwrap_or_else(|p| p.into_inner());
        !Self::plan_save(&self.cache, &saved).is_empty()
    }

    pub(crate) fn matches_disk(&self, fingerprint: [u8; 32]) -> bool {
        self.saved_state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .disk_fingerprint
            == Some(fingerprint)
    }

    /// Capture the user's decision now, then do SQLite and keyring I/O on a
    /// worker. An explicit discard covers only the edits present at this point.
    pub(crate) fn prepare_reload(
        &self,
        discard_edits: bool,
    ) -> impl FnOnce() -> Result<ProfileSnapshot> + Send + 'static {
        let saved = self.saved_state.lock().unwrap_or_else(|p| p.into_inner());
        let (previous, submitted) = (saved.disk_fingerprint, saved.submitted);
        let credentials_uncertain = saved.credentials_uncertain;
        let discard = discard_edits.then(|| SavedState::of_cache(&self.cache));
        let path = self.path.clone();
        let key = self.key;
        move || {
            if credentials_uncertain {
                return Err(SessionCredentialRollbackFailed.into());
            }
            let _ordered = Self::save_lock().lock().unwrap_or_else(|p| p.into_inner());
            let io = profile_io::ProfileIoGuard::acquire(&path)?;
            if has_explicit_data_dir() {
                let dir = path.parent().context("missing profile directory")?;
                let (_, disk_key) = Self::inspect_explicit_profile(dir, false)?;
                anyhow::ensure!(disk_key == Some(key), "the profile key changed");
            }
            // No creation or legacy migration during a reload. A missing or
            // truncated live database must not replace a valid open profile.
            let conn = Self::open_existing_db(&path)?;
            let (cache, fingerprint) = Self::read_cache_from_connection(conn, &key, &io)?;
            anyhow::ensure!(fingerprint.is_some(), "no saved profile to reload");
            drop(io);
            drop(_ordered);
            // Serialize the new baseline away from the UI and outside both
            // writer locks. A newer local submission still invalidates it.
            let baseline = SavedState {
                disk_fingerprint: fingerprint,
                submitted,
                attempted: submitted,
                ..SavedState::of_cache(&cache)
            };
            Ok(ProfileSnapshot {
                cache,
                baseline,
                previous,
                submitted,
                discard,
            })
        }
    }

    pub(crate) fn apply_reload(&mut self, snapshot: ProfileSnapshot) -> ReloadResult {
        // A worker marks itself active under this same mutex before cloning
        // its baseline. Never wait for SQLite/keyring I/O on the UI thread.
        let mut saved = self.saved_state.lock().unwrap_or_else(|p| p.into_inner());
        if saved.background_active
            || saved.credentials_uncertain
            || saved.submitted != snapshot.submitted
            || saved.disk_fingerprint != snapshot.previous
        {
            return ReloadResult::Superseded;
        }
        let accepted = snapshot.discard.as_ref().unwrap_or(&saved);
        let plan = Self::plan_save(&self.cache, accepted);
        let mut cache = snapshot.cache;
        if !plan.is_empty()
            && (snapshot.discard.is_some()
                || !replay_preferences(&saved, &plan, &self.cache, &mut cache))
        {
            return ReloadResult::PendingEdits;
        }
        // Keep the baseline exactly as read. Replayed preferences are still
        // dirty until their own checked commit succeeds.
        *saved = snapshot.baseline;
        self.cache = cache;
        if plan.is_empty() {
            ReloadResult::Applied
        } else {
            ReloadResult::ReplayedPreferences
        }
    }
}
