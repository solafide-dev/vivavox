//! Configuration: one TOML file, validated on load and on every change.

use anyhow::{Context, Result};
use directories::{ProjectDirs, UserDirs};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const DEFAULT_BIND: &str = "127.0.0.1:5111";

/// The on-disk recording format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Wav,
    Flac,
    Mp3,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Format::Wav => "wav",
            Format::Flac => "flac",
            Format::Mp3 => "mp3",
        }
    }
}

fn default_channels() -> u16 {
    2
}
fn default_sample_rate() -> u32 {
    48_000
}
fn default_format() -> Format {
    Format::Wav
}
fn default_pattern() -> String {
    "{date}-{time}".to_string()
}
fn default_max_minutes() -> u32 {
    180
}
fn default_min_free_mb() -> u64 {
    500
}
fn default_mp3_bitrate() -> u32 {
    192
}
fn default_bind() -> String {
    DEFAULT_BIND.to_string()
}
fn default_true() -> bool {
    true
}
fn default_webhook_events() -> Vec<WebhookEvent> {
    vec![
        WebhookEvent::RecordingFinished,
        WebhookEvent::RecordingFailed,
    ]
}

/// What VivaVox can tell the webhook about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebhookEvent {
    RecordingStarted,
    RecordingFinished,
    RecordingFailed,
}
fn default_output_dir() -> PathBuf {
    default_recordings_dir()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Input device name as listed by GET /devices. Empty means the system default.
    pub device: String,
    /// 1 (mono) or 2 (stereo).
    #[serde(default = "default_channels")]
    pub channels: u16,
    /// Which of the device's inputs to record, counted from 1. Empty means the
    /// first ones.
    #[serde(default)]
    pub input_channels: Vec<u16>,
    /// Show the input level while not recording, as long as a page is open.
    #[serde(default = "default_true")]
    pub monitor: bool,
    /// Sample rate in Hz.
    #[serde(default = "default_sample_rate")]
    pub sample_rate: u32,
    #[serde(default = "default_format")]
    pub format: Format,
    /// MP3 bit rate in kbit/s (ignored for wav and flac).
    #[serde(default = "default_mp3_bitrate")]
    pub mp3_bitrate_kbps: u32,
    /// Clean the voice up while recording: cut rumble and noise, even out the level.
    #[serde(default)]
    pub voice_cleanup: bool,
    /// With voice_cleanup on, also keep the untouched recording, as <name>-raw.
    #[serde(default = "default_true")]
    pub keep_raw: bool,
    /// Folder recordings are written to.
    #[serde(default = "default_output_dir")]
    pub output_dir: PathBuf,
    /// File name without extension. {date} is YYYY-MM-DD, {time} is HH-MM-SS,
    /// {datetime} is both. Other text is kept as written.
    #[serde(default = "default_pattern")]
    pub filename_pattern: String,
    /// Recordings stop by themselves after this many minutes. 0 means no limit.
    #[serde(default = "default_max_minutes")]
    pub max_minutes: u32,
    /// Refuse to start a recording when less than this much space is free.
    #[serde(default = "default_min_free_mb")]
    pub min_free_mb: u64,
    /// Address the API and web page listen on.
    #[serde(default = "default_bind")]
    pub bind: String,
    /// When set, every API call must send this token.
    #[serde(default)]
    pub token: String,
    /// When set, a JSON POST is sent here after every recording finishes.
    #[serde(default)]
    pub webhook_url: String,
    /// Which events are sent to webhook_url.
    #[serde(default = "default_webhook_events")]
    pub webhook_events: Vec<WebhookEvent>,
    /// Desktop app only: open VivaVox, in the tray, when you sign in to the computer.
    #[serde(default)]
    pub start_at_login: bool,
    /// Path to ffmpeg. Empty means: beside the program, then on PATH.
    #[serde(default)]
    pub ffmpeg_path: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            device: String::new(),
            channels: default_channels(),
            input_channels: Vec::new(),
            monitor: true,
            sample_rate: default_sample_rate(),
            format: default_format(),
            mp3_bitrate_kbps: default_mp3_bitrate(),
            voice_cleanup: false,
            keep_raw: true,
            output_dir: default_output_dir(),
            filename_pattern: default_pattern(),
            max_minutes: default_max_minutes(),
            min_free_mb: default_min_free_mb(),
            bind: default_bind(),
            token: String::new(),
            webhook_url: String::new(),
            webhook_events: default_webhook_events(),
            start_at_login: false,
            ffmpeg_path: String::new(),
        }
    }
}

