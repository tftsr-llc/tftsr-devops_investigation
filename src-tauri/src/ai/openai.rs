use async_trait::async_trait;
use std::time::Duration;

use crate::ai::provider::Provider;
use crate::ai::{ChatResponse, Message, ProviderInfo, TokenUsage};
use crate::state::ProviderConfig;

pub struct OpenAiProvider;

fn is_generic_genai_format(api_format: Option<&str>) -> bool {
    matches!(api_format, Some("generic-genai") | Some("custom_rest")) // custom_rest for backward compatibility
}

/// Messages as chat completions expects them.
pub(crate) fn wire_messages(messages: &[Message]) -> Vec<serde_json::Value> {
    messages
        .iter()
        .map(|m| {
            let mut wire = serde_json::json!(m);
            if !m.images.is_empty() {
                let mut parts = vec![serde_json::json!({ "type": "text", "text": m.content })];
                parts.extend(m.images.iter().map(|image| {
                    let url = format!("data:{};base64,{}", image.media_type, image.data);
                    serde_json::json!({ "type": "image_url", "image_url": { "url": url } })
                }));
                wire["content"] = serde_json::Value::from(parts);
            }
            wire
        })
        .collect()
}

/// The chat completions request body, shared with providers that speak the same
/// protocol.
pub(crate) fn build_chat_body(
    messages: &[Message],
    config: &ProviderConfig,
    tools: Option<Vec<crate::ai::Tool>>,
) -> serde_json::Value {
    let model = config.model.trim_end_matches('.');
    let mut body = serde_json::json!({
        "model": model,
        "messages": wire_messages(messages),
    });

    // Add max_tokens if provided, otherwise use default 4096
    body["max_tokens"] = serde_json::Value::from(config.max_tokens.unwrap_or(4096));

    // Add temperature if provided
    if let Some(temp) = config.temperature {
        body["temperature"] = serde_json::Value::from(temp);
    }

    // Add tools if provided (OpenAI function calling format)
    if let Some(tools_list) = tools {
        let formatted_tools: Vec<serde_json::Value> = tools_list
            .iter()
            .map(|tool| {
                serde_json::json!({
                    "type": "function",
                    "function": {
                        "name": tool.name,
                        "description": tool.description,
                        "parameters": tool.parameters
                    }
                })
            })
            .collect();
        body["tools"] = serde_json::Value::from(formatted_tools);
        body["tool_choice"] = serde_json::Value::from("auto");
    }
    body
}

/// This API takes one prompt, so every message it has not already seen goes in
/// it. With a session, the server holds everything up to the last finished reply.
fn genai_prompt(messages: &[Message], has_session: bool) -> String {
    let start = if has_session {
        messages
            .iter()
            .rposition(|m| m.role == "assistant" && m.tool_calls.is_none())
            .map_or(0, |i| i + 1)
    } else {
        0
    };
    let unsent: Vec<&Message> = messages[start..]
        .iter()
        .filter(|m| m.role != "system")
        .collect();
    if let [only] = unsent.as_slice() {
        return only.content.clone();
    }
    unsent
        .iter()
        .map(|m| format!("[{}]\n{}", m.role, m.content))
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Read the first choice of a chat completions response.
pub(crate) fn parse_chat_response(json: &serde_json::Value, model: &str) -> ChatResponse {
    let message = &json["choices"][0]["message"];
    let content = message["content"].as_str().unwrap_or("").to_string();

    let tool_calls = message
        .get("tool_calls")
        .and_then(|tc| tc.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|call| {
                    Some(crate::ai::ToolCall {
                        id: call["id"].as_str()?.to_string(),
                        name: call["function"]["name"].as_str()?.to_string(),
                        arguments: call["function"]["arguments"].as_str()?.to_string(),
                    })
                })
                .collect::<Vec<_>>()
        })
        .filter(|calls| !calls.is_empty());

    let usage = json.get("usage").and_then(|u| {
        Some(TokenUsage {
            prompt_tokens: u["prompt_tokens"].as_u64()? as u32,
            completion_tokens: u["completion_tokens"].as_u64()? as u32,
            total_tokens: u["total_tokens"].as_u64()? as u32,
        })
    });

    ChatResponse {
        content,
        model: model.to_string(),
        usage,
        user_message: None,
        tool_calls,
        cut_off: crate::ai::stopped_early(json["choices"][0]["finish_reason"].as_str()),
    }
}

