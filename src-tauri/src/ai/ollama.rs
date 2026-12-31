use async_trait::async_trait;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::ai::provider::Provider;
use crate::ai::{ChatResponse, Message, ProviderInfo, TokenUsage, ToolCall};
use crate::state::ProviderConfig;

// Track if we've already attempted auto-start this session
static AUTO_START_ATTEMPTED: AtomicBool = AtomicBool::new(false);

pub struct OllamaProvider;

pub(crate) fn api_message(m: &Message) -> serde_json::Value {
    let mut msg = serde_json::json!({
        "role": m.role,
        "content": m.content,
    });
    if let Some(ref tool_calls) = m.tool_calls {
        msg["tool_calls"] = serde_json::json!(tool_calls);
    }
    if let Some(ref tool_call_id) = m.tool_call_id {
        msg["tool_call_id"] = serde_json::json!(tool_call_id);
    }
    if !m.images.is_empty() {
        msg["images"] = m
            .images
            .iter()
            .map(|image| image.data.clone())
            .collect::<Vec<_>>()
            .into();
    }
    msg
}

/// Roughly what one picture takes of the window, in bytes of text.
const BYTES_PER_IMAGE: usize = 3_200;

/// The size of a request for sizing the window: pictures count by number, not
/// by the length of their encoding.
pub(crate) fn request_size(body: &serde_json::Value) -> usize {
    let images = body["messages"].as_array().into_iter().flatten();
    let (count, encoded) = images
        .flat_map(|m| m["images"].as_array().into_iter().flatten())
        .fold((0, 0), |(count, bytes), image| {
            (count + 1, bytes + image.as_str().map_or(0, str::len))
        });
    body.to_string().len().saturating_sub(encoded) + count * BYTES_PER_IMAGE
}

