use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::collections::BTreeSet;

const TOOL_PAGE_SIZE: usize = 32;

/// Full exposure remains the default for compatibility with clients that do
/// not implement progressive loading. The opt-in progressive mode keeps the
/// core catalog visible and adds groups after `load_tool_group` succeeds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ToolMode {
    Full,
    Progressive,
}

impl ToolMode {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "full" | "compat" => Some(Self::Full),
            "progressive" => Some(Self::Progressive),
            _ => None,
        }
    }

    pub(crate) fn is_progressive(self) -> bool {
        matches!(self, Self::Progressive)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ToolExposure {
    mode: ToolMode,
    loaded_groups: BTreeSet<String>,
}

impl ToolExposure {
    pub(crate) fn new(mode: ToolMode) -> Self {
        let mut loaded_groups = BTreeSet::new();
        if mode == ToolMode::Full {
            loaded_groups.extend(
                crate::automation::TOOL_GROUPS
                    .iter()
                    .map(|group| group.id.to_string()),
            );
        } else {
            loaded_groups.insert("core".to_string());
        }
        Self {
            mode,
            loaded_groups,
        }
    }

    pub(crate) fn is_progressive(&self) -> bool {
        self.mode.is_progressive()
    }

    pub(crate) fn load_group(&mut self, id: &str) -> Result<bool> {
        if crate::automation::group(id).is_none() {
            return Err(anyhow!("unknown tool group: {id}"));
        }
        if !self.is_progressive() {
            return Ok(false);
        }
        Ok(self.loaded_groups.insert(id.to_string()))
    }

    pub(crate) fn definitions(&self) -> Value {
        let mut value = definitions();
        if self.is_progressive() {
            value
                .as_array_mut()
                .expect("tool definitions array")
                .retain(|tool| {
                    tool["name"]
                        .as_str()
                        .and_then(crate::automation::group_for_tool)
                        .is_some_and(|group| self.loaded_groups.contains(group))
                });
        }
        value
    }
}

pub(super) fn definitions() -> Value {
    let mut definitions = json!([
        {
            "name": "get_access_policy",
            "description": "Read the configured MCP access mode and effective permissions without changing them. Full access permits SSH commands and file operations; restricted access follows configured capability rules. Execution history is optional and off by default. SSH account and server permissions always apply. Contains no credentials. Access mode can only be changed locally in Settings > MCP & permissions or with xenterm cli permissions.",
            "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}
        },
        {
            "name": "list_tool_groups",
            "description": "List the shared XenTerm automation catalog. Groups let a client discover commands, files, tunnels and configuration operations before choosing the tools it needs. Read-only and contains no credentials.",
            "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}
        },
        {
            "name": "load_tool_group",
            "description": "In progressive MCP mode, activate one capability group so its typed tools appear in the next tools/list result. In compatibility mode the group is already active. Use list_tool_groups first. This does not change permissions or connect to a server.",
            "inputSchema": {
                "type": "object",
                "properties": {"group": {"type": "string", "minLength": 1, "description": "Stable group id returned by list_tool_groups."}},
                "required": ["group"],
                "additionalProperties": false
            },
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}
        },
        {
            "name": "import_sessions",
            "description": "Preview or append sessions from a local MeatShell/XenTerm v1 portable export, native sessions.json, or FinalShell JSON. Defaults to dry_run=true. Applying requires --allow-config-import; all calls require the MCP file-transfer permission. Existing sessions are never overwritten: equivalent complete profiles are skipped and distinct aliases get fresh IDs. Returns counts and fixed compatibility warnings without source field values. Export files contain reversible credential obfuscation and must be kept private.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "local_path": {"type": "string", "minLength": 1, "description": "JSON file on the server host, at most 16 MiB."},
                    "dry_run": {"type": "boolean", "default": true}
                },
                "required": ["local_path"],
                "additionalProperties": false
            },
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}
        },
        {
            "name": "export_sessions",
            "description": "Write every saved session to a new private portable export on the server host. Requires both MCP saved-credentials and file-transfer permissions. An export contains reversible credential obfuscation, so keep it private. Pass include_credentials=true explicitly to acknowledge the credential export. The destination must not already exist and must be outside the source profile directory. Only saved sessions are exported; global settings, host trust and external key files are not included.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "local_path": {"type": "string", "minLength": 1, "description": "New file path on the server host. Must not exist and must be outside the XenTerm profile directory."},
                    "include_credentials": {"type": "boolean", "default": false, "description": "Must be true; acknowledged that the export contains recoverable credentials."}
                },
                "required": ["local_path", "include_credentials"],
                "additionalProperties": false
            },
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false}
        },
        {
            "name": "list_sessions",
            "description": "List saved XenTerm sessions without exposing passwords, private keys, or other secrets. Requires the MCP saved-credentials permission.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "group": { "type": "string", "description": "Optional exact session group filter." }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "get_session",
            "description": "Get non-secret connection metadata for one saved XenTerm session. Requires the MCP saved-credentials permission.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_id": { "type": "string", "description": "Stable session id returned by list_sessions." }
                },
                "required": ["session_id"],
                "additionalProperties": false
            }
        },
        {
            "name": "start_dynamic_tunnel",
            "description": "Start a saved dynamic SOCKS5 forward without a GUI or shell. Requires saved-credential and command permissions. Returns loopback proxy address, handle and state. Owned by this MCP session only; other processes are not adopted. Released on owner exit, session expiry or explicit release.",
            "inputSchema": { "type": "object", "properties": {
                "session_id": { "type": "string" },
                "forward_index": { "type": "integer", "minimum": 0, "description": "Index from get_session.dynamic_forwards. May be omitted only with one dynamic rule." }
            }, "required": ["session_id"], "additionalProperties": false }
        },
        {
            "name": "ensure_dynamic_tunnel",
            "description": "Start or reuse the same saved dynamic rule within this MCP owner. Changed configuration or a disconnected handle is an error: release then restart. Never adopts another process's listening port.",
            "inputSchema": { "type": "object", "properties": {
                "session_id": { "type": "string" }, "forward_index": { "type": "integer", "minimum": 0 }
            }, "required": ["session_id"], "additionalProperties": false }
        },
        {
            "name": "dynamic_tunnel_status",
            "description": "Get the lifecycle state for a dynamic tunnel handle owned by this MCP session.",
            "annotations": { "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false },
            "inputSchema": { "type": "object", "properties": { "handle": { "type": "string" } }, "required": ["handle"], "additionalProperties": false }
        },
        {
            "name": "release_dynamic_tunnel",
            "description": "Release this owner's dynamic tunnel, closing its listener, active SOCKS clients and SSH route. Unknown or other-owner handles are rejected.",
            "inputSchema": { "type": "object", "properties": { "handle": { "type": "string" } }, "required": ["handle"], "additionalProperties": false }
        },
        {
            "name": "run_command",
            "description": "Execute one non-interactive command on a saved SSH session. Requires the MCP saved-credentials and arbitrary-command permissions. Use get_access_policy to inspect the configured capabilities and optional execution history. SSH account and server permissions apply. XenTerm does not request per-operation risk approval.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_id": { "type": "string", "description": "Stable session id returned by list_sessions." },
                    "command": { "type": "string", "minLength": 1 },
                    "timeout_seconds": { "type": "integer", "minimum": 1, "maximum": 300, "default": 30 },
                    "max_output_bytes": { "type": "integer", "minimum": 1024, "maximum": 4194304, "default": 1048576 }
                },
                "required": ["session_id", "command"],
                "additionalProperties": false
            }
        },
        {
            "name": "list_remote_files",
            "description": "List a remote directory over XenTerm SFTP without exposing credentials. Requires the MCP file-transfer permission.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_id": { "type": "string" },
                    "path": { "type": "string", "default": "." },
                    "timeout_seconds": { "type": "integer", "minimum": 1, "maximum": 300, "default": 30 }
                },
                "required": ["session_id"],
                "additionalProperties": false
            }
        },
        {
            "name": "read_remote_text_file",
            "description": "Read a bounded UTF-8 text file over XenTerm SFTP. Binary, oversized, or excessively long files are rejected. Requires the MCP file-transfer permission.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_id": { "type": "string" },
                    "path": { "type": "string", "minLength": 1 },
                    "timeout_seconds": { "type": "integer", "minimum": 1, "maximum": 300, "default": 30 }
                },
                "required": ["session_id", "path"],
                "additionalProperties": false
            }
        },
        {
            "name": "upload_file",
            "description": "Upload one local file to a remote directory over XenTerm SFTP. Requires the MCP file-transfer permission.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_id": { "type": "string" },
                    "local_path": { "type": "string", "minLength": 1 },
                    "remote_directory": { "type": "string", "minLength": 1 },
                    "timeout_seconds": { "type": "integer", "minimum": 1, "maximum": 300, "default": 120 }
                },
                "required": ["session_id", "local_path", "remote_directory"],
                "additionalProperties": false
            }
        },
        {
            "name": "download_file",
            "description": "Download one remote file into an existing local directory over XenTerm SFTP. Existing files are not overwritten. Requires the MCP file-transfer permission.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_id": { "type": "string" },
                    "remote_path": { "type": "string", "minLength": 1 },
                    "local_directory": { "type": "string", "minLength": 1 },
                    "timeout_seconds": { "type": "integer", "minimum": 1, "maximum": 300, "default": 120 }
                },
                "required": ["session_id", "remote_path", "local_directory"],
                "additionalProperties": false
            }
        },
        {
            "name": "delete_remote_path",
            "description": "Delete one remote file or directory through XenTerm SFTP. Directories are removed recursively. Requires the MCP file-transfer permission and waits for the remote operation to finish.",
            "inputSchema": {"type": "object", "properties": {
                "session_id": {"type": "string"}, "path": {"type": "string", "minLength": 1},
                "timeout_seconds": {"type": "integer", "minimum": 1, "maximum": 300, "default": 30}
            }, "required": ["session_id", "path"], "additionalProperties": false},
            "annotations": {"readOnlyHint": false, "destructiveHint": true, "idempotentHint": false, "openWorldHint": false}
        },
        {
            "name": "rename_remote_path",
            "description": "Rename or move one remote file or directory through XenTerm SFTP. Requires the MCP file-transfer permission and waits for the remote operation to finish.",
            "inputSchema": {"type": "object", "properties": {
                "session_id": {"type": "string"}, "from": {"type": "string", "minLength": 1}, "to": {"type": "string", "minLength": 1},
                "timeout_seconds": {"type": "integer", "minimum": 1, "maximum": 300, "default": 30}
            }, "required": ["session_id", "from", "to"], "additionalProperties": false},
            "annotations": {"readOnlyHint": false, "destructiveHint": true, "idempotentHint": false, "openWorldHint": false}
        },
        {
            "name": "chmod_remote_path",
            "description": "Change POSIX permission bits on one remote path through XenTerm SFTP. Mode is an integer such as 493 for 0755. Requires the MCP file-transfer permission.",
            "inputSchema": {"type": "object", "properties": {
                "session_id": {"type": "string"}, "path": {"type": "string", "minLength": 1},
                "mode": {"type": "integer", "minimum": 0, "maximum": 4095},
                "timeout_seconds": {"type": "integer", "minimum": 1, "maximum": 300, "default": 30}
            }, "required": ["session_id", "path", "mode"], "additionalProperties": false},
            "annotations": {"readOnlyHint": false, "destructiveHint": true, "idempotentHint": true, "openWorldHint": false}
        },
        {
            "name": "mkdir_remote_path",
            "description": "Create one remote directory through XenTerm SFTP. Existing paths are not overwritten. Requires the MCP file-transfer permission.",
            "inputSchema": {"type": "object", "properties": {
                "session_id": {"type": "string"}, "path": {"type": "string", "minLength": 1},
                "timeout_seconds": {"type": "integer", "minimum": 1, "maximum": 300, "default": 30}
            }, "required": ["session_id", "path"], "additionalProperties": false},
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false}
        },
        {
            "name": "touch_remote_file",
            "description": "Create one empty remote file through XenTerm SFTP. Existing paths are rejected. Requires the MCP file-transfer permission.",
            "inputSchema": {"type": "object", "properties": {
                "session_id": {"type": "string"}, "path": {"type": "string", "minLength": 1},
                "timeout_seconds": {"type": "integer", "minimum": 1, "maximum": 300, "default": 30}
            }, "required": ["session_id", "path"], "additionalProperties": false},
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false}
        },
        {
            "name": "write_remote_text_file",
            "description": "Overwrite one remote UTF-8 text file through XenTerm SFTP, limited to 512 KiB. Requires the MCP file-transfer permission and waits for the remote write to close successfully.",
            "inputSchema": {"type": "object", "properties": {
                "session_id": {"type": "string"}, "path": {"type": "string", "minLength": 1},
                "content": {"type": "string", "maxLength": 524288},
                "timeout_seconds": {"type": "integer", "minimum": 1, "maximum": 300, "default": 30}
            }, "required": ["session_id", "path", "content"], "additionalProperties": false},
            "annotations": {"readOnlyHint": false, "destructiveHint": true, "idempotentHint": true, "openWorldHint": false}
        }
    ]);
    annotate_group_metadata(&mut definitions);
    definitions
}

