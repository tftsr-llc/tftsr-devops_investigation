//! Commands the assistant ran while investigating an issue, rendered as
//! timestamped evidence for the RCA and post-mortem.

use regex::Regex;
use rusqlite::Connection;
use std::sync::OnceLock;

const MAX_COMMANDS: usize = 50;
const MAX_STREAM_CHARS: usize = 2000;

#[derive(Debug, Clone)]
pub struct CommandEvidence {
    pub executed_at: String,
    pub command: String,
    pub tier: i64,
    pub approval_status: String,
    pub exit_code: Option<i64>,
    pub duration_ms: Option<i64>,
    pub stdout: String,
    pub stderr: String,
}

/// Loads the most recent commands for an issue (oldest first), PII-redacting
/// captured output with the user's enabled patterns.
pub fn load_command_evidence(
    db: &Connection,
    issue_id: &str,
    enabled_patterns: &std::collections::HashMap<String, bool>,
) -> Result<Vec<CommandEvidence>, String> {
    let mut stmt = db
        .prepare(
            "SELECT executed_at, command, tier, approval_status, exit_code, execution_time_ms, \
             COALESCE(stdout,''), COALESCE(stderr,'') FROM command_executions \
             WHERE issue_id = ?1 ORDER BY executed_at DESC, rowid DESC LIMIT ?2",
        )
        .map_err(|e| e.to_string())?;
    let detector = crate::pii::PiiDetector::from_enabled(enabled_patterns);
    let redact = |t: String| {
        let spans = detector.detect(&t);
        if spans.is_empty() {
            t
        } else {
            crate::pii::apply_redactions(&t, &spans)
        }
    };
    let rows = stmt
        .query_map(rusqlite::params![issue_id, MAX_COMMANDS as i64], |r| {
            Ok(CommandEvidence {
                executed_at: r.get(0)?,
                command: r.get(1)?,
                tier: r.get(2)?,
                approval_status: r.get(3)?,
                exit_code: r.get(4)?,
                duration_ms: r.get(5)?,
                stdout: r.get(6)?,
                stderr: r.get(7)?,
            })
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for row in rows {
        let mut e = row.map_err(|e| e.to_string())?;
        if reads_secrets(&e.command) {
            e.stdout = if e.stdout.trim().is_empty() {
                String::new()
            } else {
                OMITTED.into()
            };
            e.stderr = if e.stderr.trim().is_empty() {
                String::new()
            } else {
                OMITTED.into()
            };
        } else {
            e.stdout = redact(scrub_secrets(&e.stdout));
            e.stderr = redact(scrub_secrets(&e.stderr));
        }
        out.push(e);
    }
    out.reverse();
    Ok(out)
}

const OMITTED: &str = "[output omitted: the command may expose secrets]";

/// Commands whose output is credentials or likely to contain them. Their output is
/// never copied into a document, whatever the scrubber would have caught.
fn reads_secrets(command: &str) -> bool {
    let c = command.to_lowercase();
    let first = c.split_whitespace().next().unwrap_or("");
    matches!(first, "env" | "printenv" | "set")
        || [
            "secret",
            "config view",
            "--raw",
            "printenv",
            ".env",
            "id_rsa",
            ".pem",
            "shadow",
            "credential",
            "token",
            "kubeconfig",
            ".kube/config",
        ]
        .iter()
        .any(|k| c.contains(k))
}

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).expect("static regex"))
}

/// Always-on secret scrubbing for captured output (independent of the user's PII
/// toggles): PEM blocks, JWTs, cloud keys, bearer tokens, credential-looking
/// `key: value` pairs and every value under a Kubernetes `data:`/`stringData:` map.
pub fn scrub_secrets(text: &str) -> String {
    static PEM: OnceLock<Regex> = OnceLock::new();
    static PEM_OPEN: OnceLock<Regex> = OnceLock::new();
    static JWT: OnceLock<Regex> = OnceLock::new();
    static AWS: OnceLock<Regex> = OnceLock::new();
    static BEARER: OnceLock<Regex> = OnceLock::new();
    static KV: OnceLock<Regex> = OnceLock::new();
    let mut t = re(
        &PEM,
        r"(?s)-----BEGIN [A-Z0-9 ]+-----.*?-----END [A-Z0-9 ]+-----",
    )
    .replace_all(text, "[REDACTED PEM BLOCK]")
    .into_owned();
    t = re(&PEM_OPEN, r"(?s)-----BEGIN [A-Z0-9 ]+-----.*")
        .replace_all(&t, "[REDACTED PEM BLOCK]")
        .into_owned();
    t = re(
        &JWT,
        r"eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]*",
    )
    .replace_all(&t, "[REDACTED JWT]")
    .into_owned();
    t = re(&AWS, r"\b(?:AKIA|ASIA)[A-Z0-9]{16}\b")
        .replace_all(&t, "[REDACTED AWS KEY]")
        .into_owned();
    t = re(&BEARER, r"(?i)\bbearer\s+[A-Za-z0-9._~+/=-]{8,}")
        .replace_all(&t, "Bearer [REDACTED]")
        .into_owned();
    let kv = re(
        &KV,
        r#"(?i)^(\s*[-\w."/]*(?:token|password|passwd|secret|key|credential|authorization|cert)[-\w."/]*\s*[:=]\s*)\S.*$"#,
    );
    let mut out = String::new();
    let mut map_indent: Option<usize> = None;
    for line in t.lines() {
        let indent = line.len() - line.trim_start().len();
        if let Some(base) = map_indent {
            if line.trim().is_empty() || indent > base {
                // Inside a data:/stringData: map: keep the key, drop the value.
                match line.split_once(':') {
                    Some((k, _)) => out.push_str(&format!("{k}: [REDACTED]\n")),
                    None => out.push_str("[REDACTED]\n"),
                }
                continue;
            }
            map_indent = None;
        }
        let trimmed = line.trim();
        if trimmed == "data:" || trimmed == "stringData:" || trimmed == "binaryData:" {
            map_indent = Some(indent);
            out.push_str(line);
            out.push('\n');
            continue;
        }
        out.push_str(&kv.replace(line, "${1}[REDACTED]"));
        out.push('\n');
    }
    out
}

