#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CliCommand {
    Sessions,
    Session,
    Export,
    Import,
    SyncNative,
    Exec,
    Tunnel,
    Files,
    Read,
    Upload,
    Download,
    Sftp,
    Permissions,
    Tools,
    Help,
}

impl CliCommand {
    pub(crate) fn parse(value: Option<&str>) -> Option<Self> {
        match value.unwrap_or("help") {
            "sessions" => Some(Self::Sessions),
            "session" => Some(Self::Session),
            "export" => Some(Self::Export),
            "import" => Some(Self::Import),
            "sync-native" => Some(Self::SyncNative),
            "exec" => Some(Self::Exec),
            "tunnel" => Some(Self::Tunnel),
            "files" => Some(Self::Files),
            "read" => Some(Self::Read),
            "upload" => Some(Self::Upload),
            "download" => Some(Self::Download),
            "sftp" => Some(Self::Sftp),
            "permissions" => Some(Self::Permissions),
            "tools" => Some(Self::Tools),
            "help" | "--help" | "-h" => Some(Self::Help),
            _ => None,
        }
    }
}
