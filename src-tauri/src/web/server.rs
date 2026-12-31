//! HTTP and WebSocket front for the app's Tauri commands.

use super::{auth::Auth, files::FileStore};
use futures::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::convert::Infallible;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::{Listener, Manager};
use warp::http::{header, Response, StatusCode};
use warp::hyper::Body;
use warp::ws::{Message, WebSocket};
use warp::Filter;

const MAX_INVOKE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_UPLOAD_BYTES: u64 = 100 * 1024 * 1024;
const MAX_LISTENERS: usize = 64;
const CSP: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; \
    style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; \
    worker-src 'self' blob:; connect-src 'self'; object-src 'none'; base-uri 'none'; \
    frame-ancestors 'none'";

/// Commands that open a desktop window or replace the installed app.
const DESKTOP_ONLY: &[&str] = &[
    "authenticate_with_webview",
    "extract_cookies_from_webview",
    "initiate_mcp_oauth",
    "install_app_updates",
];

/// Commands that return a new terminal session, whose shell prints at once.
const SESSION_COMMANDS: &[&str] = &["start_local_terminal_session", "start_pty_exec_session"];
const MAX_HELD_EVENTS: usize = 48;
const MAX_HELD_MESSAGES: usize = 512;

/// Where an event goes: kept until the page listens for it, then forwarded.
enum Relay {
    Waiting(Vec<String>),
    Live(tokio::sync::mpsc::Sender<String>),
}

struct Held {
    name: String,
    relay: Arc<Mutex<Relay>>,
    id: tauri::EventId,
}

pub struct Ctx {
    held: Mutex<VecDeque<Held>>,
    pub(crate) window: tauri::WebviewWindow<crate::AppRuntime>,
    /// `None` when no password is set: anyone who can reach the server may use it.
    auth: Option<Auth>,
    files: FileStore,
    dist: PathBuf,
    /// A model gateway was provided by the host, so the UI should preselect it.
    gateway: bool,
}

impl Ctx {
    pub fn new(
        window: tauri::WebviewWindow<crate::AppRuntime>,
        auth: Option<Auth>,
        files: FileStore,
        dist: PathBuf,
        gateway: bool,
    ) -> Self {
        Self {
            held: Mutex::default(),
            window,
            auth,
            files,
            dist,
            gateway,
        }
    }
}

impl Ctx {
    fn record_evidence_download(&self, id: &str) -> Result<(), String> {
        use tauri::Manager;
        let state = self.window.state::<crate::state::AppState>();
        let conn = state.db.lock().map_err(|e| e.to_string())?;
        crate::collect::store::record_download(&conn, id)
    }

    /// Run until the server stops: unfetched evidence copies do not linger.
    pub(crate) async fn expire_evidence_copies(self: std::sync::Arc<Self>) {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(60));
        loop {
            tick.tick().await;
            self.files.sweep(std::time::Duration::from_secs(600));
        }
    }
}

type Reply = Response<Body>;

fn reply(status: StatusCode, body: &Value) -> Reply {
    let mut response = Response::new(Body::from(body.to_string()));
    *response.status_mut() = status;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/json"),
    );
    response
}

fn fail(status: StatusCode, message: &str) -> Reply {
    reply(status, &json!(message))
}

/// Browsers send `Origin` on cross-site requests; it must name this server.
fn same_origin(origin: Option<&str>, host: Option<&str>) -> bool {
    match origin {
        None => true,
        Some(origin) => origin
            .split_once("://")
            .is_some_and(|(_, authority)| Some(authority) == host),
    }
}

/// Why a request was turned away before its body was read.
#[derive(Debug)]
enum Denied {
    CrossOrigin,
    SignedOut,
}
impl warp::reject::Reject for Denied {}

