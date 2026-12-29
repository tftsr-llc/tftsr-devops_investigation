//! Checks that an address is served by a Tiiny before the API key or any
//! content goes to it.
//!
//! This stops another OpenAI-compatible server being used under the `tiiny`
//! provider type. It is not proof of identity: the device signs nothing, so a
//! purpose-built imitation would pass.

use serde::{Deserialize, Serialize};
use std::net::Ipv4Addr;
use std::time::Duration;

use super::net;

pub const DISCOVERY_TOKEN: &str = "GADGET_DISCOVER_V1";
pub const INFO_PORT: u16 = 39218;
const SERIAL_PREFIX: &str = "TNYM";
const MAX_REPLY_BYTES: usize = 64 * 1024;
/// A stalled host must not hold a check for as long as a chat may take.
const CHECK_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone)]
pub struct Endpoints {
    /// The device's unauthenticated description document.
    pub info_url: String,
    /// Scheme and host of the model API, without a path.
    pub api_base: String,
}

impl Endpoints {
    pub fn for_device(ip: Ipv4Addr) -> Self {
        Self {
            info_url: format!("http://{ip}:{INFO_PORT}/device.json"),
            api_base: format!("http://{ip}"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeviceInfo {
    pub device_id: String,
    pub device_name: String,
    pub serial_number: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NpuModel {
    pub model_id: String,
    pub status: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NpuStatus {
    pub npu_total: f64,
    pub npu_used: f64,
    pub models: Vec<NpuModel>,
}

/// No redirects and no system proxy: the request must reach the checked address.
pub fn http_client(timeout: Duration) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(timeout)
        .connect_timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .map_err(|e| e.to_string())
}

/// Read a JSON reply without letting the sender choose how much memory it takes.
pub(crate) async fn read_json<T: serde::de::DeserializeOwned>(
    mut response: reqwest::Response,
    max_bytes: usize,
) -> Result<T, String> {
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| format!("Reply from the Tiiny failed: {}", e.without_url()))?
    {
        if body.len() + chunk.len() > max_bytes {
            return Err("The reply is too large to be from a Tiiny".to_string());
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body).map_err(|_| "Unexpected reply from the Tiiny".to_string())
}

#[derive(Deserialize)]
struct RawInfo {
    discovery_token: String,
    device_id: String,
    #[serde(default)]
    device_name: String,
    serial_number: String,
    #[serde(default)]
    ipv4_addresses: Vec<RawAddress>,
}

#[derive(Deserialize)]
struct RawAddress {
    address: String,
}

/// Read the device description and confirm it claims the address it came from.
pub async fn fetch_device_info(
    client: &reqwest::Client,
    info_url: &str,
    ip: Ipv4Addr,
) -> Result<DeviceInfo, String> {
    let not_tiiny = || format!("No Tiiny answered at {ip}");
    let response = client
        .get(info_url)
        .timeout(CHECK_TIMEOUT)
        .send()
        .await
        .map_err(|_| not_tiiny())?;
    if !response.status().is_success() {
        return Err(not_tiiny());
    }
    let raw: RawInfo = read_json(response, MAX_REPLY_BYTES)
        .await
        .map_err(|_| not_tiiny())?;

    // A device does not list the address a VPN overlay gives it.
    let claims_address = net::is_shared_vpn_range(ip)
        || raw
            .ipv4_addresses
            .iter()
            .any(|a| a.address.parse() == Ok(ip));
    if raw.discovery_token != DISCOVERY_TOKEN
        || raw.device_id.is_empty()
        || !raw.serial_number.starts_with(SERIAL_PREFIX)
        || !claims_address
    {
        return Err(not_tiiny());
    }
    Ok(DeviceInfo {
        device_id: raw.device_id,
        device_name: raw.device_name,
        serial_number: raw.serial_number,
    })
}

/// A Tiiny refuses an anonymous request with its own error body.
pub async fn check_unauthenticated(client: &reqwest::Client, api_base: &str) -> Result<(), String> {
    let failed = || "The server there does not behave like a Tiiny".to_string();
    let response = client
        .get(format!("{api_base}/v1/models"))
        .timeout(CHECK_TIMEOUT)
        .send()
        .await
        .map_err(|_| failed())?;
    if response.status() != reqwest::StatusCode::UNAUTHORIZED {
        return Err(failed());
    }
    let body: serde_json::Value = read_json(response, MAX_REPLY_BYTES)
        .await
        .map_err(|_| failed())?;
    if body["reason"] == "missing_token" {
        Ok(())
    } else {
        Err(failed())
    }
}

pub async fn npu_status(
    client: &reqwest::Client,
    api_base: &str,
    api_key: &str,
) -> Result<NpuStatus, String> {
    let response = client
        .get(format!("{api_base}/api/v1/models/npu/status"))
        .bearer_auth(api_key)
        .timeout(CHECK_TIMEOUT)
        .send()
        .await
        .map_err(|e| format!("Cannot reach the Tiiny: {}", e.without_url()))?;
    match response.status().as_u16() {
        200 => read_json(response, MAX_REPLY_BYTES).await,
        401 | 403 => Err("The Tiiny rejected the API key (run `tiiny auth key`)".to_string()),
        502 => Err("The Tiiny is locked. Unlock it in TiinyOS and try again.".to_string()),
        status => Err(format!("The Tiiny returned HTTP {status}")),
    }
}

/// Run every check. The API key is sent only after the keyless checks pass and
/// the device is the one the user confirmed.
pub async fn verify(
    client: &reqwest::Client,
    endpoints: &Endpoints,
    ip: Ipv4Addr,
    confirmed_device_id: Option<&str>,
    api_key: &str,
) -> Result<(DeviceInfo, NpuStatus), String> {
    let info = fetch_device_info(client, &endpoints.info_url, ip).await?;
    match confirmed_device_id {
        None | Some("") => {
            return Err("Confirm this device under Settings > Tiiny first".to_string())
        }
        Some(id) if id != info.device_id => return Err(
            "A different Tiiny answered at this address. Confirm it again under Settings > Tiiny."
                .to_string(),
        ),
        Some(_) => {}
    }
    check_unauthenticated(client, &endpoints.api_base).await?;
    let npu = npu_status(client, &endpoints.api_base, api_key).await?;
    Ok((info, npu))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tiiny::testing::*;
    use mockito::Matcher;

    async fn run(
        server: &mockito::ServerGuard,
        confirmed: Option<&str>,
    ) -> Result<(DeviceInfo, NpuStatus), String> {
        let client = http_client(Duration::from_secs(5)).unwrap();
        verify(&client, &endpoints(server), DEVICE_IP, confirmed, KEY).await
    }

    #[tokio::test]
    async fn accepts_a_genuine_device() {
        let mut server = mockito::Server::new_async().await;
        let _mocks = genuine(&mut server).await;

        let (info, npu) = run(&server, Some(DEVICE_ID)).await.unwrap();

        assert_eq!(info.device_name, "Test Tiiny");
        assert_eq!(npu.models[0].model_id, "openai/gpt-oss-20b");
    }

    /// Mount a description document and assert the key is never sent.
    async fn refused_without_sending_key(body: String, confirmed: Option<&str>) -> String {
        let mut server = mockito::Server::new_async().await;
        let _info = server
            .mock("GET", "/device.json")
            .with_body(body)
            .create_async()
            .await;
        let _anon = server
            .mock("GET", "/v1/models")
            .with_status(401)
            .with_body(UNAUTHORIZED)
            .create_async()
            .await;
        let keyed = server
            .mock("GET", Matcher::Any)
            .match_header("authorization", Matcher::Regex("Bearer".into()))
            .expect(0)
            .create_async()
            .await;

        let error = run(&server, confirmed).await.unwrap_err();
        keyed.assert_async().await;
        error
    }

    fn info_with(token: &str, id: &str, serial: &str, ip: &str) -> String {
        device_json(token, id, serial, ip)
    }

    #[tokio::test]
    async fn refuses_wrong_token_serial_or_address() {
        let ok_serial = "TNYM000000000000001";
        for body in [
            info_with("OTHER", DEVICE_ID, ok_serial, "192.168.50.2"),
            info_with(DISCOVERY_TOKEN, "", ok_serial, "192.168.50.2"),
            info_with(DISCOVERY_TOKEN, DEVICE_ID, "ABC123", "192.168.50.2"),
            info_with(DISCOVERY_TOKEN, DEVICE_ID, ok_serial, "192.168.50.99"),
            "not json".to_string(),
        ] {
            refused_without_sending_key(body, Some(DEVICE_ID)).await;
        }
    }

    #[tokio::test]
    async fn refuses_an_unconfirmed_or_different_device() {
        let body = info_with(
            DISCOVERY_TOKEN,
            DEVICE_ID,
            "TNYM000000000000001",
            "192.168.50.2",
        );
        let unconfirmed = refused_without_sending_key(body.clone(), None).await;
        assert!(unconfirmed.contains("Confirm"), "{unconfirmed}");
        let changed = refused_without_sending_key(body, Some("some-other-device")).await;
        assert!(changed.contains("different"), "{changed}");
    }

    #[tokio::test]
    async fn refuses_a_proxy_that_is_not_a_tiiny() {
        // An OpenAI-compatible proxy has no description document.
        let mut server = mockito::Server::new_async().await;
        let _models = server
            .mock("GET", "/v1/models")
            .with_body(r#"{"data":[{"id":"gpt-4o"}]}"#)
            .create_async()
            .await;

        assert!(run(&server, Some(DEVICE_ID)).await.is_err());
    }

    #[tokio::test]
    async fn refuses_when_anonymous_requests_are_answered_differently() {
        let mut server = mockito::Server::new_async().await;
        let _info = server
            .mock("GET", "/device.json")
            .with_body(info_with(
                DISCOVERY_TOKEN,
                DEVICE_ID,
                "TNYM000000000000001",
                "192.168.50.2",
            ))
            .create_async()
            .await;
        let _anon = server
            .mock("GET", "/v1/models")
            .with_status(401)
            .with_body(r#"{"error":{"message":"No api key passed in."}}"#)
            .create_async()
            .await;

        assert!(run(&server, Some(DEVICE_ID)).await.is_err());
    }

    #[tokio::test]
    async fn reports_a_rejected_key_clearly() {
        let mut server = mockito::Server::new_async().await;
        let mut mocks = genuine(&mut server).await;
        mocks.pop().unwrap().remove_async().await;
        let _npu = server
            .mock("GET", "/api/v1/models/npu/status")
            .with_status(403)
            .create_async()
            .await;

        let error = run(&server, Some(DEVICE_ID)).await.unwrap_err();

        assert!(error.contains("API key"), "{error}");
    }

    #[tokio::test]
    async fn refuses_an_oversized_status_reply() {
        let mut server = mockito::Server::new_async().await;
        let mut mocks = genuine(&mut server).await;
        mocks.pop().unwrap().remove_async().await;
        let huge = format!(
            r#"{{"npu_total":100,"npu_used":1,"models":[],"pad":"{}"}}"#,
            "x".repeat(MAX_REPLY_BYTES)
        );
        let _npu = server
            .mock("GET", "/api/v1/models/npu/status")
            .with_body(huge)
            .create_async()
            .await;

        let error = run(&server, Some(DEVICE_ID)).await.unwrap_err();

        assert!(error.contains("too large"), "{error}");
    }

    #[tokio::test]
    async fn does_not_follow_redirects() {
        let mut server = mockito::Server::new_async().await;
        let _info = server
            .mock("GET", "/device.json")
            .with_status(302)
            .with_header("location", "/elsewhere")
            .create_async()
            .await;
        let elsewhere = server
            .mock("GET", "/elsewhere")
            .expect(0)
            .create_async()
            .await;

        assert!(run(&server, Some(DEVICE_ID)).await.is_err());
        elsewhere.assert_async().await;
    }
}
