// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

//! Read-only Proxmox query tool for AI chat.
//!
//! Lets the model fetch real Proxmox VE/PBS data (GET only, allowlisted API
//! paths) from a saved connection instead of guessing. Credentials never
//! leave this module and are never written to the audit log.

use crate::ai::{ParameterProperty, Tool, ToolCall, ToolParameters};
use std::collections::HashMap;

/// Maximum characters of JSON returned to the model.
const MAX_OUTPUT_CHARS: usize = 60_000;
/// Maximum accepted API path length.
const MAX_PATH_LEN: usize = 300;

/// A saved Proxmox connection, as surfaced to the AI for selection by name.
pub struct ProxmoxConnectionSummary {
    pub name: String,
    /// Stored cluster type (`ve` or `pbs`).
    pub kind: String,
}

/// Top-level path segments that may be queried.
const ALLOWED_ROOTS: &[&str] = &["version", "cluster", "nodes", "storage", "pools"];
/// Second segments permitted under `/cluster`.
const ALLOWED_CLUSTER_CHILDREN: &[&str] = &[
    "status",
    "resources",
    "nodes",
    "ha",
    "backup",
    "ceph",
    "tasks",
    "options",
    "log",
];
/// Segments that are never allowed anywhere in a path (consoles, secrets,
/// tickets, action endpoints).
const DENIED_SEGMENTS: &[&str] = &[
    "vncproxy",
    // Log contents, guest-agent RPCs and host network/hosts files are not inventory data.
    "syslog",
    "journal",
    "agent",
    "hosts",
    "firewall",
    "vncwebsocket",
    "vncshell",
    "termproxy",
    "spiceproxy",
    "spiceshell",
    "mtunnel",
    "mtunnelwebsocket",
    "ticket",
    "token",
    "tokens",
    "password",
    "shell",
    "execute",
    "upgrade",
    "subscription",
    "download",
    "download-url",
    "file-restore",
    "access",
    "users",
];

/// Load saved Proxmox connections for tool-schema generation. Empty on any
/// error so a DB hiccup degrades to "no connections" rather than failing chat.
pub fn list_connection_summaries(state: &crate::state::AppState) -> Vec<ProxmoxConnectionSummary> {
    let db = match state.db.lock() {
        Ok(db) => db,
        Err(_) => return Vec::new(),
    };
    summaries_from_conn(&db)
}

fn summaries_from_conn(conn: &rusqlite::Connection) -> Vec<ProxmoxConnectionSummary> {
    let mut stmt =
        match conn.prepare("SELECT name, cluster_type FROM proxmox_clusters ORDER BY name") {
            Ok(stmt) => stmt,
            Err(_) => return Vec::new(),
        };
    let rows = stmt.query_map([], |row| {
        Ok(ProxmoxConnectionSummary {
            name: row.get(0)?,
            kind: row.get(1)?,
        })
    });
    match rows {
        Ok(rows) => rows.filter_map(Result::ok).collect(),
        Err(_) => Vec::new(),
    }
}

/// Tool definition for `query_proxmox`.
pub fn tool_definition(conns: &[ProxmoxConnectionSummary]) -> Tool {
    let mut properties = HashMap::new();

    let names: Vec<String> = conns.iter().map(|c| c.name.clone()).collect();
    let connection_description = if names.is_empty() {
        "Name of a saved Proxmox connection. No Proxmox connections are currently saved, so this tool cannot be used yet.".to_string()
    } else {
        let listing: Vec<String> = conns
            .iter()
            .map(|c| format!("{} ({})", c.name, c.kind))
            .collect();
        format!(
            "Name of a saved Proxmox connection to query. Available: {}.",
            listing.join(", ")
        )
    };
    properties.insert(
        "connection_name".to_string(),
        ParameterProperty {
            prop_type: "string".to_string(),
            description: connection_description,
            enum_values: if names.is_empty() { None } else { Some(names) },
        },
    );
    properties.insert(
        "path".to_string(),
        ParameterProperty {
            prop_type: "string".to_string(),
            description: "Proxmox API path to GET, starting with '/', without query string. Examples: /version, /cluster/status, /cluster/resources, /nodes, /nodes/<node>/status, /nodes/<node>/qemu, /nodes/<node>/lxc, /nodes/<node>/storage, /storage.".to_string(),
            enum_values: None,
        },
    );

    Tool {
        name: "query_proxmox".to_string(),
        description: "Read-only query of a saved Proxmox VE/PBS connection: performs an HTTP GET on an allowlisted Proxmox API path and returns the real JSON data. Results are real data from the live system and must be cited, never invented or extrapolated. This tool cannot create, modify, or delete anything, cannot open consoles, and cannot read credentials or tickets. Use it to inspect cluster status, nodes, VMs, containers, storage, and tasks.".to_string(),
        parameters: ToolParameters {
            param_type: "object".to_string(),
            properties,
            required: vec!["connection_name".to_string(), "path".to_string()],
        },
    }
}