/// Whether a request's Host is a name only this network can give the server. A
/// public name can be re-pointed here, making another site look same-origin.
fn local_host(host: &str) -> bool {
    let name = match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or_default(),
        None => host.split(':').next().unwrap_or_default(),
    }
    .to_ascii_lowercase();
    name.parse::<std::net::IpAddr>().is_ok()
        || (!name.is_empty() && !name.contains('.'))
        || name.ends_with(".local")
        // TiinyOS serves agents as <name>.agent.tiiny.
        || name.ends_with(".tiiny")
        || name.ends_with(".localhost")
        || std::env::var("TRCAA_WEB_ALLOWED_HOSTS").is_ok_and(|extra| {
            extra
                .split(',')
                .any(|allowed| allowed.trim().eq_ignore_ascii_case(&name))
        })
}

/// Refuses other websites: a foreign Origin, or a Host that is not local.
fn same_origin_only() -> impl Filter<Extract = (), Error = warp::Rejection> + Clone {
    warp::header::optional::<String>("origin")
        .and(warp::header::optional::<String>("host"))
        .and_then(|origin: Option<String>, host: Option<String>| async move {
            // Browsers always send Host; its absence means a non-browser client.
            if same_origin(origin.as_deref(), host.as_deref())
                && host.as_deref().is_none_or(local_host)
            {
                Ok(())
            } else {
                Err(warp::reject::custom(Denied::CrossOrigin))
            }
        })
        .untuple_one()
}

/// The token of a signed-in request. Rejecting here, ahead of the body filters,
/// means an anonymous client cannot make the server buffer anything.
fn session(ctx: Arc<Ctx>) -> impl Filter<Extract = (String,), Error = warp::Rejection> + Clone {
    same_origin_only()
        .and(warp::header::optional::<String>("authorization"))
        .and_then(move |header: Option<String>| {
            let token = match &ctx.auth {
                None => Some(String::new()),
                Some(auth) => header
                    .as_deref()
                    .and_then(|h| h.strip_prefix("Bearer "))
                    .filter(|t| auth.is_valid(t))
                    .map(str::to_string),
            };
            async move { token.ok_or_else(|| warp::reject::custom(Denied::SignedOut)) }
        })
}

async fn refused(rejection: warp::Rejection) -> Result<Reply, Infallible> {
    Ok(match rejection.find::<Denied>() {
        Some(Denied::CrossOrigin) => fail(StatusCode::FORBIDDEN, "Cross-origin request refused"),
        Some(Denied::SignedOut) => fail(StatusCode::UNAUTHORIZED, "Sign in first"),
        None if rejection.is_not_found() => fail(StatusCode::NOT_FOUND, "Unknown route"),
        None => fail(StatusCode::BAD_REQUEST, "Bad request"),
    })
}

fn invoke(ctx: &Ctx, command: &str, args: Value) -> Result<Value, Value> {
    let request = tauri::webview::InvokeRequest {
        cmd: command.into(),
        callback: tauri::ipc::CallbackFn(0),
        error: tauri::ipc::CallbackFn(1),
        url: "tauri://localhost".parse().map_err(|_| json!("bad url"))?,
        body: tauri::ipc::InvokeBody::Json(args),
        headers: Default::default(),
        invoke_key: tauri::test::INVOKE_KEY.to_string(),
    };
    match tauri::test::get_ipc_response(&ctx.window, request)? {
        tauri::ipc::InvokeResponseBody::Json(text) => {
            serde_json::from_str(&text).map_err(|e| json!(e.to_string()))
        }
        tauri::ipc::InvokeResponseBody::Raw(bytes) => Ok(json!(bytes)),
    }
}

fn event_message(name: &str, event: tauri::Event) -> String {
    let payload: Value = serde_json::from_str(event.payload()).unwrap_or(Value::Null);
    json!({ "event": name, "payload": payload }).to_string()
}

