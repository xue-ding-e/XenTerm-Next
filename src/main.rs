// Entry point. Wires the UI shell to the config store, system sampler and
// SSH session manager.

#![cfg_attr(
    all(
        not(debug_assertions),
        any(feature = "desktop", feature = "rune-ui")
    ),
    windows_subsystem = "windows"
)]

mod allocator;

#[global_allocator]
static GLOBAL: allocator::Allocator = allocator::Allocator;
#[cfg(feature = "desktop")]
mod app;
#[cfg(feature = "rune-ui")]
mod rune_ui;
// The layering rules, asserted rather than assumed. Test-only: the module is
// nothing but `#[cfg(test)]` readers of this source tree.
#[cfg(test)]
mod arch_guards;
mod automation;
mod cli;
mod config;
mod core;
mod i18n;
#[cfg(feature = "desktop")]
mod layout;
mod logging;
mod mcp;
mod resource;
mod remote_desktop;
mod session;
mod sftp;
mod ssh;
mod terminal;
mod tunnel;
#[path = "app/updates.rs"]
mod updates;
#[cfg(feature = "desktop")]
mod ui;
mod version;
mod webdav;
mod wallpaper;

enum StartMode {
    Mcp,
    Cli,
    /// The UI shell, which is the whole UI. The explicit `gpui` argument from
    /// the migration window is still accepted so existing shortcuts, jump-list
    /// tasks and scripts keep working.
    Ui,
    Version,
}

impl StartMode {
    fn detect(args: &[String]) -> Self {
        match args.get(1).map(String::as_str) {
            Some("mcp") if args.get(2).is_some_and(|arg| arg == "serve") => Self::Mcp,
            Some("cli") => Self::Cli,
            Some("gpui") => Self::Ui,
            _ if args.iter().any(|arg| arg == "--version" || arg == "-V") => Self::Version,
            _ => Self::Ui,
        }
    }
}

// The desktop preview may be opened from an installed shortcut without the
// launcher script. It must resolve the same isolated profile as the launcher.
// Never infer that profile for CLI/MCP, probes, or unrecognised arguments.
#[cfg(feature = "rune-ui")]
fn bare_rune_window(args: &[String]) -> bool {
    matches!(args, [_]) || matches!(args, [_, name] if name == "gpui")
}

/// Unattended callers sometimes omit their subcommand. In particular a
/// process spawned with JSON on stdin must never inherit the desktop profile.
/// A GUI shortcut on Windows normally has no input handle at all.
#[cfg(all(feature = "rune-ui", windows))]
fn redirected_input() -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{GetFileType, FILE_TYPE_DISK, FILE_TYPE_PIPE},
    };
    let input = std::io::stdin();
    // SAFETY: stdin owns the borrowed handle through this call. GetFileType
    // also accepts a null/invalid handle and reports FILE_TYPE_UNKNOWN.
    let kind = unsafe { GetFileType(HANDLE(input.as_raw_handle())) };
    kind == FILE_TYPE_PIPE || kind == FILE_TYPE_DISK
}

#[cfg(all(feature = "rune-ui", unix))]
fn redirected_input() -> bool {
    use std::os::fd::AsFd;
    use std::os::unix::fs::FileTypeExt;
    // A graphical launcher can supply /dev/null. Keep character devices.
    std::io::stdin()
        .as_fd()
        .try_clone_to_owned()
        .and_then(|fd| std::fs::File::from(fd).metadata())
        .is_ok_and(|info| !info.file_type().is_char_device())
}

#[cfg(all(feature = "rune-ui", not(any(unix, windows))))]
fn redirected_input() -> bool {
    false
}

#[cfg(feature = "rune-ui")]
fn pin_rune_window_profile(args: &mut Vec<String>) -> anyhow::Result<()> {
    if config::has_explicit_data_dir() || !bare_rune_window(args) {
        return Ok(());
    }
    anyhow::ensure!(
        !redirected_input(),
        "redirected input requires --data-dir and an explicit CLI or MCP command"
    );
    let base = directories::BaseDirs::new()
        .ok_or_else(|| anyhow::anyhow!("missing local data directory, use --data-dir"))?;
    let profile = base.data_local_dir().join("XenTerm").join("RunePreview");
    let path = profile
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("invalid local data directory, use --data-dir"))?;
    args.splice(1..1, ["--data-dir".to_owned(), path.to_owned()]);
    config::configure_profile(args)?;
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let mut args: Vec<String> = std::env::args().collect();
    let migration_preview = config::configure_profile(&mut args)?;
    let mode = StartMode::detect(&args);
    if matches!(mode, StartMode::Version) {
        println!("xenterm {}", version::VERSION);
        return Ok(());
    }

    #[cfg(feature = "rune-ui")]
    pin_rune_window_profile(&mut args)?;

    #[cfg(not(feature = "desktop"))]
    anyhow::ensure!(config::has_explicit_data_dir(),
        "headless CLI/MCP requires --data-dir <independent-service-profile> or XENTERM_DATA_DIR; import an export into that profile instead of opening the default desktop profile");

    if args.get(1).is_some_and(|a| a == "--config-info") {
        anyhow::ensure!(
            args.len() == 2,
            "--config-info does not accept command arguments"
        );
        let store = config::ConfigStore::load()?;
        println!(
            "{}",
            serde_json::json!({
                "executable": std::env::current_exe()?, "version": version::VERSION,
                "data_dir": config::data_dir(), "session_count": store.sessions().len()
            })
        );
        return Ok(());
    }

    // Refuse before initializing file logging: a service launch must not even
    // touch the default desktop profile when an explicit profile is missing.
    if matches!(mode, StartMode::Mcp) && args.iter().any(|arg| arg == "--http-config") {
        anyhow::ensure!(
            config::has_explicit_data_dir(),
            "HTTP service requires an explicitly selected --data-dir or XENTERM_DATA_DIR profile"
        );
    }
    init_tracing(!migration_preview);

    match mode {
        StartMode::Mcp => mcp::run(&args),
        StartMode::Cli => cli::run(&args),
        #[cfg(feature = "rune-ui")]
        StartMode::Ui => rune_ui::run(),
        #[cfg(all(not(feature = "rune-ui"), feature = "desktop"))]
        #[cfg(feature = "desktop")]
        StartMode::Ui => ui::run(),
        #[cfg(all(not(feature = "rune-ui"), not(feature = "desktop")))]
        StartMode::Ui => anyhow::bail!("headless build: use xenterm cli help or xenterm mcp serve"),
        StartMode::Version => unreachable!("handled above"),
    }
}

