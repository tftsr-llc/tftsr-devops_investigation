//! Calls to a Tiiny's model management API.

use serde::{Deserialize, Serialize};
use std::net::Ipv4Addr;
use std::time::Duration;

use super::net::{self, LocalIface};
use super::verify::{self, DeviceInfo, Endpoints, NpuStatus};

/// Model lists carry long descriptions; a real one is about 50 KB.
const MAX_LIST_BYTES: usize = 4 * 1024 * 1024;

/// Turn a configured address into endpoints, if it may be a Tiiny at all.
pub fn checked_target(
    address: &str,
    ifaces: &[LocalIface],
) -> Result<(Ipv4Addr, Endpoints), String> {
    let ip = net::parse_address(address)?;
    net::check_address(ip, ifaces)?;
    Ok((ip, Endpoints::for_device(ip)))
}

/// An entry of `GET /v1/models`, which lists only loaded models.
#[derive(Debug, Clone, Deserialize)]
pub struct LoadedModel {
    pub id: String,
    #[serde(default)]
    pub supports_chat: bool,
    /// Feature names such as `Tool Use` and `Reasoning`.
    #[serde(default)]
    pub supported: Vec<String>,
}

#[derive(Deserialize)]
struct List<T> {
    data: Vec<T>,
}

pub async fn loaded_models(
    http: &reqwest::Client,
    api_base: &str,
    api_key: &str,
) -> Result<Vec<LoadedModel>, String> {
    get_json::<List<LoadedModel>>(http, &format!("{api_base}/v1/models"), api_key)
        .await
        .map(|list| list.data)
}

async fn get_json<T: serde::de::DeserializeOwned>(
    http: &reqwest::Client,
    url: &str,
    api_key: &str,
) -> Result<T, String> {
    let response = http
        .get(url)
        .bearer_auth(api_key)
        .send()
        .await
        .map_err(|e| format!("Cannot reach the Tiiny: {}", e.without_url()))?;
    if !response.status().is_success() {
        return Err(format!("The Tiiny returned HTTP {}", response.status()));
    }
    verify::read_json(response, MAX_LIST_BYTES).await
}

/// A downloaded chat model and whether it is in NPU memory.
#[derive(Debug, Clone, Serialize)]
pub struct TiinyModel {
    pub id: String,
    pub name: String,
    pub npu_usage: f64,
    /// `running`, `loading` or `downloaded`.
    pub state: String,
    pub supports_tools: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct TiinyStatus {
    pub device: DeviceInfo,
    pub npu_total: f64,
    pub npu_used: f64,
    pub models: Vec<TiinyModel>,
}

/// A verified connection to one device.
pub struct Session {
    pub http: reqwest::Client,
    pub endpoints: Endpoints,
    pub device: DeviceInfo,
    pub npu: NpuStatus,
    pub api_key: String,
}

impl Session {
    pub async fn open(
        endpoints: Endpoints,
        ip: Ipv4Addr,
        confirmed_device_id: Option<&str>,
        api_key: &str,
    ) -> Result<Self, String> {
        let http = verify::http_client(Duration::from_secs(30))?;
        let (device, npu) =
            verify::verify(&http, &endpoints, ip, confirmed_device_id, api_key).await?;
        Ok(Self {
            http,
            endpoints,
            device,
            npu,
            api_key: api_key.to_string(),
        })
    }

    pub async fn status(&self) -> Result<TiinyStatus, String> {
        let downloaded = self.downloaded_chat_models().await?;
        let loaded = loaded_models(&self.http, &self.endpoints.api_base, &self.api_key).await?;
        let models = downloaded
            .into_iter()
            .map(|m| {
                let state = self
                    .npu
                    .models
                    .iter()
                    .find(|n| n.model_id == m.id)
                    .map_or("downloaded", |n| n.status.as_str())
                    .to_string();
                let supports_tools = loaded
                    .iter()
                    .any(|l| l.id == m.id && l.supported.iter().any(|f| f == "Tool Use"));
                TiinyModel {
                    name: m.display_name.unwrap_or_else(|| m.id.clone()),
                    id: m.id,
                    npu_usage: m.npu_usage,
                    state,
                    supports_tools,
                }
            })
            .collect();
        Ok(TiinyStatus {
            device: self.device.clone(),
            npu_total: self.npu.npu_total,
            npu_used: self.npu.npu_used,
            models,
        })
    }

    /// Start loading a downloaded chat model. Returns before it is ready, and
    /// the device may unload other models to make room.
    pub async fn load(&self, model_id: &str) -> Result<(), String> {
        self.model_action(model_id, "start").await
    }

    /// Unload a model, interrupting any request it is serving.
    pub async fn unload(&self, model_id: &str) -> Result<(), String> {
        self.model_action(model_id, "stop").await
    }

