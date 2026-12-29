//! Chat with models running on a Tiiny device, over its OpenAI-compatible API.
//!
//! This provider is free of the `CLOUD_AI` entitlement, so every request first
//! checks that the configured address really is a Tiiny (`tiiny::verify`).
//! Custom endpoint paths and auth headers in the configuration are ignored:
//! either could send the request somewhere else.

use async_trait::async_trait;
use std::time::Duration;

use crate::ai::openai::{build_chat_body, parse_chat_response};
use crate::ai::provider::Provider;
use crate::ai::{ChatResponse, Message, ProviderInfo, Tool};
use crate::state::ProviderConfig;
use crate::tiiny::verify::{self, Endpoints};
use crate::tiiny::{client, net};

/// Local models can take minutes over a long log.
const CHAT_TIMEOUT: Duration = Duration::from_secs(180);
const MAX_CHAT_BYTES: usize = 16 * 1024 * 1024;

pub struct TiinyProvider;

fn interfaces() -> anyhow::Result<Vec<net::LocalIface>> {
    net::local_interfaces().map_err(anyhow::Error::msg)
}

async fn verified(
    endpoints: &Endpoints,
    ip: std::net::Ipv4Addr,
    config: &ProviderConfig,
    timeout: Duration,
) -> anyhow::Result<(reqwest::Client, verify::NpuStatus)> {
    let http = verify::http_client(timeout).map_err(anyhow::Error::msg)?;
    let (_, npu) = verify::verify(
        &http,
        endpoints,
        ip,
        config.device_id.as_deref(),
        &config.api_key,
    )
    .await
    .map_err(anyhow::Error::msg)?;
    Ok((http, npu))
}

fn status_message(status: u16, model: &str) -> String {
    match status {
        401 | 403 => "The Tiiny rejected the API key (run `tiiny auth key`)".to_string(),
        404 => format!("{model} is not loaded. Load it under Settings > Tiiny."),
        502 => "The model failed, or the Tiiny is locked. Unlock it in TiinyOS.".to_string(),
        503 => "The model is not ready yet. Try again shortly.".to_string(),
        _ => format!("The Tiiny returned HTTP {status}"),
    }
}

async fn chat_at(
    endpoints: &Endpoints,
    ip: std::net::Ipv4Addr,
    config: &ProviderConfig,
    messages: Vec<Message>,
    tools: Option<Vec<Tool>>,
) -> anyhow::Result<ChatResponse> {
    let (http, npu) = verified(endpoints, ip, config, CHAT_TIMEOUT).await?;
    let loaded = config.model == "default"
        || npu
            .models
            .iter()
            .any(|m| m.model_id == config.model && m.status != "loading");
    if !loaded {
        anyhow::bail!("{}", status_message(404, &config.model));
    }

    let mut body = build_chat_body(&messages, config, tools);
    // Attributes the usage in the device's own statistics.
    body["app_id"] = "trcaa".into();

    let response = http
        .post(format!("{}/v1/chat/completions", endpoints.api_base))
        .bearer_auth(&config.api_key)
        .json(&body)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("Tiiny request failed: {}", e.without_url()))?;
    let status = response.status();
    if !status.is_success() {
        anyhow::bail!("{}", status_message(status.as_u16(), &config.model));
    }

    let json: serde_json::Value = verify::read_json(response, MAX_CHAT_BYTES)
        .await
        .map_err(anyhow::Error::msg)?;
    // An interrupted request is answered with HTTP 200 and an error code.
    if let Some(code) = json.get("code").and_then(serde_json::Value::as_i64) {
        anyhow::bail!("The Tiiny did not complete the request (code {code})");
    }
    if json["choices"][0]["message"].is_null() {
        anyhow::bail!("The Tiiny returned no answer");
    }
    Ok(parse_chat_response(&json, &config.model))
}

async fn list_models_at(
    endpoints: &Endpoints,
    ip: std::net::Ipv4Addr,
    config: &ProviderConfig,
) -> anyhow::Result<Vec<String>> {
    let (http, _) = verified(endpoints, ip, config, Duration::from_secs(15)).await?;
    let mut models: Vec<String> =
        client::loaded_models(&http, &endpoints.api_base, &config.api_key)
            .await
            .map_err(anyhow::Error::msg)?
            .into_iter()
            .filter(|m| m.supports_chat)
            .map(|m| m.id)
            .collect();
    if models.is_empty() {
        anyhow::bail!("No chat model is loaded. Load one under Settings > Tiiny.");
    }
    models.sort();
    Ok(models)
}