#[async_trait]
impl Provider for OpenAiProvider {
    fn name(&self) -> &str {
        "openai"
    }

    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            name: "OpenAI Compatible".to_string(),
            supports_streaming: true,
            models: vec![
                "gpt-4o".to_string(),
                "gpt-4o-mini".to_string(),
                "gpt-4-turbo".to_string(),
            ],
        }
    }

    /// The single-prompt API has nowhere to put a picture.
    async fn accepts_images(&self, config: &ProviderConfig) -> bool {
        !is_generic_genai_format(config.api_format.as_deref())
    }

    async fn chat(
        &self,
        messages: Vec<Message>,
        config: &ProviderConfig,
        tools: Option<Vec<crate::ai::Tool>>,
    ) -> anyhow::Result<ChatResponse> {
        // Check if using GenAI format (or legacy custom_rest)
        let api_format = config.api_format.as_deref().unwrap_or("openai");

        if is_generic_genai_format(Some(api_format)) {
            self.chat_generic_genai(messages, config, tools).await
        } else {
            self.chat_openai(messages, config, tools).await
        }
    }

    /// Query the OpenAI-compatible `GET /models` discovery endpoint.
    ///
    /// Covers OpenAI and any Custom provider configured with the default
    /// OpenAI-compatible `api_format` (LM Studio, vLLM, LiteLLM, enterprise
    /// gateways, etc). Custom REST / GenAI formats have no standard discovery
    /// endpoint, so this errors for those and the caller falls back to the
    /// curated list / free text.
    ///
    /// NOTE: does NOT cover Azure OpenAI. Azure's model-listing endpoint has
    /// a different shape (`GET {endpoint}/openai/models?api-version=<ver>`
    /// with an `api-key` header, not `GET {api_url}/models` with a Bearer
    /// token) and there is currently no config field for the required
    /// `api-version` query parameter. Calling this against an Azure endpoint
    /// will fail closed (401/404) and the UI falls back to free-text entry —
    /// this is a known limitation, not a silent correctness bug, but real
    /// Azure discovery support needs a follow-up with its own request path.
    async fn list_models(&self, config: &ProviderConfig) -> anyhow::Result<Vec<String>> {
        let api_format = config.api_format.as_deref().unwrap_or("openai");
        if is_generic_genai_format(Some(api_format)) {
            anyhow::bail!(
                "Dynamic model discovery is not supported for the '{api_format}' API format"
            );
        }

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()?;

        let api_url = config.api_url.trim_end_matches('/');
        let url = format!("{api_url}/models");

        let auth_header = config
            .custom_auth_header
            .as_deref()
            .unwrap_or("Authorization");
        let auth_prefix = config.custom_auth_prefix.as_deref().unwrap_or("Bearer ");
        let auth_value = format!("{auth_prefix}{api_key}", api_key = config.api_key);

        let resp = client
            .get(&url)
            .header(auth_header, auth_value)
            .header("Content-Type", "application/json")
            .send()
            .await?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp
                .text()
                .await
                .unwrap_or_else(|_| "unable to read response body".to_string());
            anyhow::bail!("Failed to list models ({status}): {text}");
        }

        let json: serde_json::Value = resp.json().await?;
        let models: Vec<String> = json["data"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|m| m["id"].as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();

        if models.is_empty() {
            anyhow::bail!("Provider returned no models");
        }

        let mut sorted = models;
        sorted.sort();
        Ok(sorted)
    }
}

impl OpenAiProvider {
    /// OpenAI-compatible API format (default)
    async fn chat_openai(
        &self,
        messages: Vec<Message>,
        config: &ProviderConfig,
        tools: Option<Vec<crate::ai::Tool>>,
    ) -> anyhow::Result<ChatResponse> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .build()?;

        // Use custom endpoint path if provided, otherwise default to /chat/completions
        let endpoint_path = config
            .custom_endpoint_path
            .as_deref()
            .unwrap_or("/chat/completions");
        let api_url = config.api_url.trim_end_matches('/');
        let url = format!("{api_url}{endpoint_path}");