    async fn downloaded_chat_models(&self) -> Result<Vec<DownloadedModel>, String> {
        let url = format!("{}/api/v1/models/", self.endpoints.api_base);
        let list: List<DownloadedModel> = get_json(&self.http, &url, &self.api_key).await?;
        Ok(list
            .data
            .into_iter()
            .filter(|m| {
                matches!(
                    m.model_type.as_str(),
                    "Text Generation" | "Image-Text-to-Text"
                ) && m.status != "error"
            })
            .collect())
    }

    /// The ID goes into a URL path, so it must be one the device itself listed.
    async fn model_action(&self, model_id: &str, action: &str) -> Result<(), String> {
        let safe = !model_id.contains("..")
            && model_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "._-/".contains(c));
        let listed = self
            .downloaded_chat_models()
            .await?
            .iter()
            .any(|m| m.id == model_id);
        if !safe || !listed {
            return Err("That is not a chat model on this Tiiny".to_string());
        }
        let url = format!(
            "{}/api/v1/models/{model_id}/{action}",
            self.endpoints.api_base
        );
        let response = self
            .http
            .post(url)
            .bearer_auth(&self.api_key)
            .send()
            .await
            .map_err(|e| format!("Cannot reach the Tiiny: {}", e.without_url()))?;
        match response.status().as_u16() {
            200..=299 => Ok(()),
            507 => Err("Not enough NPU memory for this model".to_string()),
            status => Err(format!("The Tiiny returned HTTP {status}")),
        }
    }
}

#[derive(Deserialize)]
struct DownloadedModel {
    id: String,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(rename = "type", default)]
    model_type: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    npu_usage: f64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tiiny::testing::*;

    const DOWNLOADED: &str = r#"{"data":[
        {"id":"openai/gpt-oss-20b","display_name":"gpt-oss-20b","type":"Text Generation","status":"downloaded","npu_usage":27},
        {"id":"Qwen/Qwen3.6-35B-A3B","display_name":"Qwen3.6","type":"Image-Text-to-Text","status":"downloaded","npu_usage":47},
        {"id":"Qwen/Broken","type":"Text Generation","status":"error","npu_usage":1},
        {"id":"ACE-Step/AceStep","type":"Music Generation","status":"downloaded","npu_usage":1}]}"#;

    async fn session(server: &mockito::ServerGuard) -> Session {
        Session::open(endpoints(server), DEVICE_IP, Some(DEVICE_ID), KEY)
            .await
            .unwrap()
    }

    async fn inventory(server: &mut mockito::ServerGuard) -> Vec<mockito::Mock> {
        vec![
            server
                .mock("GET", "/api/v1/models/")
                .with_body(DOWNLOADED)
                .create_async()
                .await,
            server
                .mock("GET", "/v1/models")
                .match_header("authorization", format!("Bearer {KEY}").as_str())
                .with_body(
                    r#"{"data":[{"id":"openai/gpt-oss-20b","supports_chat":true,"supported":["Tool Use"]}]}"#,
                )
                .create_async()
                .await,
        ]
    }

    #[tokio::test]
    async fn status_lists_chat_models_with_their_state() {
        let mut server = mockito::Server::new_async().await;
        let _verify = genuine(&mut server).await;
        let _inventory = inventory(&mut server).await;

        let status = session(&server).await.status().await.unwrap();

        let ids: Vec<_> = status.models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["openai/gpt-oss-20b", "Qwen/Qwen3.6-35B-A3B"]);
        assert_eq!(status.models[0].state, "running");
        assert!(status.models[0].supports_tools);
        assert_eq!(status.models[1].state, "downloaded");
        assert_eq!(status.npu_used, 27.0);
    }

    #[tokio::test]
    async fn loads_and_unloads_a_listed_model() {
        let mut server = mockito::Server::new_async().await;
        let _verify = genuine(&mut server).await;
        let _inventory = inventory(&mut server).await;
        let start = server
            .mock("POST", "/api/v1/models/openai/gpt-oss-20b/start")
            .create_async()
            .await;
        let stop = server
            .mock("POST", "/api/v1/models/openai/gpt-oss-20b/stop")
            .create_async()
            .await;
        let session = session(&server).await;

        session.load("openai/gpt-oss-20b").await.unwrap();
        session.unload("openai/gpt-oss-20b").await.unwrap();

        start.assert_async().await;
        stop.assert_async().await;
    }

    #[tokio::test]
    async fn refuses_model_ids_that_are_not_on_the_device() {
        let mut server = mockito::Server::new_async().await;
        let _verify = genuine(&mut server).await;
        let _inventory = inventory(&mut server).await;
        let posted = server
            .mock("POST", mockito::Matcher::Any)
            .expect(0)
            .create_async()
            .await;
        let session = session(&server).await;

        for id in ["../../system", "openai/gpt-oss-20b/start?x=", "nope"] {
            assert!(session.load(id).await.is_err(), "{id}");
            assert!(session.unload(id).await.is_err(), "{id}");
        }
        posted.assert_async().await;
    }
}
