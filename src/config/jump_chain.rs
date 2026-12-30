use super::{ConfigStore, Session, SessionKind};
use anyhow::{bail, Result};
use std::collections::HashSet;

/// Bound recursive connection/authentication work even for malformed imports.
const MAX_JUMP_HOPS: usize = 16;

/// Validate the part of a VNC route that is self-contained in the target.
///
/// An empty proxy is an intentional direct route for VNC. In particular, this
/// function never calls the environment-aware proxy resolver for an empty
/// value. Saved-hop existence and SSH kinds are checked by
/// [`ConfigStore::resolve_vnc_route`].
pub fn validate_vnc_route(target: &Session) -> Result<()> {
    if target.kind != SessionKind::Vnc {
        bail!("VNC route validation requires a VNC session");
    }
    if !target.proxy.trim().is_empty() {
        let proxy = target.proxy.trim();
        let Some((scheme, authority)) = proxy.split_once("://") else {
            bail!("VNC route proxy must be an explicit SOCKS5 or HTTP URL");
        };
        if !matches!(scheme.to_ascii_lowercase().as_str(), "socks5" | "socks5h" | "http") {
            bail!("VNC route supports SOCKS5 or HTTP CONNECT proxies only");
        }
        let authority = authority.split('/').next().unwrap_or("");
        if authority.is_empty() || authority.chars().any(char::is_control) {
            bail!("VNC route proxy has an invalid authority");
        }
        let host_port = authority.rsplit_once('@').map_or(authority, |(_, value)| value);
        let (host, port) = if let Some(rest) = host_port.strip_prefix('[') {
            let Some((host, port)) = rest.split_once("]:") else {
                bail!("VNC route proxy requires a port");
            };
            (host, port)
        } else {
            let Some((host, port)) = host_port.rsplit_once(':') else {
                bail!("VNC route proxy requires a port");
            };
            (host, port)
        };
        if host.is_empty() || port.parse::<u16>().ok().filter(|p| *p > 0).is_none() {
            bail!("VNC route proxy has an invalid host or port");
        }
    }

    if !target.jump_session_id.trim().is_empty() && !target.jump_session_ids.is_empty() {
        bail!("invalid VNC route: cannot combine legacy and explicit SSH jump settings");
    }
    if !target.proxy.trim().is_empty()
        && (!target.jump_session_id.trim().is_empty() || !target.jump_session_ids.is_empty())
    {
        bail!("invalid VNC route: proxy and SSH jump settings cannot be combined");
    }
    let ids = if !target.jump_session_ids.is_empty() {
        target.jump_session_ids.iter().map(String::as_str).collect::<Vec<_>>()
    } else if !target.jump_session_id.trim().is_empty() {
        vec![target.jump_session_id.as_str()]
    } else {
        Vec::new()
    };
    if ids.len() > MAX_JUMP_HOPS {
        bail!("VNC SSH jump chain exceeds {MAX_JUMP_HOPS} hops");
    }
    let mut seen = HashSet::new();
    for id in ids {
        if id.trim().is_empty() {
            bail!("VNC SSH jump chain contains an empty hop");
        }
        if id == target.id || !seen.insert(id) {
            bail!("VNC SSH jump chain contains a cycle or duplicate hop at {id}");
        }
    }
    Ok(())
}

/// A fresh, never-selected editor row is optional UI scaffolding. Imported or
/// previously selected empty/dangling hops stay in the route and fail validation.
pub(crate) fn draft_jump_ids(rows: impl IntoIterator<Item = (String, bool)>) -> Vec<String> {
    rows.into_iter()
        .filter(|(id, placeholder)| !(*placeholder && id.trim().is_empty()))
        .map(|(id, _)| id)
        .collect()
}

impl ConfigStore {
    /// Immediate jump first; following entries are that jump's ancestors.
    /// Resolve the full graph before any network activity, never silently direct.
    pub fn resolve_jump_chain(&self, target: &Session) -> Result<Vec<Session>> {
        resolve_jump_chain(self.sessions(), target)
    }

