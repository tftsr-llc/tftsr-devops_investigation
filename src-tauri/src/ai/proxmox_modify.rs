//! Pure rules for the `modify_proxmox` assistant tool: which Proxmox changes need the
//! user's approval (Tier 2) and which are refused outright (Tier 3), and how request
//! parameters are validated and shown. Anything not listed as approvable is refused, so a
//! new Proxmox endpoint can never become auto-allowed by accident.

use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Post,
    Put,
    Delete,
}

impl Method {
    pub fn parse(s: &str) -> Option<Method> {
        match s.trim().to_ascii_uppercase().as_str() {
            "POST" => Some(Method::Post),
            "PUT" => Some(Method::Put),
            "DELETE" => Some(Method::Delete),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Delete => "DELETE",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gate {
    /// Runs only after the user approves. `keys` lists the only parameters the request may
    /// carry (`name#` stands for `name` followed by digits, e.g. `net#` = net0, net1, ...).
    Approve {
        reason: String,
        keys: &'static [&'static str],
    },
    /// Never runs; the text says why.
    Deny(String),
}

const POWER_KEYS: &[&str] = &["timeout", "forceStop"];
const SNAPSHOT_KEYS: &[&str] = &["snapname", "description", "vmstate"];
const ROLLBACK_KEYS: &[&str] = &["start"];
const CLONE_KEYS: &[&str] = &[
    "newid",
    "name",
    "description",
    "target",
    "full",
    "pool",
    "snapname",
    "storage",
];
const MIGRATE_KEYS: &[&str] = &[
    "target",
    "online",
    "targetstorage",
    "restart",
    "timeout",
    "bwlimit",
];
/// Sizing, naming and network settings only. No disks, devices, scripts, raw QEMU
/// arguments, cloud-init overrides, `delete` or `force`.
const CONFIG_KEYS: &[&str] = &[
    "cores",
    "sockets",
    "vcpus",
    "cpulimit",
    "cpuunits",
    "memory",
    "balloon",
    "swap",
    "name",
    "hostname",
    "description",
    "tags",
    "onboot",
    "startup",
    "protection",
    "nameserver",
    "searchdomain",
    "net#",
];
const RESIZE_KEYS: &[&str] = &["disk", "size"];
const VZDUMP_KEYS: &[&str] = &["vmid", "mode", "storage", "compress", "notes-template"];
const NONE: &[&str] = &[];

/// Decide the gate for `method path`. `path` is already validated (`/nodes/...`).
pub fn classify_mutation(method: Method, path: &str) -> Gate {
    let seg: Vec<&str> = path.trim_matches('/').split('/').collect();
    let approve = |why: &str, keys: &'static [&'static str]| Gate::Approve {
        reason: why.to_string(),
        keys,
    };
    let deny = |why: &str| Gate::Deny(why.to_string());

    // /nodes/{node}/(qemu|lxc)/...
    if let ["nodes", _node, "qemu" | "lxc", rest @ ..] = seg.as_slice() {
        match (method, rest) {
            (Method::Post, []) => {
                return deny("Creating or restoring a guest can overwrite an existing one; do it in the Proxmox UI")
            }
            (Method::Delete, [_id]) => {
                return deny("Destroying a VM or container is destructive and is never run by the assistant")
            }
            (Method::Post, [_id, "status", action]) => {
                return if matches!(
                    *action,
                    "start" | "stop" | "shutdown" | "reboot" | "reset" | "suspend" | "resume"
                ) {
                    approve("Change the power state of a guest", POWER_KEYS)
                } else {
                    deny("Unknown power action")
                };
            }
            (Method::Post, [_id, "snapshot"]) => return approve("Create a snapshot", SNAPSHOT_KEYS),
            (Method::Post, [_id, "snapshot", _name, "rollback"]) => {
                return approve(
                    "IRREVERSIBLE: roll a guest back to a snapshot (discards changes made since)",
                    ROLLBACK_KEYS,
                )
            }
            (Method::Delete, [_id, "snapshot", _name]) => {
                return approve("IRREVERSIBLE: delete a snapshot", NONE)
            }
            (Method::Post, [_id, "clone"]) => return approve("Clone a guest", CLONE_KEYS),
            (Method::Post, [_id, "migrate"]) => {
                return approve("Migrate a guest to another node", MIGRATE_KEYS)
            }
            (Method::Put | Method::Post, [_id, "config"]) => {
                return approve("Change a guest's sizing, name or network settings", CONFIG_KEYS)
            }
            (Method::Put, [_id, "resize"]) => return approve("Grow a guest disk", RESIZE_KEYS),
            _ => {}
        }
    }
    match (method, seg.as_slice()) {
        (Method::Post, ["nodes", _node, "vzdump"]) => approve("Start a backup", VZDUMP_KEYS),
        (Method::Post, ["nodes", _node, "services", _svc, "start" | "restart" | "reload"]) => {
            approve("Control a host service", NONE)
        }
        (Method::Post, ["nodes", _node, "services", _svc, "stop"]) => deny(
            "Stopping a host service can cut off management access or break quorum; \
             restart or reload it instead",
        ),
        (Method::Delete, ["nodes", _node, "tasks", _upid]) => approve("Stop a running task", NONE),
        (Method::Delete, _) => deny("This delete is destructive and is never run by the assistant"),
        _ => deny(
            "This change is not on the list of actions the assistant may request; \
             make it in the Proxmox UI",
        ),
    }
}

fn key_matches(pattern: &str, key: &str) -> bool {
    match pattern.strip_suffix('#') {
        Some(prefix) => key
            .strip_prefix(prefix)
            .is_some_and(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit())),
        None => pattern == key,
    }
}