/// Validate and normalise an API path. Only allowlisted GET paths pass.
pub fn validate_path(path: &str) -> Result<String, String> {
    if path.is_empty() {
        return Err("Path is empty".to_string());
    }
    if path.len() > MAX_PATH_LEN {
        return Err(format!("Path exceeds {MAX_PATH_LEN} characters"));
    }
    if !path.starts_with('/') {
        return Err("Path must start with '/'".to_string());
    }
    if path.contains("..") {
        return Err("Path must not contain '..'".to_string());
    }
    if path.contains("//") {
        return Err("Path must not contain '//'".to_string());
    }
    if let Some(bad) = path
        .chars()
        .find(|c| !(c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_' | '.' | ':' | '@')))
    {
        return Err(format!(
            "Path contains a disallowed character ({bad:?}); query strings, encoding and whitespace are not permitted"
        ));
    }

    let trimmed = path.trim_end_matches('/');
    let segments: Vec<&str> = trimmed.split('/').skip(1).collect();
    if segments.is_empty() || segments.iter().any(|s| s.is_empty() || *s == ".") {
        return Err("Path has no valid segments".to_string());
    }

    let root = segments[0].to_ascii_lowercase();
    if !ALLOWED_ROOTS.contains(&root.as_str()) {
        return Err(format!(
            "Path /{} is not allowed. Allowed prefixes: {}",
            segments[0],
            ALLOWED_ROOTS
                .iter()
                .map(|r| format!("/{r}"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if root == "cluster" {
        let child_ok = segments
            .get(1)
            .map(|s| ALLOWED_CLUSTER_CHILDREN.contains(&s.to_ascii_lowercase().as_str()))
            .unwrap_or(false);
        if !child_ok {
            return Err(format!(
                "Path under /cluster must start with one of: {}",
                ALLOWED_CLUSTER_CHILDREN
                    .iter()
                    .map(|c| format!("/cluster/{c}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    for seg in &segments {
        if DENIED_SEGMENTS.contains(&seg.to_ascii_lowercase().as_str()) {
            return Err(format!("Path segment '{seg}' is not permitted"));
        }
    }

    Ok(trimmed.to_string())
}

/// Truncate to `max` characters with an explicit note of what was dropped.
fn truncate_output(text: &str, max: usize) -> String {
    let total = text.chars().count();
    if total <= max {
        return text.to_string();
    }
    let kept: String = text.chars().take(max).collect();
    format!("{kept}\n[truncated: {} more characters]", total - max)
}

fn parse_args(arguments: &str) -> Result<(String, String), String> {
    let args: serde_json::Value = serde_json::from_str(arguments)
        .map_err(|e| format!("Failed to parse tool arguments: {e}"))?;
    let name = args
        .get("connection_name")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing connection_name parameter".to_string())?;
    let path = args
        .get("path")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing path parameter".to_string())?;
    Ok((name.to_string(), path.to_string()))
}

struct ConnectionRow {
    id: String,
    name: String,
    url: String,
    port: u16,
    username: String,
    encrypted_credentials: String,
}

fn find_connection(conn: &rusqlite::Connection, name: &str) -> Result<ConnectionRow, String> {
    let available = summaries_from_conn(conn);
    if available.is_empty() {
        return Err("No Proxmox connections are saved".to_string());
    }
    let wanted = available
        .iter()
        .find(|c| c.name == name)
        .or_else(|| available.iter().find(|c| c.name.eq_ignore_ascii_case(name)));
    let Some(wanted) = wanted else {
        let names: Vec<&str> = available.iter().map(|c| c.name.as_str()).collect();
        return Err(format!(
            "Unknown Proxmox connection '{name}'. Available connections: {}",
            names.join(", ")
        ));
    };
    conn.query_row(
        "SELECT id, name, url, port, username, encrypted_credentials \
         FROM proxmox_clusters WHERE name = ?1 LIMIT 1",
        [&wanted.name],
        |row| {
            Ok(ConnectionRow {
                id: row.get(0)?,
                name: row.get(1)?,
                url: row.get(2)?,
                port: row.get(3)?,
                username: row.get(4)?,
                encrypted_credentials: row.get(5)?,
            })
        },
    )
    .map_err(|e| format!("Failed to load Proxmox connection: {e}"))
}

fn decrypt_password(encrypted: &str) -> Result<String, String> {
    let json = crate::integrations::auth::decrypt_token(encrypted)
        .map_err(|e| format!("Failed to decrypt credentials: {e}"))?;
    let value: serde_json::Value =
        serde_json::from_str(&json).map_err(|e| format!("Failed to parse credentials: {e}"))?;
    value
        .get("password")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .ok_or_else(|| "Password not found in credentials".to_string())
}

fn audit(
    state: &crate::state::AppState,
    connection: &str,
    path: &str,
    outcome: &str,
    bytes: usize,
) {
    // The model controls both strings: bound what lands in the audit table.
    let connection: String = connection.chars().take(MAX_PATH_LEN).collect();
    let path: String = path.chars().take(MAX_PATH_LEN).collect();
    let details = serde_json::json!({
        "tool": "query_proxmox",
        "connection": connection,
        "path": path,
        "outcome": outcome,
        "bytes_returned": bytes,
    })
    .to_string();
    if let Ok(db) = state.db.lock() {
        if let Err(e) = crate::audit::log::write_audit_event(
            &db,
            "proxmox_query",
            "proxmox_connection",
            &connection,
            &details,
        ) {
            tracing::warn!("Failed to write Proxmox query audit event: {e}");
        }
    }
}

/// Execute a `query_proxmox` tool call (GET only).
pub async fn execute(
    tool_call: &ToolCall,
    state: &crate::state::AppState,
) -> Result<String, String> {
    let (name, raw_path) = parse_args(&tool_call.arguments)?;

    let path = match validate_path(&raw_path) {
        Ok(p) => p,
        Err(e) => {
            audit(state, &name, &raw_path, "rejected", 0);
            return Err(format!("Path rejected: {e}"));
        }
    };

    match fetch(state, &name, &path).await {
        Ok(output) => {
            audit(state, &name, &path, "success", output.len());
            Ok(output)
        }
        Err(e) => {
            audit(state, &name, &path, "failure", 0);
            Err(e)
        }
    }
}

async fn fetch(state: &crate::state::AppState, name: &str, path: &str) -> Result<String, String> {
    crate::licensing::guard::require(state, crate::licensing::guard::Entitlement::Proxmox)?;

    // Resolve the saved connection; the std MutexGuard is dropped before any await.
    let row = {
        let db = state
            .db
            .lock()
            .map_err(|e| format!("Failed to lock database: {e}"))?;
        find_connection(&db, name)?
    };

    let cached = {
        let clusters = state.proxmox_clusters.lock().await;
        clusters.get(&row.id).cloned()
    };
    let client = match cached {
        Some(client) => client,
        None => {
            let password = decrypt_password(&row.encrypted_credentials)?;
            let mut client = crate::proxmox::ProxmoxClient::new(&row.url, row.port, &row.username);
            client
                .authenticate(&password)
                .await
                .map_err(|e| format!("Failed to authenticate with Proxmox '{}': {e}", row.name))?;
            let arc = std::sync::Arc::new(tokio::sync::Mutex::new(client));
            let mut clusters = state.proxmox_clusters.lock().await;
            clusters.entry(row.id.clone()).or_insert(arc).clone()
        }
    };

    let mut guard = client.lock().await;
    if guard.ticket_needs_refresh() {
        let password = decrypt_password(&row.encrypted_credentials)?;
        guard
            .authenticate(&password)
            .await
            .map_err(|e| format!("Failed to re-authenticate with Proxmox '{}': {e}", row.name))?;
    }
    let data: serde_json::Value = guard
        .get(path, guard.ticket.as_deref())
        .await
        .map_err(|e| format!("Proxmox GET {path} failed: {e}"))?;
    drop(guard);

    let pretty = serde_json::to_string_pretty(&data)
        .map_err(|e| format!("Failed to serialise response: {e}"))?;
    Ok(truncate_output(&pretty, MAX_OUTPUT_CHARS))
}

#[cfg(test)]
mod tests {
    #[test]
    fn rejects_log_agent_and_host_file_paths() {
        for p in [
            "/nodes/pve1/syslog",
            "/nodes/pve1/journal",
            "/nodes/pve1/qemu/100/agent/get-fsinfo",
            "/nodes/pve1/hosts",
            "/nodes/pve1/firewall/rules",
        ] {
            assert!(validate_path(p).is_err(), "{p}");
        }
    }

    use super::*;

    #[test]
    fn accepts_allowlisted_paths() {
        for p in [
            "/version",
            "/cluster/status",
            "/cluster/resources",
            "/cluster/nodes",
            "/cluster/ha/status/current",
            "/cluster/backup",
            "/cluster/ceph/status",
            "/nodes",
            "/nodes/pve1/status",
            "/nodes/pve1/qemu",
            "/nodes/pve1/qemu/100/status/current",
            "/nodes/pve1/apt/changelog",
            "/storage",
            "/storage/local-lvm",
            "/pools",
        ] {
            assert_eq!(validate_path(p).as_deref(), Ok(p), "{p}");
        }
    }

    #[test]
    fn strips_trailing_slash() {
        assert_eq!(validate_path("/nodes/").unwrap(), "/nodes");
    }

    #[test]
    fn rejects_malformed_paths() {
        assert!(validate_path("").is_err());
        assert!(validate_path("/").is_err());
        assert!(validate_path("nodes").is_err());
        assert!(validate_path("/nodes/../access/users").is_err());
        assert!(validate_path("/nodes//x").is_err());
        assert!(validate_path("/nodes?x=1").is_err());
        assert!(validate_path("/nodes#a").is_err());
        assert!(validate_path("/nodes/%2e%2e").is_err());
        assert!(validate_path("/nodes/a b").is_err());
        assert!(validate_path("/nodes/a\tb").is_err());
        assert!(validate_path("/nodes\\x").is_err());
        assert!(validate_path("/nodes\n").is_err());
    }

    #[test]
    fn rejects_length_over_cap() {
        let long = format!("/nodes/{}", "a".repeat(MAX_PATH_LEN));
        assert!(validate_path(&long).is_err());
        let ok = format!("/nodes/{}", "a".repeat(MAX_PATH_LEN - 7));
        assert!(validate_path(&ok).is_ok());
    }

    #[test]
    fn rejects_non_allowlisted_roots() {
        for p in [
            "/access/users",
            "/access/ticket",
            "/cluster/config",
            "/cluster",
            "/etc/passwd",
        ] {
            assert!(validate_path(p).is_err(), "{p}");
        }
    }

    #[test]
    fn rejects_denied_segments() {
        for p in [
            "/nodes/pve1/qemu/100/vncproxy",
            "/nodes/pve1/qemu/100/vncwebsocket",
            "/nodes/pve1/termproxy",
            "/nodes/pve1/lxc/100/spiceproxy",
            "/nodes/pve1/qemu/100/mtunnel",
            "/nodes/pve1/ticket",
            "/nodes/pve1/token",
            "/nodes/pve1/password",
            "/nodes/pve1/shell",
            "/nodes/pve1/execute",
            "/nodes/pve1/aplinfo/upgrade",
            "/nodes/pve1/subscription",
            "/NODES/pve1/VNCPROXY",
        ] {
            assert!(validate_path(p).is_err(), "{p}");
        }
    }

    #[test]
    fn tool_definition_lists_names_and_requires_params() {
        let conns = vec![
            ProxmoxConnectionSummary {
                name: "prod".into(),
                kind: "ve".into(),
            },
            ProxmoxConnectionSummary {
                name: "backup".into(),
                kind: "pbs".into(),
            },
        ];
        let tool = tool_definition(&conns);
        assert_eq!(tool.name, "query_proxmox");
        assert_eq!(
            tool.parameters.required,
            vec!["connection_name".to_string(), "path".to_string()]
        );
        let prop = &tool.parameters.properties["connection_name"];
        assert_eq!(
            prop.enum_values.as_deref(),
            Some(&["prod".to_string(), "backup".to_string()][..])
        );
        assert!(tool.parameters.properties.contains_key("path"));
        let d = tool.description.to_lowercase();
        assert!(d.contains("read-only") && d.contains("get") && d.contains("cited"));
        assert!(d.contains("cannot create, modify, or delete"));
    }

    #[test]
    fn tool_definition_without_connections_has_no_enum() {
        let tool = tool_definition(&[]);
        assert!(tool.parameters.properties["connection_name"]
            .enum_values
            .is_none());
        assert!(tool.parameters.properties["connection_name"]
            .description
            .contains("No Proxmox connections"));
    }

    #[test]
    fn truncate_keeps_short_text() {
        assert_eq!(truncate_output("abc", 10), "abc");
        assert_eq!(truncate_output("abc", 3), "abc");
    }

    #[test]
    fn truncate_notes_dropped_characters() {
        let out = truncate_output("abcdefghij", 4);
        assert_eq!(out, "abcd\n[truncated: 6 more characters]");
    }

    #[test]
    fn truncate_is_char_boundary_safe() {
        let out = truncate_output("ééééé", 2);
        assert!(out.starts_with("éé\n[truncated: 3 more"));
    }

    #[test]
    fn parse_args_requires_both_fields() {
        assert!(parse_args("not json").is_err());
        assert!(parse_args(r#"{"path":"/nodes"}"#).is_err());
        assert!(parse_args(r#"{"connection_name":"a"}"#).is_err());
        assert_eq!(
            parse_args(r#"{"connection_name":"a","path":"/nodes"}"#).unwrap(),
            ("a".to_string(), "/nodes".to_string())
        );
    }

    fn test_conn() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE proxmox_clusters (
                id TEXT PRIMARY KEY, name TEXT NOT NULL, cluster_type TEXT NOT NULL,
                url TEXT NOT NULL, port INTEGER NOT NULL DEFAULT 8006,
                username TEXT NOT NULL DEFAULT 'root@pam',
                encrypted_credentials TEXT NOT NULL DEFAULT '');",
        )
        .unwrap();
        conn
    }

    #[test]
    fn summaries_empty_when_table_missing() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        assert!(summaries_from_conn(&conn).is_empty());
    }

    #[test]
    fn summaries_list_saved_connections_sorted() {
        let conn = test_conn();
        conn.execute_batch(
            "INSERT INTO proxmox_clusters (id,name,cluster_type,url) VALUES ('2','zeta','pbs','h2');
             INSERT INTO proxmox_clusters (id,name,cluster_type,url) VALUES ('1','alpha','ve','h1');",
        )
        .unwrap();
        let s = summaries_from_conn(&conn);
        assert_eq!(s.len(), 2);
        assert_eq!((s[0].name.as_str(), s[0].kind.as_str()), ("alpha", "ve"));
        assert_eq!(s[1].name, "zeta");
    }

    #[test]
    fn find_connection_errors_are_descriptive() {
        let conn = test_conn();
        assert_eq!(
            find_connection(&conn, "x").err().unwrap(),
            "No Proxmox connections are saved"
        );
        conn.execute_batch(
            "INSERT INTO proxmox_clusters (id,name,cluster_type,url) VALUES ('1','alpha','ve','h1');",
        )
        .unwrap();
        let err = find_connection(&conn, "nope").err().unwrap();
        assert!(err.contains("alpha"), "{err}");
        assert_eq!(find_connection(&conn, "ALPHA").unwrap().id, "1");
    }
}