fn excerpt(text: &str) -> String {
    let t = text.trim();
    // Output must not be able to close the surrounding code fence.
    let t = t.replace("```", "'''");
    if t.chars().count() <= MAX_STREAM_CHARS {
        return t;
    }
    let cut: String = t.chars().take(MAX_STREAM_CHARS).collect();
    format!("{cut}\n... [truncated]")
}

fn one_line(text: &str) -> String {
    text.replace(['\n', '\r', '|'], " ").replace('`', "'")
}

/// One timeline row per command: `(timestamp, text)`.
pub fn timeline_rows(evidence: &[CommandEvidence]) -> Vec<(String, String)> {
    evidence
        .iter()
        .map(|e| {
            let exit = e.exit_code.map_or("n/a".to_string(), |c| c.to_string());
            (
                e.executed_at.clone(),
                format!("Command run: `{}` (exit {exit})", one_line(&e.command)),
            )
        })
        .collect()
}

/// "Investigation Evidence" section body (no heading).
pub fn evidence_markdown(evidence: &[CommandEvidence]) -> String {
    if evidence.is_empty() {
        return "_No commands were run through the assistant for this issue._\n\n".to_string();
    }
    let mut md = String::new();
    if evidence.len() >= MAX_COMMANDS {
        md.push_str(&format!(
            "_Showing the most recent {MAX_COMMANDS} commands; earlier ones are not included._\n\n"
        ));
    }
    md.push_str("| Time (UTC) | Command | Tier | Approval | Exit | Duration |\n");
    md.push_str("|------------|---------|------|----------|------|----------|\n");
    for e in evidence {
        md.push_str(&format!(
            "| {} | `{}` | {} | {} | {} | {} |\n",
            e.executed_at,
            one_line(&e.command),
            e.tier,
            e.approval_status,
            e.exit_code.map_or("n/a".to_string(), |c| c.to_string()),
            e.duration_ms
                .map_or("n/a".to_string(), |d| format!("{d} ms")),
        ));
    }
    md.push('\n');
    for (i, e) in evidence.iter().enumerate() {
        md.push_str(&format!(
            "### Command {}: {} (`{}`)\n\n",
            i + 1,
            e.executed_at,
            one_line(&e.command)
        ));
        for (label, text) in [("stdout", &e.stdout), ("stderr", &e.stderr)] {
            if !text.trim().is_empty() {
                md.push_str(&format!("**{label}:**\n\n```\n{}\n```\n\n", excerpt(text)));
            }
        }
    }
    md
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(cmd: &str, out: &str) -> CommandEvidence {
        CommandEvidence {
            executed_at: "2026-12-25 10:00:00".into(),
            command: cmd.into(),
            tier: 1,
            approval_status: "auto".into(),
            exit_code: Some(0),
            duration_ms: Some(12),
            stdout: out.into(),
            stderr: String::new(),
        }
    }

    #[test]
    fn renders_timestamp_command_and_output() {
        let md = evidence_markdown(&[ev("kubectl get pods", "NAME READY")]);
        assert!(md.contains("2026-12-25 10:00:00"));
        assert!(md.contains("`kubectl get pods`"));
        assert!(md.contains("NAME READY"));
    }

    #[test]
    fn output_cannot_close_the_code_fence_and_is_truncated() {
        let md = evidence_markdown(&[ev("x", &format!("a```\n## Fake\n{}", "z".repeat(5000)))]);
        assert!(!md.contains("a```"));
        assert!(md.contains("[truncated]"));
    }

    #[test]
    fn scrubs_kubernetes_secret_yaml_and_key_material() {
        let raw = "apiVersion: v1\ndata:\n  password: aHVudGVyMg==\n  tls.key: LS0tLS1CRUdJTg==\nkind: Secret\nmetadata:\n  name: db\nclient-key-data: QUJD\n-----BEGIN RSA PRIVATE KEY-----\nMIIE\n-----END RSA PRIVATE KEY-----\nAuthorization: Bearer abcdefgh12345678\ntoken: eyJhbGciOiJI.eyJzdWIiOiIx.sig\nAKIAABCDEFGHIJKLMNOP\n";
        let out = scrub_secrets(raw);
        for leak in [
            "aHVudGVyMg",
            "LS0tLS1C",
            "QUJD",
            "MIIE",
            "abcdefgh12345678",
            "eyJhbGci",
            "AKIAABCD",
        ] {
            assert!(!out.contains(leak), "leaked {leak}: {out}");
        }
        assert!(out.contains("kind: Secret") && out.contains("name: db"));
    }

    #[test]
    fn output_of_secret_reading_commands_is_dropped() {
        for c in [
            "kubectl get secret db -o yaml",
            "env",
            "cat .env",
            "kubectl config view --raw",
        ] {
            assert!(reads_secrets(c), "{c}");
        }
        assert!(!reads_secrets("kubectl get pods -A"));
    }

    #[test]
    fn empty_evidence_has_a_placeholder() {
        assert!(evidence_markdown(&[]).contains("No commands were run"));
    }

    #[test]
    fn timeline_rows_are_single_line() {
        let rows = timeline_rows(&[ev("a\nb | c", "")]);
        assert!(!rows[0].1.contains('\n') && !rows[0].1.contains('|'));
    }
}
