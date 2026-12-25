//! The HTTP API and the web page.

use crate::config::{Config, ConfigPatch};
use crate::recorder::{Event, FileError, Recorder};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;
use tower::ServiceExt;

#[derive(Clone)]
pub struct AppState {
    pub recorder: Arc<Recorder>,
}

pub fn router(recorder: Arc<Recorder>) -> Router {
    let state = AppState { recorder };
    let api = Router::new()
        .route("/status", get(status))
        .route("/start", post(start).get(start))
        .route("/stop", post(stop).get(stop))
        .route("/devices", get(devices))
        .route("/recordings", get(recordings))
        .route(
            "/recordings/{name}",
            get(download_recording).delete(delete_recording),
        )
        .route(
            "/config",
            get(get_config).put(put_config).patch(patch_config),
        )
        .route("/events", get(events))
        .route_layer(middleware::from_fn_with_state(state.clone(), auth));
    Router::new()
        .route("/", get(index))
        .route("/index.html", get(index))
        .route("/app.js", get(app_js))
        .route("/style.css", get(style_css))
        .route("/favicon.svg", get(favicon_svg))
        .route("/favicon.ico", get(favicon_ico))
        .merge(api)
        .with_state(state)
}

async fn index() -> Html<&'static str> {
    Html(include_str!("../web/index.html"))
}
async fn app_js() -> impl IntoResponse {
    (
        [(
            header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )],
        include_str!("../web/app.js"),
    )
}
async fn style_css() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        include_str!("../web/style.css"),
    )
}

async fn favicon_svg() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "image/svg+xml")],
        include_str!("../web/favicon.svg"),
    )
}
async fn favicon_ico() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "image/x-icon")],
        include_bytes!("../web/favicon.ico").as_slice(),
    )
}

fn token_from(headers: &HeaderMap, query: &HashMap<String, String>) -> Option<String> {
    if let Some(v) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    {
        if let Some(t) = v
            .strip_prefix("Bearer ")
            .or_else(|| v.strip_prefix("bearer "))
        {
            return Some(t.trim().to_string());
        }
    }
    query.get("token").cloned()
}

async fn auth(
    State(st): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    req: Request,
    next: Next,
) -> Response {
    let want = st.recorder.config().token;
    if want.is_empty() {
        return next.run(req).await;
    }
    match token_from(req.headers(), &q) {
        Some(t) if constant_eq(t.as_bytes(), want.as_bytes()) => next.run(req).await,
        _ => (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error": "missing or wrong token; send Authorization: Bearer <token> or ?token=<token>"})),
        )
            .into_response(),
    }
}

fn constant_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn err(code: StatusCode, msg: impl Into<String>) -> Response {
    (code, Json(json!({"error": msg.into()}))).into_response()
}

async fn status(State(st): State<AppState>) -> Response {
    Json(st.recorder.status()).into_response()
}

/// The name for this one recording: `?name=` or a JSON body `{"name": "..."}`.
fn start_name(q: &HashMap<String, String>, body: &str) -> Result<Option<String>, Response> {
    if let Some(n) = q.get("name") {
        return Ok(Some(n.clone()));
    }
    if body.trim().is_empty() {
        return Ok(None);
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Body {
        name: Option<String>,
    }
    match serde_json::from_str::<Body>(body) {
        Ok(b) => Ok(b.name),
        Err(e) => Err(err(StatusCode::BAD_REQUEST, format!("bad body: {e}"))),
    }
}

async fn start(
    State(st): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    body: String,
) -> Response {
    let name = match start_name(&q, &body) {
        Ok(n) => n.filter(|n| !n.is_empty()),
        Err(r) => return r,
    };
    if let Some(n) = &name {
        if let Err(e) = crate::config::validate_pattern(n) {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({"error": "invalid name", "problems": [e.replace("filename_pattern", "name")]})),
            )
                .into_response();
        }
    }
    match st.recorder.start_named(name).await {
        Ok((status, started)) => {
            Json(json!({"started": started, "status": status})).into_response()
        }
        Err(e) => err(StatusCode::CONFLICT, format!("{e:#}")),
    }
}

async fn stop(State(st): State<AppState>) -> Response {
    match st.recorder.stop().await {
        Ok((status, finished)) => {
            Json(json!({"stopped": finished.is_some(), "recording": finished, "status": status}))
                .into_response()
        }
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")),
    }
}