/// A partial change, as sent to PATCH /config. Every field is optional.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigPatch {
    pub device: Option<String>,
    pub channels: Option<u16>,
    pub input_channels: Option<Vec<u16>>,
    pub monitor: Option<bool>,
    pub sample_rate: Option<u32>,
    pub format: Option<Format>,
    pub mp3_bitrate_kbps: Option<u32>,
    pub voice_cleanup: Option<bool>,
    pub keep_raw: Option<bool>,
    pub output_dir: Option<PathBuf>,
    pub filename_pattern: Option<String>,
    pub max_minutes: Option<u32>,
    pub min_free_mb: Option<u64>,
    pub bind: Option<String>,
    pub token: Option<String>,
    pub webhook_url: Option<String>,
    pub webhook_events: Option<Vec<WebhookEvent>>,
    pub start_at_login: Option<bool>,
    pub ffmpeg_path: Option<String>,
}

impl Config {
    pub fn apply(&self, p: ConfigPatch) -> Config {
        let mut c = self.clone();
        if let Some(v) = p.device {
            c.device = v;
        }
        if let Some(v) = p.channels {
            c.channels = v;
        }
        if let Some(v) = p.input_channels {
            c.input_channels = v;
        }
        if let Some(v) = p.monitor {
            c.monitor = v;
        }
        if let Some(v) = p.webhook_events {
            c.webhook_events = v;
        }
        if let Some(v) = p.start_at_login {
            c.start_at_login = v;
        }
        if let Some(v) = p.sample_rate {
            c.sample_rate = v;
        }
        if let Some(v) = p.format {
            c.format = v;
        }
        if let Some(v) = p.mp3_bitrate_kbps {
            c.mp3_bitrate_kbps = v;
        }
        if let Some(v) = p.voice_cleanup {
            c.voice_cleanup = v;
        }
        if let Some(v) = p.keep_raw {
            c.keep_raw = v;
        }
        if let Some(v) = p.output_dir {
            c.output_dir = v;
        }
        if let Some(v) = p.filename_pattern {
            c.filename_pattern = v;
        }
        if let Some(v) = p.max_minutes {
            c.max_minutes = v;
        }
        if let Some(v) = p.min_free_mb {
            c.min_free_mb = v;
        }
        if let Some(v) = p.bind {
            c.bind = v;
        }
        if let Some(v) = p.token {
            c.token = v;
        }
        if let Some(v) = p.webhook_url {
            c.webhook_url = v;
        }
        if let Some(v) = p.ffmpeg_path {
            c.ffmpeg_path = v;
        }
        c
    }

    /// Returns every problem found, or Ok.
    pub fn validate(&self) -> std::result::Result<(), Vec<String>> {
        let mut errs = Vec::new();
        if !(1..=2).contains(&self.channels) {
            errs.push(format!("channels must be 1 or 2, not {}", self.channels));
        }
        if self.input_channels.iter().any(|c| !(1..=64).contains(c)) {
            errs.push("input_channels must be numbers from 1 to 64".into());
        }
        if self.channels == 2 && self.input_channels.len() > 2 {
            errs.push("input_channels can name at most two inputs for a stereo recording".into());
        }
        if !(8_000..=192_000).contains(&self.sample_rate) {
            errs.push(format!(
                "sample_rate must be between 8000 and 192000, not {}",
                self.sample_rate
            ));
        }
        if ![64, 96, 128, 160, 192, 224, 256, 320].contains(&self.mp3_bitrate_kbps) {
            errs.push(format!(
                "mp3_bitrate_kbps must be one of 64, 96, 128, 160, 192, 224, 256, 320, not {}",
                self.mp3_bitrate_kbps
            ));
        }
        if self.output_dir.as_os_str().is_empty() {
            errs.push("output_dir must not be empty".into());
        }
        if let Err(e) = validate_pattern(&self.filename_pattern) {
            errs.push(e);
        }
        if self.max_minutes > 24 * 60 {
            errs.push(format!(
                "max_minutes must be 0 (no limit) to 1440, not {}",
                self.max_minutes
            ));
        }
        if self.bind.parse::<std::net::SocketAddr>().is_err() {
            errs.push(format!(
                "bind must be an address and port such as {}, not {:?}",
                DEFAULT_BIND, self.bind
            ));
        }
        if !self.webhook_url.is_empty()
            && !(self.webhook_url.starts_with("http://")
                || self.webhook_url.starts_with("https://"))
        {
            errs.push("webhook_url must start with http:// or https://".into());
        }
        if self.token.chars().any(|c| c.is_whitespace()) {
            errs.push("token must not contain spaces".into());
        }
        if errs.is_empty() {
            Ok(())
        } else {
            Err(errs)
        }
    }

    /// Builds the file name (without extension) for a recording started at now.
    pub fn render_filename(&self, now: chrono::DateTime<chrono::Local>) -> String {
        render_pattern(&self.filename_pattern, now)
    }
}

/// Fills {date}, {time} and {datetime} in a file name pattern.
pub fn render_pattern(pattern: &str, now: chrono::DateTime<chrono::Local>) -> String {
    let date = now.format("%Y-%m-%d").to_string();
    let time = now.format("%H-%M-%S").to_string();
    pattern
        .replace("{datetime}", &format!("{date}-{time}"))
        .replace("{date}", &date)
        .replace("{time}", &time)
}