impl Ctx {
    /// The page learns a session's ID only from the command's reply, so its
    /// events are collected from here until the page asks for them.
    pub(crate) fn hold_session_events(&self, command: &str, reply: &Value) {
        let Some(session) = reply.as_str() else {
            return;
        };
        if !SESSION_COMMANDS.contains(&command) {
            return;
        }
        let Ok(mut held) = self.held.lock() else {
            return;
        };
        for kind in ["output", "error", "closed"] {
            let name = format!("terminal-{kind}-{session}");
            let relay = Arc::new(Mutex::new(Relay::Waiting(Vec::new())));
            let (sink, event_name) = (relay.clone(), name.clone());
            let id = self.window.app_handle().listen_any(&name, move |event| {
                let message = event_message(&event_name, event);
                let Ok(mut relay) = sink.lock() else { return };
                match &mut *relay {
                    Relay::Waiting(kept) if kept.len() < MAX_HELD_MESSAGES => kept.push(message),
                    Relay::Waiting(_) => {}
                    Relay::Live(sender) => {
                        let _ = sender.try_send(message);
                    }
                }
            });
            held.push_back(Held { name, relay, id });
        }
        while held.len() > MAX_HELD_EVENTS {
            if let Some(old) = held.pop_front() {
                self.window.app_handle().unlisten(old.id);
            }
        }
    }

    /// Hand a held event to `sender`: what was kept first, then what follows.
    fn claim(
        &self,
        name: &str,
        sender: &tokio::sync::mpsc::Sender<String>,
    ) -> Option<tauri::EventId> {
        let mut held = self.held.lock().ok()?;
        let index = held.iter().position(|h| h.name == name)?;
        let found = held.remove(index)?;
        let mut relay = found.relay.lock().ok()?;
        if let Relay::Waiting(kept) = &mut *relay {
            for message in kept.drain(..) {
                let _ = sender.try_send(message);
            }
        }
        *relay = Relay::Live(sender.clone());
        Some(found.id)
    }
}

async fn run_command(ctx: Arc<Ctx>, command: String, args: Value) -> Reply {
    // Plugin commands (`plugin:x|y`) are never reachable over HTTP.
    let plain = !command.is_empty()
        && command
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if !plain {
        return fail(StatusCode::NOT_FOUND, "Unknown command");
    }
    if DESKTOP_ONLY.contains(&command.as_str()) {
        return fail(
            StatusCode::UNPROCESSABLE_ENTITY,
            "This feature needs the TRCAA desktop app",
        );
    }
    // `get_ipc_response` blocks until the command replies.
    let run = move || {
        let outcome = invoke(&ctx, &command, args);
        if let Ok(value) = &outcome {
            ctx.hold_session_events(&command, value);
        }
        outcome
    };
    match tokio::task::spawn_blocking(run).await {
        Ok(Ok(value)) => reply(StatusCode::OK, &value),
        Ok(Err(error)) => reply(StatusCode::UNPROCESSABLE_ENTITY, &error),
        Err(_) => fail(StatusCode::INTERNAL_SERVER_ERROR, "The command failed"),
    }
}

fn valid_event(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-/:_".contains(c))
}

/// Forwards backend events the page asked for, until the socket closes.
async fn events(ctx: Arc<Ctx>, socket: WebSocket) {
    let (mut sink, mut stream) = socket.split();
    // Bounded: a slow client loses output rather than growing the server.
    let (sender, mut receiver) = tokio::sync::mpsc::channel::<String>(1024);
    let app = ctx.window.app_handle().clone();
    let mut listening: HashMap<String, tauri::EventId> = HashMap::new();
    loop {
        tokio::select! {
            Some(text) = receiver.recv() => {
                if sink.send(Message::text(text)).await.is_err() {
                    break;
                }
            }
            incoming = stream.next() => {
                let Some(Ok(message)) = incoming else { break };
                let Ok(text) = message.to_str() else { continue };
                let Ok(request) = serde_json::from_str::<Value>(text) else { continue };
                if let Some(name) = request["listen"].as_str() {
                    if valid_event(name)
                        && listening.len() < MAX_LISTENERS
                        && !listening.contains_key(name)
                    {
                        let id = ctx.claim(name, &sender).unwrap_or_else(|| {
                            let sender = sender.clone();
                            let event_name = name.to_string();
                            app.listen_any(name, move |event| {
                                let _ = sender.try_send(event_message(&event_name, event));
                            })
                        });
                        listening.insert(name.to_string(), id);
                    }
                } else if let Some(name) = request["unlisten"].as_str() {
                    if let Some(id) = listening.remove(name) {
                        app.unlisten(id);
                    }
                }
            }
        }
    }
    for id in listening.into_values() {
        app.unlisten(id);
    }
}

