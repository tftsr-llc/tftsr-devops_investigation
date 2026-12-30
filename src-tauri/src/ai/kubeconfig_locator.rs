//! Find which saved kubeconfig a named host or namespace belongs to.
//!
//! The default for Kubernetes work is the user's local `~/.kube/config`. When the
//! user names a specific host or namespace, the assistant calls `find_kubeconfig`,
//! which looks through every saved kubeconfig: it matches the host against each
//! entry's name, context and server address, and probes each cluster read-only for
//! the namespace. Everything it reports comes from those lookups.

/// One saved kubeconfig, as needed for matching.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub id: String,
    pub name: String,
    pub context: String,
    pub server: String,
}

/// What a namespace probe against one kubeconfig found.
#[derive(Debug, Clone, PartialEq)]
pub enum Probe {
    Found,
    NotFound,
    Unreachable(String),
}

/// Indexes of the candidates whose name, context or server address contains `needle`
/// (case-insensitive). An empty needle matches nothing.
pub fn host_matches(candidates: &[Candidate], needle: &str) -> Vec<usize> {
    let needle = needle.trim().to_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    candidates
        .iter()
        .enumerate()
        .filter(|(_, c)| {
            [&c.name, &c.context, &c.server]
                .iter()
                .any(|field| field.to_lowercase().contains(&needle))
        })
        .map(|(i, _)| i)
        .collect()
}

/// A Kubernetes namespace name: an RFC 1123 label, at most 63 characters.
pub fn valid_namespace(ns: &str) -> bool {
    let b = ns.as_bytes();
    !b.is_empty()
        && b.len() <= 63
        && b[0].is_ascii_alphanumeric()
        && b[b.len() - 1].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
        && !b[0].is_ascii_uppercase()
}

/// The text returned to the assistant: what was searched, what matched, and where each
/// fact came from. Never claims more than the probes returned.
pub fn render_report(
    host: Option<&str>,
    namespace: Option<&str>,
    candidates: &[Candidate],
    host_hits: &[usize],
    probes: &[(usize, Probe)],
    skipped: usize,
) -> String {
    let mut out = String::new();
    let mut usable: Vec<&Candidate> = Vec::new();

    if let Some(h) = host {
        out.push_str(&format!(
            "Host search for `{h}` over {} saved kubeconfig(s) (matched on name, context and server address):\n",
            candidates.len()
        ));
        if host_hits.is_empty() {
            out.push_str("- No saved kubeconfig matches that host.\n");
        }
        for &i in host_hits {
            if let Some(c) = candidates.get(i) {
                out.push_str(&format!(
                    "- MATCH: kubeconfig `{}` (context `{}`, server {})\n",
                    c.name, c.context, c.server
                ));
                usable.push(c);
            }
        }
        out.push('\n');
    }

    if let Some(ns) = namespace {
        out.push_str(&format!(
            "Namespace `{ns}` probed read-only on each saved kubeconfig with `kubectl get namespace {ns}`:\n"
        ));
        for (i, probe) in probes {
            let Some(c) = candidates.get(*i) else {
                continue;
            };
            match probe {
                Probe::Found => {
                    out.push_str(&format!(
                        "- FOUND on kubeconfig `{}` (source: `kubectl get namespace {ns}`, kubeconfig `{}`)\n",
                        c.name, c.name
                    ));
                    usable.push(c);
                }
                Probe::NotFound => out.push_str(&format!(
                    "- not found on kubeconfig `{}` (source: `kubectl get namespace {ns}`, kubeconfig `{}`)\n",
                    c.name, c.name
                )),
                Probe::Unreachable(why) => out.push_str(&format!(
                    "- kubeconfig `{}` unreachable, so it was not checked: {why}\n",
                    c.name
                )),
            }
        }
        if skipped > 0 {
            out.push_str(&format!(
                "- {skipped} more kubeconfig(s) were not probed (probe limit reached).\n"
            ));
        }
        out.push('\n');
    }

    let mut seen: Vec<&str> = Vec::new();
    usable.retain(|c| {
        if seen.contains(&c.name.as_str()) {
            false
        } else {
            seen.push(c.name.as_str());
            true
        }
    });
    match usable.as_slice() {
        [] => out.push_str(
            "Nothing matched. The default stays the local ~/.kube/config (omit kubeconfig_id). \
             Do not assume a cluster: tell the user nothing matched.",
        ),
        [one] => out.push_str(&format!(
            "Use kubeconfig_id `{}` for commands about this target.",
            one.name
        )),
        many => out.push_str(&format!(
            "More than one kubeconfig matched ({}). Say which ones matched and ask the user which to use, \
             or run the command on each with its own kubeconfig_id; do not pick silently.",
            many.iter().map(|c| format!("`{}`", c.name)).collect::<Vec<_>>().join(", ")
        )),
    }
    out
}

