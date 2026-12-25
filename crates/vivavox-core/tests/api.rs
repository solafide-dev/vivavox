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

/// A place for webhooks to go: its address, and what arrives there.
async fn webhook_catcher() -> (String, tokio::sync::mpsc::Receiver<Value>) {
    let (tx, rx) = tokio::sync::mpsc::channel::<Value>(8);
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
    (url, rx)
}

async fn next(rx: &mut tokio::sync::mpsc::Receiver<Value>) -> Value {
    tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .expect("a webhook arrives")
        .unwrap()
}

#[tokio::test]
async fn webhook_is_posted_when_a_recording_finishes() {
    let env = Env::new();
    let (url, mut rx) = webhook_catcher().await;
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

#[tokio::test]
async fn webhook_events_are_a_choice() {
    use vivavox_core::config::WebhookEvent::*;
    let env = Env::new();
    let (url, mut rx) = webhook_catcher().await;
    let (s, v) = call(
        &env.rec,
        "PATCH",
        "/config",
        Some(json!({"webhook_url": url, "webhook_events": ["recording_started", "recording_finished", "recording_failed"]})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(
        env.rec.config().webhook_events,
        vec![RecordingStarted, RecordingFinished, RecordingFailed]
    );

    env.rec.start().await.unwrap();
    let v = next(&mut rx).await;
    assert_eq!(v["event"], "recording_started");
    assert!(v["recording"]["name"].as_str().unwrap().ends_with(".wav"));
    assert!(v["recording"]["started_at"].is_string());
    tokio::time::sleep(Duration::from_millis(400)).await;
    env.rec.stop().await.unwrap();
    assert_eq!(next(&mut rx).await["event"], "recording_finished");

    // A start that fails.
    let mut c = env.rec.config();
    c.device = "fake-missing".into();
    env.rec.set_config(c).unwrap();
    env.rec.start().await.unwrap_err();
    let v = next(&mut rx).await;
    assert_eq!(v["event"], "recording_failed");
    assert!(v["error"].as_str().unwrap().contains("not found"));
    assert!(v["recording"].is_null());

    // A recording that fails part-way: started, then failed, with what was saved.
    let mut c = env.rec.config();
    c.device = "fake-dies".into();
    env.rec.set_config(c).unwrap();
    env.rec.start().await.unwrap();
    assert_eq!(next(&mut rx).await["event"], "recording_started");
    let v = next(&mut rx).await;
    assert_eq!(v["event"], "recording_failed");
    assert!(v["error"].as_str().unwrap().contains("died"));
    assert_eq!(v["recording"]["reason"], "error");

    // Only what is asked for is sent.
    let mut c = env.rec.config();
    c.device = String::new();
    c.webhook_events = vec![RecordingFailed];
    env.rec.set_config(c).unwrap();
    env.rec.start().await.unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
    env.rec.stop().await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(700), rx.recv())
            .await
            .is_err(),
        "nothing was asked for"
    );
}

#[tokio::test]
async fn start_takes_a_name() {
    let env = Env::new();
    let (s, v) = call(&env.rec, "GET", "/start?name=a%2Fb", None, None).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
    assert!(v["problems"][0].as_str().unwrap().starts_with("name must"));

    let (s, v) = call(&env.rec, "GET", "/start?name=carols", None, None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(v["status"]["file"]
        .as_str()
        .unwrap()
        .ends_with("carols.wav"));
    tokio::time::sleep(Duration::from_millis(300)).await;
    call(&env.rec, "POST", "/stop", None, None).await;

    let (s, v) = call(
        &env.rec,
        "POST",
        "/start",
        Some(json!({"name": "sermon-{date}"})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let file = v["status"]["file"].as_str().unwrap();
    assert!(file.contains("sermon-20") && !file.contains('{'), "{file}");
    call(&env.rec, "POST", "/stop", None, None).await;

    let (s, _) = call(&env.rec, "POST", "/start", Some(json!({"nmae": "x"})), None).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_recording_can_be_downloaded_and_deleted() {
    let env = Env::new();
    call(&env.rec, "GET", "/start?name=sermon", None, None).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let (s, _) = call(&env.rec, "DELETE", "/recordings/sermon.wav", None, None).await;
    assert_eq!(s, StatusCode::CONFLICT, "the one being made is refused");
    call(&env.rec, "POST", "/stop", None, None).await;

    let get = |range: Option<&'static str>| {
        let rec = env.rec.clone();
        async move {
            let mut b = Request::builder().uri("/recordings/sermon.wav");
            if let Some(r) = range {
                b = b.header("range", r);
            }
            let res = vivavox_core::api::router(rec)
                .oneshot(b.body(Body::empty()).unwrap())
                .await
                .unwrap();
            let (status, kind) = (
                res.status(),
                res.headers()["content-type"].to_str().unwrap().to_string(),
            );
            (
                status,
                kind,
                res.into_body().collect().await.unwrap().to_bytes(),
            )
        }
    };
    let on_disk = std::fs::read(env.out().join("sermon.wav")).unwrap();
    let (s, kind, bytes) = get(None).await;
    assert_eq!(s, StatusCode::OK);
    assert!(kind.starts_with("audio/"), "{kind}");
    assert_eq!(&bytes[..], &on_disk[..]);
    let (s, _, bytes) = get(Some("bytes=0-3")).await;
    assert_eq!(s, StatusCode::PARTIAL_CONTENT);
    assert_eq!(&bytes[..], b"RIFF");

    for missing in ["/recordings/nothing.wav", "/recordings/..%2Fconfig.toml"] {
        let (s, _) = call(&env.rec, "GET", missing, None, None).await;
        assert_eq!(s, StatusCode::NOT_FOUND, "{missing}");
        let (s, _) = call(&env.rec, "DELETE", missing, None, None).await;
        assert_eq!(s, StatusCode::NOT_FOUND, "{missing}");
    }
    assert!(env.dir.join("config.toml").exists());

    let (s, v) = call(&env.rec, "DELETE", "/recordings/sermon.wav", None, None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(!env.out().join("sermon.wav").exists());
    let (_, v) = call(&env.rec, "GET", "/recordings", None, None).await;
    assert_eq!(v["recordings"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn a_page_watching_gets_the_level_before_recording() {
    use futures_util::StreamExt;
    let env = Env::new();
    let base = serve(env.rec.clone()).await;
    let (mut ws, _) =
        tokio_tungstenite::connect_async(format!("{}/events", base.replace("http", "ws")))
            .await
            .unwrap();
    let mut saw_level = false;
    for _ in 0..60 {
        let Ok(Some(Ok(msg))) = tokio::time::timeout(Duration::from_secs(5), ws.next()).await
        else {
            break;
        };
        if let tokio_tungstenite::tungstenite::Message::Text(t) = msg {
            let v: Value = serde_json::from_str(&t).unwrap();
            if v["type"] == "level" && v["level"].as_f64().unwrap() > 0.1 {
                saw_level = true;
                break;
            }
        }
    }
    assert!(saw_level);
    assert!(!env.rec.is_recording());
    drop(ws);
    for _ in 0..100 {
        if !env.rec.status().monitoring {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the input stayed open after the page left");
}
