use crate::pii::PiiSpan;
use sha2::{Digest, Sha256};

pub fn apply_redactions(text: &str, spans: &[PiiSpan]) -> String {
    if spans.is_empty() {
        return text.to_string();
    }

    let mut result = String::with_capacity(text.len());
    let mut last_end = 0;

    for span in spans {
        if span.start >= last_end {
            result.push_str(&text[last_end..span.start]);
            result.push_str(&span.replacement);
            last_end = span.end;
        }
    }
    result.push_str(&text[last_end..]);
    result
}

pub fn hash_content(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

/// Redact `text` according to the user's PII settings: enabled pattern types are replaced,
/// disabled ones are left alone. Returns the text and how many spans were replaced.
pub fn redact_with_settings(
    text: &str,
    enabled: &std::collections::HashMap<String, bool>,
) -> (String, usize) {
    let spans = crate::pii::detector::PiiDetector::from_enabled(enabled).detect(text);
    (apply_redactions(text, &spans), spans.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pii::{PiiSpan, PiiType};

    #[test]
    fn test_apply_redactions() {
        let text = "Server 192.168.1.1 is down";
        let spans = vec![PiiSpan::new(
            PiiType::Ipv4,
            7,
            18,
            "192.168.1.1".to_string(),
        )];
        let redacted = apply_redactions(text, &spans);
        assert_eq!(redacted, "Server [IPv4] is down");
        assert!(!redacted.contains("192.168.1.1"));
    }

    #[test]
    fn test_empty_spans() {
        let text = "No PII here";
        let redacted = apply_redactions(text, &[]);
        assert_eq!(redacted, text);
    }

    #[test]
    fn settings_decide_what_is_redacted() {
        use std::collections::HashMap;
        let text = "node 172.16.4.9 owner admin@example.com";
        let mut enabled: HashMap<String, bool> = HashMap::new();
        let (out, n) = redact_with_settings(text, &enabled);
        assert!(
            !out.contains("172.16.4.9") && !out.contains("admin@example.com"),
            "{out}"
        );
        assert!(n >= 2);

        enabled.insert("ip_address".into(), false);
        let (out, _) = redact_with_settings(text, &enabled);
        assert!(
            out.contains("172.16.4.9"),
            "disabled type must pass through: {out}"
        );
        assert!(!out.contains("admin@example.com"), "{out}");

        enabled.insert("email".into(), false);
        enabled.insert("hostname".into(), false);
        let (out, n) = redact_with_settings(text, &enabled);
        assert_eq!((out.as_str(), n), (text, 0));
    }
}