    /// Resolve a VNC route without opening a connection. The returned order is
    /// immediate-hop-first, matching the SSH chain resolver.
    pub fn resolve_vnc_route(&self, target: &Session) -> Result<Vec<Session>> {
        validate_vnc_route(target)?;
        resolve_vnc_route_in(self.sessions(), target)
    }
}

pub(super) fn resolve_vnc_route_in(sessions: &[Session], target: &Session) -> Result<Vec<Session>> {
    validate_vnc_route(target)?;
    if target.jump_session_id.is_empty() && target.jump_session_ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut ssh_target = target.clone();
    ssh_target.kind = SessionKind::Ssh;
    resolve_jump_chain(sessions, &ssh_target)
}

pub(super) fn resolve_jump_chain(sessions: &[Session], target: &Session) -> Result<Vec<Session>> {
    if target.kind != SessionKind::Ssh {
        return Ok(Vec::new());
    }
    if !target.jump_session_ids.is_empty() {
        return resolve_explicit_chain(sessions, target);
    }
    if target.jump_session_id.trim().is_empty() {
        return Ok(Vec::new());
    }
    let mut visited = HashSet::from([target.id.clone()]);
    let mut next = target.jump_session_id.as_str();
    let mut chain = Vec::new();
    while !next.trim().is_empty() {
        if !visited.insert(next.to_string()) {
            bail!("SSH jump chain contains a cycle at session {next}");
        }
        if chain.len() >= MAX_JUMP_HOPS {
            bail!("SSH jump chain exceeds {MAX_JUMP_HOPS} hops");
        }
        let hop = sessions
            .iter()
            .find(|s| s.id == next)
            .ok_or_else(|| anyhow::anyhow!("SSH jump session not found: {next}"))?;
        if hop.kind != SessionKind::Ssh {
            bail!("SSH jump session must use SSH: {}", hop.id);
        }
        chain.push(hop.clone());
        if !hop.jump_session_ids.is_empty() {
            for ancestor in resolve_explicit_chain(sessions, hop)? {
                if !visited.insert(ancestor.id.clone()) {
                    bail!("SSH jump chain contains a cycle at session {}", ancestor.id);
                }
                chain.push(ancestor);
            }
            if chain.len() > MAX_JUMP_HOPS {
                bail!("SSH jump chain exceeds {MAX_JUMP_HOPS} hops");
            }
            break;
        }
        next = hop.jump_session_id.as_str();
    }
    Ok(chain)
}