/// Set up tracing: stderr (honours RUST_LOG, default info) **plus** a capped
/// `error.log` file at WARN and above so users can send diagnostics — e.g. a
/// bastion disconnect reason — without setting RUST_LOG (#86).
fn init_tracing(file_logging: bool) {
    use tracing_subscriber::prelude::*;
    use tracing_subscriber::{fmt, EnvFilter};

    // Third-party noise routed through `log` → tracing: ICU4X data-error warnings
    // (icu_provider dependency) and fontdb's "malformed font" warning for fonts it
    // can't parse but harmlessly skips (e.g. Windows' mstmc.ttf). Silence on every
    // layer; keep fontdb at `error` so genuine failures still surface.
    fn quiet_noise(mut f: EnvFilter) -> EnvFilter {
        for d in [
            "icu_provider=off",
            "icu_segmenter=off",
            "icu_normalizer=off",
            "fontdb=error",
        ] {
            if let Ok(dir) = d.parse() {
                f = f.add_directive(dir);
            }
        }
        f
    }

    let env_filter =
        quiet_noise(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")));
    let stderr_layer = fmt::layer()
        .with_writer(std::io::stderr)
        .with_filter(env_filter);

    // One file, capped at 50 MiB, auto-overwriting when full (5 MiB was too
    // small to diagnose anything useful).
    // Resolving the log path itself creates directories. Previews retain
    // stderr diagnostics without touching the selected profile's log files.
    let file_layer = file_logging
        .then(logging::path)
        .flatten()
        .and_then(|p| logging::CappedFile::open(p, 50 * 1024 * 1024).ok())
        .map(|cf| {
            fmt::layer()
                .with_ansi(false)
                .with_writer(logging::CappedWriter::new(cf))
                .with_filter(quiet_noise(EnvFilter::new("warn")))
        });

    tracing_subscriber::registry()
        .with(stderr_layer)
        .with(file_layer)
        .init();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "rune-ui")]
    #[test]
    fn piped_launch_cannot_touch_an_implicit_desktop_profile() {
        const CHILD: &str = "XT_TEST_RUNE_PIPE_CHILD";
        if std::env::var_os(CHILD).is_some() {
            let mut args = vec!["xenterm".to_owned()];
            assert!(redirected_input());
            assert!(pin_rune_window_profile(&mut args)
                .unwrap_err()
                .to_string()
                .contains("--data-dir"));
            assert!(!config::has_explicit_data_dir());
            return;
        }
        // Exercise the real platform handles in a unit-test child. This
        // cannot fall through to application startup or open a native window.
        let outcome = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "tests::piped_launch_cannot_touch_an_implicit_desktop_profile",
            ])
            .env(CHILD, "true")
            .stdin(std::process::Stdio::piped())
            .output()
            .unwrap();
        assert!(
            outcome.status.success()
                && String::from_utf8_lossy(&outcome.stdout).contains("1 passed; 0 failed"),
            "pipe test failed: {} {}",
            String::from_utf8_lossy(&outcome.stdout),
            String::from_utf8_lossy(&outcome.stderr)
        );
    }

    #[cfg(feature = "rune-ui")]
    #[test]
    fn only_window_launch_can_choose_a_default_rune_profile() {
        let args = |s: &str| s.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
        for launch in ["xenterm", "xenterm gpui"] {
            assert!(bare_rune_window(&args(launch)));
        }
        for request in [
            "xenterm cli help",
            "xenterm mcp serve",
            "xenterm mcp serve --http-config demo",
            "xenterm --config-info",
            "xenterm --version",
            "xenterm --unknown",
            "xenterm gpui --config-info",
        ] {
            assert!(!bare_rune_window(&args(request)), "{request}");
        }
    }

    #[test]
    fn detects_start_mode() {
        let mcp = vec![
            "xenterm".to_string(),
            "mcp".to_string(),
            "serve".to_string(),
        ];
        assert!(matches!(StartMode::detect(&mcp), StartMode::Mcp));

        let cli = vec![
            "xenterm".to_string(),
            "cli".to_string(),
            "sessions".to_string(),
        ];
        assert!(matches!(StartMode::detect(&cli), StartMode::Cli));

        let version = vec!["xenterm".to_string(), "--version".to_string()];
        assert!(matches!(StartMode::detect(&version), StartMode::Version));

        // Both the bare launch and the migration-era `gpui` argument open the
        // UI shell.
        let app = vec!["xenterm".to_string()];
        assert!(matches!(StartMode::detect(&app), StartMode::Ui));
        let gpui = vec!["xenterm".to_string(), "gpui".to_string()];
        assert!(matches!(StartMode::detect(&gpui), StartMode::Ui));
    }
}
