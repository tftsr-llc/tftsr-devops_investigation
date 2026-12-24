// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

use crate::pii::patterns::get_patterns;
use crate::pii::{PiiSpan, PiiType};
use regex::Regex;
use std::collections::HashMap;

/// Maps a frontend Security-settings toggle id to the `PiiType` variant(s) it
/// controls. Some backend types have no dedicated frontend toggle and are
/// folded into a related id: MacAddress rides with "hostname" (both are
/// network identifiers); BearerToken and UrlWithCreds ride with "api_key"
/// (both are credential-shaped secrets).
/// The PII settings toggles, in display order. The single source of truth: the detector,
/// the settings defaults and (checked by a test) the frontend toggles all use these ids,
/// and every `PiiType` must be controlled by one of them.
pub const PII_TOGGLE_IDS: &[&str] = &[
    "email",
    "ip_address",
    "phone",
    "ssn",
    "credit_card",
    "hostname",
    "password",
    "api_key",
];

fn pii_types_for_id(id: &str) -> &'static [PiiType] {
    match id {
        "email" => &[PiiType::Email],
        "ip_address" => &[PiiType::Ipv4, PiiType::Ipv6],
        "phone" => &[PiiType::PhoneNumber],
        "ssn" => &[PiiType::Ssn],
        "credit_card" => &[PiiType::CreditCard],
        "hostname" => &[PiiType::Hostname, PiiType::MacAddress],
        "password" => &[PiiType::Password],
        "api_key" => &[PiiType::ApiKey, PiiType::BearerToken, PiiType::UrlWithCreds],
        _ => &[],
    }
}

pub struct PiiDetector {
    patterns: Vec<(PiiType, Regex)>,
}

impl PiiDetector {
    pub fn new() -> Self {
        PiiDetector {
            patterns: get_patterns(),
        }
    }

    /// Builds a detector scanning only the `PiiType`s enabled per the given
    /// settings map (keyed by frontend toggle id). An id absent from the map
    /// is treated as enabled, so a pattern type added in a future release
    /// isn't silently disabled by settings persisted before it existed.
    pub fn from_enabled(enabled: &HashMap<String, bool>) -> Self {
        let enabled_types: std::collections::HashSet<PiiType> = PII_TOGGLE_IDS
            .iter()
            .filter(|id| *enabled.get(**id).unwrap_or(&true))
            .flat_map(|id| pii_types_for_id(id))
            .cloned()
            .collect();

        PiiDetector {
            patterns: get_patterns()
                .into_iter()
                .filter(|(pii_type, _)| enabled_types.contains(pii_type))
                .collect(),
        }
    }

    pub fn detect(&self, text: &str) -> Vec<PiiSpan> {
        let mut spans: Vec<PiiSpan> = Vec::new();

        for (pii_type, regex) in &self.patterns {
            for mat in regex.find_iter(text) {
                spans.push(PiiSpan::new(
                    pii_type.clone(),
                    mat.start(),
                    mat.end(),
                    mat.as_str().to_string(),
                ));
            }
        }

        // Sort by start position
        spans.sort_by_key(|s| s.start);

        // Remove overlapping spans (keep longer one)
        let mut filtered: Vec<PiiSpan> = Vec::new();
        for span in spans {
            if let Some(last) = filtered.last() {
                if span.start < last.end {
                    // Overlap: keep the longer one
                    if span.end - span.start > last.end - last.start {
                        filtered.pop();
                        filtered.push(span);
                    }
                    continue;
                }
            }
            filtered.push(span);
        }

        filtered
    }
}

impl Default for PiiDetector {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_from_enabled_disables_selected_type() {
        let mut enabled = HashMap::new();
        for id in [
            "email",
            "ip_address",
            "phone",
            "ssn",
            "credit_card",
            "hostname",
            "password",
            "api_key",
        ] {
            enabled.insert(id.to_string(), true);
        }
        enabled.insert("ip_address".to_string(), false);

        let detector = PiiDetector::from_enabled(&enabled);
        let spans = detector.detect("Connect to 192.168.1.100 or email admin@example.com");

        assert!(
            !spans.iter().any(|s| s.pii_type == "IPv4"),
            "IPv4 should be disabled"
        );
        assert!(
            spans.iter().any(|s| s.pii_type == "Email"),
            "Email should still be detected"
        );
    }