/// Every parameter must be one the endpoint's rule lists.
pub fn check_keys(params: &BTreeMap<String, String>, allowed: &[&str]) -> Result<(), String> {
    for k in params.keys() {
        if !allowed.iter().any(|p| key_matches(p, k)) {
            return Err(if allowed.is_empty() {
                format!("This action takes no parameters, but `{k}` was given")
            } else {
                format!(
                    "Parameter `{k}` is not allowed for this action. Allowed: {}",
                    allowed.join(", ")
                )
            });
        }
    }
    Ok(())
}

const MAX_PARAMS: usize = 20;
const MAX_VALUE: usize = 500;
/// A key naming any of these is a credential, whatever its exact spelling.
const SECRET_FRAGMENTS: &[&str] = &["pass", "key", "secret", "token", "ticket", "cred"];

fn scalar_params(
    params: &serde_json::Map<String, serde_json::Value>,
) -> Result<BTreeMap<String, String>, String> {
    if params.len() > MAX_PARAMS {
        return Err(format!("At most {MAX_PARAMS} parameters are allowed"));
    }
    let mut out = BTreeMap::new();
    for (k, v) in params {
        let key_ok = !k.is_empty()
            && k.len() <= 40
            && k.chars().all(|c| {
                c.is_ascii_lowercase()
                    || c.is_ascii_uppercase()
                    || c.is_ascii_digit()
                    || c == '_'
                    || c == '-'
            });
        if !key_ok {
            return Err(format!("Parameter name `{k}` is not valid"));
        }
        let lower = k.to_ascii_lowercase();
        if SECRET_FRAGMENTS.iter().any(|f| lower.contains(f)) {
            return Err(format!(
                "Parameter `{k}` looks like a credential; the assistant may not send it"
            ));
        }
        let value = match v {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Bool(b) => (if *b { "1" } else { "0" }).to_string(),
            serde_json::Value::Number(n) => n.to_string(),
            _ => {
                return Err(format!(
                    "Parameter `{k}` must be a string, number or boolean"
                ))
            }
        };
        // Printable ASCII only: no control, zero-width, bidi or line-separator characters.
        if value.len() > MAX_VALUE || !value.chars().all(|c| (' '..='~').contains(&c)) {
            return Err(format!(
                "Parameter `{k}` is too long or has characters other than printable ASCII"
            ));
        }
        out.insert(k.clone(), value);
    }
    Ok(out)
}

/// Request parameters of a change: scalar values only, bounded, never credentials.
pub fn validate_params(
    params: &serde_json::Map<String, serde_json::Value>,
) -> Result<BTreeMap<String, String>, String> {
    scalar_params(params)
}

