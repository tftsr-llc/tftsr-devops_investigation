use super::auth::Auth;
use super::files::FileStore;
use super::server::{routes, Ctx};
use serde_json::json;
use std::sync::Arc;
use tauri::{Emitter, Manager};

const PASSWORD: &str = "correct horse battery";

#[tauri::command]
fn echo(text: String) -> String {
    text
}

#[tauri::command]
fn refuse() -> Result<(), String> {
    Err("nope".into())
}

fn ctx(dir: &std::path::Path) -> Arc<Ctx> {
    ctx_with(dir, Some(Auth::new(PASSWORD).unwrap()))
}

fn ctx_with(dir: &std::path::Path, auth: Option<Auth>) -> Arc<Ctx> {
    let app = tauri::test::mock_builder()
        .invoke_handler(tauri::generate_handler![echo, refuse])
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    std::fs::write(dir.join("index.html"), "<html>trcaa</html>").unwrap();
    Arc::new(Ctx::new(
        window,
        auth,
        FileStore::new(dir.join("web-files")).unwrap(),
        dir.to_path_buf(),
        false,
    ))
}

async fn login(ctx: &Arc<Ctx>) -> String {
    let res = warp::test::request()
        .method("POST")
        .path("/api/login")
        .json(&json!({ "password": PASSWORD }))
        .reply(&routes(ctx.clone()))
        .await;
    assert_eq!(res.status(), 200);
    // Cookies are shared by every app on the same address, whatever the port.
    assert!(res.headers().get("set-cookie").is_none());
    let body: serde_json::Value = serde_json::from_slice(res.body()).unwrap();
    body["token"].as_str().unwrap().to_string()
}

fn invoke(cmd: &str, token: Option<&str>, args: serde_json::Value) -> warp::test::RequestBuilder {
    let request = warp::test::request()
        .method("POST")
        .path(&format!("/api/invoke/{cmd}"))
        .header("host", "tiiny:8080")
        .json(&args);
    match token {
        Some(t) => request.header("authorization", format!("Bearer {t}")),
        None => request,
    }
}

#[test]
fn refuses_to_start_without_a_usable_password() {
    assert!(Auth::new("").is_err());
    assert!(Auth::new("short").is_err());
}

#[test]
fn wrong_passwords_lock_out_only_the_address_that_sent_them() {
    let auth = Auth::new(PASSWORD).unwrap();
    let (attacker, owner) = ("10.0.0.9".parse().ok(), "10.0.0.2".parse().ok());
    for _ in 0..10 {
        assert!(auth.login(attacker, "wrong").is_err());
    }
    assert!(
        auth.login(attacker, PASSWORD).is_err(),
        "locked out after 10 failures"
    );
    assert!(
        auth.login(owner, PASSWORD).is_ok(),
        "others can still sign in"
    );
}

