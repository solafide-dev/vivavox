#![allow(dead_code)]
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use vivavox_core::config::{self, Config};
use vivavox_core::recorder::Recorder;
use vivavox_core::source::FakeSource;

static N: AtomicU32 = AtomicU32::new(0);

pub struct Env {
    pub dir: PathBuf,
    pub rec: Arc<Recorder>,
}

impl Env {
    pub fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "vivavox-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut cfg = Config::default();
        cfg.output_dir = dir.join("recordings");
        cfg.sample_rate = 16_000;
        cfg.bind = "127.0.0.1:0".into();
        let path = dir.join("config.toml");
        config::save(&path, &cfg).unwrap();
        let rec = Recorder::new(cfg, path, Arc::new(FakeSource::default()));
        Env { dir, rec }
    }
    pub fn out(&self) -> PathBuf {
        self.dir.join("recordings")
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Starts the API on a free port and returns its base URL.
pub async fn serve(rec: Arc<Recorder>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, vivavox_core::api::router(rec))
            .await
            .unwrap();
    });
    format!("http://{addr}")
}

pub fn ffprobe(path: &std::path::Path) -> String {
    let out = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_name,sample_rate,channels:format=duration",
            "-of",
            "compact",
        ])
        .arg(path)
        .output()
        .expect("ffprobe runs");
    String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr)
}
