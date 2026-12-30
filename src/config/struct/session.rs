use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::Secret;

/// Which transport a session uses.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum SessionKind {
    /// SSH shell + SFTP (the original and default behaviour).
    #[default]
    Ssh,
    /// Local serial port (COM3 / /dev/ttyUSB0) for switches, routers, MCUs (#14).
    Serial,
    /// Plain Telnet over TCP, for legacy network gear (#17).
    Telnet,
    /// Local shell process on this machine (PowerShell/CMD/WSL/$SHELL).
    Local,
    /// Remote Desktop Protocol endpoint. The transport worker is added separately.
    Rdp,
    /// Virtual Network Computing endpoint. The transport worker is added separately.
    Vnc,
}

impl SessionKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            SessionKind::Ssh => "ssh",
            SessionKind::Serial => "serial",
            SessionKind::Telnet => "telnet",
            SessionKind::Local => "local",
            SessionKind::Rdp => "rdp",
            SessionKind::Vnc => "vnc",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "serial" => SessionKind::Serial,
            "telnet" => SessionKind::Telnet,
            "local" => SessionKind::Local,
            "rdp" => SessionKind::Rdp,
            "vnc" => SessionKind::Vnc,
            _ => SessionKind::Ssh,
        }
    }
}

fn default_baud() -> u32 {
    115_200
}
fn default_data_bits() -> u8 {
    8
}
fn default_stop_bits() -> u8 {
    1
}
fn default_parity() -> String {
    "none".to_string()
}

fn default_flow() -> String {
    "none".to_string()
}

fn default_encoding() -> String {
    "UTF-8".to_string()
}

fn default_vt100_drawing() -> bool {
    false
}

/// How a session authenticates.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum AuthMethod {
    Password,
    #[serde(rename = "keyboard-interactive")]
    KeyboardInteractive,
    Key,
}

impl AuthMethod {
    pub fn as_str(&self) -> &'static str {
        match self {
            AuthMethod::Password => "password",
            AuthMethod::KeyboardInteractive => "keyboard-interactive",
            AuthMethod::Key => "key",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "keyboard-interactive" | "keyboard" | "interactive" => AuthMethod::KeyboardInteractive,
            "key" => AuthMethod::Key,
            _ => AuthMethod::Password,
        }
    }
}