#[test]
fn a_flood_of_addresses_does_not_shut_out_the_owner() {
    let auth = Auth::new(PASSWORD).unwrap();
    for n in 0..1100u32 {
        let address = std::net::Ipv4Addr::from(0x0a00_0100 + n);
        assert!(auth.login(Some(address.into()), "wrong").is_err());
    }
    assert!(auth.login("10.0.0.2".parse().ok(), PASSWORD).is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn refuses_before_reading_a_body() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = ctx(dir.path());
    for path in ["/api/upload", "/api/invoke/echo", "/api/save-path"] {
        // Far over every size limit: only an auth check that runs first answers 401.
        let res = warp::test::request()
            .method("POST")
            .path(path)
            .header("content-length", "999999999999")
            .reply(&routes(ctx.clone()))
            .await;
        assert_eq!(res.status(), 401, "{path}");
        assert_eq!(res.headers()["cache-control"], "no-store");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn sign_in_needs_json_from_this_origin() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = ctx(dir.path());
    let body = json!({ "password": PASSWORD }).to_string();
    let request = || {
        warp::test::request()
            .method("POST")
            .path("/api/login")
            .header("host", "tiiny:8080")
            .body(body.clone())
    };
    let res = request().reply(&routes(ctx.clone())).await;
    assert_ne!(res.status(), 200, "no content type");
    let res = request()
        .header("content-type", "application/json")
        .header("origin", "http://evil.example")
        .reply(&routes(ctx.clone()))
        .await;
    assert_eq!(res.status(), 403);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_event_socket_needs_the_token() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = ctx(dir.path());
    let token = login(&ctx).await;
    let connect = |protocols: String| {
        let ctx = ctx.clone();
        async move {
            warp::test::ws()
                .path("/api/events")
                .header("sec-websocket-protocol", protocols)
                .handshake(routes(ctx))
                .await
                .is_ok()
        }
    };
    assert!(!connect("trcaa, forged".into()).await);
    assert!(connect(format!("trcaa, {token}")).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn output_from_before_the_page_listens_is_not_lost() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = ctx(dir.path());
    let token = login(&ctx).await;
    ctx.hold_session_events("start_local_terminal_session", &json!("abc"));
    let app = ctx.window.app_handle().clone();
    app.emit("terminal-output-abc", "prompt$ ").unwrap();

    let mut socket = warp::test::ws()
        .path("/api/events")
        .header("sec-websocket-protocol", format!("trcaa, {token}"))
        .handshake(routes(ctx.clone()))
        .await
        .unwrap();
    socket
        .send_text(r#"{"listen":"terminal-output-abc"}"#)
        .await;
    let first = socket.recv().await.unwrap();
    assert!(first.to_str().unwrap().contains("prompt$ "));

    // Later output keeps flowing, once each and in order.
    app.emit("terminal-output-abc", "next").unwrap();
    let second = socket.recv().await.unwrap();
    assert!(second.to_str().unwrap().contains("next"));
}

#[tokio::test(flavor = "multi_thread")]
async fn runs_a_command_only_when_signed_in() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = ctx(dir.path());
    let args = json!({ "text": "hi" });

    let res = invoke("echo", None, args.clone())
        .reply(&routes(ctx.clone()))
        .await;
    assert_eq!(res.status(), 401);
    let res = invoke("echo", Some("forged"), args.clone())
        .reply(&routes(ctx.clone()))
        .await;
    assert_eq!(res.status(), 401);

    let token = login(&ctx).await;
    let res = invoke("echo", Some(&token), args)
        .reply(&routes(ctx.clone()))
        .await;
    assert_eq!(res.status(), 200);
    assert_eq!(res.body().as_ref(), br#""hi""#);
}

#[tokio::test(flavor = "multi_thread")]
async fn returns_command_errors_and_blocks_cross_origin_and_plugin_calls() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = ctx(dir.path());
    let token = login(&ctx).await;

    let res = invoke("refuse", Some(&token), json!({}))
        .reply(&routes(ctx.clone()))
        .await;
    assert_eq!(res.status(), 422);
    assert_eq!(res.body().as_ref(), br#""nope""#);

    let res = invoke("echo", Some(&token), json!({ "text": "x" }))
        .header("origin", "http://evil.example")
        .reply(&routes(ctx.clone()))
        .await;
    assert_eq!(res.status(), 403);

    let res = invoke("plugin:shell%7Cexecute", Some(&token), json!({}))
        .reply(&routes(ctx.clone()))
        .await;
    assert_eq!(res.status(), 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn serves_the_ui_with_security_headers() {
    let dir = tempfile::tempdir().unwrap();
    let res = warp::test::request()
        .path("/settings/tiiny")
        .reply(&routes(ctx(dir.path())))
        .await;
    assert_eq!(res.status(), 200);
    assert_eq!(res.body().as_ref(), b"<html>trcaa</html>");
    let csp = res.headers()["content-security-policy"].to_str().unwrap();
    assert!(csp.contains("frame-ancestors 'none'"));
    // After an upgrade the browser must not reuse the old page.
    assert_eq!(res.headers()["cache-control"], "no-cache");
}

#[test]
fn file_store_keeps_names_and_paths_inside_its_folder() {
    let dir = tempfile::tempdir().unwrap();
    let store = FileStore::new(dir.path().join("web-files")).unwrap();
    let path = store.new_path("../../etc/passwd").unwrap();
    assert!(path.starts_with(dir.path().join("web-files").canonicalize().unwrap()));
    assert_eq!(path.file_name().unwrap(), "passwd");
    std::fs::write(&path, "x").unwrap();
    assert!(store.resolve(path.to_str().unwrap()).is_ok());
    assert!(store.resolve("/etc/hosts").is_err());
    let escape = format!("{}/../../web-files-escape", path.display());
    assert!(store.resolve(&escape).is_err());
    assert!(store.new_path("..").is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_password_no_sign_in_is_needed() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = ctx_with(dir.path(), None);
    let res = warp::test::request()
        .path("/api/config")
        .reply(&routes(ctx.clone()))
        .await;
    assert_eq!(res.status(), 200);
    let res = invoke("echo", None, json!({ "text": "hi" }))
        .reply(&routes(ctx.clone()))
        .await;
    assert_eq!(res.status(), 200);
    let socket = warp::test::ws()
        .path("/api/events")
        .header("sec-websocket-protocol", "trcaa")
        .handshake(routes(ctx.clone()))
        .await;
    assert!(socket.is_ok());

    // Other websites still cannot drive it.
    let res = invoke("echo", None, json!({ "text": "x" }))
        .header("host", "172.0.1.63:8090")
        .header("origin", "http://evil.example")
        .reply(&routes(ctx.clone()))
        .await;
    assert_eq!(res.status(), 403);
}

#[tokio::test(flavor = "multi_thread")]
async fn answers_only_to_local_names() {
    // A public name can be re-pointed at this server, which would make another
    // website's requests look same-origin.
    let dir = tempfile::tempdir().unwrap();
    let ctx = ctx_with(dir.path(), None);
    for (host, status) in [
        ("172.0.1.63:8090", 200),
        ("[fe80::1]:8090", 200),
        ("localhost:8080", 200),
        ("tiiny.local", 200),
        ("trcaa.agent.tiiny", 200),
        ("trcaa.agent.tiiny.local", 200),
        ("tiinyhost:8090", 200),
        ("evil.example:8090", 403),
        ("172.0.1.63.evil.example", 403),
    ] {
        let res = warp::test::request()
            .path("/api/config")
            .header("host", host)
            .header("origin", format!("http://{host}"))
            .reply(&routes(ctx.clone()))
            .await;
        assert_eq!(res.status(), status, "{host}");
    }
}
