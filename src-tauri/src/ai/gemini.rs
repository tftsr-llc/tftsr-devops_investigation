use async_trait::async_trait;
use std::time::Duration;

use crate::ai::provider::Provider;
use crate::ai::{ChatResponse, Message, ProviderInfo, TokenUsage};
use crate::state::ProviderConfig;

pub struct GeminiProvider;

/// Resolve the Gemini API base (defaults to the real Google endpoint; a
/// `config.api_url` override lets tests point at a mock server).
fn gemini_base_url(config: &ProviderConfig) -> String {
    if config.api_url.is_empty() {
        "https://generativelanguage.googleapis.com/v1beta".to_string()
    } else {
        config.api_url.trim_end_matches('/').to_string()
    }
}

pub(crate) fn message_parts(message: &Message) -> Vec<serde_json::Value> {
    let mut parts = vec![serde_json::json!({ "text": message.content })];
    parts.extend(message.images.iter().map(|image| {
        serde_json::json!({
            "inline_data": { "mime_type": image.media_type, "data": image.data }
        })
    }));
    parts
}

#[async_trait]
impl Provider for GeminiProvider {
    fn name(&self) -> &str {
        "gemini"
    }

    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            name: "Google Gemini".to_string(),
            supports_streaming: true,
            models: vec![
                "gemini-2.0-flash".to_string(),
                "gemini-2.0-pro".to_string(),
                "gemini-1.5-pro".to_string(),
                "gemini-1.5-flash".to_string(),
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
        let base_url = gemini_base_url(config);
        let url = format!("{base_url}/models/{}:generateContent", config.model);

        // Map OpenAI-style messages to Gemini format
        // Gemini uses "user" and "model" roles (not "assistant")
        // System messages are passed as a systemInstruction
        let mut system_text: Option<String> = None;
        let mut contents: Vec<serde_json::Value> = Vec::new();

        for msg in &messages {
            match msg.role.as_str() {
                "system" => {
                    system_text = Some(msg.content.clone());
                }
                "assistant" => {
                    contents.push(serde_json::json!({
                        "role": "model",
                        "parts": [{"text": msg.content}],
                    }));
                }
                _ => {
                    // "user" and anything else maps to "user"
                    contents.push(serde_json::json!({
                        "role": "user",
                        "parts": message_parts(msg),
                    }));
                }
            }
        }

        let mut body = serde_json::json!({
            "contents": contents,
            "generationConfig": {
                "maxOutputTokens": 4096,
            },
        });

        if let Some(sys) = &system_text {
            body["systemInstruction"] = serde_json::json!({
                "parts": [{"text": sys}],
            });
        }

        let resp = client
            .post(&url)
            .header("Content-Type", "application/json")
            .header("x-goog-api-key", &config.api_key)
            .json(&body)
            .send()
            .await?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await?;
            anyhow::bail!("Gemini API error {status}: {text}");
        }

        let json: serde_json::Value = resp.json().await?;

        // Parse candidates[0].content.parts[0].text
        let content = json["candidates"]
            .as_array()
            .and_then(|arr| arr.first())
            .and_then(|candidate| candidate["content"]["parts"].as_array())
            .map(|parts| {
                parts
                    .iter()
                    .filter_map(|part| part["text"].as_str())
                    .collect::<String>()
            })
            .filter(|text| !text.is_empty())
            .ok_or_else(|| anyhow::anyhow!("No text content in Gemini response"))?;

        // Parse token usage from usageMetadata
        let usage = json.get("usageMetadata").and_then(|u| {
            Some(TokenUsage {
                prompt_tokens: u["promptTokenCount"].as_u64()? as u32,
                completion_tokens: u["candidatesTokenCount"].as_u64()? as u32,
                total_tokens: u["totalTokenCount"].as_u64()? as u32,
            })
        });