/// Scale locally without changing the remote screen resolution. The original
/// mode scrolls a native-size canvas, while Crop fills and clips the viewport.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DisplayMode {
    #[default]
    Fit,
    Original,
    Crop,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DesktopEncoding {
    #[default]
    Auto,
    Tight,
    Zrle,
    Raw,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct RemoteDisplay {
    pub mode: DisplayMode,
    pub shared: bool,
    pub read_only: bool,
    pub encoding: DesktopEncoding,
    pub width: u16,
    pub height: u16,
    pub scale: u16,
}

impl Default for RemoteDisplay {
    fn default() -> Self {
        Self {
            mode: DisplayMode::Fit,
            shared: true,
            read_only: false,
            encoding: DesktopEncoding::Auto,
            width: 1280,
            height: 800,
            scale: 100,
        }
    }
}

impl RemoteDisplay {
    fn is_default(&self) -> bool { *self == Self::default() }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SshOptions {
    pub connect_timeout_ms: Option<u32>,
    pub keepalive_ms: Option<u32>,
    pub term: String,
    pub disable_proxy: bool,
}

impl SshOptions {
    pub(crate) const CONNECT_RANGE: std::ops::RangeInclusive<u32> = 100..=300_000;
    pub(crate) const KEEPALIVE_RANGE: std::ops::RangeInclusive<u32> = 1_000..=3_600_000;
    pub(crate) const TERMINALS: &'static [&'static str] = &[
        "xterm-256color", "xterm", "screen", "screen-256color", "tmux-256color", "vt100", "linux",
    ];

    fn is_default(&self) -> bool {
        self == &Self::default()
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        if let Some(ms) = self.connect_timeout_ms {
            anyhow::ensure!(Self::CONNECT_RANGE.contains(&ms), "SSH connection timeout must be 100..=300000 ms");
        }
        if let Some(ms) = self.keepalive_ms {
            anyhow::ensure!(Self::KEEPALIVE_RANGE.contains(&ms), "SSH keepalive must be 1000..=3600000 ms");
        }
        anyhow::ensure!(
            self.term.is_empty() || Self::TERMINALS.contains(&self.term.as_str()),
            "unsupported SSH terminal type"
        );
        Ok(())
    }

    pub(crate) fn terminal_type(&self) -> &str {
        if self.term.is_empty() { "xterm-256color" } else { &self.term }
    }
}

#[cfg(test)]
mod ssh_options_tests {
    use super::*;

    #[test]
    fn legacy_sessions_omit_defaults_and_partial_options_round_trip() {
        let mut json = serde_json::to_value(Session::new_empty()).unwrap();
        assert!(json.get("ssh_options").is_none());
        let legacy: Session = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(legacy.ssh_options.terminal_type(), "xterm-256color");
        json["ssh_options"] = serde_json::json!({"disable_proxy": true});
        let loaded: Session = serde_json::from_value(json).unwrap();
        assert!(loaded.ssh_options.disable_proxy);
        assert_eq!(loaded.ssh_options.connect_timeout_ms, None);
        let saved = serde_json::to_value(&loaded).unwrap();
        assert_eq!(serde_json::from_value::<Session>(saved).unwrap(), loaded);
    }

    #[test]
    fn validate_inclusive_limits_and_exact_terminal_names() {
        let mut options = SshOptions::default();
        for ms in [99, 100, 300_000, 300_001] {
            options.connect_timeout_ms = Some(ms);
            assert_eq!(options.validate().is_ok(), matches!(ms, 100 | 300_000));
        }
        options.connect_timeout_ms = None;
        for ms in [999, 1_000, 3_600_000, 3_600_001] {
            options.keepalive_ms = Some(ms);
            assert_eq!(options.validate().is_ok(), matches!(ms, 1_000 | 3_600_000));
        }
        options.keepalive_ms = None;
        for term in ["", "xterm-256color", "xterm", "screen", "screen-256color",
                     "tmux-256color", "vt100", "linux"] {
            options.term = term.into();
            options.validate().unwrap();
        }
        for term in [" ", "xterm ", "vt100\n", "linux\0", "xterm;id", "unknown"] {
            options.term = term.into();
            assert!(options.validate().is_err());
        }
    }
}

/// A single saved connection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: AuthMethod,
    #[serde(default)]
    pub password: Secret,
    #[serde(default)]
    pub private_key_path: String,
    #[serde(default)]
    pub private_key_inline: Secret,
    /// Local GUI permission only. Editors start hidden and require a separate reveal click.
    /// Imports reset this permission so a file cannot enable it on another machine.
    #[serde(default)]
    pub allow_secret_reveal: bool,
    /// Optional outbound proxy, e.g. "socks5://127.0.0.1:1080" or
    /// "http://user:pass@host:8080". Empty = use $ALL_PROXY, else direct.
    /// SSH sessions can explicitly skip environment lookup with disable_proxy.
    #[serde(default)]
    pub proxy: String,
    #[serde(default, skip_serializing_if = "SshOptions::is_default")]
    pub ssh_options: SshOptions,
    /// Optional SSH jump host (bastion): the id of another saved SSH session to
    /// tunnel this connection through, like OpenSSH's ProxyJump. Empty = direct.
    /// Legacy route link; used only when `jump_session_ids` is empty.
    #[serde(default)]
    pub jump_session_id: String,
    /// Explicit route in connection order: outermost bastion first. Each hop
    /// supplies its own credentials; nested routes on these sessions are ignored.
    #[serde(default)]
    pub jump_session_ids: Vec<String>,
    #[serde(default)]
    pub last_used: Option<String>,
    /// Optional folder/group name to organize sessions in the list (#41).
    /// Empty = ungrouped. Sessions are grouped by this in Quick Connect.
    #[serde(default)]
    pub group: String,

    // --- Transport ----------------------------------------------------------
    /// SSH (default), Serial, or Telnet. Absent in old config files → Ssh.
    #[serde(default)]
    pub kind: SessionKind,
    #[serde(default, skip_serializing_if = "RemoteDisplay::is_default")]
    pub remote_display: RemoteDisplay,

    /// WSL distribution and startup directory for generated local sessions.
    /// The directory defaults to the selected distribution user's home (`~`).
    #[serde(default)]
    pub local_distribution: String,
    #[serde(default)]
    pub local_working_dir: String,

    // --- Serial-only fields (ignored unless kind == Serial) -----------------
    /// Serial device path, e.g. "COM3" (Windows) or "/dev/ttyUSB0" (Linux).
    #[serde(default)]
    pub serial_port: String,
    #[serde(default = "default_baud")]
    pub baud_rate: u32,
    #[serde(default = "default_data_bits")]
    pub data_bits: u8,
    #[serde(default = "default_stop_bits")]
    pub stop_bits: u8,
    /// "none" | "odd" | "even".
    #[serde(default = "default_parity")]
    pub parity: String,
    /// "none" | "hardware" | "software".
    #[serde(default = "default_flow")]
    pub flow_control: String,

    /// Character encoding used by the interactive terminal stream (#338).
    /// UTF-8 remains the default for existing and newly created sessions.
    #[serde(default = "default_encoding")]
    pub encoding: String,

    /// Honor VT100 line drawing (DEC Special Graphics via `ESC ( 0` and SO/SI)
    /// even when the encoding is UTF-8 (#376). PuTTY's "Enable VT100 line
    /// drawing even in UTF-8 mode"; opt-in, off for new/existing sessions.
    #[serde(default = "default_vt100_drawing")]
    pub vt100_drawing: bool,

    // --- SSH port forwarding / tunnels (#56) --------------------------------
    /// Tunnels established automatically when this SSH session connects.
    #[serde(default)]
    pub forwards: Vec<PortForward>,

    /// Expect/send rules evaluated against interactive terminal output (#212).
    #[serde(default)]
    pub triggers: Vec<SessionTrigger>,

    /// Skip the shell-integration setup (the cwd-follow PROMPT_COMMAND hook + the
    /// remote resource monitor). Those assume a POSIX shell; on a Windows server
    /// whose shell is pwsh/cmd the injected hook breaks the shell. Turn this on
    /// for such servers (#140).
    #[serde(default)]
    pub disable_shell_integration: bool,
    /// Free-form note for this session — somewhere to stash extra info (jump-host
    /// details, credentials hints, owner, etc.). Shown only in the edit dialog.
    /// (B站 suggestion)
    #[serde(default)]
    pub note: String,
}