// Return immediate-hop-first, as required by SshSession::connect_via_chain.
fn resolve_explicit_chain(sessions: &[Session], target: &Session) -> Result<Vec<Session>> {
    if target.jump_session_ids.len() > MAX_JUMP_HOPS {
        bail!("SSH jump chain exceeds {MAX_JUMP_HOPS} hops");
    }
    let mut visited = HashSet::from([target.id.as_str()]);
    target
        .jump_session_ids
        .iter()
        .rev()
        .map(|id| {
            if id.trim().is_empty() {
                bail!("Select a session for every SSH jump hop");
            }
            if !visited.insert(id.as_str()) {
                bail!("SSH jump chain contains a cycle at session {id}");
            }
            let hop = sessions
                .iter()
                .find(|s| s.id == *id)
                .ok_or_else(|| anyhow::anyhow!("SSH jump session not found: {id}"))?;
            if hop.kind != SessionKind::Ssh {
                bail!("SSH jump session must use SSH: {id}");
            }
            Ok(hop.clone())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn session(id: &str, jump: &str) -> Session {
        let mut s = Session::new_empty();
        s.id = id.into();
        s.jump_session_id = jump.into();
        s
    }
    #[test]
    fn unused_editor_rows_do_not_block_save_but_broken_routes_do() {
        let mut target = session("target", "");
        target.jump_session_ids = draft_jump_ids([(String::new(), true)]);
        assert!(resolve_jump_chain(&[], &target).unwrap().is_empty());
        target.jump_session_ids = draft_jump_ids([
            ("outer".into(), false),
            (String::new(), true),
            ("inner".into(), false),
        ]);
        let saved = [session("outer", ""), session("inner", "")];
        assert_eq!(
            resolve_jump_chain(&saved, &target)
                .unwrap()
                .iter()
                .map(|hop| hop.id.as_str())
                .collect::<Vec<_>>(),
            ["inner", "outer"]
        );
        // The legacy broken-route sentinel and saved empty entries are not placeholders.
        target.jump_session_ids = draft_jump_ids([(String::new(), false), ("inner".into(), false)]);
        assert!(resolve_jump_chain(&saved, &target)
            .unwrap_err()
            .to_string()
            .contains("Select a session"));
        target.jump_session_ids = draft_jump_ids([("missing".into(), false)]);
        assert!(resolve_jump_chain(&saved, &target)
            .unwrap_err()
            .to_string()
            .contains("not found"));
        target.jump_session_ids = draft_jump_ids([("target".into(), false)]);
        assert!(resolve_jump_chain(&saved, &target)
            .unwrap_err()
            .to_string()
            .contains("cycle"));
    }

    #[test]
    fn direct_and_single_hop() {
        let direct = session("direct", "");
        assert!(resolve_jump_chain(&[], &direct).unwrap().is_empty());
        let target = session("target", "direct");
        assert_eq!(
            resolve_jump_chain(&[direct], &target).unwrap()[0].id,
            "direct"
        );
    }
    #[test]
    fn nested_hops_preserve_order_and_individual_credentials() {
        let target = session("target", "inner");
        let mut inner = session("inner", "outer");
        inner.user = "inside".into();
        let mut outer = session("outer", "");
        outer.user = "outside".into();
        let hops = resolve_jump_chain(&[outer, inner], &target).unwrap();
        assert_eq!(
            hops.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            ["inner", "outer"]
        );
        assert_eq!(
            hops.iter().map(|s| s.user.as_str()).collect::<Vec<_>>(),
            ["inside", "outside"]
        );
    }
    #[test]
    fn missing_inner_ancestor_fails_instead_of_direct_connect() {
        let target = session("target", "inner");
        assert!(resolve_jump_chain(&[], &target).is_err());
        let err = resolve_jump_chain(&[session("inner", "missing")], &target).unwrap_err();
        assert!(err.to_string().contains("missing"));
    }
    #[test]
    fn self_reference_and_long_cycles_are_rejected() {
        let target = session("target", "target");
        assert!(resolve_jump_chain(&[], &target)
            .unwrap_err()
            .to_string()
            .contains("cycle"));
        let target = session("target", "a");
        let saved = [session("a", "b"), session("b", "a")];
        assert!(resolve_jump_chain(&saved, &target)
            .unwrap_err()
            .to_string()
            .contains("cycle"));
    }
    #[test]
    fn non_ssh_hop_is_rejected() {
        let mut hop = session("serial", "");
        hop.kind = SessionKind::Serial;
        assert!(resolve_jump_chain(&[hop], &session("target", "serial")).is_err());
    }
    #[test]
    fn maximum_depth_is_bounded() {
        let mut saved: Vec<Session> = (0..MAX_JUMP_HOPS)
            .map(|i| session(&format!("h{i}"), if i == 0 { "" } else { "unused" }))
            .collect();
        for i in 1..saved.len() {
            saved[i].jump_session_id = format!("h{}", i - 1);
        }
        let target = session("target", &format!("h{}", MAX_JUMP_HOPS - 1));
        assert_eq!(
            resolve_jump_chain(&saved, &target).unwrap().len(),
            MAX_JUMP_HOPS
        );
        saved.push(target);
        let err = resolve_jump_chain(&saved, &session("extra", "target")).unwrap_err();
        assert!(err.to_string().contains("exceeds"));
    }

    #[test]
    fn vnc_route_is_direct_without_proxy_environment_and_rejects_ambiguous_routes() {
        let mut direct = session("vnc", "");
        direct.kind = SessionKind::Vnc;
        assert!(validate_vnc_route(&direct).is_ok());

        direct.proxy = "socks5://127.0.0.1:1080".into();
        assert!(validate_vnc_route(&direct).is_ok());

        direct.jump_session_ids = vec!["hop".into()];
        assert!(validate_vnc_route(&direct).is_err());
        direct.proxy.clear();
        direct.jump_session_ids = vec!["hop".into(), "hop".into()];
        assert!(validate_vnc_route(&direct).is_err());
    }

    #[test]
    fn vnc_route_resolves_only_saved_ssh_hops() {
        let mut target = session("vnc", "");
        target.kind = SessionKind::Vnc;
        target.jump_session_ids = vec!["outer".into(), "inner".into()];
        let outer = session("outer", "");
        let inner = session("inner", "");
        assert_eq!(
            resolve_vnc_route_in(&[outer, inner], &target)
                .unwrap()
                .iter()
                .map(|hop| hop.id.as_str())
                .collect::<Vec<_>>(),
            ["inner", "outer"]
        );
        let mut serial = session("serial", "");
        serial.kind = SessionKind::Serial;
        target.jump_session_ids = vec![serial.id.clone()];
        assert!(resolve_vnc_route_in(&[serial], &target).is_err());
    }
}

#[cfg(test)]
mod editor_tests {
    use super::*;

    fn saved(id: &str) -> Session {
        let mut value = Session::new_empty();
        value.id = id.into();
        value
    }

    #[test]
    fn explicit_order_overrides_inherited_routes_without_mutating_hops() {
        let mut outer = saved("a");
        outer.jump_session_id = "missing".into();
        let inner = saved("b");
        let mut target = saved("target");
        target.jump_session_ids = vec!["a".into(), "b".into()];
        let sessions = [outer, inner];
        let result = resolve_jump_chain(&sessions, &target).unwrap();
        assert_eq!(
            result.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            ["b", "a"]
        );
        target.jump_session_ids.reverse();
        let result = resolve_jump_chain(&sessions, &target).unwrap();
        assert_eq!(
            result.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert_eq!(sessions[0].jump_session_id, "missing");
    }

    #[test]
    fn explicit_invalid_routes_fail_before_connecting() {
        let mut target = saved("target");
        let mut serial = saved("serial");
        serial.kind = SessionKind::Serial;
        let sessions = [saved("a"), serial];
        for ids in [
            vec![""],
            vec!["missing"],
            vec!["target"],
            vec!["serial"],
            vec!["a", "a"],
        ] {
            target.jump_session_ids = ids.into_iter().map(String::from).collect();
            assert!(resolve_jump_chain(&sessions, &target).is_err());
        }
        target.jump_session_ids = (0..17).map(|i| format!("h{i}")).collect();
        assert!(resolve_jump_chain(&sessions, &target)
            .unwrap_err()
            .to_string()
            .contains("exceeds"));
        target.jump_session_ids.clear();
        assert!(resolve_jump_chain(&sessions, &target).unwrap().is_empty());
    }

    #[test]
    fn legacy_target_can_reference_an_explicit_route_and_detect_cross_format_cycles() {
        let mut target = saved("target");
        target.jump_session_id = "b".into();
        let mut inner = saved("b");
        inner.jump_session_ids = vec!["a".into()];
        let hops = resolve_jump_chain(&[saved("a"), inner.clone()], &target).unwrap();
        assert_eq!(
            hops.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            ["b", "a"]
        );
        inner.jump_session_ids = vec!["target".into()];
        assert!(resolve_jump_chain(&[target.clone(), inner], &target).is_err());
    }

    #[test]
    fn ordered_routes_round_trip_and_old_configs_default_to_legacy() {
        let mut target = saved("target");
        target.jump_session_ids = vec!["a".into(), "b".into()];
        let json = serde_json::to_value(&target).unwrap();
        let restored: Session = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(restored.jump_session_ids, ["a", "b"]);
        let mut legacy = json;
        legacy.as_object_mut().unwrap().remove("jump_session_ids");
        let restored: Session = serde_json::from_value(legacy).unwrap();
        assert!(restored.jump_session_ids.is_empty());
    }
}