async fn devices(State(st): State<AppState>) -> Response {
    let r = st.recorder.clone();
    match tokio::task::spawn_blocking(move || r.devices()).await {
        Ok(Ok(d)) => Json(json!({"devices": d})).into_response(),
        Ok(Err(e)) => err(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn recordings(State(st): State<AppState>) -> Response {
    let r = st.recorder.clone();
    match tokio::task::spawn_blocking(move || r.recordings()).await {
        Ok(Ok(d)) => Json(json!({"recordings": d})).into_response(),
        Ok(Err(e)) => err(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

fn file_error(e: FileError) -> Response {
    match e {
        FileError::NotFound => err(StatusCode::NOT_FOUND, "no such recording"),
        FileError::Busy => err(
            StatusCode::CONFLICT,
            "that recording is being made now; stop it first",
        ),
        FileError::Other(e) => err(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")),
    }
}

/// GET /recordings/{name} sends the file itself. Part of a file can be asked for
/// with a Range header, so a player can skip about in it.
async fn download_recording(
    State(st): State<AppState>,
    Path(name): Path<String>,
    req: Request,
) -> Response {
    let path = match st.recorder.recording_path(&name) {
        Ok(p) => p,
        Err(e) => return file_error(e),
    };
    match tower_http::services::ServeFile::new(path)
        .oneshot(req)
        .await
    {
        Ok(res) => res.map(axum::body::Body::new),
        Err(never) => match never {},
    }
}

async fn delete_recording(State(st): State<AppState>, Path(name): Path<String>) -> Response {
    match st.recorder.delete_recording(&name) {
        Ok(()) => Json(json!({"deleted": name})).into_response(),
        Err(e) => file_error(e),
    }
}

fn config_json(st: &AppState) -> serde_json::Value {
    let c = st.recorder.config();
    let mut v = serde_json::to_value(&c).unwrap_or_default();
    if let Some(o) = v.as_object_mut() {
        o.insert("config_path".into(), json!(st.recorder.config_path()));
        o.insert("restart_needed_for".into(), json!(["bind"]));
    }
    v
}

async fn get_config(State(st): State<AppState>) -> Response {
    Json(config_json(&st)).into_response()
}

/// PUT /config replaces every setting with the body (missing fields take defaults).
async fn put_config(State(st): State<AppState>, body: String) -> Response {
    let new: Config = match serde_json::from_str(&body) {
        Ok(c) => c,
        Err(e) => return err(StatusCode::BAD_REQUEST, format!("bad config: {e}")),
    };
    apply(&st, new)
}

/// PATCH /config changes only the fields given.
async fn patch_config(State(st): State<AppState>, body: String) -> Response {
    let patch: ConfigPatch = match serde_json::from_str(&body) {
        Ok(c) => c,
        Err(e) => return err(StatusCode::BAD_REQUEST, format!("bad config: {e}")),
    };
    let new = st.recorder.config().apply(patch);
    apply(&st, new)
}

fn apply(st: &AppState, new: Config) -> Response {
    if let Err(e) = new.validate() {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"error": "invalid config", "problems": e})),
        )
            .into_response();
    }
    let old_bind = st.recorder.config().bind;
    match st.recorder.set_config(new) {
        Ok(c) => {
            let mut v = config_json(st);
            if let Some(o) = v.as_object_mut() {
                o.insert("restart_needed".into(), json!(c.bind != old_bind));
            }
            Json(v).into_response()
        }
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")),
    }
}

async fn events(State(st): State<AppState>, ws: WebSocketUpgrade) -> Response {
    ws.on_upgrade(move |socket| events_socket(socket, st.recorder))
}

/// Counts a connection to /events for as long as it lasts.
struct Listener(Arc<Recorder>);
impl Drop for Listener {
    fn drop(&mut self) {
        self.0.listener_left();
    }
}

async fn events_socket(mut socket: WebSocket, rec: Arc<Recorder>) {
    let mut rx = rec.subscribe();
    rec.listener_joined();
    let _listener = Listener(rec.clone());
    let first = Event::State {
        status: rec.status(),
    };
    if socket
        .send(Message::Text(serde_json::to_string(&first).unwrap().into()))
        .await
        .is_err()
    {
        return;
    }
    loop {
        tokio::select! {
            ev = rx.recv() => {
                match ev {
                    Ok(e) => {
                        if socket.send(Message::Text(serde_json::to_string(&e).unwrap().into())).await.is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                }
            }
            msg = socket.recv() => {
                match msg {
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Err(_)) => break,
                    _ => {}
                }
            }
        }
    }
}

#[derive(Deserialize)]
pub struct ServeOptions {
    pub bind: Option<String>,
}

/// Binds and serves until the process ends.
pub async fn serve(recorder: Arc<Recorder>) -> anyhow::Result<()> {
    let bind = recorder.config().bind;
    let listener = tokio::net::TcpListener::bind(&bind)
        .await
        .map_err(|e| anyhow::anyhow!("cannot listen on {bind}: {e}"))?;
    tracing::info!("VivaVox listening on http://{bind}/");
    println!("VivaVox listening on http://{bind}/");
    let rec = recorder.clone();
    axum::serve(listener, router(recorder))
        .with_graceful_shutdown(async move {
            shutdown_signal().await;
            if rec.is_recording() {
                tracing::info!("stopping the recording before exit");
                let _ = rec.stop_with(crate::recorder::StopReason::Shutdown).await;
            }
        })
        .await?;
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = term => {},
    }
}
