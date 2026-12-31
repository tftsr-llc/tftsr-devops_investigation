// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

pub mod agents;
pub mod anthropic;
pub mod attachments;
pub mod gemini;
pub mod grounding;
pub mod kubeconfig_locator;
pub mod mistral;
pub mod ollama;
pub mod openai;
pub mod provider;
pub mod proxmox_modify;
pub mod proxmox_tool;
pub mod tiiny;
pub mod tools;

pub use provider::*;
pub use tools::*;

pub use agents::{create_agent_registry, detect_domain, load_agent, Agent, AgentRegistry};

use serde::{Deserialize, Serialize};
use serde_json;
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub role: String,
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<ToolCall>>,
    /// Pictures sent with this message. Each adapter puts them in its own
    /// wire format, so they are never serialized as they are.
    #[serde(default, skip_serializing)]
    pub images: Vec<ImagePart>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImagePart {
    pub media_type: String,
    /// Base64.
    pub data: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatResponse {
    pub content: String,
    pub model: String,
    pub usage: Option<TokenUsage>,
    /// The user message as it was stored in the DB (may be auto-redacted).
    /// Set by chat_message; absent from direct provider calls.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<ToolCall>>,
    /// The model stopped before finishing, so `content` is incomplete.
    #[serde(default)]
    pub cut_off: bool,
}

/// Represents a tool call made by the AI
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String, // JSON string
}

// Custom serialization to match OpenAI's expected format
impl Serialize for ToolCall {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(3))?;
        map.serialize_entry("id", &self.id)?;
        map.serialize_entry("type", "function")?;

        // Nest name and arguments under "function"
        let function = serde_json::json!({
            "name": self.name,
            "arguments": self.arguments
        });
        map.serialize_entry("function", &function)?;
        map.end()
    }
}

/// Tool definition that describes available functions to the AI
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tool {
    pub name: String,
    pub description: String,
    pub parameters: ToolParameters,
}

/// JSON Schema-style parameter definition for tools
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolParameters {
    #[serde(rename = "type")]
    pub param_type: String, // Usually "object"
    pub properties: HashMap<String, ParameterProperty>,
    pub required: Vec<String>,
}

/// Individual parameter property definition
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParameterProperty {
    #[serde(rename = "type")]
    pub prop_type: String, // "string", "number", "integer", "boolean"
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "enum")]
    pub enum_values: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenUsage {
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    pub total_tokens: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalysisResult {
    pub summary: String,
    pub key_findings: Vec<String>,
    pub suggested_why1: String,
    pub severity_assessment: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderInfo {
    pub name: String,
    pub supports_streaming: bool,
    pub models: Vec<String>,
}

/// Whether a reply ended for any reason other than finishing: a length limit,
/// a content filter or a refusal. No reason given counts as finished.
pub(crate) fn stopped_early(reason: Option<&str>) -> bool {
    reason.is_some_and(|reason| {
        !matches!(
            reason.to_ascii_lowercase().as_str(),
            "stop"
                | "end_turn"
                | "stop_sequence"
                | "tool_calls"
                | "tool_use"
                | "function_call"
                | "eos"
                | "eos_token"
                | ""
        )
    })
}

#[cfg(test)]
mod stop_reason_tests {
    use super::stopped_early;

    #[test]
    fn only_a_normal_stop_counts_as_a_complete_reply() {
        for reason in [
            "stop",
            "STOP",
            "end_turn",
            "tool_calls",
            "tool_use",
            "stop_sequence",
        ] {
            assert!(!stopped_early(Some(reason)), "{reason}");
        }
        for reason in [
            "length",
            "max_tokens",
            "MAX_TOKENS",
            "SAFETY",
            "RECITATION",
            "content_filter",
            "refusal",
            "model_context_window_exceeded",
        ] {
            assert!(stopped_early(Some(reason)), "{reason}");
        }
        assert!(!stopped_early(None));
    }
}

#[cfg(test)]
mod image_wire_tests {
    use super::{ImagePart, Message};

    fn with_image() -> Message {
        Message {
            role: "user".into(),
            content: "look".into(),
            tool_call_id: None,
            tool_calls: None,
            images: vec![ImagePart {
                media_type: "image/png".into(),
                data: "QUJD".into(),
            }],
        }
    }

    fn without() -> Message {
        Message {
            images: Vec::new(),
            ..with_image()
        }
    }

    #[test]
    fn openai_style_requests_carry_the_image() {
        let wire = crate::ai::openai::wire_messages(&[with_image(), without()]);
        assert_eq!(wire[0]["content"][0]["text"], "look");
        assert_eq!(
            wire[0]["content"][1]["image_url"]["url"],
            "data:image/png;base64,QUJD"
        );
        assert_eq!(wire[1]["content"], "look");
        assert!(wire[1].get("images").is_none());
    }

    #[test]
    fn anthropic_gemini_and_ollama_requests_carry_the_image() {
        let claude = crate::ai::anthropic::api_message(&with_image());
        assert_eq!(claude["content"][0]["source"]["data"], "QUJD");
        assert_eq!(claude["content"][1]["text"], "look");
        assert_eq!(
            crate::ai::anthropic::api_message(&without())["content"],
            "look"
        );
        let gemini = crate::ai::gemini::message_parts(&with_image());
        assert_eq!(gemini[1]["inline_data"]["data"], "QUJD");
        assert_eq!(
            crate::ai::ollama::api_message(&with_image())["images"][0],
            "QUJD"
        );
    }

    #[test]
    fn image_bytes_do_not_count_as_prompt_text() {
        let mut big = with_image();
        big.images[0].data = "A".repeat(500_000);
        let body = serde_json::json!({ "messages": [crate::ai::ollama::api_message(&big)] });
        assert!(crate::ai::ollama::request_size(&body) < 10_000);
    }
}
