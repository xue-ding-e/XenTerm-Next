use serde_json::{json, Value};

/// The stable capability catalog shared by the CLI and MCP adapters.
///
/// Tool schemas still belong to the protocol adapter because MCP and CLI have
/// different presentation needs. The operation names and their grouping belong
/// here so a capability cannot be advertised by one adapter and silently
/// omitted from the other.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ToolGroup {
    pub id: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub tools: &'static [&'static str],
}

const CORE_TOOLS: &[&str] = &[
    "get_access_policy",
    "list_tool_groups",
    "load_tool_group",
    "list_sessions",
    "get_session",
];
const COMMAND_TOOLS: &[&str] = &["run_command"];
const FILE_TOOLS: &[&str] = &[
    "list_remote_files",
    "read_remote_text_file",
    "upload_file",
    "download_file",
    "delete_remote_path",
    "rename_remote_path",
    "chmod_remote_path",
    "mkdir_remote_path",
    "touch_remote_file",
    "write_remote_text_file",
];
const TUNNEL_TOOLS: &[&str] = &[
    "start_dynamic_tunnel",
    "ensure_dynamic_tunnel",
    "dynamic_tunnel_status",
    "release_dynamic_tunnel",
];
const CONFIGURATION_TOOLS: &[&str] = &["import_sessions", "export_sessions"];

pub(crate) const TOOL_GROUPS: &[ToolGroup] = &[
    ToolGroup {
        id: "core",
        title: "Session catalog",
        description: "Access policy, session metadata and the capability catalog.",
        tools: CORE_TOOLS,
    },
    ToolGroup {
        id: "commands",
        title: "Remote commands",
        description: "Run non-interactive commands through saved SSH sessions.",
        tools: COMMAND_TOOLS,
    },
    ToolGroup {
        id: "files",
        title: "Remote files",
        description: "Browse, read, transfer and mutate remote files through SFTP.",
        tools: FILE_TOOLS,
    },
    ToolGroup {
        id: "tunnels",
        title: "Dynamic tunnels",
        description: "Own and inspect saved dynamic SOCKS5 tunnel lifecycles.",
        tools: TUNNEL_TOOLS,
    },
    ToolGroup {
        id: "configuration",
        title: "Configuration transfer",
        description: "Preview or explicitly transfer saved session configurations.",
        tools: CONFIGURATION_TOOLS,
    },
];

pub(crate) fn group(id: &str) -> Option<&'static ToolGroup> {
    TOOL_GROUPS.iter().find(|group| group.id == id)
}

pub(crate) fn group_for_tool(name: &str) -> Option<&'static str> {
    TOOL_GROUPS
        .iter()
        .find(|group| group.tools.iter().any(|tool| *tool == name))
        .map(|group| group.id)
}

pub(crate) fn groups_value() -> Value {
    json!({
        "groups": TOOL_GROUPS.iter().map(|group| json!({
            "id": group.id,
            "title": group.title,
            "description": group.description,
            "tools": group.tools,
        })).collect::<Vec<_>>(),
        "source": "shared automation catalog",
        "loading": {
            "full": "all groups are exposed in the default compatibility mode",
            "progressive": "core is exposed first and load_tool_group activates one group at a time"
        }
    })
}

pub(crate) fn group_value(id: &str) -> Option<Value> {
    group(id).map(|group| {
        json!({
            "id": group.id,
            "title": group.title,
            "description": group.description,
            "tools": group.tools,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_has_one_stable_group() {
        let mut names = Vec::new();
        for group in TOOL_GROUPS {
            for tool in group.tools {
                assert!(group_for_tool(tool).is_some(), "missing group for {tool}");
                assert!(!names.contains(tool), "tool appears in multiple groups: {tool}");
                names.push(*tool);
            }
        }
        assert_eq!(names.len(), 22);
    }

    #[test]
    fn groups_are_deterministic_and_descriptive() {
        let value = groups_value();
        let groups = value["groups"].as_array().expect("groups array");
        assert_eq!(groups.len(), TOOL_GROUPS.len());
        assert!(groups.iter().all(|group| {
            group["id"].as_str().is_some()
                && group["title"].as_str().is_some()
                && group["description"].as_str().is_some()
        }));
    }
}
