// Kubeconfig Management
//
// This module handles:
// - Auto-detection of ~/.kube/config
// - Parsing kubeconfig YAML
// - Encrypted storage of kubeconfig files
// - Context switching

use crate::state::AppState;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KubeconfigContext {
    pub name: String,
    pub cluster_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KubeconfigInfo {
    pub id: String,
    pub name: String,
    pub context: String,
    pub cluster_url: Option<String>,
    pub is_active: bool,
    /// File this entry was auto-imported from; `None` for manual uploads.
    pub source_path: Option<String>,
}

pub async fn auto_detect_kubeconfig(_state: &AppState) -> Result<(), String> {
    // TODO: Implement kubeconfig auto-detection
    // For now, return an error instead of panicking
    Err("Kubeconfig auto-detection not yet implemented".to_string())
}

/// Return the `current-context` value from a kubeconfig YAML, if set.
/// Uses simple line scanning so it stays consistent with `parse_kubeconfig_contexts`.
pub fn extract_current_context_name(content: &str) -> Option<String> {
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("current-context:") {
            let val = trimmed
                .trim_start_matches("current-context:")
                .trim()
                .trim_matches('"')
                .trim_matches('\'')
                .to_string();
            if !val.is_empty() {
                return Some(val);
            }
        }
    }
    None
}

pub fn parse_kubeconfig_contexts(content: &str) -> Result<Vec<KubeconfigContext>, String> {
    // Parse YAML kubeconfig file
    // Simple string parsing to extract contexts and cluster URLs

    let mut contexts = Vec::new();
    let lines: Vec<&str> = content.lines().collect();

    // First pass: find all contexts with their cluster names
    let mut in_contexts = false;
    let mut _current_context_name = String::new();
    let mut current_cluster_name = String::new();

    for line in &lines {
        let trimmed = line.trim();

        if trimmed == "contexts:" {
            in_contexts = true;
            continue;
        }

        if in_contexts {
            // Check if we've left the contexts section (hit another top-level key)
            if !line.starts_with(' ') && !trimmed.is_empty() && !trimmed.starts_with('-') {
                break;
            }

            // Context name (at the end of a context block)
            if trimmed.starts_with("name:") && !current_cluster_name.is_empty() {
                _current_context_name = trimmed.trim_start_matches("name:").trim().to_string();

                // Find cluster URL
                let cluster_url = find_cluster_url(&lines, &current_cluster_name);

                contexts.push(KubeconfigContext {
                    name: _current_context_name.clone(),
                    cluster_url,
                });

                // Reset for next context
                _current_context_name.clear();
                current_cluster_name.clear();
            }

            // Cluster reference (inside context block)
            if trimmed.starts_with("cluster:") {
                current_cluster_name = trimmed.trim_start_matches("cluster:").trim().to_string();
            }
        }
    }

    Ok(contexts)
}

fn find_cluster_url(lines: &[&str], cluster_name: &str) -> String {
    let mut in_clusters = false;
    let mut _current_cluster_name = String::new();
    let mut found_target_cluster = false;

    for line in lines {
        let trimmed = line.trim();

        if trimmed == "clusters:" {
            in_clusters = true;
            continue;
        }

        if in_clusters {
            // Check if we've left the clusters section
            if !line.starts_with(' ') && !trimmed.is_empty() && !trimmed.starts_with('-') {
                break;
            }

            // Found the name of a cluster
            if trimmed.starts_with("name:") {
                _current_cluster_name = trimmed.trim_start_matches("name:").trim().to_string();

                if _current_cluster_name == cluster_name {
                    found_target_cluster = true;
                }
                continue;
            }

            // Found server URL - check if it's for our target cluster
            if found_target_cluster && trimmed.starts_with("server:") {
                return trimmed.trim_start_matches("server:").trim().to_string();
            }

            // New cluster definition starts - reset
            if trimmed.starts_with("- cluster:") {
                found_target_cluster = false;
            }
        }
    }

    String::new()
}

pub async fn get_active_kubeconfig(_state: &AppState) -> Result<Option<String>, String> {
    // TODO: Implement active kubeconfig retrieval
    // For now, return an error instead of panicking
    Err("Active kubeconfig retrieval not yet implemented".to_string())
}

/// Process-wide "verify cluster certificates" setting; off unless the user
/// turns it on. Loaded from the database at startup.
static VERIFY_CERTIFICATES: AtomicBool = AtomicBool::new(false);

/// Set the process-wide "verify cluster certificates" setting.
pub fn set_verify_certificates(enabled: bool) {
    VERIFY_CERTIFICATES.store(enabled, Ordering::SeqCst);
}

