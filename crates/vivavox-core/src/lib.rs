//! VivaVox core: config, recorder and HTTP API, with no GUI.

pub mod api;
pub mod cleanup;
pub mod config;
pub mod recorder;
pub mod source;

use anyhow::Result;
use recorder::Recorder;
use std::path::PathBuf;
use std::sync::Arc;

/// Which audio source to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    Device,
    /// A generated tone, for testing without a sound card.
    Fake,
}

/// Loads the config (creating it if missing), recovers partial recordings and
/// builds the recorder.
pub fn build(config_path: Option<PathBuf>, kind: SourceKind) -> Result<(Arc<Recorder>, PathBuf)> {
    let path = config_path.unwrap_or_else(config::default_config_path);
    // Absolute, so the folder the file is in can always be named: a bare
    // `--config my.toml` has no folder in its path.
    let path = std::path::absolute(&path).unwrap_or(path);
    let cfg = config::load_or_create(&path)?;
    let source: Arc<dyn source::AudioSource> = match kind {
        SourceKind::Device => Arc::new(source::CpalSource),
        SourceKind::Fake => Arc::new(source::FakeSource::default()),
    };
    let rec = Recorder::new(cfg, path.clone(), source);
    rec.recover_partials();
    Ok((rec, path))
}

pub fn init_logging() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .try_init();
}