/// Query parameters of a read: only the log and filter options, with a bounded `limit`.
pub fn validate_read_params(
    params: &serde_json::Map<String, serde_json::Value>,
) -> Result<BTreeMap<String, String>, String> {
    const READ_KEYS: &[&str] = &[
        "limit",
        "start",
        "since",
        "until",
        "lastentries",
        "service",
        "typefilter",
        "vmid",
        "type",
        "errors",
        "source",
    ];
    let out = scalar_params(params)?;
    check_keys(&out, READ_KEYS)?;
    if let Some(l) = out.get("limit") {
        if l.parse::<u32>().map_or(true, |n| n > 1000) {
            return Err("`limit` must be a number up to 1000".to_string());
        }
    }
    Ok(out)
}

/// What the approval dialog shows: connection, method, path and one line per parameter,
/// values quoted so they cannot pass for extra parameters.
pub fn approval_text(
    connection: &str,
    method: Method,
    path: &str,
    params: &BTreeMap<String, String>,
) -> String {
    let mut text = format!("[Proxmox: {connection}] {} {path}", method.as_str());
    for (k, v) in params {
        let quoted = serde_json::to_string(v).unwrap_or_default();
        text.push_str(&format!("\n  {k}={quoted}"));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn approve(m: Method, p: &str) -> bool {
        matches!(classify_mutation(m, p), Gate::Approve { .. })
    }
    fn deny(m: Method, p: &str) -> bool {
        matches!(classify_mutation(m, p), Gate::Deny(_))
    }

    #[test]
    fn methods_parse_case_insensitively_and_get_is_not_one() {
        assert_eq!(Method::parse("post"), Some(Method::Post));
        assert_eq!(Method::parse("PUT"), Some(Method::Put));
        assert_eq!(Method::parse("Delete"), Some(Method::Delete));
        assert_eq!(Method::parse("GET"), None);
        assert_eq!(Method::parse("PATCH"), None);
    }

    #[test]
    fn power_snapshot_clone_migrate_config_backup_need_approval() {
        for (m, p) in [
            (Method::Post, "/nodes/pve1/qemu/100/status/start"),
            (Method::Post, "/nodes/pve1/qemu/100/status/shutdown"),
            (Method::Post, "/nodes/pve1/qemu/100/status/stop"),
            (Method::Post, "/nodes/pve1/lxc/200/status/reboot"),
            (Method::Post, "/nodes/pve1/qemu/100/snapshot"),
            (Method::Post, "/nodes/pve1/qemu/100/snapshot/s1/rollback"),
            (Method::Delete, "/nodes/pve1/qemu/100/snapshot/s1"),
            (Method::Post, "/nodes/pve1/qemu/100/clone"),
            (Method::Post, "/nodes/pve1/qemu/100/migrate"),
            (Method::Put, "/nodes/pve1/qemu/100/config"),
            (Method::Post, "/nodes/pve1/qemu/100/config"),
            (Method::Put, "/nodes/pve1/lxc/200/config"),
            (Method::Post, "/nodes/pve1/vzdump"),
            (Method::Post, "/nodes/pve1/services/pveproxy/restart"),
            (Method::Post, "/nodes/pve1/services/pveproxy/reload"),
            (
                Method::Delete,
                "/nodes/pve1/tasks/UPID:pve1:0001:0002:0003:qmstart:100:root@pam:",
            ),
        ] {
            assert!(approve(m, p), "{m:?} {p}");
        }
    }

    #[test]
    fn destructive_and_unlisted_changes_are_refused() {
        for (m, p) in [
            (Method::Post, "/nodes/pve1/qemu"),
            (Method::Post, "/nodes/pve1/lxc"),
            (Method::Post, "/nodes/pve1/services/pveproxy/stop"),
            (Method::Post, "/nodes/pve1/services/sshd/stop"),
            (Method::Delete, "/nodes/pve1/qemu/100"),
            (Method::Delete, "/nodes/pve1/lxc/200"),
            (Method::Post, "/nodes/pve1/status"),
            (
                Method::Delete,
                "/nodes/pve1/storage/local/content/local:iso/x.iso",
            ),
            (Method::Post, "/nodes/pve1/disks/wipedisk"),
            (Method::Post, "/nodes/pve1/disks/zfs"),
            (Method::Put, "/nodes/pve1/disks/initgpt"),
            (Method::Post, "/cluster/config/join"),
            (Method::Delete, "/cluster/ha/resources/vm:100"),
            (Method::Delete, "/storage/local"),
            (Method::Delete, "/pools/p"),
            (Method::Post, "/nodes/pve1/qemu/100/template"),
            (Method::Post, "/nodes/pve1/qemu/100/agent/exec"),
            (Method::Post, "/nodes/pve1/qemu/100/status/unknown"),
            (Method::Post, "/nodes/pve1/services/pveproxy/disable"),
            (Method::Post, "/nodes/pve1/ceph/osd"),
        ] {
            assert!(deny(m, p), "{m:?} {p}");
        }
    }

    #[test]
    fn the_method_must_match_the_endpoint() {
        assert!(deny(Method::Delete, "/nodes/pve1/qemu/100/status/stop"));
        assert!(deny(Method::Put, "/nodes/pve1/qemu/100/status/start"));
        assert!(deny(Method::Post, "/nodes/pve1/qemu/100/snapshot/s1"));
    }

    #[test]
    fn approval_reasons_are_human_readable() {
        match classify_mutation(Method::Post, "/nodes/pve1/qemu/100/status/stop") {
            Gate::Approve { reason, .. } => {
                assert!(reason.to_lowercase().contains("power"), "{reason}")
            }
            g => panic!("{g:?}"),
        }
        match classify_mutation(Method::Delete, "/nodes/pve1/qemu/100") {
            Gate::Deny(t) => assert!(t.to_lowercase().contains("destroy"), "{t}"),
            g => panic!("{g:?}"),
        }
    }

    #[test]
    fn params_accept_scalars_and_reject_credentials_and_structures() {
        let ok = json!({"snapname": "before-upgrade", "vmstate": 0, "force": true, "newid": 101});
        let got = validate_params(ok.as_object().unwrap()).unwrap();
        assert_eq!(got["snapname"], "before-upgrade");
        assert_eq!(got["vmstate"], "0");
        assert_eq!(got["force"], "1");
        assert_eq!(got["newid"], "101");
        for bad in [
            json!({"password": "x"}),
            json!({"cipassword": "x"}),
            json!({"sshkeys": "k"}),
            json!({"token": "t"}),
            json!({"a": {"nested": 1}}),
            json!({"a": [1, 2]}),
            json!({"a": null}),
            json!({"Bad Key": 1}),
            json!({"k": "line\nbreak"}),
            json!({"k": "x".repeat(501)}),
        ] {
            assert!(validate_params(bad.as_object().unwrap()).is_err(), "{bad}");
        }
        let many: serde_json::Map<String, serde_json::Value> =
            (0..21).map(|i| (format!("k{i}"), json!(1))).collect();
        assert!(validate_params(&many).is_err());
    }

    #[test]
    fn approval_text_names_connection_method_path_and_params() {
        let mut p = BTreeMap::new();
        p.insert("snapname".to_string(), "s1".to_string());
        let t = approval_text("prod", Method::Post, "/nodes/pve1/qemu/100/snapshot", &p);
        assert!(
            t.contains("prod")
                && t.contains("POST")
                && t.contains("/nodes/pve1/qemu/100/snapshot")
                && t.contains("snapname=\"s1\""),
            "{t}"
        );
    }

    fn keys_of(m: Method, p: &str) -> Vec<&'static str> {
        match classify_mutation(m, p) {
            Gate::Approve { keys, .. } => keys.to_vec(),
            g => panic!("{g:?}"),
        }
    }

    fn params(v: serde_json::Value) -> BTreeMap<String, String> {
        validate_params(v.as_object().unwrap()).unwrap()
    }

    #[test]
    fn only_listed_keys_pass_for_an_endpoint() {
        let cfg = "/nodes/pve1/qemu/100/config";
        assert!(check_keys(
            &params(json!({"cores": 4, "memory": 8192, "net0": "virtio,bridge=vmbr0"})),
            &keys_of(Method::Put, cfg)
        )
        .is_ok());
        for bad in [
            json!({"args": "-chardev x"}),
            json!({"hookscript": "local:snippets/x.sh"}),
            json!({"cicustom": "user=local:snippets/u"}),
            json!({"skiplock": 1}),
            json!({"delete": "scsi0"}),
            json!({"force": 1}),
            json!({"hostpci0": "0000:01:00"}),
            json!({"virtio0": "/dev/sda"}),
            json!({"mp0": "/,mp=/host"}),
            json!({"serial0": "/dev/ttyS0"}),
        ] {
            assert!(
                check_keys(&params(bad.clone()), &keys_of(Method::Put, cfg)).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn vzdump_and_power_keys_are_narrow() {
        let vz = keys_of(Method::Post, "/nodes/pve1/vzdump");
        assert!(check_keys(
            &params(
                json!({"vmid": 100, "mode": "snapshot", "storage": "local", "compress": "zstd"})
            ),
            &vz
        )
        .is_ok());
        for bad in [
            "script",
            "dumpdir",
            "tmpdir",
            "remove",
            "prune-backups",
            "mailto",
            "all",
            "exclude",
            "stdout",
        ] {
            assert!(
                check_keys(&params(json!({bad: "x"})), &vz).is_err(),
                "{bad}"
            );
        }
        let st = keys_of(Method::Post, "/nodes/pve1/qemu/100/status/stop");
        assert!(check_keys(&params(json!({"timeout": 30})), &st).is_ok());
        assert!(check_keys(&params(json!({"skiplock": 1})), &st).is_err());
    }

    #[test]
    fn delete_and_param_less_endpoints_take_no_params() {
        assert!(keys_of(Method::Delete, "/nodes/pve1/qemu/100/snapshot/s1").is_empty());
        assert!(check_keys(&params(json!({"force": 1})), &[]).is_err());
        assert!(check_keys(&BTreeMap::new(), &[]).is_ok());
    }

    #[test]
    fn irreversible_actions_say_so() {
        for (m, p) in [
            (Method::Post, "/nodes/pve1/qemu/100/snapshot/s1/rollback"),
            (Method::Delete, "/nodes/pve1/qemu/100/snapshot/s1"),
        ] {
            match classify_mutation(m, p) {
                Gate::Approve { reason, .. } => {
                    assert!(reason.contains("IRREVERSIBLE"), "{reason}")
                }
                g => panic!("{g:?}"),
            }
        }
    }

    #[test]
    fn values_are_printable_ascii_and_the_approval_text_cannot_be_spoofed() {
        for bad in ["a\u{202e}b", "a\u{200b}b", "a\u{2028}b", "caf\u{e9}"] {
            assert!(
                validate_params(json!({"name": bad}).as_object().unwrap()).is_err(),
                "{bad:?}"
            );
        }
        let p = params(json!({"name": "x  args=-foo"}));
        let t = approval_text("prod", Method::Put, "/nodes/pve1/qemu/100/config", &p);
        assert!(t.contains("name=\"x  args=-foo\""), "{t}");
        assert!(t.lines().count() > 1, "one parameter per line: {t}");
    }

    #[test]
    fn credential_like_keys_are_found_by_substring() {
        for k in [
            "ssh-public-keys",
            "encryption-key",
            "new-password",
            "master-pubkey",
            "api-token",
            "my-secret",
        ] {
            assert!(
                validate_params(json!({k: "x"}).as_object().unwrap()).is_err(),
                "{k}"
            );
        }
    }

    #[test]
    fn read_params_are_limited_to_log_and_filter_options() {
        assert!(validate_read_params(
            json!({"limit": 200, "since": "2026-01-01", "service": "pveproxy"})
                .as_object()
                .unwrap()
        )
        .is_ok());
        assert!(validate_read_params(json!({"limit": 5000}).as_object().unwrap()).is_err());
        assert!(
            validate_read_params(json!({"type": "user", "x": 1}).as_object().unwrap()).is_err()
        );
    }
}
