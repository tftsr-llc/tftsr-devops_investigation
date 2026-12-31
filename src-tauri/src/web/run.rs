//! Start the web edition: the app on Tiiny's headless runtime, plus HTTP.

use super::auth::Auth;
use super::files::FileStore;
use super::server::{routes, Ctx};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::Manager;

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

/// The shells this server opens run as the same user, and could otherwise read
/// the API key from the server's original environment in `/proc`.
fn keep_environment_private() {
    #[cfg(target_os = "linux")]
    // SAFETY: PR_SET_DUMPABLE takes no pointers and only changes this process.
    unsafe {
        libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0);
    }
}

pub fn run() -> Result<(), String> {
    keep_environment_private();
    // A Tiiny is a trusted device on its own network, so sign-in is opt-in.
    let auth = env("TRCAA_WEB_PASSWORD")
        .map(|password| Auth::new(&password))
        .transpose()?;
    if auth.is_none() {
        tracing::warn!("No TRCAA_WEB_PASSWORD: anyone who can reach this server can use it");
    }
    let gateway = crate::ai::tiiny::Gateway::configure(env("TIINY_BASE_URL"), env("TIINY_API_KEY"));
    // Shells, kubectl, AI tools and MCP servers inherit the environment, and
    // none of them needs these. No other thread exists yet.
    std::env::remove_var("TRCAA_WEB_PASSWORD");
    std::env::remove_var("TIINY_API_KEY");
    let host: IpAddr = env("TRCAA_WEB_HOST")
        .unwrap_or_else(|| "127.0.0.1".into())
        .parse()
        .map_err(|_| "TRCAA_WEB_HOST is not an IP address".to_string())?;
    let port: u16 = env("TRCAA_WEB_PORT")
        .unwrap_or_else(|| "8080".into())
        .parse()
        .map_err(|_| "TRCAA_WEB_PORT is not a port number".to_string())?;
    let dist = PathBuf::from(env("TRCAA_WEB_DIST").unwrap_or_else(|| "dist-web".into()));
    if !dist.join("index.html").is_file() {
        return Err(format!("No web UI found in {}", dist.display()));
    }

    let app = crate::configure(tauri::test::mock_builder())
        .build(tauri::generate_context!())
        .map_err(|e| e.to_string())?;

    let mut pending = Some((auth, dist));
    app.run(move |handle, event| {
        if !matches!(event, tauri::RunEvent::Ready) {
            return;
        }
        let Some((auth, dist)) = pending.take() else {
            return;
        };
        let Some(window) = handle.get_webview_window("main") else {
            tracing::error!("The application window was not created");
            std::process::exit(1);
        };
        let data_dir = handle
            .state::<crate::state::AppState>()
            .app_data_dir
            .clone();
        let files = match FileStore::new(data_dir.join("web-files")) {
            Ok(files) => files,
            Err(e) => {
                tracing::error!("Cannot create the upload folder: {e}");
                std::process::exit(1);
            }
        };
        let ctx = Arc::new(Ctx::new(window, auth, files, dist, gateway));
        let address = SocketAddr::new(host, port);
        tauri::async_runtime::spawn(ctx.clone().expire_evidence_copies());
        tauri::async_runtime::spawn(async move {
            match warp::serve(routes(ctx)).try_bind_ephemeral(address) {
                Ok((bound, server)) => {
                    tracing::info!("Web edition listening on http://{bound}");
                    server.await;
                }
                Err(e) => {
                    tracing::error!("Cannot listen on {address}: {e}");
                    std::process::exit(1);
                }
            }
        });
    });
    Ok(())
}
