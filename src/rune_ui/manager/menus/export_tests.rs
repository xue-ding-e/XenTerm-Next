//! Exercise the save dialog's continuation with a disposable store and no window.
use super::*;
use crate::config::{ConfigFile, SavedState};
use std::fs;
use tempfile::TempDir;

fn fixture() -> (State, TempDir, TempDir) {
    let profile = tempfile::tempdir().unwrap();
    let destination = tempfile::tempdir().unwrap();
    let cache = ConfigFile::default();
    let store = ConfigStore {
        path: profile.path().join("synthetic-profile.db"),
        backup_dir: None,
        saved_state: Mutex::new(SavedState::of_cache(&cache)).into(),
        cache,
        key: [0; 32],
        keyring_enabled: false,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let state = State::new(Rc::new(RefCell::new(store)), Arc::new(runtime));
    (state, profile, destination)
}

#[test]
fn gui_export_existing_destination_is_preserved_and_explains_rename() {
    let (mut state, _profile, destination) = fixture();
    let path = destination.path().join("existing.json");
    fs::write(&path, b"KEEP ORIGINAL").unwrap();
    state.export_connections_to(&path);
    assert_eq!(fs::read(path).unwrap(), b"KEEP ORIGINAL");
    let message = state.manager.notice.as_deref().unwrap();
    assert!(message.contains(t("新文件名", "new filename")));
    #[cfg(unix)]
    assert_eq!(
        message,
        t(
            "未导出：目标已存在。为保护已有文件，请换一个新文件名后重试。",
            "Not exported: the destination already exists. Choose a new filename to protect the existing file.",
        )
    );
}

#[test]
fn gui_export_protected_profile_cannot_fall_back_to_plain_write() {
    let (mut state, profile, _destination) = fixture();
    let path = state.store.borrow().path.clone();
    fs::write(&path, b"KEEP PROFILE").unwrap();
    state.export_connections_to(&path);
    assert_eq!(fs::read(path).unwrap(), b"KEEP PROFILE");
    let message = state.manager.notice.as_deref().unwrap();
    assert!(message.starts_with(t("导出失败", "Export failed")));
    assert!(message.contains("outside the source profile directory"));

    // A new name inside the profile must also be rejected.
    let new_path = profile.path().join("new.json");
    state.export_connections_to(&new_path);
    assert!(!new_path.try_exists().unwrap());
}

#[test]
fn gui_export_oversize_payload_preserves_existing_file() {
    let (mut state, _profile, destination) = fixture();
    let path = destination.path().join("existing.json");
    fs::write(&path, b"KEEP ORIGINAL").unwrap();
    let mut session = Session::new_empty();
    session.note = "x".repeat(16 * 1024 * 1024);
    state.store.borrow_mut().cache.sessions.push(session);
    state.export_connections_to(&path);
    assert_eq!(fs::read(path).unwrap(), b"KEEP ORIGINAL");
    assert!(state.manager.notice.as_deref().unwrap().contains("16 MiB"));
    assert_eq!(fs::read_dir(destination.path()).unwrap().count(), 1);
}

#[test]
fn gui_export_link_does_not_write_through_to_profile() {
    let (mut state, _profile, destination) = fixture();
    let target = state.store.borrow().path.clone();
    fs::write(&target, b"KEEP PROFILE").unwrap();
    let link = destination.path().join("alias.json");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &link).unwrap();
    // Windows runners need no symlink privilege for a hard link.
    #[cfg(windows)]
    fs::hard_link(&target, &link).unwrap();
    state.export_connections_to(&link);
    assert_eq!(fs::read(&target).unwrap(), b"KEEP PROFILE");
    assert_eq!(fs::read(&link).unwrap(), b"KEEP PROFILE");
    #[cfg(unix)]
    assert_eq!(fs::read_link(link).unwrap(), target);
}

#[test]
fn gui_export_new_file_succeeds_through_private_publisher() {
    let (mut state, _profile, destination) = fixture();
    let path = destination.path().join("new.json");
    state.export_connections_to(&path);
    assert_eq!(
        state.manager.notice.as_deref(),
        Some(t(
            "已导出 0 项连接，请妥善保管文件。",
            "Exported 0 connections. Keep the file secure.",
        ))
    );
    let json: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(json["meatshell_export"], 1);
    assert_eq!(json["sessions"], serde_json::json!([]));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(path).unwrap().permissions().mode() & 0o077, 0);
    }
}
