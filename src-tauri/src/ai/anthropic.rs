use async_trait::async_trait;
use std::time::Duration;

use crate::ai::provider::Provider;
use crate::ai::{ChatResponse, Message, ProviderInfo, TokenUsage};
use crate::state::ProviderConfig;

pub struct AnthropicProvider;

pub(crate) fn api_message(m: &Message) -> serde_json::Value {
    let role = if m.role == "assistant" {
        "assistant"
    } else {
        "user"
    };
    if m.images.is_empty() {
        return serde_json::json!({ "role": role, "content": m.content });
    }
    let mut blocks: Vec<serde_json::Value> = m
        .images
        .iter()
        .map(|image| {
            serde_json::json!({
                "type": "image",
                "source": {
                    "type": "base64",
                    "media_type": image.media_type,
                    "data": image.data,
                },
            })
        })
        .collect();
    blocks.push(serde_json::json!({ "type": "text", "text": m.content }));
    serde_json::json!({ "role": role, "content": blocks })
}

#[async_trait]
impl Provider for AnthropicProvider {
    fn name(&self) -> &str {
        "anthropic"
    }

    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            name: "Anthropic".to_string(),
            supports_streaming: true,
            models: vec![
                "claude-sonnet-4-20250514".to_string(),
                "claude-haiku-4-20250414".to_string(),
                "claude-3-5-sonnet-20241022".to_string(),
            ],
        }
    }

    fn supports_tools(&self) -> bool {
        false
    }

    async fn chat(
        &self,
        messages: Vec<Message>,
        config: &ProviderConfig,
        _tools: Option<Vec<crate::ai::Tool>>,
    ) -> anyhow::Result<ChatResponse> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .build()?;
        let url = format!(
            "{}/v1/messages",
            config
                .api_url
                .trim_end_matches('/')
                .trim_end_matches("/v1/messages")
        );

        // Extract system message if the first message has role "system"
        let (system_text, chat_messages): (Option<String>, Vec<&Message>) = {
            let mut sys = None;
            let mut msgs = Vec::new();
            for msg in &messages {
                if msg.role == "system" && sys.is_none() {
                    sys = Some(msg.content.clone());
                } else {
                    msgs.push(msg);
                }
            }
            (sys, msgs)
        };

        // Build Anthropic messages format
        let api_messages: Vec<serde_json::Value> =
            chat_messages.iter().map(|m| api_message(m)).collect();

        let mut body = serde_json::json!({
            "model": config.model,
            "messages": api_messages,
            "max_tokens": 4096,
        });

        if let Some(sys) = &system_text {
            body["system"] = serde_json::Value::String(sys.clone());
        }

        let resp = client
            .post(&url)
            .header("x-api-key", &config.api_key)
            .header("anthropic-version", "2023-06-01")
            .header("Content-Type", "application/json")
            .json(&body)
            .send()
            .await?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await?;
            anyhow::bail!("Anthropic API error {status}: {text}");
        }

        let json: serde_json::Value = resp.json().await?;

        // Parse content from response.content[0].text
        let content: String = json["content"]
            .as_array()
            .map(|blocks| blocks.iter().filter_map(|b| b["text"].as_str()).collect())
            .unwrap_or_default();
        if content.is_empty() {
            anyhow::bail!("No text content in Anthropic response");
        }

        let usage = json.get("usage").and_then(|u| {
            Some(TokenUsage {
                prompt_tokens: u["input_tokens"].as_u64()? as u32,
                completion_tokens: u["output_tokens"].as_u64()? as u32,
                total_tokens: (u["input_tokens"].as_u64()? + u["output_tokens"].as_u64()?) as u32,
            })
        });

        let model = json["model"].as_str().unwrap_or(&config.model).to_string();

        Ok(ChatResponse {
            content,
            model,
            usage,
            user_message: None,
            tool_calls: None,
            cut_off: crate::ai::stopped_early(json["stop_reason"].as_str()),
        })
    }

    /// Query Anthropic's `GET /v1/models` discovery endpoint.
    async fn list_models(&self, config: &ProviderConfig) -> anyhow::Result<Vec<String>> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()?;
        let base = config
            .api_url
            .trim_end_matches('/')
            .trim_end_matches("/v1/messages");
        let url = format!("{base}/v1/models");

        let resp = client
            .get(&url)
            .header("x-api-key", &config.api_key)
            .header("anthropic-version", "2023-06-01")
            .send()
            .await?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await?;
            anyhow::bail!("Failed to list Anthropic models ({status}): {text}");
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
            anyhow::bail!("Anthropic returned no models");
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
            name: "anthropic".to_string(),
            provider_type: "anthropic".to_string(),
            api_url,
            api_key: "test-key".to_string(),
            model: "claude-sonnet-4-20250514".to_string(),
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
    async fn list_models_returns_sorted_ids_on_success() {
        let mut server = mockito::Server::new_async().await;
        let mock = server
            .mock("GET", "/v1/models")
            .match_header("x-api-key", "test-key")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(
                r#"{"data":[{"id":"claude-haiku-4-20250414"},{"id":"claude-sonnet-4-20250514"}]}"#,
            )
            .create_async()
            .await;

        let config = test_config(server.url());
        let models = AnthropicProvider.list_models(&config).await.unwrap();

        mock.assert_async().await;
        assert_eq!(
            models,
            vec!["claude-haiku-4-20250414", "claude-sonnet-4-20250514"]
        );
    }

    #[tokio::test]
    async fn list_models_errors_on_http_failure() {
        let mut server = mockito::Server::new_async().await;
        let _mock = server
            .mock("GET", "/v1/models")
            .with_status(403)
            .with_body("forbidden")
            .create_async()
            .await;

        let config = test_config(server.url());
        let result = AnthropicProvider.list_models(&config).await;

        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("403"));
    }

    #[tokio::test]
    async fn list_models_errors_on_empty_model_list() {
        let mut server = mockito::Server::new_async().await;
        let _mock = server
            .mock("GET", "/v1/models")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(r#"{"data":[]}"#)
            .create_async()
            .await;

        let config = test_config(server.url());
        let result = AnthropicProvider.list_models(&config).await;

        assert!(result.is_err());
    }
}