        tracing::debug!(
            url = %url,
            model = %config.model,
            max_tokens = ?config.max_tokens,
            temperature = ?config.temperature,
            "OpenAI API request"
        );

        let body = build_chat_body(&messages, config, tools);

        // Use custom auth header and prefix if provided
        let auth_header = config
            .custom_auth_header
            .as_deref()
            .unwrap_or("Authorization");
        let auth_prefix = config.custom_auth_prefix.as_deref().unwrap_or("Bearer ");
        let auth_value = format!("{auth_prefix}{api_key}", api_key = config.api_key);

        let resp = client
            .post(&url)
            .header(auth_header, auth_value)
            .header("Content-Type", "application/json")
            .json(&body)
            .send()
            .await;

        let resp = match resp {
            Ok(response) => response,
            Err(e) => {
                tracing::error!(url = %url, error = %e, "OpenAI API request failed");
                anyhow::bail!("OpenAI API request failed: {e}");
            }
        };

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp
                .text()
                .await
                .unwrap_or_else(|_| "unable to read response body".to_string());
            tracing::error!(url = %url, status = %status, response = %text, "OpenAI API error response");
            anyhow::bail!("OpenAI API error {status}: {text}");
        }

        let json: serde_json::Value = resp.json().await?;
        Ok(parse_chat_response(&json, &config.model))
    }

    /// GenAI format (non-OpenAI payload contract)
    ///
    /// GenAI uses a custom API format with 'prompt' field instead of 'messages',
    /// and has a known bug where tool calls are returned as JSON text in the 'msg'
    /// field instead of structured 'tool_calls' array. This implementation includes
    /// workaround parsing to extract tool calls from text.
    async fn chat_generic_genai(
        &self,
        messages: Vec<Message>,
        config: &ProviderConfig,
        tools: Option<Vec<crate::ai::Tool>>,
    ) -> anyhow::Result<ChatResponse> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .build()?;

        // Use custom endpoint path, default to empty (API URL already includes /api/v2/chat)
        let endpoint_path = config.custom_endpoint_path.as_deref().unwrap_or("");
        let api_url = config.api_url.trim_end_matches('/');
        let url = format!("{api_url}{endpoint_path}");

        // Extract ALL system messages and combine them (must be at the beginning)
        let system_messages: Vec<String> = messages
            .iter()
            .filter(|m| m.role == "system")
            .map(|m| m.content.clone())
            .collect();

        let combined_system = if system_messages.is_empty() {
            None
        } else {
            Some(system_messages.join("\n\n"))
        };

        if !messages.iter().any(|m| m.role == "user") {
            anyhow::bail!("No user message found");
        }
        let prompt = genai_prompt(&messages, config.session_id.is_some());

        // Build request body
        let mut body = serde_json::json!({
            "model": config.model,
            "prompt": prompt,
        });

        // Add userId if provided (CORE ID email)
        if let Some(user_id) = &config.user_id {
            body["userId"] = serde_json::Value::String(user_id.clone());
        }

        // Add optional system message
        if let Some(system) = combined_system {
            body["system"] = serde_json::Value::String(system);
        }

        // Add session ID if available (for conversation continuity)
        if let Some(session_id) = &config.session_id {
            body["sessionId"] = serde_json::Value::String(session_id.clone());
        }

        // Add modelConfig with temperature and max_tokens if provided
        let mut model_config = serde_json::json!({});
        if let Some(temp) = config.temperature {
            model_config["temperature"] = serde_json::Value::from(temp);
        }
        if let Some(max_tokens) = config.max_tokens {
            model_config["max_tokens"] = serde_json::Value::from(max_tokens);
        }
        if !model_config.is_null() && model_config.as_object().is_some_and(|obj| !obj.is_empty()) {
            body["modelConfig"] = model_config;
        }

        // Add tools if provided (OpenAI-style format, most common standard)
        if let Some(tools_list) = tools {
            let formatted_tools: Vec<serde_json::Value> = tools_list
                .iter()
                .map(|tool| {
                    serde_json::json!({
                        "type": "function",
                        "function": {
                            "name": tool.name,
                            "description": tool.description,
                            "parameters": tool.parameters
                        }
                    })
                })
                .collect();
            let tool_count = formatted_tools.len();
            body["tools"] = serde_json::Value::from(formatted_tools);
            body["tool_choice"] = serde_json::Value::from("auto");

            tracing::info!("GenAI: Sending {tool_count} tools in request");
        }

        // Use custom auth header and prefix (no default prefix for custom REST)
        let auth_header = config
            .custom_auth_header
            .as_deref()
            .unwrap_or("Authorization");
        let auth_prefix = config.custom_auth_prefix.as_deref().unwrap_or("");
        let auth_value = format!("{auth_prefix}{api_key}", api_key = config.api_key);

        let resp = client
            .post(&url)
            .header(auth_header, auth_value)
            .header("Content-Type", "application/json")
            .json(&body)
            .send()
            .await?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await?;
            anyhow::bail!("GenAI API error {status}: {text}");
        }

        let json: serde_json::Value = resp.json().await?;

        tracing::debug!(
            has_msg = json.get("msg").is_some(),
            has_tool_calls = json.get("tool_calls").is_some()
                || json.get("toolCalls").is_some()
                || json.get("function_calls").is_some(),
            "GenAI response metadata"
        );

        // Extract response content from "msg" field
        let content = json["msg"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("No 'msg' field in response"))?
            .to_string();

        // Parse tool_calls if present (check multiple possible field names)
        let mut tool_calls = json
            .get("tool_calls")
            .or_else(|| json.get("toolCalls"))
            .or_else(|| json.get("function_calls"))
            .and_then(|tc| {
                if let Some(arr) = tc.as_array() {
                    let calls: Vec<crate::ai::ToolCall> = arr
                        .iter()
                        .enumerate()
                        .filter_map(|(index, call)| {
                            // Try OpenAI format first
                            if let (Some(id), Some(name)) = (
                                call.get("id").and_then(|v| v.as_str()),
                                call.get("function")
                                    .and_then(|f| f.get("name"))
                                    .and_then(|n| n.as_str())
                                    .or_else(|| call.get("name").and_then(|n| n.as_str())),
                            ) {
                                // Accept arguments as either string or object (GenAI returns both)
                                let arguments = call
                                    .get("function")
                                    .and_then(|f| f.get("arguments"))
                                    .or_else(|| call.get("arguments"))
                                    .and_then(|args| {
                                        if let Some(s) = args.as_str() {
                                            Some(s.to_string())
                                        } else {
                                            // Serialize object to JSON string
                                            serde_json::to_string(args).ok()
                                        }
                                    });

                                if let Some(args) = arguments {
                                    tracing::info!("GenAI: Parsed tool call: {name} ({id})");
                                    return Some(crate::ai::ToolCall {
                                        id: id.to_string(),
                                        name: name.to_string(),
                                        arguments: args,
                                    });
                                }
                            }

                            // Try simpler format
                            if let Some(name) = call.get("name").and_then(|n| n.as_str()) {
                                // Accept arguments as either string or object
                                let arguments = call.get("arguments").and_then(|args| {
                                    if let Some(s) = args.as_str() {
                                        Some(s.to_string())
                                    } else {
                                        // Serialize object to JSON string
                                        serde_json::to_string(args).ok()
                                    }
                                });

                                if let Some(args) = arguments {
                                    // Generate unique ID if missing (avoids duplicates)
                                    let id = call
                                        .get("id")
                                        .and_then(|v| v.as_str())
                                        .map(|s| s.to_string())
                                        .unwrap_or_else(|| format!("tool_call_{index}"));
                                    tracing::info!(
                                        "GenAI: Parsed tool call (simple format): {name} ({id})"
                                    );
                                    return Some(crate::ai::ToolCall {
                                        id,
                                        name: name.to_string(),
                                        arguments: args,
                                    });
                                }
                            }

                            tracing::warn!(
                                has_id = call.get("id").is_some(),
                                has_name = call.get("name").is_some()
                                    || call.get("function").and_then(|f| f.get("name")).is_some(),
                                has_args = call.get("arguments").is_some()
                                    || call
                                        .get("function")
                                        .and_then(|f| f.get("arguments"))
                                        .is_some(),
                                "GenAI: Failed to parse tool call"
                            );
                            None
                        })
                        .collect();
                    if calls.is_empty() {
                        None
                    } else {
                        tracing::info!("GenAI: Found {} tool calls", calls.len());
                        Some(calls)
                    }
                } else {
                    None
                }
            });

        // WORKAROUND: GenAI gateway bug - tool calls returned as JSON text in 'msg' field
        // Expected: {"tool_calls": [...]}
        // Actual: {"msg": '{"tool_calls":[...]}'}  or  {"msg": '<tool_calls>[...]</tool_calls>'}
        if tool_calls.is_none() {
            // Try parsing tool calls from msg content (GenAI workaround)
            if let Some(parsed_calls) = Self::parse_tool_calls_from_text(&content) {
                tracing::warn!(
                    "GenAI: GenAI workaround - parsed {} tool calls from msg text (gateway should return structured tool_calls field)",
                    parsed_calls.len()
                );
                tool_calls = Some(parsed_calls);
            }
        }

        // Note: sessionId from response should be stored back to config.session_id
        // This would require making config mutable or returning it as part of ChatResponse
        // For now, the caller can extract it from the response if needed
        // TODO: Consider adding session_id to ChatResponse struct

        Ok(ChatResponse {
            content,
            model: config.model.clone(),
            usage: None, // This custom REST contract doesn't provide token usage in response
            user_message: None,
            tool_calls,
            cut_off: ["finish_reason", "finishReason", "stop_reason"]
                .iter()
                .any(|key| crate::ai::stopped_early(json[*key].as_str())),
        })
    }

    /// Parse tool calls from text content (GenAI gateway workaround)
    ///
    /// GenAI returns tool calls as JSON text in the 'msg' field instead of structured data:
    /// - ChatGPT models: `{"tool_calls":[...]}`
    /// - Claude models: `<tool_calls>[...]</tool_calls>`
    fn parse_tool_calls_from_text(content: &str) -> Option<Vec<crate::ai::ToolCall>> {
        // Try parsing as direct JSON object
        if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(content) {
            if let Some(calls) = parsed.get("tool_calls").and_then(|v| v.as_array()) {
                return Self::extract_tool_calls_from_array(calls);
            }
        }

        // Try finding JSON in text (handle Claude XML wrapper: <tool_calls>[...]</tool_calls>)
        if let Some(start) = content.find("<tool_calls>") {
            if let Some(end) = content.find("</tool_calls>") {
                let json_str = &content[start + 12..end].trim();
                if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(json_str) {
                    if let Some(calls) = parsed.as_array() {
                        return Self::extract_tool_calls_from_array(calls);
                    }
                }
            }
        }

        // Try finding raw JSON array in text
        if let Some(start) = content.find("[{") {
            if let Some(end) = content.rfind("}]") {
                let json_str = &content[start..=end + 1];
                if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(json_str) {
                    if let Some(calls) = parsed.as_array() {
                        return Self::extract_tool_calls_from_array(calls);
                    }
                }
            }
        }

        None
    }

    /// Extract ToolCall structs from JSON array
    fn extract_tool_calls_from_array(
        calls: &[serde_json::Value],
    ) -> Option<Vec<crate::ai::ToolCall>> {
        let parsed: Vec<crate::ai::ToolCall> = calls
            .iter()
            .enumerate()
            .filter_map(|(index, call)| {
                // Generate fallback ID if missing (consistent with earlier parsing logic in this file)
                let id = call
                    .get("id")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| format!("tool_call_{index}"));

                // Try nested function.name format (OpenAI style)
                let name = call
                    .get("function")
                    .and_then(|f| f.get("name"))
                    .and_then(|n| n.as_str())
                    .or_else(|| call.get("name").and_then(|n| n.as_str()))?
                    .to_string();

                // Arguments can be string or object
                let arguments = call
                    .get("function")
                    .and_then(|f| f.get("arguments"))
                    .or_else(|| call.get("arguments"))
                    .and_then(|args| {
                        if let Some(s) = args.as_str() {
                            Some(s.to_string())
                        } else {
                            serde_json::to_string(args).ok()
                        }
                    })?;

                Some(crate::ai::ToolCall {
                    id,
                    name,
                    arguments,
                })
            })
            .collect();

        if parsed.is_empty() {
            None
        } else {
            Some(parsed)
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_reply_stopped_by_the_token_limit_is_marked() {
        for (reason, cut) in [("length", true), ("stop", false)] {
            let json = serde_json::json!({
                "choices": [{ "finish_reason": reason, "message": { "content": "x" } }]
            });
            assert_eq!(super::parse_chat_response(&json, "m").cut_off, cut);
        }
    }

    fn message(role: &str, content: &str) -> crate::ai::Message {
        crate::ai::Message {
            role: role.into(),
            content: content.into(),
            tool_call_id: None,
            tool_calls: None,
            images: Vec::new(),
        }
    }

    #[test]
    fn the_genai_prompt_keeps_the_attachment_after_later_messages() {
        let messages = vec![
            message("system", "sys"),
            message("user", "look\nATTACHED LOG"),
            message("assistant", "calling"),
            message("tool", "PART TWO"),
            message("user", "2 rounds remaining"),
        ];
        let prompt = super::genai_prompt(&messages, false);
        for wanted in ["ATTACHED LOG", "PART TWO", "2 rounds remaining"] {
            assert!(prompt.contains(wanted), "{prompt}");
        }
        assert!(!prompt.contains("sys"));
        assert_eq!(
            super::genai_prompt(&messages[..2], false),
            "look\nATTACHED LOG"
        );
        // With a server-side session, earlier turns are already held there.
        let next = vec![
            message("user", "old question"),
            message("assistant", "old answer"),
            message("user", "new question"),
        ];
        assert_eq!(super::genai_prompt(&next, true), "new question");
    }

    use super::{is_generic_genai_format, OpenAiProvider};
    use crate::ai::provider::Provider;
    use crate::state::ProviderConfig;

    fn test_config(api_url: String, api_format: Option<&str>) -> ProviderConfig {
        ProviderConfig {
            name: "openai".to_string(),
            provider_type: "openai".to_string(),
            api_url,
            api_key: "test-key".to_string(),
            model: "gpt-4o".to_string(),
            max_tokens: None,
            temperature: None,
            custom_endpoint_path: None,
            custom_auth_header: None,
            custom_auth_prefix: None,
            api_format: api_format.map(|s| s.to_string()),
            session_id: None,
            user_id: None,
            use_datastore_upload: None,
            supports_tool_calling: None,
            device_id: None,
        }
    }

    #[test]
    fn generic_genai_format_is_recognized() {
        assert!(is_generic_genai_format(Some("generic-genai")));
    }

    #[test]
    fn custom_rest_format_backward_compatible() {
        // Keep backward compatibility with old format name
        assert!(is_generic_genai_format(Some("custom_rest")));
    }

    #[test]
    fn openai_format_is_not_generic_genai() {
        assert!(!is_generic_genai_format(Some("openai")));
        assert!(!is_generic_genai_format(None));
    }

    #[test]
    fn parse_genericai_chatgpt_tool_calls_from_json_text() {
        // GenAI ChatGPT format: returns tool calls as JSON object in msg
        let content = r#"{"tool_calls":[{"id":"call_1","type":"function","function":{"name":"execute_shell_command","arguments":{"command":"kubectl get namespaces"}}}]}"#;

        let result = OpenAiProvider::parse_tool_calls_from_text(content);
        assert!(result.is_some());

        let calls = result.unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].id, "call_1");
        assert_eq!(calls[0].name, "execute_shell_command");
        assert!(calls[0].arguments.contains("kubectl get namespaces"));
    }

    #[test]
    fn parse_genericai_claude_tool_calls_from_xml_wrapper() {
        // GenAI Claude format: XML wrapper around JSON array
        let content = r#"<tool_calls>
[{"id":"call_1","type":"function","function":{"name":"execute_shell_command","arguments":{"command":"kubectl get pods"}}}]
</tool_calls>"#;

        let result = OpenAiProvider::parse_tool_calls_from_text(content);
        assert!(result.is_some());

        let calls = result.unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].id, "call_1");
        assert_eq!(calls[0].name, "execute_shell_command");
        assert!(calls[0].arguments.contains("kubectl get pods"));
    }

    #[test]
    fn parse_multiple_tool_calls_from_text() {
        let content = r#"{"tool_calls":[
            {"id":"call_1","function":{"name":"kubectl_get","arguments":{"resource":"pods"}}},
            {"id":"call_2","function":{"name":"kubectl_describe","arguments":{"resource":"svc/nginx"}}}
        ]}"#;

        let result = OpenAiProvider::parse_tool_calls_from_text(content);
        assert!(result.is_some());

        let calls = result.unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].name, "kubectl_get");
        assert_eq!(calls[1].name, "kubectl_describe");
    }

    #[test]
    fn parse_tool_calls_returns_none_for_normal_text() {
        let content = "Hello, I found 5 pods running in the cluster.";
        let result = OpenAiProvider::parse_tool_calls_from_text(content);
        assert!(result.is_none());
    }

    #[test]
    fn parse_tool_calls_handles_arguments_as_string() {
        // Some providers return arguments as string, not object
        let content = r#"{"tool_calls":[{"id":"call_1","function":{"name":"test","arguments":"{\"key\":\"value\"}"}}]}"#;

        let result = OpenAiProvider::parse_tool_calls_from_text(content);
        assert!(result.is_some());

        let calls = result.unwrap();
        assert_eq!(calls[0].arguments, r#"{"key":"value"}"#);
    }

    #[test]
    fn parse_tool_calls_generates_fallback_id_when_missing() {
        // Some providers may omit id field - generate fallback to prevent silent drop
        let content = r#"{"tool_calls":[
            {"function":{"name":"kubectl_get","arguments":{"resource":"pods"}}},
            {"id":"call_2","function":{"name":"kubectl_describe","arguments":{"resource":"svc"}}}
        ]}"#;

        let result = OpenAiProvider::parse_tool_calls_from_text(content);
        assert!(result.is_some());

        let calls = result.unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].id, "tool_call_0"); // Fallback generated
        assert_eq!(calls[0].name, "kubectl_get");
        assert_eq!(calls[1].id, "call_2"); // Original preserved
        assert_eq!(calls[1].name, "kubectl_describe");
    }

    #[tokio::test]
    async fn list_models_returns_sorted_ids_on_success() {
        let mut server = mockito::Server::new_async().await;
        let mock = server
            .mock("GET", "/models")
            .match_header("authorization", "Bearer test-key")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(r#"{"data":[{"id":"gpt-4o-mini"},{"id":"gpt-4o"},{"id":"gpt-4-turbo"}]}"#)
            .create_async()
            .await;

        let config = test_config(server.url(), None);
        let models = OpenAiProvider.list_models(&config).await.unwrap();

        mock.assert_async().await;
        assert_eq!(models, vec!["gpt-4-turbo", "gpt-4o", "gpt-4o-mini"]);
    }

    #[tokio::test]
    async fn list_models_errors_on_http_failure() {
        let mut server = mockito::Server::new_async().await;
        let _mock = server
            .mock("GET", "/models")
            .with_status(500)
            .with_body("server error")
            .create_async()
            .await;

        let config = test_config(server.url(), None);
        let result = OpenAiProvider.list_models(&config).await;

        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("500"));
    }

    #[tokio::test]
    async fn list_models_errors_on_empty_model_list() {
        let mut server = mockito::Server::new_async().await;
        let _mock = server
            .mock("GET", "/models")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(r#"{"data":[]}"#)
            .create_async()
            .await;

        let config = test_config(server.url(), None);
        let result = OpenAiProvider.list_models(&config).await;

        assert!(result.is_err());
    }

    #[tokio::test]
    async fn list_models_rejects_custom_rest_format_without_network_call() {
        // Custom REST / GenAI formats have no discovery endpoint; must fail
        // fast with a clear message instead of hitting the network.
        let config = test_config("http://127.0.0.1:1".to_string(), Some("custom_rest"));
        let result = OpenAiProvider.list_models(&config).await;

        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("not supported for the 'custom_rest'"));
    }

    #[tokio::test]
    async fn list_models_rejects_generic_genai_format_without_network_call() {
        let config = test_config("http://127.0.0.1:1".to_string(), Some("generic-genai"));
        let result = OpenAiProvider.list_models(&config).await;

        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("not supported for the 'generic-genai'"));
    }
}
