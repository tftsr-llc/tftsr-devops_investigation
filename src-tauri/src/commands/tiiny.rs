//! Commands behind Settings > Tiiny.
//!
//! These are free. Every command that takes a configuration verifies that the
//! address is the confirmed Tiiny before the API key is sent.

use crate::ai::tiiny::Gateway;
use tauri::State;

use crate::audit::log::write_audit_event;
use crate::state::{AppState, ProviderConfig};
use crate::tiiny::client::{checked_target, Session, TiinyStatus};
use crate::tiiny::discovery::{self, DiscoveredDevice};
use crate::tiiny::{net, verify};

#[tauri::command]
pub async fn discover_tiiny() -> Result<Vec<DiscoveredDevice>, String> {
    discovery::discover(&net::local_interfaces()?).await
}

/// Ask who is at a typed address, without sending a key, so the user can
/// confirm the device.
#[tauri::command]
pub async fn identify_tiiny(address: String) -> Result<DiscoveredDevice, String> {
    let ifaces = net::local_interfaces()?;
    let (ip, endpoints) = checked_target(&address, &ifaces)?;
    let http = verify::http_client(std::time::Duration::from_secs(5))?;
    let info = verify::fetch_device_info(&http, &endpoints.info_url, ip).await?;
    verify::check_unauthenticated(&http, &endpoints.api_base).await?;
    let usb = net::usb_peers(&ifaces).contains(&ip);
    Ok(DiscoveredDevice {
        address: ip.to_string(),
        device_id: info.device_id,
        device_name: info.device_name,
        serial_number: info.serial_number,
        link: if usb { "usb" } else { "network" }.to_string(),
    })
}

async fn session(config: &ProviderConfig) -> Result<Session, String> {
    // On a Tiiny the web edition manages the device it runs on.
    if let Some(gateway) = Gateway::current() {
        return gateway.session().await;
    }
    let (ip, endpoints) = checked_target(&config.api_url, &net::local_interfaces()?)?;
    Session::open(endpoints, ip, config.device_id.as_deref(), &config.api_key).await
}

#[tauri::command]
pub async fn get_tiiny_status(provider_config: ProviderConfig) -> Result<TiinyStatus, String> {
    session(&provider_config).await?.status().await
}

fn audit(
    state: &State<'_, AppState>,
    action: &str,
    session: &Session,
    model_id: &str,
    outcome: &Result<(), String>,
) {
    let details = serde_json::json!({
        "device_id": session.device.device_id,
        "model": model_id,
        "error": outcome.as_ref().err(),
    });
    let written = state.db.lock().map_err(|e| e.to_string()).and_then(|db| {
        write_audit_event(&db, action, "tiiny_model", model_id, &details.to_string())
            .map_err(|e| e.to_string())
    });
    if let Err(e) = written {
        tracing::warn!("Failed to audit {action}: {e}");
    }
}

#[tauri::command]
pub async fn load_tiiny_model(
    provider_config: ProviderConfig,
    model_id: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let session = session(&provider_config).await?;
    let outcome = session.load(&model_id).await;
    audit(&state, "tiiny_model_load", &session, &model_id, &outcome);
    outcome
}

#[tauri::command]
pub async fn unload_tiiny_model(
    provider_config: ProviderConfig,
    model_id: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let session = session(&provider_config).await?;
    let outcome = session.unload(&model_id).await;
    audit(&state, "tiiny_model_unload", &session, &model_id, &outcome);
    outcome
}