fn annotate_group_metadata(definitions: &mut Value) {
    let Some(tools) = definitions.as_array_mut() else {
        return;
    };
    for tool in tools {
        let Some(name) = tool["name"].as_str() else {
            continue;
        };
        let Some(group) = crate::automation::group_for_tool(name) else {
            continue;
        };
        let object = tool.as_object_mut().expect("tool definition object");
        let metadata = object
            .entry("_meta")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .expect("tool metadata object");
        metadata.insert("xenterm".to_string(), json!({"group": group}));
    }
}

/// Apply the standard MCP cursor pagination contract to a deterministic tool
/// array. The page size is deliberately large enough that today's default
/// compatibility catalog remains one page, while future additions can grow
/// without forcing clients to receive an unbounded response.
pub(super) fn paginate_tools(definitions: Value, cursor: Option<&str>) -> Result<Value, String> {
    let tools = definitions
        .as_array()
        .ok_or_else(|| "tool definitions must be an array".to_string())?;
    let start = match cursor {
        None => 0,
        Some(cursor) => parse_cursor(cursor)?,
    };
    if start > tools.len() {
        return Err("tool cursor is outside the current tool list".to_string());
    }
    let end = start.saturating_add(TOOL_PAGE_SIZE).min(tools.len());
    let mut result = json!({"tools": tools[start..end].to_vec()});
    if end < tools.len() {
        result["nextCursor"] = json!(format!("xenterm-tools-v1:{end}"));
    }
    Ok(result)
}

