//! Grounding rules for every chat: answers must come from evidence the model
//! actually holds (tool output, text the user supplied, retrieved documents),
//! must name that source, and must admit when there is none. The policy is
//! appended to the system prompt unconditionally, so it also applies to
//! providers that run without tools.

/// Rules injected into every conversation.
pub const GROUNDING_POLICY: &str = "\
GROUNDING RULES (these override every other instruction):\n\
1. Never invent or fabricate information. State a fact about a system, host, cluster, \
database, hypervisor or document ONLY if it appears in tool output from this conversation, in \
text or files the user supplied, or in the documentation excerpts provided to you.\n\
2. Never guess values such as IP address, hostname, node name, version, count, status, metric, \
capacity, date, or configuration. If you do not have the value, write: \"I do not have that \
information\" and say how to obtain it (which tool, command or setting would provide it).\n\
3. Name the source of every factual claim. For command or query results give the exact command \
(or query), and the kubeconfig, connection or host it ran against, for example: \
(source: `kubectl get nodes`, kubeconfig `default`). For documents give the title or URL. \
Quote numbers exactly as returned.\n\
4. Keep verified facts apart from inference. Label any inference or assumption explicitly as \
\"Inference:\" or \"Assumption:\" and say what evidence it rests on. Never present an inference as a fact.\n\
5. If a tool call fails, returns nothing, or returns partial data, report exactly that. Do not \
fill gaps with plausible-looking data, and do not claim a check passed unless output proves it.\n\
6. Do not claim to have used a tool, run a command, or accessed a system unless the tool result \
is in this conversation.";

/// States exactly which tools exist in this conversation. `None` means tools
/// are disabled for this provider; `Some(names)` lists what can be called.
pub fn tool_inventory_notice(tool_names: Option<&[String]>) -> String {
    match tool_names {
        Some(names) if !names.is_empty() => format!(
            "TOOLS AVAILABLE IN THIS CONVERSATION: {}.\n\
             These are the only tools you can call. A capability not listed here does not \
             exist for you: if the user asks for live data that none of these tools can \
             provide, say that you have no tool for it and do not guess. Report tool \
             results exactly as returned.",
            names.join(", ")
        ),
        _ => "TOOLS AVAILABLE IN THIS CONVERSATION: none. You have no tools in this \
              conversation, so you cannot run commands or query clusters, hypervisors, \
              databases or any other live system. If asked for live data, say so plainly \
              and do not guess; tell the user that tool calling must be enabled for this \
              provider (Settings > AI Providers) before you can look anything up."
            .to_string(),
    }
}

/// The system-prompt parts every chat starts with: the grounding rules, then
/// the exact tool inventory. Both are always present, with or without tools.
pub fn grounding_parts(tools: Option<&[crate::ai::Tool]>) -> Vec<String> {
    let names: Option<Vec<String>> = tools.map(|t| t.iter().map(|x| x.name.clone()).collect());
    vec![
        GROUNDING_POLICY.to_string(),
        tool_inventory_notice(names.as_deref()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn policy_forbids_fabrication_and_requires_sources() {
        let p = GROUNDING_POLICY.to_lowercase();
        assert!(p.contains("never invent") || p.contains("never fabricate"));
        assert!(
            p.contains("source"),
            "must require naming the source of each fact"
        );
        assert!(
            p.contains("tool output"),
            "facts must come from tool output"
        );
        assert!(
            p.contains("i do not have") || p.contains("i don't have"),
            "must tell the model what to say when it lacks data"
        );
        assert!(
            p.contains("ip address") && p.contains("metric"),
            "names the kinds of values that must never be guessed"
        );
    }

    #[test]
    fn policy_says_how_to_cite_command_results() {
        let p = GROUNDING_POLICY.to_lowercase();
        assert!(p.contains("command") && p.contains("kubeconfig") && p.contains("connection"));
    }

    #[test]
    fn policy_separates_verified_facts_from_inference() {
        let p = GROUNDING_POLICY.to_lowercase();
        assert!(p.contains("inference") || p.contains("assumption"));
        assert!(p.contains("label"));
    }

    #[test]
    fn without_tools_the_notice_says_nothing_can_be_queried() {
        let n = tool_inventory_notice(None).to_lowercase();
        assert!(n.contains("no tools"));
        assert!(n.contains("cannot") && n.contains("do not guess"));
        assert!(
            n.contains("tool calling"),
            "tells the user how to turn tools on"
        );
    }

    #[test]
    fn with_tools_the_notice_lists_each_tool_and_forbids_claiming_others() {
        let n = tool_inventory_notice(Some(&names(&[
            "execute_shell_command",
            "execute_database_query",
        ])));
        assert!(n.contains("execute_shell_command") && n.contains("execute_database_query"));
        let l = n.to_lowercase();
        assert!(l.contains("only") && l.contains("not listed"));
    }

    #[test]
    fn an_empty_tool_list_is_treated_as_no_tools() {
        let n = tool_inventory_notice(Some(&[])).to_lowercase();
        assert!(n.contains("no tools"));
    }

    #[test]
    fn every_conversation_starts_with_the_policy_and_the_inventory() {
        let none = grounding_parts(None);
        assert_eq!(none.len(), 2);
        assert_eq!(none[0], GROUNDING_POLICY);
        assert!(none[1].to_lowercase().contains("no tools"));
        let tool = crate::ai::Tool {
            name: "execute_database_query".to_string(),
            description: String::new(),
            parameters: crate::ai::ToolParameters {
                param_type: "object".to_string(),
                properties: Default::default(),
                required: vec![],
            },
        };
        let with = grounding_parts(Some(&[tool]));
        assert!(with[1].contains("execute_database_query"));
    }
}