#[async_trait]
impl Provider for TiinyProvider {
    fn name(&self) -> &str {
        "tiiny"
    }

    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            name: "Tiiny (Local device)".to_string(),
            supports_streaming: false,
            models: vec!["default".to_string()],
        }
    }

    async fn chat(
        &self,
        messages: Vec<Message>,
        config: &ProviderConfig,
        tools: Option<Vec<Tool>>,
    ) -> anyhow::Result<ChatResponse> {
        let (ip, endpoints) =
            client::checked_target(&config.api_url, &interfaces()?).map_err(anyhow::Error::msg)?;
        chat_at(&endpoints, ip, config, messages, tools).await
    }

    async fn list_models(&self, config: &ProviderConfig) -> anyhow::Result<Vec<String>> {
        let (ip, endpoints) =
            client::checked_target(&config.api_url, &interfaces()?).map_err(anyhow::Error::msg)?;
        list_models_at(&endpoints, ip, config).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tiiny::testing::*;
    use mockito::Matcher;

    fn config(model: &str) -> ProviderConfig {
        ProviderConfig {
            name: "Tiiny".into(),
            provider_type: "tiiny".into(),
            api_url: format!("http://{DEVICE_IP}"),
            api_key: KEY.into(),
            model: model.into(),
            device_id: Some(DEVICE_ID.into()),
            custom_endpoint_path: Some("@evil.example/x".into()),
            custom_auth_header: Some("X-Other".into()),
            ..Default::default()
        }
    }

    fn user(text: &str) -> Vec<Message> {
        vec![Message {
            role: "user".into(),
            content: text.into(),
            tool_call_id: None,
            tool_calls: None,
        }]
    }

    async fn chat(server: &mockito::ServerGuard, model: &str) -> anyhow::Result<ChatResponse> {
        chat_at(
            &endpoints(server),
            DEVICE_IP,
            &config(model),
            user("hi"),
            None,
        )
        .await
    }

    async fn completion(
        server: &mut mockito::ServerGuard,
        status: usize,
        body: &str,
    ) -> mockito::Mock {
        server
            .mock("POST", "/v1/chat/completions")
            .match_header("authorization", format!("Bearer {KEY}").as_str())
            .match_body(Matcher::PartialJson(serde_json::json!({"app_id": "trcaa"})))
            .with_status(status)
            .with_body(body)
            .create_async()
            .await
    }

    #[tokio::test]
    async fn chats_and_parses_tool_calls() {
        let mut server = mockito::Server::new_async().await;
        let _mocks = genuine(&mut server).await;
        let mock = completion(
            &mut server,
            200,
            r#"{"choices":[{"finish_reason":"tool_calls","message":{"role":"assistant","content":"",
                "reasoning_content":"thinking","tool_calls":[{"type":"function","id":"c1",
                "function":{"name":"test_tool","arguments":"{}"}}]}}],
                "usage":{"prompt_tokens":43,"completion_tokens":200,"total_tokens":243}}"#,
        )
        .await;

        let response = chat(&server, "openai/gpt-oss-20b").await.unwrap();

        mock.assert_async().await;
        assert_eq!(response.tool_calls.unwrap()[0].name, "test_tool");
        assert_eq!(response.usage.unwrap().total_tokens, 243);
    }

    #[tokio::test]
    async fn treats_a_200_interrupted_body_as_a_failure() {
        let mut server = mockito::Server::new_async().await;
        let _mocks = genuine(&mut server).await;
        let _mock = completion(
            &mut server,
            200,
            r#"{"code":150004,"message":"The operation failed to complete."}"#,
        )
        .await;

        let error = chat(&server, "openai/gpt-oss-20b").await.unwrap_err();

        assert!(error.to_string().contains("150004"), "{error}");
    }

    #[tokio::test]
    async fn accepts_a_null_code_but_not_a_reply_without_choices() {
        let mut server = mockito::Server::new_async().await;
        let _mocks = genuine(&mut server).await;
        let ok = completion(
            &mut server,
            200,
            r#"{"code":null,"choices":[{"message":{"content":"ok"}}]}"#,
        )
        .await;
        assert_eq!(
            chat(&server, "openai/gpt-oss-20b").await.unwrap().content,
            "ok"
        );
        ok.remove_async().await;

        let _empty = completion(&mut server, 200, r#"{"choices":[]}"#).await;
        assert!(chat(&server, "openai/gpt-oss-20b").await.is_err());
    }

    #[tokio::test]
    async fn does_not_send_content_for_a_model_tiiny_has_not_loaded() {
        let mut server = mockito::Server::new_async().await;
        let _mocks = genuine(&mut server).await;
        let post = server
            .mock("POST", "/v1/chat/completions")
            .expect(0)
            .create_async()
            .await;

        let error = chat(&server, "gpt-4o").await.unwrap_err();

        assert!(error.to_string().contains("not loaded"), "{error}");
        post.assert_async().await;
    }

    #[tokio::test]
    async fn sends_nothing_to_a_server_that_fails_verification() {
        let mut server = mockito::Server::new_async().await;
        let post = server
            .mock("POST", "/v1/chat/completions")
            .expect(0)
            .create_async()
            .await;

        assert!(chat(&server, "openai/gpt-oss-20b").await.is_err());
        post.assert_async().await;
    }

    #[tokio::test]
    async fn refuses_a_loopback_address() {
        let mut cfg = config("default");
        cfg.api_url = "http://127.0.0.1".into();

        let error = TiinyProvider
            .chat(user("hi"), &cfg, None)
            .await
            .unwrap_err();

        assert!(error.to_string().contains("this computer"), "{error}");
    }

    #[tokio::test]
    async fn lists_only_loaded_chat_models() {
        let mut server = mockito::Server::new_async().await;
        let _mocks = genuine(&mut server).await;
        let _models = server
            .mock("GET", "/v1/models")
            .match_header("authorization", format!("Bearer {KEY}").as_str())
            .with_body(
                r#"{"data":[{"id":"openai/gpt-oss-20b","supports_chat":true},
                    {"id":"Tongyi-MAI/Z-Image-Turbo","supports_chat":false}]}"#,
            )
            .create_async()
            .await;

        let models = list_models_at(&endpoints(&server), DEVICE_IP, &config("default"))
            .await
            .unwrap();

        assert_eq!(models, vec!["openai/gpt-oss-20b"]);
    }
}