pub fn validate_pattern(p: &str) -> std::result::Result<(), String> {
    if p.trim().is_empty() {
        return Err("filename_pattern must not be empty".into());
    }
    let rest = p
        .replace("{datetime}", "")
        .replace("{date}", "")
        .replace("{time}", "");
    if rest.contains('{') || rest.contains('}') {
        return Err(format!("filename_pattern has an unknown placeholder in {:?}; only {{date}}, {{time}} and {{datetime}} are known", p));
    }
    if p.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']) {
        return Err("filename_pattern must not contain / \\ : * ? \" < > |".into());
    }
    Ok(())
}

/// The folder holding the config file: the OS config directory for VivaVox.
/// Override with the VIVAVOX_CONFIG_DIR environment variable.
pub fn config_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("VIVAVOX_CONFIG_DIR") {
        return PathBuf::from(d);
    }
    ProjectDirs::from("dev", "solafide", "VivaVox")
        .map(|d| d.config_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn default_config_path() -> PathBuf {
    config_dir().join("config.toml")
}

pub fn default_recordings_dir() -> PathBuf {
    if let Some(u) = UserDirs::new() {
        if let Some(a) = u.audio_dir() {
            return a.join("VivaVox");
        }
        return u.home_dir().join("Music").join("VivaVox");
    }
    PathBuf::from("recordings")
}

/// Loads the config, creating it with defaults when it does not exist.
pub fn load_or_create(path: &Path) -> Result<Config> {
    if !path.exists() {
        let c = Config::default();
        save(path, &c)?;
        return Ok(c);
    }
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let c: Config = toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
    if let Err(e) = c.validate() {
        anyhow::bail!("{} is not valid: {}", path.display(), e.join("; "));
    }
    Ok(c)
}

/// Writes the config atomically (to a temporary file, then renamed).
pub fn save(path: &Path, c: &Config) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let header = "# VivaVox configuration. Edit here, in the app, or through the API.\n\
                  # Changes to bind take effect after a restart.\n\n";
    let body = toml::to_string_pretty(c)?;
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, format!("{header}{body}"))?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid() {
        Config::default().validate().unwrap();
        assert_eq!(Config::default().bind, "127.0.0.1:5111");
    }

    #[test]
    fn rejects_bad_values() {
        let mut c = Config::default();
        c.channels = 3;
        c.sample_rate = 100;
        c.bind = "nope".into();
        c.filename_pattern = "a/b".into();
        c.webhook_url = "ftp://x".into();
        c.max_minutes = 5000;
        c.mp3_bitrate_kbps = 100;
        c.input_channels = vec![1, 2, 0];
        let errs = c.validate().unwrap_err();
        assert_eq!(errs.len(), 8, "{errs:?}");
    }

    #[test]
    fn rejects_unknown_placeholder() {
        assert!(validate_pattern("{sermon}-{date}").is_err());
        assert!(validate_pattern("").is_err());
        assert!(validate_pattern("sermon-{date}").is_ok());
    }

    #[test]
    fn unknown_keys_are_refused() {
        let r: std::result::Result<Config, _> = toml::from_str("chanels = 2\n");
        assert!(r.is_err());
    }

    #[test]
    fn partial_file_uses_defaults() {
        let c: Config = toml::from_str("format = \"flac\"\n").unwrap();
        assert_eq!(c.format, Format::Flac);
        assert_eq!(c.channels, 2);
        assert!(!c.voice_cleanup, "clean-up is opt-in");
        assert!(c.keep_raw, "the raw recording is kept unless turned off");
    }

    #[test]
    fn patch_changes_only_given_fields() {
        let c = Config::default();
        let p: ConfigPatch =
            serde_json::from_str(r#"{"channels": 1, "format": "mp3", "voice_cleanup": true}"#)
                .unwrap();
        let n = c.apply(p);
        assert_eq!(n.channels, 1);
        assert_eq!(n.format, Format::Mp3);
        assert_eq!(n.sample_rate, c.sample_rate);
        assert!(n.voice_cleanup);
        assert!(n.keep_raw);
    }

    #[test]
    fn filename_rendering() {
        let now = chrono::Local::now();
        let mut c = Config::default();
        c.filename_pattern = "sermon-{date}_{time}".into();
        let n = c.render_filename(now);
        assert!(n.starts_with("sermon-"));
        assert!(!n.contains('{'));
    }

    #[test]
    fn save_and_load_round_trip() {
        let dir = std::env::temp_dir().join(format!("vivavox-cfg-{}", std::process::id()));
        let path = dir.join("config.toml");
        let c = load_or_create(&path).unwrap();
        assert_eq!(c, Config::default());
        let mut c2 = c.clone();
        c2.channels = 1;
        save(&path, &c2).unwrap();
        assert_eq!(load_or_create(&path).unwrap(), c2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
