use async_trait::async_trait;
use std::time::Duration;

use crate::ai::provider::Provider;
use crate::ai::{ChatResponse, Message, ProviderInfo, TokenUsage};
use crate::state::ProviderConfig;

pub struct MistralProvider;

#[async_trait]
impl Provider for MistralProvider {
    fn name(&self) -> &str {
        "mistral"
    }

    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            name: "Mistral AI".to_string(),
            supports_streaming: true,
            models: vec![
                "mistral-large-latest".to_string(),
                "mistral-medium-latest".to_string(),
                "mistral-small-latest".to_string(),
                "open-mistral-nemo".to_string(),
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
        // Mistral uses OpenAI-compatible format
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .build()?;
        let base_url = if config.api_url.is_empty() {
            "https://api.mistral.ai/v1".to_string()
        } else {
            config.api_url.trim_end_matches('/').to_string()
        };
        let url = format!("{base_url}/chat/completions");

        let body = serde_json::json!({
            "model": config.model,
            "messages": crate::ai::openai::wire_messages(&messages),
            "max_tokens": 4096,
        });

        let resp = client
            .post(&url)
            .header(
                "Authorization",
                format!("Bearer {api_key}", api_key = config.api_key),
            )
            .header("Content-Type", "application/json")
            .json(&body)
            .send()
            .await?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await?;
            anyhow::bail!("Mistral API error {status}: {text}");
        }

        let json: serde_json::Value = resp.json().await?;
        let content = json["choices"][0]["message"]["content"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("No content in Mistral response"))?
            .to_string();

        let usage = json.get("usage").and_then(|u| {
            Some(TokenUsage {
                prompt_tokens: u["prompt_tokens"].as_u64()? as u32,
                completion_tokens: u["completion_tokens"].as_u64()? as u32,
                total_tokens: u["total_tokens"].as_u64()? as u32,
            })
        });

        Ok(ChatResponse {
            content,
            model: config.model.clone(),
            usage,
            user_message: None,
            tool_calls: None,
            cut_off: crate::ai::stopped_early(json["choices"][0]["finish_reason"].as_str()),
        })
    }

    /// Query Mistral's `GET /v1/models` discovery endpoint.
    async fn list_models(&self, config: &ProviderConfig) -> anyhow::Result<Vec<String>> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()?;
        let base_url = if config.api_url.is_empty() {
            "https://api.mistral.ai/v1".to_string()
        } else {
            config.api_url.trim_end_matches('/').to_string()
        };
        let url = format!("{base_url}/models");

        let resp = client
            .get(&url)
            .header(
                "Authorization",
                format!("Bearer {api_key}", api_key = config.api_key),
            )
            .send()
            .await?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await?;
            anyhow::bail!("Failed to list Mistral models ({status}): {text}");
        }

        let json: serde_json::Value = resp.json().await?;
        let models: Vec<String> = json["data"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|m| {
                        // Skip models that explicitly declare no chat-completion
                        // capability (e.g. embedding models like `mistral-embed`);
                        // default to including the model when the field is absent,
                        // since older/undocumented Mistral models may omit it.
                        let chat_capable = m["capabilities"]["completion_chat"]
                            .as_bool()
                            .unwrap_or(true);
                        if !chat_capable {
                            return None;
                        }
                        m["id"].as_str().map(|s| s.to_string())
                    })
                    .collect()
            })
            .unwrap_or_default();

        if models.is_empty() {
            anyhow::bail!("Mistral returned no models");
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
            name: "mistral".to_string(),
            provider_type: "mistral".to_string(),
            api_url,
            api_key: "test-key".to_string(),
            model: "mistral-large-latest".to_string(),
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
            .mock("GET", "/models")
            .match_header("authorization", "Bearer test-key")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(
                r#"{"data":[{"id":"mistral-small-latest"},{"id":"mistral-large-latest"},{"id":"open-mistral-nemo"}]}"#,
            )
            .create_async()
            .await;

        let config = test_config(server.url());
        let models = MistralProvider.list_models(&config).await.unwrap();

        mock.assert_async().await;
        assert_eq!(
            models,
            vec![
                "mistral-large-latest",
                "mistral-small-latest",
                "open-mistral-nemo"
            ]
        );
    }

    #[tokio::test]
    async fn list_models_errors_on_http_failure() {
        let mut server = mockito::Server::new_async().await;
        let _mock = server
            .mock("GET", "/models")
            .with_status(401)
            .with_body("unauthorized")
            .create_async()
            .await;

        let config = test_config(server.url());
        let result = MistralProvider.list_models(&config).await;

        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("401"));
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

        let config = test_config(server.url());
        let result = MistralProvider.list_models(&config).await;

        assert!(result.is_err());
    }

    #[tokio::test]
    async fn list_models_filters_out_non_chat_capable_models() {
        let mut server = mockito::Server::new_async().await;
        let mock = server
            .mock("GET", "/models")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(
                r#"{"data":[
                    {"id":"mistral-large-latest","capabilities":{"completion_chat":true}},
                    {"id":"mistral-embed","capabilities":{"completion_chat":false}},
                    {"id":"open-mistral-nemo"}
                ]}"#,
            )
            .create_async()
            .await;

        let config = test_config(server.url());
        let models = MistralProvider.list_models(&config).await.unwrap();

        mock.assert_async().await;
        // mistral-embed explicitly declares completion_chat: false and must be
        // excluded; open-mistral-nemo has no capabilities field and defaults
        // to included.
        assert_eq!(models, vec!["mistral-large-latest", "open-mistral-nemo"]);
    }
}