fn parse_cursor(cursor: &str) -> Result<usize, String> {
    let value = cursor
        .strip_prefix("xenterm-tools-v1:")
        .ok_or_else(|| "invalid tool cursor".to_string())?;
    value
        .parse::<usize>()
        .map_err(|_| "invalid tool cursor".to_string())
}

pub(super) async fn call_mcp(
    name: &str,
    arguments: &Value,
    allow_config_import: bool,
) -> Result<Value> {
    crate::automation::call(
        name,
        arguments,
        crate::automation::Frontend::Mcp {
            allow_config_import,
        },
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn definitions_do_not_expose_secret_arguments() {
        let text = definitions().to_string();
        assert!(!text.contains("\"password\":"));
        assert!(!text.contains("\"private_key_inline\":"));
        assert!(text.contains("run_command"));
        assert!(text.contains("\"group\":\"commands\""));
    }

    /// Export must stay reachable from the protocol adapter.
    ///
    /// It used to exist only in the CLI, which meant an MCP caller allowed to
    /// run arbitrary commands still could not read the profile it was acting
    /// on. Both adapters now route through `automation::call`, so the tool has
    /// to be advertised here or the parity silently comes back.
    #[test]
    fn export_sessions_is_advertised() {
        let tools: Value = definitions();
        let tools = tools.as_array().expect("tool definitions");
        let export = tools
            .iter()
            .find(|tool| tool["name"] == "export_sessions")
            .expect("export_sessions must be advertised");

        let required: Vec<&str> = export["inputSchema"]["required"]
            .as_array()
            .expect("required list")
            .iter()
            .filter_map(|value| value.as_str())
            .collect();
        assert!(required.contains(&"local_path"));
        assert!(
            required.contains(&"include_credentials"),
            "export must require an explicit credential acknowledgement"
        );
    }

    /// Every advertised tool must have a dispatch arm.
    ///
    /// A definition with no matching arm only fails when a client calls it, so
    /// assert the pairing here instead. The dispatch table lives in the shared
    /// automation layer because CLI and MCP both call through it.
    #[test]
    fn advertised_tools_are_dispatched() {
        let source = include_str!("../../automation/impls/tools.rs");
        let tools: Value = definitions();
        let tools = tools.as_array().expect("tool definitions");
        for tool in tools {
            let name = tool["name"].as_str().expect("tool name");
            let expected = format!("\"{name}\" =>");
            assert!(
                source.contains(&expected),
                "tool {name} is advertised but has no dispatch arm"
            );
        }
    }

    /// The export must stay behind the saved-credentials and file-transfer gates.
    ///
    /// The description promises the gate, so the implementation has to apply
    /// it. Only checking the file-transfer switch would let an MCP caller with
    /// transfers enabled but credential use disabled read every password in
    /// the profile -- the exact bypass the gate exists to prevent.
    #[test]
    fn export_checks_the_saved_credentials_gate() {
        let source = include_str!("../../automation/impls/tools.rs");
        let start = source
            .find("fn export_sessions(")
            .expect("export_sessions implementation");
        let body = &source[start..];
        let end = body.find("\nasync fn ").unwrap_or(body.len());
        let body = &body[..end];

        assert!(
            body.contains("mcp_use_saved_credentials"),
            "export_sessions must check the saved-credentials permission"
        );
        assert!(
            body.contains("is_unattended"),
            "the saved-credentials gate must only constrain unattended callers"
        );
        assert!(
            body.contains("enforce_export_permissions"),
            "export_sessions must also require file-transfer permission"
        );
        assert!(
            body.contains("export_to_new"),
            "export_sessions must publish through the no-clobber writer"
        );
    }

    #[test]
    fn cursor_pagination_is_stable_and_rejects_unknown_cursors() {
        let definitions = Value::Array(
            (0..(TOOL_PAGE_SIZE + 1))
                .map(|index| json!({"name": format!("tool-{index}")}))
                .collect(),
        );
        let first = paginate_tools(definitions.clone(), None).expect("first page");
        assert_eq!(first["tools"].as_array().unwrap().len(), TOOL_PAGE_SIZE);
        let cursor = first["nextCursor"].as_str().expect("next cursor");
        let second = paginate_tools(definitions.clone(), Some(cursor)).expect("second page");
        assert_eq!(second["tools"].as_array().unwrap().len(), 1);
        assert!(second.get("nextCursor").is_none());
        assert!(paginate_tools(definitions, Some("other-server:10")).is_err());
    }

    #[test]
    fn progressive_exposure_starts_with_core_and_loads_only_requested_group() {
        let mut exposure = ToolExposure::new(ToolMode::Progressive);
        let initial_definitions = exposure.definitions();
        let initial = initial_definitions
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert!(initial.contains(&"list_tool_groups"));
        assert!(!initial.contains(&"run_command"));
        assert!(exposure.load_group("commands").unwrap());
        let loaded_definitions = exposure.definitions();
        let loaded = loaded_definitions
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert!(loaded.contains(&"run_command"));
        assert!(!loaded.contains(&"upload_file"));
        assert!(exposure.load_group("commands").is_ok_and(|changed| !changed));
    }
}
