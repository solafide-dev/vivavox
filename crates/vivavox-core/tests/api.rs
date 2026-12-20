mod common;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::*;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::time::Duration;
use tower::ServiceExt;

async fn call(
    rec: &std::sync::Arc<vivavox_core::recorder::Recorder>,
    method: &str,
    uri: &str,
    body: Option<Value>,
    auth: Option<&str>,
) -> (StatusCode, Value) {
    let mut b = Request::builder().method(method).uri(uri);
    if let Some(a) = auth {
        b = b.header("authorization", a);
    }
    let req = match body {
        Some(v) => b
            .header("content-type", "application/json")
            .body(Body::from(v.to_string()))
            .unwrap(),
        None => b.body(Body::empty()).unwrap(),
    };
    let res = vivavox_core::api::router(rec.clone())
        .oneshot(req)
        .await
        .unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let v = serde_json::from_slice(&bytes)
        .unwrap_or(Value::String(String::from_utf8_lossy(&bytes).to_string()));
    (status, v)
}

#[tokio::test]
async fn start_status_stop_over_get_and_post() {
    let env = Env::new();
    let (s, v) = call(&env.rec, "GET", "/status", None, None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["state"], "idle");

    let (s, v) = call(&env.rec, "GET", "/start", None, None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["started"], true);
    tokio::time::sleep(Duration::from_millis(1200)).await;

    let (_, v) = call(&env.rec, "POST", "/start", None, None).await;
    assert_eq!(v["started"], false, "repeat start is harmless");

    let (_, v) = call(&env.rec, "GET", "/status", None, None).await;
    assert_eq!(v["recording"], true);
    assert!(v["elapsed_seconds"].as_f64().unwrap() > 0.5);

    let (_, v) = call(&env.rec, "GET", "/stop", None, None).await;
    assert_eq!(v["stopped"], true);
    let path = v["recording"]["path"].as_str().unwrap().to_string();
    assert!(ffprobe(std::path::Path::new(&path)).contains("pcm_s16le"));

    let (_, v) = call(&env.rec, "POST", "/stop", None, None).await;
    assert_eq!(v["stopped"], false, "stop while idle is a no-op");

    let (_, v) = call(&env.rec, "GET", "/recordings", None, None).await;
    assert_eq!(v["recordings"].as_array().unwrap().len(), 1);
    let (_, v) = call(&env.rec, "GET", "/devices", None, None).await;
    assert_eq!(v["devices"][0]["name"], "Fake tone");
}

#[tokio::test]
async fn config_read_patch_put_and_validation() {
    let env = Env::new();
    let (s, v) = call(&env.rec, "GET", "/config", None, None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["format"], "wav");

    let (s, v) = call(
        &env.rec,
        "PATCH",
        "/config",
        Some(json!({"format": "flac", "channels": 1})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["format"], "flac");
    assert_eq!(v["channels"], 1);
    let saved = std::fs::read_to_string(env.dir.join("config.toml")).unwrap();
    assert!(saved.contains("format = \"flac\""), "{saved}");

    let (s, v) = call(
        &env.rec,
        "PATCH",
        "/config",
        Some(json!({"channels": 7})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(v["problems"].as_array().unwrap().len() == 1);
    assert_eq!(env.rec.config().channels, 1, "invalid change not applied");

    let (s, _) = call(
        &env.rec,
        "PATCH",
        "/config",
        Some(json!({"chanels": 1})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "unknown field refused");

    let (s, v) = call(
        &env.rec,
        "PUT",
        "/config",
        Some(json!({"format": "mp3"})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["channels"], 2, "PUT resets missing fields to defaults");

    let (_, v) = call(
        &env.rec,
        "PATCH",
        "/config",
        Some(json!({"bind": "127.0.0.1:5999"})),
        None,
    )
    .await;
    assert_eq!(v["restart_needed"], true);
}

#[tokio::test]
async fn token_protects_the_api() {
    let env = Env::new();
    let mut c = env.rec.config();
    c.token = "secret".into();
    env.rec.set_config(c).unwrap();
    let (s, _) = call(&env.rec, "GET", "/status", None, None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _) = call(&env.rec, "GET", "/status", None, Some("Bearer wrong")).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _) = call(&env.rec, "GET", "/status", None, Some("Bearer secret")).await;
    assert_eq!(s, StatusCode::OK);
    let (s, _) = call(&env.rec, "GET", "/start?token=secret", None, None).await;
    assert_eq!(s, StatusCode::OK);
    let (s, _) = call(&env.rec, "GET", "/stop?token=secret", None, None).await;
    assert_eq!(s, StatusCode::OK);
    // the page itself loads without a token
    let res = vivavox_core::api::router(env.rec.clone())
        .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn start_failure_reports_conflict() {
    let env = Env::new();
    let mut c = env.rec.config();
    c.device = "fake-missing".into();
    env.rec.set_config(c).unwrap();
    let (s, v) = call(&env.rec, "POST", "/start", None, None).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert!(v["error"].as_str().unwrap().contains("not found"));
}

#[tokio::test]
async fn websocket_reports_state_and_levels() {
    use futures_util::StreamExt;
    let env = Env::new();
    let base = serve(env.rec.clone()).await;
    env.rec.start().await.unwrap();
    let (mut ws, _) =
        tokio_tungstenite::connect_async(format!("{}/events", base.replace("http", "ws")))
            .await
            .unwrap();
    let mut saw_state = false;
    let mut saw_level = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !(saw_state && saw_level) && tokio::time::Instant::now() < deadline {
        let Ok(Some(Ok(msg))) = tokio::time::timeout(Duration::from_secs(5), ws.next()).await
        else {
            break;
        };
        if let tokio_tungstenite::tungstenite::Message::Text(t) = msg {
            let v: Value = serde_json::from_str(&t).unwrap();
            if v["type"] == "state" && v["status"]["recording"] == true {
                saw_state = true;
            }
            if v["type"] == "level" && v["level"].as_f64().unwrap() > 0.1 {
                saw_level = true;
            }
        }
    }
    env.rec.stop().await.unwrap();
    assert!(
        saw_state && saw_level,
        "state {saw_state}, level {saw_level}"
    );
}

#[tokio::test]
async fn webhook_is_posted_when_a_recording_finishes() {
    let env = Env::new();
    let (tx, mut rx) = tokio::sync::mpsc::channel::<Value>(4);
    let app = axum::Router::new().route(
        "/hook",
        axum::routing::post(move |axum::Json(v): axum::Json<Value>| {
            let tx = tx.clone();
            async move {
                let _ = tx.send(v).await;
                "ok"
            }
        }),
    );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/hook", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let mut c = env.rec.config();
    c.webhook_url = url;
    env.rec.set_config(c).unwrap();
    env.rec.start().await.unwrap();
    tokio::time::sleep(Duration::from_millis(600)).await;
    env.rec.stop().await.unwrap();
    let v = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(v["event"], "recording_finished");
    assert!(v["recording"]["path"].as_str().unwrap().ends_with(".wav"));
}
