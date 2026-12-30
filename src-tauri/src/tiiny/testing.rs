//! A fake Tiiny for tests. Response bodies follow those recorded from a real
//! device, with the identifiers replaced.

use mockito::{Matcher, Mock, ServerGuard};
use std::net::Ipv4Addr;

use super::verify::Endpoints;

pub const DEVICE_ID: &str = "0123456789abcdef0123456789abcdef";
pub const DEVICE_IP: Ipv4Addr = Ipv4Addr::new(192, 168, 50, 2);
pub const KEY: &str = "sk-test-not-a-real-key";

pub fn device_json(token: &str, device_id: &str, serial: &str, ip: &str) -> String {
    serde_json::json!({
        "schema_version": "1",
        "device_name": "Test Tiiny",
        "device_id": device_id,
        "serial_number": serial,
        "discovery_token": token,
        "ipv4_addresses": [{"interface": "usb0", "address": ip}],
    })
    .to_string()
}

pub const UNAUTHORIZED: &str =
    r#"{"error":"unauthorized","reason":"missing_token","message":"Missing token"}"#;

pub const NPU_STATUS: &str = r#"{"npu_total":100,"npu_used":27,"npu_available":73,
    "models":[{"model_id":"openai/gpt-oss-20b","npu_usage":27,"status":"running","instance_id":"r1"}]}"#;

pub fn endpoints(server: &ServerGuard) -> Endpoints {
    Endpoints {
        info_url: format!("{}/device.json", server.url()),
        api_base: server.url(),
    }
}

/// Mount everything a genuine device answers during verification.
pub async fn genuine(server: &mut ServerGuard) -> Vec<Mock> {
    vec![
        server
            .mock("GET", "/device.json")
            .with_body(device_json(
                "GADGET_DISCOVER_V1",
                DEVICE_ID,
                "TNYM000000000000001",
                "192.168.50.2",
            ))
            .create_async()
            .await,
        server
            .mock("GET", "/v1/models")
            .match_header("authorization", Matcher::Missing)
            .with_status(401)
            .with_body(UNAUTHORIZED)
            .create_async()
            .await,
        server
            .mock("GET", "/api/v1/models/npu/status")
            .match_header("authorization", format!("Bearer {KEY}").as_str())
            .with_body(NPU_STATUS)
            .create_async()
            .await,
    ]
}