/// Most clusters probed per call, and the time each probe may take.
const MAX_PROBES: usize = 15;
const PROBE_TIMEOUT_SECS: u64 = 10;

/// Saved kubeconfigs as match candidates (name, context, server address).
pub fn list_candidates(state: &crate::state::AppState) -> Vec<Candidate> {
    let Ok(db) = state.db.lock() else {
        return Vec::new();
    };
    let Ok(mut stmt) = db.prepare(
        "SELECT id, name, context, COALESCE(cluster_url, '') FROM kubeconfig_files ORDER BY name",
    ) else {
        return Vec::new();
    };
    let rows = stmt.query_map([], |row| {
        Ok(Candidate {
            id: row.get(0)?,
            name: row.get(1)?,
            context: row.get(2)?,
            server: row.get(3)?,
        })
    });
    match rows {
        Ok(rows) => rows.filter_map(Result::ok).collect(),
        Err(_) => Vec::new(),
    }
}

/// The `find_kubeconfig` tool: arguments `host` and/or `namespace`.
pub async fn execute(
    tool_call: &crate::ai::ToolCall,
    app_handle: &tauri::AppHandle<crate::AppRuntime>,
    state: &crate::state::AppState,
) -> Result<String, String> {
    crate::licensing::guard::require(state, crate::licensing::guard::Entitlement::Kubernetes)?;
    let args: serde_json::Value = serde_json::from_str(&tool_call.arguments)
        .map_err(|e| format!("Failed to parse tool arguments: {e}"))?;
    let host = args
        .get("host")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|v| !v.is_empty());
    let namespace = args
        .get("namespace")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|v| !v.is_empty());
    if host.is_none() && namespace.is_none() {
        return Err("Provide a host and/or a namespace to look for.".to_string());
    }
    if let Some(ns) = namespace {
        if !valid_namespace(ns) {
            return Err(format!(
                "`{ns}` is not a valid namespace name (lowercase letters, digits and '-')."
            ));
        }
    }

    let candidates = list_candidates(state);
    if candidates.is_empty() {
        return Err("No kubeconfigs are saved, so there is nothing to search.".to_string());
    }
    let host_hits = host
        .map(|h| host_matches(&candidates, h))
        .unwrap_or_default();

    let mut probes: Vec<(usize, Probe)> = Vec::new();
    let mut skipped = 0;
    if let Some(ns) = namespace {
        // When a host narrowed the search, probe only those clusters.
        let order: Vec<usize> = if host.is_some() && !host_hits.is_empty() {
            host_hits.clone()
        } else {
            (0..candidates.len()).collect()
        };
        // kubectl stops by itself before our own timeout, so no process is left running.
        let command = format!("kubectl get namespace {ns} -o name --request-timeout=8s");
        for (n, i) in order.iter().enumerate() {
            if n >= MAX_PROBES {
                skipped = order.len() - n;
                break;
            }
            let run = crate::shell::executor::execute_with_approval(
                &command,
                app_handle,
                state,
                Some(&candidates[*i].id),
                None,
                None,
            );
            let probe =
                match tokio::time::timeout(std::time::Duration::from_secs(PROBE_TIMEOUT_SECS), run)
                    .await
                {
                    Err(_) => Probe::Unreachable(format!("no answer within {PROBE_TIMEOUT_SECS}s")),
                    Ok(Err(e)) => Probe::Unreachable(e),
                    Ok(Ok(out)) if out.exit_code == 0 => Probe::Found,
                    Ok(Ok(out)) if out.stderr.contains("NotFound") => Probe::NotFound,
                    Ok(Ok(out)) => {
                        Probe::Unreachable(out.stderr.trim().chars().take(200).collect())
                    }
                };
            probes.push((*i, probe));
        }
    }
    Ok(render_report(
        host,
        namespace,
        &candidates,
        &host_hits,
        &probes,
        skipped,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(name: &str, ctx: &str, server: &str) -> Candidate {
        Candidate {
            id: format!("id-{name}"),
            name: name.into(),
            context: ctx.into(),
            server: server.into(),
        }
    }

    fn sample() -> Vec<Candidate> {
        vec![
            c("default", "k3s-prod", "https://172.0.0.61:6443"),
            c("vault-uploaded", "k3s-lab", "https://172.0.0.60:6443"),
            c("Edge-Site", "edge", "https://edge.example.com:6443"),
        ]
    }

    #[test]
    fn host_matches_name_context_and_server_ignoring_case() {
        let s = sample();
        assert_eq!(host_matches(&s, "172.0.0.60"), vec![1]);
        assert_eq!(host_matches(&s, "K3S-PROD"), vec![0]);
        assert_eq!(host_matches(&s, "edge-site"), vec![2]);
        assert_eq!(host_matches(&s, "example.com"), vec![2]);
        assert_eq!(host_matches(&s, "172.0.0."), vec![0, 1]);
    }

    #[test]
    fn host_matches_nothing_for_empty_or_unknown() {
        let s = sample();
        assert!(host_matches(&s, "").is_empty());
        assert!(host_matches(&s, "   ").is_empty());
        assert!(host_matches(&s, "no-such-host").is_empty());
    }

    #[test]
    fn namespace_must_be_a_dns_label() {
        for ok in [
            "default",
            "kube-system",
            "a",
            "ryz-prod",
            "n1",
            &"a".repeat(63),
        ] {
            assert!(valid_namespace(ok), "{ok}");
        }
        for bad in [
            "",
            "Default",
            "-lead",
            "trail-",
            "has space",
            "a;b",
            "a$(x)",
            "a/b",
            "a.b",
            "a\nb",
            &"a".repeat(64),
        ] {
            assert!(!valid_namespace(bad), "{bad:?}");
        }
    }

    #[test]
    fn report_cites_each_probe_and_never_invents_a_match() {
        let s = sample();
        let probes = vec![
            (0, Probe::NotFound),
            (1, Probe::Found),
            (2, Probe::Unreachable("connection refused".into())),
        ];
        let r = render_report(None, Some("ryz-prod"), &s, &[], &probes, 0);
        assert!(r.contains("Namespace `ryz-prod`"));
        assert!(
            r.contains("kubectl get namespace ryz-prod"),
            "cites the command"
        );
        assert!(r.contains("vault-uploaded") && r.contains("FOUND"));
        assert!(r.contains("default") && r.contains("not found"));
        assert!(
            r.contains("Edge-Site")
                && r.contains("unreachable")
                && r.contains("connection refused")
        );
        assert!(r.contains("Use kubeconfig_id `vault-uploaded`"));
    }

    #[test]
    fn report_says_so_when_nothing_matched_or_nothing_was_probed() {
        let s = sample();
        let r = render_report(Some("zzz"), None, &s, &[], &[], 0);
        assert!(r.to_lowercase().contains("no saved kubeconfig matches"));
        assert!(
            r.contains("default"),
            "tells the assistant the default stays in force"
        );
        let r2 = render_report(None, Some("x"), &s, &[], &[(0, Probe::NotFound)], 2);
        assert!(
            r2.contains("2 more kubeconfig"),
            "reports probes it skipped"
        );
        assert!(!r2.contains("Use kubeconfig_id"));
    }

    #[test]
    fn host_hits_are_listed_with_their_server() {
        let s = sample();
        let r = render_report(Some("172.0.0.60"), None, &s, &[1], &[], 0);
        assert!(
            r.contains("vault-uploaded")
                && r.contains("https://172.0.0.60:6443")
                && r.contains("k3s-lab")
        );
        assert!(r.contains("Use kubeconfig_id `vault-uploaded`"));
    }
}