        Ok(ChatResponse {
            content,
            model: config.model.clone(),
            usage,
            user_message: None,
            tool_calls: None,
            cut_off: crate::ai::stopped_early(json["candidates"][0]["finishReason"].as_str()),
        })
    }

    /// Query Gemini's `GET /v1beta/models` discovery endpoint.
    async fn list_models(&self, config: &ProviderConfig) -> anyhow::Result<Vec<String>> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()?;
        let base_url = gemini_base_url(config);
        let url = format!("{base_url}/models");

        let resp = client
            .get(&url)
            .header("x-goog-api-key", &config.api_key)
            .send()
            .await?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await?;
            anyhow::bail!("Failed to list Gemini models ({status}): {text}");
        }

        let json: serde_json::Value = resp.json().await?;
        let models: Vec<String> = json["models"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|m| {
                        // Only models that support generateContent are usable for chat.
                        let supports_generate = m["supportedGenerationMethods"]
                            .as_array()
                            .map(|methods| {
                                methods
                                    .iter()
                                    .any(|meth| meth.as_str() == Some("generateContent"))
                            })
                            .unwrap_or(true);
                        if !supports_generate {
                            return None;
                        }
                        // Gemini returns names like "models/gemini-2.0-flash"; strip the prefix.
                        m["name"]
                            .as_str()
                            .map(|s| s.strip_prefix("models/").unwrap_or(s).to_string())
                    })
                    .collect()
            })
            .unwrap_or_default();

        if models.is_empty() {
            anyhow::bail!("Gemini returned no models");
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
            name: "gemini".to_string(),
            provider_type: "gemini".to_string(),
            api_url,
            api_key: "test-key".to_string(),
            model: "gemini-2.0-flash".to_string(),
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

    #[test]
    fn gemini_base_url_defaults_to_google_endpoint_when_config_url_empty() {
        let config = test_config(String::new());
        assert_eq!(
            gemini_base_url(&config),
            "https://generativelanguage.googleapis.com/v1beta"
        );
    }

    #[test]
    fn gemini_base_url_uses_config_override_when_set() {
        let config = test_config("http://127.0.0.1:9999/".to_string());
        assert_eq!(gemini_base_url(&config), "http://127.0.0.1:9999");
    }

    #[tokio::test]
    async fn list_models_filters_to_generate_content_and_strips_prefix() {
        let mut server = mockito::Server::new_async().await;
        let mock = server
            .mock("GET", "/models")
            .match_header("x-goog-api-key", "test-key")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(
                r#"{"models":[
                    {"name":"models/gemini-2.0-flash","supportedGenerationMethods":["generateContent"]},
                    {"name":"models/gemini-1.5-pro","supportedGenerationMethods":["generateContent"]},
                    {"name":"models/embedding-001","supportedGenerationMethods":["embedContent"]}
                ]}"#,
            )
            .create_async()
            .await;

        let config = test_config(server.url());
        let models = GeminiProvider.list_models(&config).await.unwrap();

        mock.assert_async().await;
        // embedding-001 lacks generateContent support and must be excluded;
        // the "models/" prefix must be stripped.
        assert_eq!(models, vec!["gemini-1.5-pro", "gemini-2.0-flash"]);
    }

    #[tokio::test]
    async fn list_models_errors_on_http_failure() {
        let mut server = mockito::Server::new_async().await;
        let _mock = server
            .mock("GET", "/models")
            .with_status(429)
            .with_body("rate limited")
            .create_async()
            .await;

        let config = test_config(server.url());
        let result = GeminiProvider.list_models(&config).await;

        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("429"));
    }

    #[tokio::test]
    async fn list_models_errors_on_empty_model_list() {
        let mut server = mockito::Server::new_async().await;
        let _mock = server
            .mock("GET", "/models")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(r#"{"models":[]}"#)
            .create_async()
            .await;

        let config = test_config(server.url());
        let result = GeminiProvider.list_models(&config).await;

        assert!(result.is_err());
    }
}