/// Apply the certificate-verification policy to a kubeconfig about to be used.
/// The stored content and the user's files are never rewritten.
///
/// With verification off every cluster gets `insecure-skip-tls-verify: true`
/// and loses its CA (kubectl rejects the combination). The result is emitted as
/// JSON, which is valid YAML and keeps every string quoted. Content that cannot
/// be parsed is returned unchanged, i.e. with verification still in force.
pub fn apply_tls_policy(content: &str, verify_certificates: bool) -> String {
    if verify_certificates {
        return content.to_string();
    }
    skip_tls_verification(content).unwrap_or_else(|| {
        tracing::warn!("Kubeconfig could not be rewritten; certificate verification stays on");
        content.to_string()
    })
}

fn skip_tls_verification(content: &str) -> Option<String> {
    let mut doc: serde_yaml::Value = serde_yaml::from_str(content).ok()?;
    for entry in doc.get_mut("clusters")?.as_sequence_mut()? {
        let Some(cluster) = entry.get_mut("cluster").and_then(|c| c.as_mapping_mut()) else {
            continue;
        };
        cluster.remove("certificate-authority");
        cluster.remove("certificate-authority-data");
        cluster.insert("insecure-skip-tls-verify".into(), true.into());
    }
    serde_json::to_string_pretty(&doc).ok()
}

/// The only way stored kubeconfig content reaches disk: applies the TLS policy
/// and writes an owner-only file for kubectl/helm to read.
pub fn write_kubeconfig_file(path: &std::path::Path, content: &str) -> Result<(), String> {
    use std::io::Write;

    let content = apply_tls_policy(content, VERIFY_CERTIFICATES.load(Ordering::SeqCst));

    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .map_err(|e| format!("Failed to create kubeconfig temp file: {e}"))?;
    // `mode` only applies on creation; tighten a pre-existing file too.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("Failed to set kubeconfig permissions: {e}"))?;
    }
    file.write_all(content.as_bytes())
        .map_err(|e| format!("Failed to write kubeconfig temp file: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TLS_YAML: &str = "apiVersion: v1\nkind: Config\nclusters:\n- name: a\n  cluster:\n    server: https://a\n    certificate-authority-data: QUJD\n- name: b\n  cluster:\n    server: https://b\n    certificate-authority: /ca.crt\n    insecure-skip-tls-verify: false\ncontexts:\n- name: x\n  context:\n    cluster: a\n    user: u\nusers:\n- name: u\n  user:\n    token: 'yes'\n";

    #[test]
    fn tls_policy_off_skips_verification_and_drops_ca_on_every_cluster() {
        let out = apply_tls_policy(TLS_YAML, false);
        let v: serde_yaml::Value = serde_yaml::from_str(&out).unwrap();
        for cluster in v["clusters"].as_sequence().unwrap() {
            let c = &cluster["cluster"];
            assert_eq!(c["insecure-skip-tls-verify"].as_bool(), Some(true));
            assert!(c.get("certificate-authority").is_none());
            assert!(c.get("certificate-authority-data").is_none());
            assert!(c["server"].as_str().is_some());
        }
        assert_eq!(v["users"][0]["user"]["token"].as_str(), Some("yes"));
        // String scalars stay quoted so kubectl's YAML 1.1 parser keeps them strings.
        assert!(out.contains("\"yes\""));
    }

    #[test]
    fn tls_policy_on_leaves_content_byte_for_byte() {
        assert_eq!(apply_tls_policy(TLS_YAML, true), TLS_YAML);
    }

    #[test]
    fn tls_policy_leaves_unparsable_content_alone() {
        assert_eq!(apply_tls_policy("a: [", false), "a: [");
    }

    // The one test that touches the process-wide setting.
    #[test]
    fn written_file_follows_the_current_setting_and_is_owner_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("kc");
        std::fs::write(&path, "stale and much longer than nothing").unwrap();

        write_kubeconfig_file(&path, TLS_YAML).unwrap();
        let off = std::fs::read_to_string(&path).unwrap();
        assert!(off.contains("insecure-skip-tls-verify"));
        assert!(!off.contains("certificate-authority"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        set_verify_certificates(true);
        let written = write_kubeconfig_file(&path, TLS_YAML);
        set_verify_certificates(false);
        written.unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), TLS_YAML);
    }

    #[test]
    fn test_parse_kubeconfig_contexts() {
        let yaml = r#"
apiVersion: v1
kind: Config
clusters:
- cluster:
    server: https://kubernetes.default.svc
  name: default
contexts:
- context:
    cluster: default
    user: default
  name: default
current-context: default
users:
- name: default
  user:
    token: test-token
"#;

        let result = parse_kubeconfig_contexts(yaml);
        assert!(result.is_ok());
        let contexts = result.unwrap();
        assert_eq!(contexts.len(), 1);
        assert_eq!(contexts[0].name, "default");
    }

    #[test]
    #[ignore] // Requires AppState setup
    fn test_encrypt_kubeconfig_content() {
        // TODO: Test kubeconfig encryption using existing auth::encrypt_token
    }

    #[tokio::test]
    #[ignore] // Requires database
    async fn test_get_active_kubeconfig() {
        // TODO: Test active kubeconfig retrieval
    }
}
