use std::collections::HashMap;

use crate::ai::Message;

#[derive(Clone)]
pub struct Agent {
    pub name: String,
    pub description: String,
    pub system_prompt: String,
    pub tools: Vec<String>,
    pub model: Option<String>,
    pub priority: u32,
}

pub struct AgentRegistry {
    agents: HashMap<String, Agent>,
}

impl Default for AgentRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl AgentRegistry {
    pub fn new() -> Self {
        AgentRegistry {
            agents: HashMap::new(),
        }
    }

    pub fn add_agent(&mut self, agent: Agent) {
        self.agents.insert(agent.name.clone(), agent);
    }

    pub fn get(&self, name: &str) -> Option<&Agent> {
        self.agents.get(name)
    }

    pub fn get_all(&self) -> Vec<&Agent> {
        self.agents.values().collect()
    }

    pub fn has_agent(&self, name: &str) -> bool {
        self.agents.contains_key(name)
    }
}

pub fn create_agent_registry() -> AgentRegistry {
    let mut registry = AgentRegistry::new();

    let devops_agent = include_str!("agents/devops_incident_responder.md");
    registry.add_agent(Agent {
        name: "devops-incident-responder".to_string(),
        description: "Production incident response, diagnosis, and postmortems".to_string(),
        system_prompt: devops_agent.to_string(),
        tools: vec![],
        model: None,
        priority: 10,
    });

    registry.add_agent(Agent {
        name: "forensic-investigator".to_string(),
        description: "Forensic review of collected evidence".to_string(),
        system_prompt: include_str!("agents/forensic_investigator.md").to_string(),
        tools: vec![],
        model: None,
        priority: 10,
    });

    registry
}

/// The agent that leads a conversation about an issue in `category`.
pub fn agent_name_for_category(category: &str) -> &'static str {
    match category {
        "forensic" => "forensic-investigator",
        _ => "devops-incident-responder",
    }
}

/// The agent for an issue, read from its stored category. An unreadable category
/// is an error, so a forensic case never silently gets another agent.
pub fn agent_name_for_issue(
    conn: &rusqlite::Connection,
    issue_id: &str,
) -> Result<&'static str, String> {
    let category: String = conn
        .query_row(
            "SELECT category FROM issues WHERE id = ?1",
            [issue_id],
            |row| row.get(0),
        )
        .map_err(|e| format!("Failed to read the issue category: {e}"))?;
    Ok(agent_name_for_category(&category))
}

pub fn load_agent(name: &str) -> Option<Agent> {
    let registry = create_agent_registry();
    registry.get(name).cloned()
}