/// One SSH tunnel (#56). `kind` is "local" (-L), "remote" (-R) or
/// "dynamic" (-D / SOCKS5). For local/remote, `host:host_port` is the target;
/// for dynamic it is ignored (the SOCKS client picks the destination).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct PortForward {
    pub kind: String,
    /// Optional label to tell rules apart (#100). Empty = unnamed.
    #[serde(default)]
    pub name: String,
    /// Listener bind address (local side for L/D, remote side for R).
    /// Empty → 127.0.0.1.
    #[serde(default)]
    pub bind_addr: String,
    pub bind_port: u16,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub host_port: u16,
}

/// Automatically send a response when literal terminal output is observed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct SessionTrigger {
    pub expect: String,
    #[serde(default)]
    pub response: Secret,
    #[serde(default = "default_true")]
    pub append_enter: bool,
    /// False means the rule is consumed after its first match.
    #[serde(default)]
    pub repeat: bool,
}

fn default_true() -> bool {
    true
}

impl Session {
    pub fn validate_ssh_options(&self) -> anyhow::Result<()> {
        anyhow::ensure!(self.kind == SessionKind::Ssh || self.ssh_options.is_default(),
            "SSH options require an SSH session");
        self.ssh_options.validate()?;
        anyhow::ensure!(!self.ssh_options.disable_proxy || self.proxy.trim().is_empty(),
            "cannot disable proxy with an explicit SSH proxy");
        Ok(())
    }

    pub fn new_empty() -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            name: String::new(),
            host: String::new(),
            port: 22,
            user: "root".into(),
            auth: AuthMethod::Password,
            password: Secret::default(),
            private_key_path: String::new(),
            private_key_inline: Secret::default(),
            allow_secret_reveal: false,
            proxy: String::new(),
            ssh_options: SshOptions::default(),
            jump_session_id: String::new(),
            jump_session_ids: Vec::new(),
            last_used: None,
            group: String::new(),
            kind: SessionKind::Ssh,
            remote_display: RemoteDisplay::default(),
            local_distribution: String::new(),
            local_working_dir: String::new(),
            serial_port: String::new(),
            baud_rate: default_baud(),
            data_bits: default_data_bits(),
            stop_bits: default_stop_bits(),
            parity: default_parity(),
            flow_control: default_flow(),
            encoding: default_encoding(),
            vt100_drawing: default_vt100_drawing(),
            forwards: Vec::new(),
            triggers: Vec::new(),
            disable_shell_integration: false,
            note: String::new(),
        }
    }
}