fn with_security_headers(mut response: Reply) -> Reply {
    let headers = response.headers_mut();
    for (name, value) in [
        ("content-security-policy", CSP),
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "no-referrer"),
    ] {
        headers.insert(name, header::HeaderValue::from_static(value));
    }
    response
}

pub fn routes(
    ctx: Arc<Ctx>,
) -> impl Filter<Extract = (impl warp::Reply,), Error = Infallible> + Clone {
    let with_ctx = {
        let ctx = ctx.clone();
        warp::any().map(move || ctx.clone())
    };

    let login = warp::path!("api" / "login")
        .and(warp::post())
        .and(same_origin_only())
        // A cross-site page cannot send this type without a preflight.
        .and(warp::header::exact_ignore_case(
            "content-type",
            "application/json",
        ))
        .and(warp::body::content_length_limit(4096))
        .and(warp::body::json())
        .and(warp::addr::remote())
        .and(with_ctx.clone())
        .map(|body: Value, remote: Option<SocketAddr>, ctx: Arc<Ctx>| {
            let password = body["password"].as_str().unwrap_or_default();
            let Some(auth) = &ctx.auth else {
                return fail(StatusCode::NOT_FOUND, "No password is set");
            };
            match auth.login(remote.map(|a| a.ip()), password) {
                Ok(token) => reply(StatusCode::OK, &json!({ "token": token })),
                Err(message) => fail(StatusCode::UNAUTHORIZED, &message),
            }
        });

    let config = warp::path!("api" / "config")
        .and(warp::get())
        .and(session(ctx.clone()))
        .and(with_ctx.clone())
        .map(|_: String, ctx: Arc<Ctx>| {
            reply(StatusCode::OK, &json!({ "tiinyGateway": ctx.gateway }))
        });

    let logout = warp::path!("api" / "logout")
        .and(warp::post())
        .and(session(ctx.clone()))
        .and(with_ctx.clone())
        .map(|token: String, ctx: Arc<Ctx>| {
            if let Some(auth) = &ctx.auth {
                auth.logout(&token);
            }
            reply(StatusCode::OK, &json!(true))
        });

    let command = warp::path!("api" / "invoke" / String)
        .and(warp::post())
        .and(session(ctx.clone()))
        .and(warp::body::content_length_limit(MAX_INVOKE_BYTES))
        .and(warp::body::json())
        .and(with_ctx.clone())
        .then(
            |command: String, _: String, args: Value, ctx: Arc<Ctx>| async move {
                run_command(ctx, command, args).await
            },
        );

    let upload = warp::path!("api" / "upload")
        .and(warp::post())
        .and(session(ctx.clone()))
        .and(warp::query::<HashMap<String, String>>())
        .and(warp::body::content_length_limit(MAX_UPLOAD_BYTES))
        .and(warp::body::bytes())
        .and(with_ctx.clone())
        .then(
            |_: String,
             query: HashMap<String, String>,
             bytes: warp::hyper::body::Bytes,
             ctx: Arc<Ctx>| async move {
                let name = query.get("name").map_or("upload", String::as_str);
                let path = match ctx.files.new_path(name) {
                    Ok(path) => path,
                    Err(message) => return fail(StatusCode::BAD_REQUEST, &message),
                };
                match tokio::fs::write(&path, &bytes).await {
                    Ok(()) => reply(StatusCode::OK, &json!(path)),
                    Err(_) => fail(StatusCode::INTERNAL_SERVER_ERROR, "Upload failed"),
                }
            },
        );

    // A path for a command to write to, fetched afterwards with `download`.
    let save_path = warp::path!("api" / "save-path")
        .and(warp::post())
        .and(session(ctx.clone()))
        .and(warp::body::content_length_limit(4096))
        .and(warp::body::json())
        .and(with_ctx.clone())
        .map(|_: String, body: Value, ctx: Arc<Ctx>| {
            match ctx
                .files
                .new_path(body["name"].as_str().unwrap_or("download"))
            {
                Ok(path) => reply(StatusCode::OK, &json!(path)),
                Err(message) => fail(StatusCode::BAD_REQUEST, &message),
            }
        });

    let download = warp::path!("api" / "download")
        .and(warp::get())
        .and(session(ctx.clone()))
        .and(warp::query::<HashMap<String, String>>())
        .and(with_ctx.clone())
        .then(
            |_: String, query: HashMap<String, String>, ctx: Arc<Ctx>| async move {
                let Ok(path) = ctx
                    .files
                    .resolve(query.get("path").map_or("", String::as_str))
                else {
                    return fail(StatusCode::NOT_FOUND, "No such file");
                };
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
                let disposition =
                    format!("attachment; filename*=UTF-8''{}", urlencoding::encode(name));
                match tokio::fs::read(&path).await {
                    Ok(bytes) => {
                        if let Some(id) = super::files::evidence_id(&path) {
                            if let Err(e) = ctx.record_evidence_download(&id) {
                                return fail(StatusCode::INTERNAL_SERVER_ERROR, &e);
                            }
                        }
                        ctx.files.served(&path);
                        let mut response = Response::new(Body::from(bytes));
                        if let Ok(value) = header::HeaderValue::from_str(&disposition) {
                            response
                                .headers_mut()
                                .insert(header::CONTENT_DISPOSITION, value);
                        }
                        response
                    }
                    Err(_) => fail(StatusCode::NOT_FOUND, "No such file"),
                }
            },
        );

    // Browsers cannot set headers on a WebSocket, so the token travels as a
    // second subprotocol: `trcaa, <token>`.
    let socket = warp::path!("api" / "events")
        .and(same_origin_only())
        .and(warp::header::<String>("sec-websocket-protocol"))
        .and(warp::ws())
        .and(with_ctx)
        .and_then(
            |protocols: String, ws: warp::ws::Ws, ctx: Arc<Ctx>| async move {
                let token = protocols.split(',').map(str::trim).nth(1);
                let allowed = ctx
                    .auth
                    .as_ref()
                    .is_none_or(|auth| token.is_some_and(|t| auth.is_valid(t)));
                if !allowed {
                    return Err(warp::reject::custom(Denied::SignedOut));
                }
                let upgrade = ws
                    .max_message_size(4096)
                    .on_upgrade(move |socket| events(ctx, socket));
                Ok(warp::reply::with_header(
                    upgrade,
                    "sec-websocket-protocol",
                    "trcaa",
                ))
            },
        )
        .map(warp::Reply::into_response);

    let api = login
        .or(logout)
        .unify()
        .or(config)
        .unify()
        .or(command)
        .unify()
        .or(upload)
        .unify()
        .or(save_path)
        .unify()
        .or(download)
        .unify()
        .or(socket)
        .unify();

    let not_api = warp::path::full().and_then(|path: warp::path::FullPath| async move {
        if path.as_str().starts_with("/api/") {
            Err(warp::reject::not_found())
        } else {
            Ok(())
        }
    });
    let assets = warp::get().and(warp::fs::dir(ctx.dist.clone()));
    let index = warp::get().and(warp::fs::file(ctx.dist.join("index.html")));
    let ui = not_api
        .untuple_one()
        .and(assets.or(index))
        .map(warp::Reply::into_response);

    let all = api.or(ui).unify().recover(refused).unify();
    warp::path::full()
        .and(all)
        .map(|path: warp::path::FullPath, mut response: Reply| {
            // Command results and downloads must not sit in the browser cache,
            // and the UI is revalidated so an upgrade is picked up at once.
            let cache = if path.as_str().starts_with("/api/") {
                "no-store"
            } else {
                "no-cache"
            };
            response.headers_mut().insert(
                header::CACHE_CONTROL,
                header::HeaderValue::from_static(cache),
            );
            with_security_headers(response)
        })
}
