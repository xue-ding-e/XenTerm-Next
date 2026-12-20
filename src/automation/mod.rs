//! Shared non-interactive automation capabilities.
//!
//! CLI and MCP are adapters over this module. Protocol framing, argument
//! presentation, and human-readable output stay in their respective adapters.

#[path = "impls/sftp.rs"]
mod sftp;
#[path = "impls/catalog.rs"]
mod catalog;
#[path = "struct/mod.rs"]
mod structs;
#[path = "impls/tools.rs"]
mod tools;
#[path = "impls/saved_route.rs"]
mod saved_route;

pub(crate) use structs::Frontend;
pub(crate) use structs::execution_log;

pub(crate) use catalog::{group, group_for_tool, group_value, groups_value, TOOL_GROUPS};
pub(crate) use tools::{access_policy, call};

/// Safe remote diagnostic shared by MCP gates and subsequent tool loads.
pub(crate) const MCP_CONFIG_UNAVAILABLE_MESSAGE: &str =
    "MCP configuration is unavailable; request denied. Check the selected profile and retry.";