    #[test]
    fn test_from_enabled_absent_id_defaults_to_enabled() {
        // Empty map: no id explicitly disabled, so everything is still detected.
        let enabled = HashMap::new();
        let detector = PiiDetector::from_enabled(&enabled);
        let spans = detector.detect("IP: 10.0.0.1");
        assert!(spans.iter().any(|s| s.pii_type == "IPv4"));
    }

    #[test]
    fn test_from_enabled_groups_mac_address_with_hostname_toggle() {
        let mut enabled = HashMap::new();
        enabled.insert("hostname".to_string(), false);
        let detector = PiiDetector::from_enabled(&enabled);
        let spans = detector.detect("MAC: aa:bb:cc:dd:ee:ff");
        assert!(
            !spans.iter().any(|s| s.pii_type == "MAC"),
            "MAC should be disabled when the hostname toggle is off"
        );
    }

    #[test]
    fn test_from_enabled_groups_bearer_token_with_api_key_toggle() {
        let mut enabled = HashMap::new();
        enabled.insert("api_key".to_string(), false);
        let detector = PiiDetector::from_enabled(&enabled);
        let spans =
            detector.detect("Authorization: Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.test");
        assert!(
            !spans.iter().any(|s| s.pii_type == "Bearer"),
            "Bearer token should be disabled when the api_key toggle is off"
        );
    }

    #[test]
    fn test_detect_ipv4() {
        let detector = PiiDetector::new();
        let text = "Connected to 192.168.1.100 from 10.0.0.1";
        let spans = detector.detect(text);
        let ipv4_spans: Vec<_> = spans.iter().filter(|s| s.pii_type == "IPv4").collect();
        assert!(!ipv4_spans.is_empty());
        assert!(ipv4_spans.iter().any(|s| s.original == "192.168.1.100"));
    }

    #[test]
    fn test_detect_email() {
        let detector = PiiDetector::new();
        let text = "User admin@example.com logged in";
        let spans = detector.detect(text);
        assert!(spans.iter().any(|s| s.pii_type == "Email"));
    }

    #[test]
    fn test_detect_bearer_token() {
        let detector = PiiDetector::new();
        let text = "Authorization: Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.test";
        let spans = detector.detect(text);
        assert!(spans.iter().any(|s| s.pii_type == "Bearer"));
    }

    #[test]
    fn test_detect_password_keyword() {
        let detector = PiiDetector::new();
        // Full keyword forms
        assert!(detector
            .detect("password: hunter2")
            .iter()
            .any(|s| s.pii_type == "Password"));
        assert!(detector
            .detect("passwd=hunter2")
            .iter()
            .any(|s| s.pii_type == "Password"));
        assert!(detector
            .detect("pwd: hunter2")
            .iter()
            .any(|s| s.pii_type == "Password"));
    }

    #[test]
    fn test_detect_pass_abbreviation() {
        let detector = PiiDetector::new();
        // Abbreviated form used in credential files (was the failing case)
        let text = "user: alpha\npass: abc123!!";
        let spans = detector.detect(text);
        assert!(
            spans.iter().any(|s| s.pii_type == "Password"),
            "Expected Password span for 'pass: abc123!!' — got: {spans:?}"
        );
    }

    #[test]
    fn test_detect_secret_keyword() {
        let detector = PiiDetector::new();
        assert!(detector
            .detect("secret: mysecretvalue")
            .iter()
            .any(|s| s.pii_type == "Password"));
        assert!(detector
            .detect("passphrase: correct horse battery staple")
            .iter()
            .any(|s| s.pii_type == "Password"));
    }

    #[test]
    fn test_detect_password_natural_language() {
        let detector = PiiDetector::new();
        // Direct juxtaposition: "password <value>" (was the second failing case)
        let spans = detector.detect("Is the password password123 good");
        assert!(
            spans.iter().any(|s| s.pii_type == "Password"),
            "Expected Password span for natural-language 'password password123' — got: {spans:?}"
        );
        // "password is X"
        assert!(detector
            .detect("my password is hunter2")
            .iter()
            .any(|s| s.pii_type == "Password"));
        // Value must have digit or special — plain words should not trigger
        assert!(
            !detector
                .detect("password strength")
                .iter()
                .any(|s| s.pii_type == "Password"),
            "False positive: 'password strength' should not match"
        );
        assert!(
            !detector
                .detect("password policy")
                .iter()
                .any(|s| s.pii_type == "Password"),
            "False positive: 'password policy' should not match"
        );
    }