#[async_trait]
impl Provider for OllamaProvider {
    fn name(&self) -> &str {
        "ollama"
    }

    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            name: "Ollama (Local)".to_string(),
            supports_streaming: true,
            models: vec![
                "llama3.2:3b".to_string(),
                "phi3.5:3.8b".to_string(),
                "llama3.1:8b".to_string(),
                "qwen2.5:14b".to_string(),
                "gemma2:9b".to_string(),
            ],
        }
    }

    /// Models without vision ignore pictures without saying so.
    async fn accepts_images(&self, config: &ProviderConfig) -> bool {
        let base_url = if config.api_url.is_empty() {
            "http://localhost:11434"
        } else {
            config.api_url.trim_end_matches('/')
        };
        let details = reqwest::Client::new()
            .post(format!("{base_url}/api/show"))
            .timeout(std::time::Duration::from_secs(10))
            .json(&serde_json::json!({ "model": config.model }))
            .send()
            .await;
        let Ok(reply) = details else { return true };
        let Ok(details) = reply.json::<serde_json::Value>().await else {
            return true;
        };
        details["capabilities"]
            .as_array()
            .is_none_or(|all| all.iter().any(|c| c == "vision"))
    }

    async fn chat(
        &self,
        messages: Vec<Message>,
        config: &ProviderConfig,
        tools: Option<Vec<crate::ai::Tool>>,
    ) -> anyhow::Result<ChatResponse> {
        // Longer timeouts for tool calling and for long prompts, which local models read slowly.
        let prompt_bytes: usize = messages.iter().map(|m| m.content.len()).sum();
        let timeout_secs = if prompt_bytes > 16_000 {
            600
        } else if tools.is_some() {
            180
        } else {
            60
        };

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(timeout_secs))
            .connect_timeout(Duration::from_secs(10))
            .build()?;
        let base_url = if config.api_url.is_empty() {
            "http://localhost:11434".to_string()
        } else {
            config.api_url.trim_end_matches('/').to_string()
        };

        // Auto-start Ollama if using localhost and we haven't tried yet this session
        // Only attempt once to avoid recurring latency on every chat() call
        if base_url == "http://localhost:11434"
            && !AUTO_START_ATTEMPTED.swap(true, Ordering::Relaxed)
        {
            // Check if already running before attempting start
            let pre_status = crate::ollama::installer::check_ollama().await;
            let already_running = pre_status.map(|s| s.running).unwrap_or(false);

            if !already_running {
                match crate::ollama::installer::start_ollama_service().await {
                    Ok(true) => {
                        tracing::info!("Ollama service auto-started successfully");
                        // Give it a moment to fully initialize
                        tokio::time::sleep(Duration::from_secs(2)).await;
                    }
                    Ok(false) => {
                        tracing::debug!("Ollama not started (not installed or already running)");
                    }
                    Err(e) => {
                        tracing::warn!("Failed to auto-start Ollama: {e}");
                        // Continue anyway - maybe it's already running or will start soon
                    }
                }
            } else {
                tracing::debug!("Ollama already running, skipping auto-start");
            }
        }

        // Quick health check before attempting chat (short timeout for fast failure)
        let health_client = reqwest::Client::builder()
            .timeout(Duration::from_secs(2))
            .build()?;
        let health_check_result = health_client
            .get(format!("{base_url}/api/tags"))
            .send()
            .await;

        match health_check_result {
            Ok(resp) if resp.status().is_success() => {
                tracing::debug!("Ollama health check passed");
            }
            Ok(resp) => {
                let status = resp.status();
                tracing::warn!("Ollama health check returned status {status}");
                anyhow::bail!(
                    "Ollama is not ready (status {status}). Please ensure Ollama is running."
                );
            }
            Err(e) => {
                tracing::error!("Cannot connect to Ollama at {base_url}: {e}");
                anyhow::bail!("Cannot connect to Ollama at {base_url}. Please ensure Ollama is running and accessible.");
            }
        }

        let url = format!("{base_url}/api/chat");

        // Ollama expects {model, messages: [{role, content, tool_calls?, tool_call_id?}], stream: false}
        let api_messages: Vec<serde_json::Value> = messages.iter().map(api_message).collect();

        let mut body = serde_json::json!({
            "model": config.model,
            "messages": api_messages,
            "stream": false,
        });

        // Add tools if provided (Ollama function calling format)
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
        }

        // Ollama silently drops what does not fit its window, so size it to the request.
        let request_bytes = request_size(&body);
        let details: Option<serde_json::Value> = match client
            .post(format!("{base_url}/api/show"))
            .json(&serde_json::json!({ "model": config.model }))
            .send()
            .await
        {
            Ok(reply) if reply.status().is_success() => reply.json().await.ok(),
            _ => None,
        };
        let limit = details.as_ref().and_then(model_context_length);
        let window = context_window(request_bytes, limit).map_err(|e| anyhow::anyhow!(e))?;
        body["options"] = serde_json::json!({ "num_ctx": window });

        // Retry logic for transient connection issues
        let max_retries = 2;
        let mut last_error = None;

        for attempt in 0..=max_retries {
            if attempt > 0 {
                tracing::warn!(
                    "Ollama request failed, retrying (attempt {}/{})...",
                    attempt + 1,
                    max_retries + 1
                );
                tokio::time::sleep(Duration::from_secs(2)).await;
            }

            let resp_result = client
                .post(&url)
                .header("Content-Type", "application/json")
                .json(&body)
                .send()
                .await;

            let resp = match resp_result {
                Ok(r) => r,
                Err(e) => {
                    last_error = Some(format!("Connection error: {e}"));
                    if attempt < max_retries {
                        continue; // Retry
                    } else {
                        anyhow::bail!(
                            "Failed to connect to Ollama after {} attempts. Last error: {e}",
                            max_retries + 1
                        );
                    }
                }
            };

            if !resp.status().is_success() {
                let status = resp.status();
                let text = resp.text().await?;
                last_error = Some(format!("API error {status}: {text}"));
                if attempt < max_retries && status.is_server_error() {
                    continue; // Retry on 5xx errors
                } else {
                    anyhow::bail!("Ollama API error {status}: {text}");
                }
            }

            // Success - parse response and return
            let json: serde_json::Value = match resp.json().await {
                Ok(j) => j,
                Err(e) => {
                    last_error = Some(format!("JSON parse error: {e}"));
                    if attempt < max_retries {
                        continue; // Retry
                    } else {
                        anyhow::bail!("Failed to parse Ollama response: {e}");
                    }
                }
            };

            if filled_window(json["prompt_eval_count"].as_u64(), window) {
                anyhow::bail!(
                    "The request was longer than the context length Ollama gave it \
                     ({window} tokens), so part of it was not read."
                );
            }

            // Parse response.message.content
            let content = json["message"]["content"]
                .as_str()
                .unwrap_or("")
                .to_string();

            // Parse tool calls from Ollama response
            // Ollama returns tool_calls in message.tool_calls array
            let tool_calls = if let Some(calls_array) = json["message"]["tool_calls"].as_array() {
                let mut parsed_calls = Vec::new();
                for (idx, call) in calls_array.iter().enumerate() {
                    // Generate fallback ID if not provided
                    let id = call["id"]
                        .as_str()
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| format!("tool_call_{idx}"));

                    let function = &call["function"];

                    // Skip malformed tool calls (missing name) instead of failing entire response
                    let name = match function["name"].as_str() {
                        Some(n) => n.to_string(),
                        None => {
                            tracing::warn!("Skipping tool call with missing name at index {idx}");
                            continue;
                        }
                    };

                    // Arguments can be either an object or a string
                    let arguments = if let Some(args_obj) = function["arguments"].as_object() {
                        match serde_json::to_string(args_obj) {
                            Ok(s) => s,
                            Err(e) => {
                                tracing::warn!(
                                    "Failed to serialize tool call arguments at index {idx}: {e}"
                                );
                                continue;
                            }
                        }
                    } else if let Some(args_str) = function["arguments"].as_str() {
                        args_str.to_string()
                    } else {
                        "{}".to_string()
                    };

                    parsed_calls.push(ToolCall {
                        id,
                        name,
                        arguments,
                    });
                }
                if !parsed_calls.is_empty() {
                    Some(parsed_calls)
                } else {
                    None
                }
            } else {
                None
            };

            // Ollama provides eval_count / prompt_eval_count
            let usage = {
                let prompt_tokens = json["prompt_eval_count"].as_u64().unwrap_or(0) as u32;
                let completion_tokens = json["eval_count"].as_u64().unwrap_or(0) as u32;
                if prompt_tokens > 0 || completion_tokens > 0 {
                    Some(TokenUsage {
                        prompt_tokens,
                        completion_tokens,
                        total_tokens: prompt_tokens + completion_tokens,
                    })
                } else {
                    None
                }
            };

            return Ok(ChatResponse {
                content,
                model: config.model.clone(),
                usage,
                user_message: None,
                tool_calls,
                cut_off: crate::ai::stopped_early(json["done_reason"].as_str()),
            });
        }

        // If we get here, all retries failed
        anyhow::bail!(
            "Failed to get response from Ollama after {} attempts. Last error: {last_error:?}",
            max_retries + 1
        )
    }

    /// List locally installed Ollama models via `GET /api/tags`.
    async fn list_models(&self, config: &ProviderConfig) -> anyhow::Result<Vec<String>> {
        let base_url = if config.api_url.is_empty() {
            "http://localhost:11434".to_string()
        } else {
            config.api_url.trim_end_matches('/').to_string()
        };

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()?;
        let resp = client.get(format!("{base_url}/api/tags")).send().await?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            anyhow::bail!("Ollama model listing failed ({status}): {text}");
        }

        let resp: serde_json::Value = resp.json().await?;

        let models: Vec<String> = resp["models"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|m| m["name"].as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();

        if models.is_empty() {
            anyhow::bail!("No Ollama models installed. Go to Settings → Ollama to pull a model.");
        }

        let mut sorted = models;
        sorted.sort();
        Ok(sorted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_config(api_url: String) -> ProviderConfig {
        ProviderConfig {
            name: "ollama".to_string(),
            provider_type: "ollama".to_string(),
            api_url,
            api_key: String::new(),
            model: "llama3.1:8b".to_string(),
            max_tokens: None,
            temperature: None,
            custom_endpoint_path: None,
            custom_auth_header: None,
            custom_auth_prefix: None,
            api_format: None,
            session_id: None,
            user_id: None,
            use_datastore_upload: None,
            supports_tool_calling: None,
            device_id: None,
        }
    }

    #[tokio::test]
    async fn list_models_returns_sorted_names_on_success() {
        let mut server = mockito::Server::new_async().await;
        let mock = server
            .mock("GET", "/api/tags")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(
                r#"{"models":[{"name":"qwen2.5:14b"},{"name":"llama3.1:8b"},{"name":"gemma2:9b"}]}"#,
            )
            .create_async()
            .await;

        let config = test_config(server.url());
        let models = OllamaProvider.list_models(&config).await.unwrap();

        mock.assert_async().await;
        assert_eq!(models, vec!["gemma2:9b", "llama3.1:8b", "qwen2.5:14b"]);
    }

    #[tokio::test]
    async fn list_models_errors_with_status_on_http_failure() {
        let mut server = mockito::Server::new_async().await;
        let _mock = server
            .mock("GET", "/api/tags")
            .with_status(502)
            .with_body("bad gateway")
            .create_async()
            .await;

        let config = test_config(server.url());
        let result = OllamaProvider.list_models(&config).await;

        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("502"));
    }

    #[tokio::test]
    async fn list_models_errors_on_empty_model_list() {
        let mut server = mockito::Server::new_async().await;
        let _mock = server
            .mock("GET", "/api/tags")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(r#"{"models":[]}"#)
            .create_async()
            .await;

        let config = test_config(server.url());
        let result = OllamaProvider.list_models(&config).await;

        assert!(result.is_err());
    }
}

/// Room kept in the window for the model's reply.
const REPLY_TOKENS: usize = 4096;

/// The largest context the model supports, from `/api/show`.
fn model_context_length(details: &serde_json::Value) -> Option<u32> {
    details["model_info"]
        .as_object()?
        .iter()
        .find(|(key, _)| key.ends_with(".context_length"))
        .and_then(|(_, value)| value.as_u64())
        .and_then(|value| u32::try_from(value).ok())
}

/// Ollama drops what does not fit without saying, leaving the prompt at the
/// size of the window.
fn filled_window(prompt_tokens: Option<u64>, window: u32) -> bool {
    prompt_tokens.is_some_and(|tokens| tokens >= u64::from(window - window / 32))
}

/// The `num_ctx` to ask for. Tokens are estimated at two bytes each, which
/// covers dense text such as hex dumps.
fn context_window(request_bytes: usize, model_limit: Option<u32>) -> Result<u32, String> {
    let wanted = (request_bytes / 2 + REPLY_TOKENS)
        .next_power_of_two()
        .max(8192);
    let wanted = u32::try_from(wanted).unwrap_or(u32::MAX);
    // Ollama clamps to the real limit without saying, so assume a small one.
    let limit = model_limit.unwrap_or(8192);
    let reply = REPLY_TOKENS.min(limit as usize / 4);
    if request_bytes / 2 + reply > limit as usize {
        return Err(format!(
            "The request is longer than this model's context length of {limit} tokens. \
             Start a new issue or choose a model with a larger context."
        ));
    }
    Ok(wanted.min(limit))
}

#[cfg(test)]
mod context_window_tests {
    use super::*;

    #[test]
    fn dense_text_still_fits_the_window_asked_for() {
        assert_eq!(context_window(36_000, Some(131_072)).unwrap(), 32_768);
    }

    #[test]
    fn a_prompt_that_filled_the_window_was_truncated() {
        assert!(filled_window(Some(8191), 8192));
        assert!(!filled_window(Some(4000), 8192));
        assert!(!filled_window(None, 8192));
    }

    #[test]
    fn room_for_the_reply_counts_against_the_model_limit() {
        assert!(context_window(32_000, Some(8192)).is_err());
        assert!(context_window(12_000, Some(8192)).is_ok());
        assert!(context_window(6_000, Some(4096)).is_ok());
    }

    #[test]
    fn an_unknown_model_limit_is_assumed_to_be_small() {
        assert!(context_window(90_000, None).is_err());
        assert_eq!(context_window(9_000, None).unwrap(), 8192);
    }

    #[test]
    fn the_window_grows_to_hold_the_request() {
        assert_eq!(context_window(100, None).unwrap(), 8192);
        assert_eq!(context_window(90_000, Some(131_072)).unwrap(), 65_536);
    }

    #[test]
    fn the_window_never_exceeds_the_model_and_oversize_is_an_error() {
        assert_eq!(context_window(12_000, Some(8192)).unwrap(), 8192);
        let error = context_window(60_000, Some(8192)).unwrap_err();
        assert!(error.contains("context length"), "{error}");
    }

    #[test]
    fn the_model_limit_is_read_from_its_details() {
        let details = serde_json::json!({ "model_info": { "llama.context_length": 4096 } });
        assert_eq!(model_context_length(&details), Some(4096));
        assert_eq!(model_context_length(&serde_json::json!({})), None);
    }
}