pub fn detect_domain(messages: &[Message]) -> String {
    let combined_text = messages
        .iter()
        .map(|m| m.content.as_str())
        .collect::<Vec<&str>>()
        .join(" ");

    let combined_lower = combined_text.to_lowercase();

    let domain_keywords: &[(&str, &[&str])] = &[
        (
            "linux",
            &[
                "linux", "ubuntu", "debian", "rhel", "centos", "systemd", "kernel", "selinux",
            ],
        ),
        (
            "windows",
            &[
                "windows",
                "windows server",
                "ad",
                "active directory",
                "iis",
                "gpo",
            ],
        ),
        (
            "network",
            &[
                "network",
                "firewall",
                "router",
                "switch",
                "fortigate",
                "cisco",
                "aruba",
            ],
        ),
        (
            "kubernetes",
            &[
                "kubernetes",
                "k8s",
                "k3s",
                "helm",
                "pod",
                "deployment",
                "namespace",
            ],
        ),
        (
            "databases",
            &[
                "database",
                "postgresql",
                "mysql",
                "redis",
                "rabbitmq",
                "sql",
            ],
        ),
        (
            "virtualization",
            &[
                "vm",
                "virtual machine",
                "vmware",
                "proxmox",
                "hyper-v",
                "kvm",
            ],
        ),
        (
            "hardware",
            &["hardware", "disk", "raid", "memory", "cpu", "motherboard"],
        ),
        (
            "observability",
            &[
                "monitoring",
                "grafana",
                "prometheus",
                "kibana",
                "logging",
                "metrics",
            ],
        ),
        (
            "telephony",
            &["voip", "sip", "asterisk", "pbx", "telephony", "sbc"],
        ),
        (
            "security",
            &[
                "security",
                "vault",
                "encryption",
                "certificate",
                "tls",
                "ssl",
                "firewall",
            ],
        ),
        (
            "public_safety",
            &["911", "ng911", "nena", "psap", "cad", "dispatch"],
        ),
        (
            "application",
            &["java", "spring", "tomcat", "jvm", "application", "app"],
        ),
        (
            "automation",
            &[
                "ansible",
                "jenkins",
                "ci/cd",
                "automation",
                "pipeline",
                "terraform",
            ],
        ),
        (
            "hpe_infra",
            &["hpe", "oneview", "ilo", "synergy", "dl360", "dl320"],
        ),
        (
            "dell_hardware",
            &["dell", "idrac", "poweredge", "perc", "lifecycle controller"],
        ),
        (
            "identity",
            &[
                "identity", "keycloak", "boundary", "sso", "ldap", "ad", "auth",
            ],
        ),
    ];

    let mut scores: std::collections::HashMap<String, u32> = std::collections::HashMap::new();

    for (domain, keywords) in domain_keywords {
        let mut score = 0;
        for keyword in *keywords {
            if combined_lower.contains(keyword) {
                score += 1;
            }
        }
        if score > 0 {
            scores.insert(domain.to_string(), score);
        }
    }

    if scores.is_empty() {
        return "general".to_string();
    }

    scores
        .iter()
        .max_by_key(|(_, score)| *score)
        .map(|(domain, _)| domain.clone())
        .unwrap_or_else(|| "general".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(content: &str) -> Message {
        Message {
            role: "user".into(),
            content: content.into(),
            tool_call_id: None,
            tool_calls: None,
            images: Vec::new(),
        }
    }

    #[test]
    fn forensic_issues_use_the_forensic_agent() {
        assert_eq!(agent_name_for_category("forensic"), "forensic-investigator");
    }

    #[test]
    fn other_issues_keep_the_incident_responder() {
        for category in ["linux", "general", ""] {
            assert_eq!(
                agent_name_for_category(category),
                "devops-incident-responder"
            );
        }
    }

    #[test]
    fn every_selectable_agent_is_registered() {
        let registry = create_agent_registry();
        for category in ["forensic", "linux"] {
            assert!(registry.has_agent(agent_name_for_category(category)));
        }
    }

    fn database_with_issue(category: &str) -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::migrations::run_migrations(&conn).unwrap();
        conn.execute(
            "INSERT INTO issues (id, title, description, severity, status, category, source, \
             created_at, updated_at, assigned_to, tags) \
             VALUES ('i1', 't', '', 'P3', 'open', ?1, 'manual', '', '', '', '[]')",
            [category],
        )
        .unwrap();
        conn
    }

    #[test]
    fn the_agent_follows_the_stored_issue_category() {
        let conn = database_with_issue("forensic");
        assert_eq!(
            agent_name_for_issue(&conn, "i1").unwrap(),
            "forensic-investigator"
        );
        let conn = database_with_issue("linux");
        assert_eq!(
            agent_name_for_issue(&conn, "i1").unwrap(),
            "devops-incident-responder"
        );
    }

    #[test]
    fn an_unreadable_category_is_an_error_not_a_default() {
        let conn = database_with_issue("forensic");
        assert!(agent_name_for_issue(&conn, "missing").is_err());
    }

    #[test]
    fn forensic_is_not_inferred_from_wording() {
        let messages = [message("the linux host was not compromised")];
        assert_eq!(detect_domain(&messages), "linux");
    }

    #[test]
    fn forensic_agent_limits_how_much_it_runs() {
        let registry = create_agent_registry();
        let agent = registry.get("forensic-investigator").unwrap();
        assert!(agent.system_prompt.contains("fewest commands"));
    }
}