    #[test]
    fn test_password_no_false_positive_bypass() {
        let detector = PiiDetector::new();
        // "bypass" contains "pass" as a substring — must NOT match
        let spans = detector.detect("bypass: enabled");
        assert!(
            !spans.iter().any(|s| s.pii_type == "Password"),
            "False positive: 'bypass:' should not match Password pattern"
        );
    }

    #[test]
    fn test_no_overlap() {
        let detector = PiiDetector::new();
        let text = "IP: 192.168.1.1 user: test@test.com";
        let spans = detector.detect(text);
        // Verify no two spans overlap
        for i in 0..spans.len() {
            for j in (i + 1)..spans.len() {
                assert!(spans[i].end <= spans[j].start, "Spans overlap!");
            }
        }
    }

    /// Exhaustive on purpose: adding a `PiiType` variant fails to compile here until it is
    /// listed, and then `every_pii_type_is_controlled_by_a_toggle` checks it has a toggle.
    fn all_pii_types() -> Vec<PiiType> {
        fn _exhaustive(t: PiiType) {
            match t {
                PiiType::Ipv4
                | PiiType::Ipv6
                | PiiType::Email
                | PiiType::PhoneNumber
                | PiiType::Ssn
                | PiiType::CreditCard
                | PiiType::MacAddress
                | PiiType::Hostname
                | PiiType::ApiKey
                | PiiType::BearerToken
                | PiiType::Password
                | PiiType::UrlWithCreds => {}
            }
        }
        vec![
            PiiType::Ipv4,
            PiiType::Ipv6,
            PiiType::Email,
            PiiType::PhoneNumber,
            PiiType::Ssn,
            PiiType::CreditCard,
            PiiType::MacAddress,
            PiiType::Hostname,
            PiiType::ApiKey,
            PiiType::BearerToken,
            PiiType::Password,
            PiiType::UrlWithCreds,
        ]
    }

    #[test]
    fn every_pii_type_is_controlled_by_a_toggle() {
        for t in all_pii_types() {
            assert!(
                PII_TOGGLE_IDS
                    .iter()
                    .any(|id| pii_types_for_id(id).contains(&t)),
                "{t:?} has no settings toggle"
            );
        }
    }

    #[test]
    fn every_toggle_controls_at_least_one_type() {
        for id in PII_TOGGLE_IDS {
            assert!(
                !pii_types_for_id(id).is_empty(),
                "toggle `{id}` maps to nothing"
            );
        }
        let mut seen = std::collections::HashSet::new();
        assert!(
            PII_TOGGLE_IDS.iter().all(|id| seen.insert(*id)),
            "duplicate toggle id"
        );
    }

    #[test]
    fn every_detector_pattern_belongs_to_a_toggle() {
        let all = PiiDetector::new();
        let none: HashMap<String, bool> = PII_TOGGLE_IDS
            .iter()
            .map(|i| (i.to_string(), false))
            .collect();
        let off = PiiDetector::from_enabled(&none);
        // With every toggle off, nothing may still be scanned: no pattern is outside the toggles.
        assert!(
            off.patterns.is_empty(),
            "patterns not controlled by any toggle"
        );
        assert!(!all.patterns.is_empty());
    }

    #[test]
    fn frontend_toggles_match_the_backend_ids() {
        let backend: Vec<String> = PII_TOGGLE_IDS.iter().map(|s| s.to_string()).collect();
        let page = include_str!("../../../src/pages/Settings/Security.tsx");
        let page_ids: Vec<String> = page[page.find("const piiPatterns").unwrap()..]
            .lines()
            .take_while(|l| !l.starts_with("];"))
            .filter_map(|l| l.split("id: \"").nth(1))
            .map(|r| r.split('"').next().unwrap().to_string())
            .collect();
        assert_eq!(
            page_ids, backend,
            "Security.tsx toggles differ from the backend list"
        );
        let store = include_str!("../../../src/stores/settingsStore.ts");
        let from = store
            .find("pii_enabled_patterns: Object.fromEntries(")
            .unwrap();
        let block = &store[from..];
        let block = &block[..block.find(".map(").unwrap()];
        let store_ids: Vec<String> = block
            .split('"')
            .skip(1)
            .step_by(2)
            .map(String::from)
            .collect();
        assert_eq!(
            store_ids, backend,
            "settingsStore.ts defaults differ from the backend list"
        );
    }
}
