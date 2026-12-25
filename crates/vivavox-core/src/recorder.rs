//! The recorder: owns the current recording, talks to an AudioSource and to ffmpeg.

use crate::cleanup;
use crate::config::{Config, Format, WebhookEvent};
use crate::source::{peak, AudioSource, CaptureEvent, CaptureSpec, DeviceInfo, LevelMeter};
use anyhow::{anyhow, bail, Context, Result};
use serde::Serialize;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant, SystemTime};
use tokio::sync::broadcast;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Why a recording ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    Requested,
    MaxLength,
    Error,
    Shutdown,
}

#[derive(Debug, Clone, Serialize)]
pub struct FinishedRecording {
    pub path: PathBuf,
    pub name: String,
    pub format: Format,
    pub started_at: String,
    pub finished_at: String,
    pub duration_seconds: f64,
    pub size_bytes: u64,
    pub reason: StopReason,
    pub error: Option<String>,
    /// True when `path` went through the voice clean-up.
    pub voice_cleanup: bool,
    /// The untouched recording kept beside a cleaned one.
    pub raw_path: Option<PathBuf>,
    /// Something to know about a recording that is otherwise fine.
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub state: &'static str,
    pub recording: bool,
    pub file: Option<PathBuf>,
    pub started_at: Option<String>,
    pub elapsed_seconds: f64,
    pub level: f32,
    pub device: String,
    pub format: Format,
    pub source: &'static str,
    /// True while the input is open only to show its level.
    pub monitoring: bool,
    /// Why the input could not be opened to show its level.
    pub input_error: Option<String>,
    /// True in the desktop app, false when running headless.
    pub desktop: bool,
    pub version: &'static str,
    pub last_recording: Option<FinishedRecording>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RecordingEntry {
    pub name: String,
    pub path: PathBuf,
    pub size_bytes: u64,
    pub modified: String,
    /// True for a file left behind by a crash that could not be recovered yet.
    pub partial: bool,
}

/// Something worth telling listeners on the /events websocket.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    State {
        status: Status,
    },
    Level {
        level: f32,
    },
    Finished {
        recording: FinishedRecording,
    },
    /// The settings changed.
    Config,
}

/// Why a recording could not be fetched or deleted.
#[derive(Debug)]
pub enum FileError {
    NotFound,
    /// It is the recording being made now.
    Busy,
    Other(anyhow::Error),
}

/// The input held open only to show its level.
struct Monitor {
    key: String,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

struct Active {
    final_path: PathBuf,
    part_path: PathBuf,
    format: Format,
    started_wall: chrono::DateTime<chrono::Local>,
    started: Instant,
    stop_tx: std::sync::mpsc::Sender<()>,
    done_rx: tokio::sync::oneshot::Receiver<FinishedRecording>,
    warning: Option<String>,
    voice_cleanup: bool,
    raw_path: Option<PathBuf>,
}

struct Inner {
    config: Config,
    active: Option<Active>,
    last_recording: Option<FinishedRecording>,
    last_error: Option<String>,
}

pub struct Recorder {
    inner: Mutex<Inner>,
    op: tokio::sync::Mutex<()>,
    source: Arc<dyn AudioSource>,
    config_path: PathBuf,
    level: LevelMeter,
    events: broadcast::Sender<Event>,
    /// Overrides max_minutes, for tests.
    max_override: Mutex<Option<Duration>>,
    monitor: Mutex<Option<Monitor>>,
    monitoring: AtomicBool,
    input_error: Arc<Mutex<Option<String>>>,
    /// Pages and programs connected to /events.
    listeners: AtomicUsize,
    /// True from the moment a start is asked for until it has succeeded or failed.
    starting: AtomicBool,
    desktop: AtomicBool,
}

impl Recorder {
    pub fn new(config: Config, config_path: PathBuf, source: Arc<dyn AudioSource>) -> Arc<Self> {
        let (events, _) = broadcast::channel(64);
        Arc::new(Self {
            inner: Mutex::new(Inner {
                config,
                active: None,
                last_recording: None,
                last_error: None,
            }),
            op: tokio::sync::Mutex::new(()),
            source,
            config_path,
            level: LevelMeter::default(),
            events,
            max_override: Mutex::new(None),
            monitor: Mutex::new(None),
            monitoring: AtomicBool::new(false),
            input_error: Arc::new(Mutex::new(None)),
            listeners: AtomicUsize::new(0),
            starting: AtomicBool::new(false),
            desktop: AtomicBool::new(false),
        })
    }

    /// Says this is the desktop app, so the page offers what only it can do.
    pub fn set_desktop(&self, yes: bool) {
        self.desktop.store(yes, Ordering::SeqCst);
    }

    /// A page or program has connected to /events. The input level is shown
    /// while not recording only when someone is there to see it.
    pub fn listener_joined(self: &Arc<Self>) {
        self.listeners.fetch_add(1, Ordering::SeqCst);
        self.sync_monitor_soon();
    }

    pub fn listener_left(self: &Arc<Self>) {
        self.listeners.fetch_sub(1, Ordering::SeqCst);
        self.sync_monitor_soon();
    }

    fn sync_monitor_soon(self: &Arc<Self>) {
        let me = self.clone();
        std::thread::spawn(move || me.sync_monitor());
    }

    /// Opens or closes the input for the level meter, to match the settings and
    /// what is going on. Blocks until an input being closed is closed.
    fn sync_monitor(self: &Arc<Self>) {
        let cfg = self.config();
        let want = cfg.monitor
            && self.listeners.load(Ordering::SeqCst) > 0
            && !self.starting.load(Ordering::SeqCst)
            && !self.is_recording();
        let key = format!(
            "{}|{:?}|{}|{}",
            cfg.device, cfg.input_channels, cfg.channels, cfg.sample_rate
        );
        let mut slot = self.monitor.lock().unwrap();
        if want && slot.as_ref().is_some_and(|m| m.key == key) {
            return;
        }
        if let Some(mut old) = slot.take() {
            old.stop.store(true, Ordering::SeqCst);
            if let Some(t) = old.thread.take() {
                let _ = t.join();
            }
            self.monitoring.store(false, Ordering::SeqCst);
            *self.input_error.lock().unwrap() = None;
            if !self.is_recording() {
                self.level.set(0.0);
            }
        }
        if !want {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let spec = capture_spec(&cfg);
        let (source, level, events) =
            (self.source.clone(), self.level.clone(), self.events.clone());
        let (flag, input_error) = (stop.clone(), self.input_error.clone());
        let me: Weak<Recorder> = Arc::downgrade(self);
        let tell = move || {
            if let Some(me) = me.upgrade() {
                me.emit_state();
            }
        };
        self.monitoring.store(true, Ordering::SeqCst);
        let thread = std::thread::spawn(move || {
            while !flag.load(Ordering::SeqCst) {
                match source.start(&spec) {
                    Ok(capture) => {
                        if input_error.lock().unwrap().take().is_some() {
                            tell();
                        }
                        let mut last = Instant::now();
                        loop {
                            if flag.load(Ordering::SeqCst) {
                                return;
                            }
                            match capture.rx.recv_timeout(Duration::from_millis(100)) {
                                Ok(CaptureEvent::Samples(s)) => {
                                    level.set(peak(&s).max(level.get() * 0.8));
                                }
                                Ok(CaptureEvent::Error(e)) => {
                                    *input_error.lock().unwrap() = Some(e);
                                    break;
                                }
                                Err(RecvTimeoutError::Timeout) => {}
                                Err(RecvTimeoutError::Disconnected) => break,
                            }
                            if last.elapsed() >= Duration::from_millis(100) {
                                let _ = events.send(Event::Level { level: level.get() });
                                last = Instant::now();
                            }
                        }
                    }
                    Err(e) => *input_error.lock().unwrap() = Some(format!("{e:#}")),
                }
                level.set(0.0);
                tell();
                // Try again in a while: the device may be plugged back in.
                for _ in 0..30 {
                    if flag.load(Ordering::SeqCst) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        });
        *slot = Some(Monitor {
            key,
            stop,
            thread: Some(thread),
        });
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    pub fn config(&self) -> Config {
        self.inner.lock().unwrap().config.clone()
    }

    pub fn config_path(&self) -> &Path {
        &self.config_path
    }

    pub fn is_recording(&self) -> bool {
        self.inner.lock().unwrap().active.is_some()
    }

    #[doc(hidden)]
    pub fn set_max_override(&self, d: Option<Duration>) {
        *self.max_override.lock().unwrap() = d;
    }

    /// Validates, saves and applies a new config. Refused while recording if it
    /// would change how the current recording is captured; other fields apply.
    pub fn set_config(self: &Arc<Self>, new: Config) -> Result<Config> {
        new.validate().map_err(|e| anyhow!(e.join("; ")))?;
        {
            let mut inner = self.inner.lock().unwrap();
            crate::config::save(&self.config_path, &new)?;
            inner.config = new.clone();
        }
        let _ = self.events.send(Event::Config);
        self.sync_monitor_soon();
        Ok(new)
    }

    pub fn devices(&self) -> Result<Vec<DeviceInfo>> {
        self.source.list_devices()
    }

    pub fn status(&self) -> Status {
        let inner = self.inner.lock().unwrap();
        let monitoring = self.monitoring.load(Ordering::SeqCst);
        let (state, file, started_at, elapsed) = match &inner.active {
            Some(a) => (
                "recording",
                Some(a.final_path.clone()),
                Some(a.started_wall.to_rfc3339()),
                a.started.elapsed().as_secs_f64(),
            ),
            None => ("idle", None, None, 0.0),
        };
        Status {
            state,
            recording: inner.active.is_some(),
            file,
            started_at,
            elapsed_seconds: (elapsed * 10.0).round() / 10.0,
            level: if inner.active.is_some() || monitoring {
                self.level.get()
            } else {
                0.0
            },
            device: inner.config.device.clone(),
            format: inner.config.format,
            source: self.source.kind(),
            monitoring,
            input_error: self.input_error.lock().unwrap().clone(),
            desktop: self.desktop.load(Ordering::SeqCst),
            version: VERSION,
            last_recording: inner.last_recording.clone(),
            last_error: inner.last_error.clone(),
        }
    }

    fn emit_state(&self) {
        let _ = self.events.send(Event::State {
            status: self.status(),
        });
    }

    /// Starts recording. If already recording, does nothing and returns the status.
    /// Returns (status, started_now).
    pub async fn start(self: &Arc<Self>) -> Result<(Status, bool)> {
        self.start_named(None).await
    }

    /// As `start`, with a file name for this one recording in place of
    /// filename_pattern. The name may use the same placeholders.
    pub async fn start_named(self: &Arc<Self>, name: Option<String>) -> Result<(Status, bool)> {
        if let Some(n) = &name {
            crate::config::validate_pattern(n)
                .map_err(|e| anyhow!(e.replace("filename_pattern", "name")))?;
        }
        let _guard = self.op.lock().await;
        {
            let inner = self.inner.lock().unwrap();
            if inner.active.is_some() {
                drop(inner);
                return Ok((self.status(), false));
            }
        }
        let cfg = self.config();
        let me = self.clone();
        self.starting.store(true, Ordering::SeqCst);
        let result = tokio::task::spawn_blocking(move || {
            // The level meter's hold on the input is let go first.
            me.sync_monitor();
            me.begin(&cfg, name.as_deref())
        })
        .await;
        let result = match result {
            Ok(r) => r,
            Err(e) => Err(anyhow!("the start was interrupted: {e}")),
        };
        match result {
            Ok(active) => {
                let started = serde_json::json!({
                    "path": active.final_path,
                    "name": file_name(&active.final_path),
                    "format": active.format,
                    "started_at": active.started_wall.to_rfc3339(),
                    "voice_cleanup": active.voice_cleanup,
                    "raw_path": active.raw_path,
                });
                {
                    let mut inner = self.inner.lock().unwrap();
                    inner.last_error = active.warning.clone();
                    inner.active = Some(active);
                }
                self.starting.store(false, Ordering::SeqCst);
                self.emit_state();
                self.webhook(
                    WebhookEvent::RecordingStarted,
                    serde_json::json!({"recording": started}),
                );
                Ok((self.status(), true))
            }
            Err(e) => {
                let msg = format!("{e:#}");
                self.inner.lock().unwrap().last_error = Some(msg.clone());
                self.starting.store(false, Ordering::SeqCst);
                self.sync_monitor_soon();
                self.emit_state();
                self.webhook(
                    WebhookEvent::RecordingFailed,
                    serde_json::json!({"error": msg, "recording": null}),
                );
                Err(e)
            }
        }
    }

    /// Sends one event to the webhook, if a webhook is set and wants that event.
    fn webhook(
        &self,
        event: WebhookEvent,
        mut body: serde_json::Value,
    ) -> Option<tokio::task::JoinHandle<()>> {
        let cfg = self.config();
        if cfg.webhook_url.is_empty() || !cfg.webhook_events.contains(&event) {
            return None;
        }
        body["event"] = serde_json::json!(event);
        let url = cfg.webhook_url;
        Some(tokio::spawn(async move {
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(15))
                .build();
            if let Ok(c) = client {
                match c.post(&url).json(&body).send().await {
                    Ok(r) => tracing::info!("webhook {url} answered {}", r.status()),
                    Err(e) => tracing::warn!("webhook {url} failed: {e}"),
                }
            }
        }))
    }

    fn begin(self: &Arc<Self>, cfg: &Config, name: Option<&str>) -> Result<Active> {
        // Absolute, because ffmpeg may be run from another folder (see below).
        let output_dir = std::path::absolute(&cfg.output_dir)
            .with_context(|| format!("output folder {}", cfg.output_dir.display()))?;
        std::fs::create_dir_all(&output_dir)
            .with_context(|| format!("creating output folder {}", cfg.output_dir.display()))?;
        let free = fs4::available_space(&cfg.output_dir)
            .with_context(|| format!("checking free space on {}", cfg.output_dir.display()))?;
        let need = cfg.min_free_mb * 1024 * 1024;
        if free < need {
            bail!(
                "not enough free space in {}: {:.0} MB free, {} MB required",
                cfg.output_dir.display(),
                free as f64 / 1_048_576.0,
                cfg.min_free_mb
            );
        }
        let ffmpeg = std::path::absolute(find_ffmpeg(&cfg.ffmpeg_path)?)?;

        // A clean-up that cannot run must not cost the recording: record without it.
        let mut warning = None;
        let mut cleanup_dir = None;
        if cfg.voice_cleanup {
            let dir = match self.config_path.parent() {
                Some(d) if !d.as_os_str().is_empty() => d,
                _ => Path::new("."),
            };
            match cleanup::prepare(&ffmpeg, dir, cfg.sample_rate, cfg.channels) {
                Ok(dir) => cleanup_dir = Some(dir),
                Err(e) => {
                    let w = format!("recording without voice clean-up, which could not run: {e:#}");
                    tracing::warn!("{w}");
                    warning = Some(w);
                }
            }
        }
        let keep_raw = cleanup_dir.is_some() && cfg.keep_raw;

        let now = chrono::Local::now();
        let stem = match name {
            Some(n) => crate::config::render_pattern(n, now),
            None => cfg.render_filename(now),
        };
        let ext = cfg.format.extension();
        let taken = |p: &Path| p.exists() || part_path_for(p).exists();
        let mut final_path = output_dir.join(format!("{stem}.{ext}"));
        let mut n = 2;
        while taken(&final_path) || (keep_raw && taken(&raw_path_for(&final_path))) {
            final_path = output_dir.join(format!("{stem}-{n}.{ext}"));
            n += 1;
        }
        let raw_path = keep_raw.then(|| raw_path_for(&final_path));
        let part_path = part_path_for(&final_path);

        // What the device gives may not be the rate asked for; ffmpeg converts.
        let spec = capture_spec(cfg);
        let capture_rate = self.source.capture_rate(&spec)?;
        let rate_out = ["-ar".to_string(), cfg.sample_rate.to_string()];

        let mut cmd = Command::new(&ffmpeg);
        cmd.args(["-hide_banner", "-nostdin", "-loglevel", "error", "-y"])
            .args([
                "-f",
                "f32le",
                "-ar",
                &capture_rate.to_string(),
                "-ac",
                &cfg.channels.to_string(),
                "-i",
                "pipe:0",
            ]);
        if let Some(raw) = &raw_path {
            cmd.args(["-map", "0:a"])
                .args(&rate_out)
                .args(codec_args(cfg))
                .arg(part_path_for(raw));
        }
        cmd.args(["-map", "0:a"]);
        if let Some(dir) = &cleanup_dir {
            // The filter names its model relative to this folder.
            cmd.current_dir(dir).args(["-af", cleanup::FILTERS]);
        }
        cmd.args(&rate_out)
            .args(codec_args(cfg))
            .arg(&part_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = cmd
            .spawn()
            .with_context(|| format!("starting ffmpeg at {}", ffmpeg.display()))?;
        let mut stdin = child.stdin.take().unwrap();
        // Give ffmpeg a moment to fail fast (bad encoder, unwritable path).
        std::thread::sleep(Duration::from_millis(150));
        if let Ok(Some(status)) = child.try_wait() {
            let err = read_stderr(&mut child);
            bail!("ffmpeg exited at once ({status}): {err}");
        }

        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
        let (done_tx, done_rx) = tokio::sync::oneshot::channel::<FinishedRecording>();
        let level = self.level.clone();
        let events = self.events.clone();
        let format = cfg.format;
        let (fp, pp) = (final_path.clone(), part_path.clone());
        let voice_cleanup = cleanup_dir.is_some();
        let thread_warning = warning.clone();
        let started = Instant::now();

        // The capture is opened on the writer thread and stays there, because on
        // macOS a cpal stream cannot be moved to another thread.
        let source = self.source.clone();
        let runtime = tokio::runtime::Handle::current();
        let me: Weak<Recorder> = Arc::downgrade(self);
        let kept_raw = raw_path.clone();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<std::result::Result<(), String>>();
        std::thread::spawn(move || {
            let capture = match source.start(&spec) {
                Ok(c) => {
                    let _ = ready_tx.send(Ok(()));
                    c
                }
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = std::fs::remove_file(&pp);
                    if let Some(raw) = &raw_path {
                        let _ = std::fs::remove_file(part_path_for(raw));
                    }
                    let _ = ready_tx.send(Err(format!("{e:#}")));
                    return;
                }
            };
            let mut error: Option<String> = None;
            let mut last_level = Instant::now();
            loop {
                if stop_rx.try_recv().is_ok() {
                    break;
                }
                match capture.rx.recv_timeout(Duration::from_millis(100)) {
                    Ok(CaptureEvent::Samples(s)) => {
                        let p = peak(&s);
                        // decay slowly so the meter is readable
                        level.set(p.max(level.get() * 0.8));
                        let mut bytes = Vec::with_capacity(s.len() * 4);
                        for v in &s {
                            bytes.extend_from_slice(&v.to_le_bytes());
                        }
                        if let Err(e) = stdin.write_all(&bytes) {
                            error = Some(format!("writing to ffmpeg failed: {e}"));
                            break;
                        }
                    }
                    Ok(CaptureEvent::Error(e)) => {
                        error = Some(format!("audio device error: {e}"));
                        break;
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
                if last_level.elapsed() >= Duration::from_millis(100) {
                    let _ = events.send(Event::Level { level: level.get() });
                    last_level = Instant::now();
                }
            }
            drop(capture); // stops capture
            drop(stdin); // lets ffmpeg finish the file
            let status = child.wait();
            let stderr = read_stderr(&mut child);
            if error.is_none() {
                match status {
                    Ok(s) if s.success() => {}
                    Ok(s) => error = Some(format!("ffmpeg exited with {s}: {stderr}")),
                    Err(e) => error = Some(format!("waiting for ffmpeg failed: {e}")),
                }
            }
            let path = match std::fs::rename(&pp, &fp) {
                Ok(()) => fp.clone(),
                Err(e) => {
                    error.get_or_insert(format!("renaming {} failed: {e}", pp.display()));
                    pp.clone()
                }
            };
            let raw_path = raw_path.map(|raw| {
                let part = part_path_for(&raw);
                match std::fs::rename(&part, &raw) {
                    Ok(()) => raw,
                    Err(e) => {
                        error.get_or_insert(format!("renaming {} failed: {e}", part.display()));
                        part
                    }
                }
            });
            let size_bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            let finished = FinishedRecording {
                name: path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default(),
                path,
                format,
                started_at: String::new(),
                finished_at: chrono::Local::now().to_rfc3339(),
                duration_seconds: (started.elapsed().as_secs_f64() * 10.0).round() / 10.0,
                size_bytes,
                reason: if error.is_some() {
                    StopReason::Error
                } else {
                    StopReason::Requested
                },
                error,
                voice_cleanup,
                raw_path,
                warning: thread_warning,
            };
            level.set(0.0);
            let failed = finished.error.is_some();
            let _ = done_tx.send(finished);
            // A recording that ended by itself (the device went away, ffmpeg
            // died) is closed here; nobody else will come to stop it.
            if failed {
                if let Some(me) = me.upgrade() {
                    runtime.spawn(async move {
                        if me.started_instant() == Some(started) {
                            let _ = me.stop_with(StopReason::Error).await;
                        }
                    });
                }
            }
        });

        match ready_rx.recv_timeout(Duration::from_secs(15)) {
            Ok(Ok(())) => {}
            Ok(Err(e)) => bail!("{e}"),
            Err(_) => bail!("timed out opening the audio input"),
        }

        // Watch for the maximum length and for capture errors.
        let max = self
            .max_override
            .lock()
            .unwrap()
            .unwrap_or_else(|| Duration::from_secs(cfg.max_minutes as u64 * 60));
        let limited = self.max_override.lock().unwrap().is_some() || cfg.max_minutes > 0;
        let me = self.clone();
        tokio::spawn(async move {
            if limited {
                tokio::time::sleep(max).await;
                if me.is_recording() && me.started_instant().map(|s| s == started).unwrap_or(false)
                {
                    if let Err(e) = me.stop_with(StopReason::MaxLength).await {
                        tracing::warn!("automatic stop failed: {e:#}");
                    }
                }
            }
        });

        Ok(Active {
            final_path,
            part_path,
            format,
            started_wall: now,
            started,
            stop_tx,
            done_rx,
            warning,
            voice_cleanup,
            raw_path: kept_raw,
        })
    }

    fn started_instant(&self) -> Option<Instant> {
        self.inner
            .lock()
            .unwrap()
            .active
            .as_ref()
            .map(|a| a.started)
    }

    /// Stops recording. If idle, does nothing. Returns (status, finished recording if one ended).
    pub async fn stop(self: &Arc<Self>) -> Result<(Status, Option<FinishedRecording>)> {
        self.stop_with(StopReason::Requested).await
    }

    pub async fn stop_with(
        self: &Arc<Self>,
        reason: StopReason,
    ) -> Result<(Status, Option<FinishedRecording>)> {
        let _guard = self.op.lock().await;
        let active = self.inner.lock().unwrap().active.take();
        let Some(a) = active else {
            return Ok((self.status(), None));
        };
        let _ = a.stop_tx.send(());
        let mut fin = match a.done_rx.await {
            Ok(f) => f,
            Err(_) => bail!("the recording thread ended without a result"),
        };
        fin.started_at = a.started_wall.to_rfc3339();
        if fin.reason != StopReason::Error {
            fin.reason = reason;
        }
        let _ = a.format;
        let _ = &a.part_path;
        {
            let mut inner = self.inner.lock().unwrap();
            inner.last_recording = Some(fin.clone());
            inner.last_error = fin.error.clone().or(fin.warning.clone());
        }
        let _ = self.events.send(Event::Finished {
            recording: fin.clone(),
        });
        self.emit_state();
        self.sync_monitor_soon();
        let sent = if fin.reason == StopReason::Error {
            self.webhook(
                WebhookEvent::RecordingFailed,
                serde_json::json!({"error": fin.error, "recording": fin}),
            )
        } else {
            self.webhook(
                WebhookEvent::RecordingFinished,
                serde_json::json!({"recording": fin}),
            )
        };
        // The program is about to end: give the webhook a moment to go out.
        if let (StopReason::Shutdown, Some(sent)) = (reason, sent) {
            let _ = tokio::time::timeout(Duration::from_secs(5), sent).await;
        }
        Ok((self.status(), Some(fin)))
    }

    /// The names of the files being written now.
    fn busy_names(&self) -> Vec<String> {
        let inner = self.inner.lock().unwrap();
        let Some(a) = &inner.active else {
            return Vec::new();
        };
        let mut v = vec![file_name(&a.final_path), file_name(&a.part_path)];
        if let Some(raw) = &a.raw_path {
            v.push(file_name(raw));
            v.push(file_name(&part_path_for(raw)));
        }
        v
    }

    /// Where a recording is, by its name as listed by `recordings`.
    pub fn recording_path(&self, name: &str) -> std::result::Result<PathBuf, FileError> {
        let ext = Path::new(name)
            .extension()
            .and_then(|x| x.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if name.contains(['/', '\\']) || name.starts_with('.') || !AUDIO.contains(&ext.as_str()) {
            return Err(FileError::NotFound);
        }
        let path = self.config().output_dir.join(name);
        if !path.is_file() {
            return Err(FileError::NotFound);
        }
        Ok(path)
    }

    /// Deletes a recording. The one being made now is refused.
    pub fn delete_recording(&self, name: &str) -> std::result::Result<(), FileError> {
        if self.busy_names().iter().any(|b| b == name) {
            return Err(FileError::Busy);
        }
        let path = self.recording_path(name)?;
        std::fs::remove_file(&path)
            .map_err(|e| FileError::Other(anyhow!("deleting {}: {e}", path.display())))
    }

    pub fn recordings(&self) -> Result<Vec<RecordingEntry>> {
        let dir = self.config().output_dir;
        let mut out = Vec::new();
        if !dir.exists() {
            return Ok(out);
        }
        for e in std::fs::read_dir(&dir)? {
            let e = e?;
            let path = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            let ext = path
                .extension()
                .and_then(|x| x.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if !AUDIO.contains(&ext.as_str()) || !path.is_file() {
                continue;
            }
            let md = e.metadata()?;
            let modified: chrono::DateTime<chrono::Local> =
                md.modified().unwrap_or(SystemTime::UNIX_EPOCH).into();
            out.push(RecordingEntry {
                partial: name.contains(".part."),
                name,
                path,
                size_bytes: md.len(),
                modified: modified.to_rfc3339(),
            });
        }
        out.sort_by(|a, b| b.modified.cmp(&a.modified));
        Ok(out)
    }

    /// Finds files left as .part by a crash or power loss and makes them usable again.
    pub fn recover_partials(&self) -> Vec<PathBuf> {
        let dir = self.config().output_dir;
        let mut recovered = Vec::new();
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return recovered;
        };
        for e in entries.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            let Some(idx) = name.rfind(".part.") else {
                continue;
            };
            let ext = &name[idx + 6..];
            if !["wav", "flac", "mp3"].contains(&ext) {
                continue;
            }
            if ext == "wav" {
                if let Err(err) = repair_wav(&p) {
                    tracing::warn!("could not repair {}: {err:#}", p.display());
                    continue;
                }
            }
            let target_base = format!("{}{}", &name[..idx], &name[idx + 5..]);
            let mut target = dir.join(&target_base);
            let mut n = 2;
            while target.exists() {
                let stem = target_base.trim_end_matches(&format!(".{ext}"));
                target = dir.join(format!("{stem}-recovered-{n}.{ext}"));
                n += 1;
            }
            match std::fs::rename(&p, &target) {
                Ok(()) => {
                    tracing::info!("recovered {} as {}", p.display(), target.display());
                    recovered.push(target);
                }
                Err(err) => tracing::warn!("could not rename {}: {err}", p.display()),
            }
        }
        recovered
    }
}

const AUDIO: [&str; 3] = ["wav", "flac", "mp3"];

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default()
}

fn capture_spec(cfg: &Config) -> CaptureSpec {
    CaptureSpec {
        device: cfg.device.clone(),
        channels: cfg.channels,
        sample_rate: cfg.sample_rate,
        input_channels: cfg.input_channels.clone(),
    }
}

fn read_stderr(child: &mut Child) -> String {
    use std::io::Read;
    let mut s = String::new();
    if let Some(mut e) = child.stderr.take() {
        let _ = e.read_to_string(&mut s);
    }
    s.trim().to_string()
}

fn codec_args(cfg: &Config) -> Vec<String> {
    match cfg.format {
        Format::Wav => vec!["-c:a".into(), "pcm_s16le".into()],
        Format::Flac => vec!["-c:a".into(), "flac".into()],
        Format::Mp3 => vec![
            "-c:a".into(),
            "libmp3lame".into(),
            "-b:a".into(),
            format!("{}k", cfg.mp3_bitrate_kbps),
        ],
    }
}

/// "x/2026-12-20.wav" -> "x/2026-12-20-raw.wav"
pub fn raw_path_for(final_path: &Path) -> PathBuf {
    let ext = final_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("wav");
    let stem = final_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("recording");
    final_path.with_file_name(format!("{stem}-raw.{ext}"))
}

/// "x/2026-12-20.wav" -> "x/2026-12-20.part.wav"
pub fn part_path_for(final_path: &Path) -> PathBuf {
    let ext = final_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("wav");
    let stem = final_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("recording");
    final_path.with_file_name(format!("{stem}.part.{ext}"))
}

/// Fixes the RIFF and data chunk sizes of a WAV file from its actual length.
pub fn repair_wav(path: &Path) -> Result<()> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)?;
    let len = f.metadata()?.len();
    if len < 44 {
        bail!("too short to be a WAV file");
    }
    let mut head = vec![0u8; len.min(4096) as usize];
    f.read_exact(&mut head)?;
    if &head[0..4] != b"RIFF" || &head[8..12] != b"WAVE" {
        bail!("not a RIFF/WAVE file");
    }
    let mut pos = 12usize;
    let mut data_size_pos = None;
    while pos + 8 <= head.len() {
        let id = &head[pos..pos + 4];
        let size = u32::from_le_bytes(head[pos + 4..pos + 8].try_into().unwrap()) as usize;
        if id == b"data" {
            data_size_pos = Some(pos + 4);
            break;
        }
        pos += 8 + size + (size & 1);
    }
    let Some(dsp) = data_size_pos else {
        bail!("no data chunk found")
    };
    let data_len = (len - (dsp as u64 + 4)).min(u32::MAX as u64) as u32;
    let riff_len = (len - 8).min(u32::MAX as u64) as u32;
    f.seek(SeekFrom::Start(4))?;
    f.write_all(&riff_len.to_le_bytes())?;
    f.seek(SeekFrom::Start(dsp as u64))?;
    f.write_all(&data_len.to_le_bytes())?;
    f.flush()?;
    Ok(())
}

/// Finds ffmpeg: the configured path, then beside this program, then on PATH.
pub fn find_ffmpeg(configured: &str) -> Result<PathBuf> {
    let exe_name = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    if !configured.is_empty() {
        let p = PathBuf::from(configured);
        if p.is_file() {
            return Ok(p);
        }
        bail!("ffmpeg_path {configured:?} is not a file");
    }
    if let Ok(exe) = std::env::current_exe() {
        let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
        if let Some(dir) = exe.parent() {
            // Beside the program: a plain `ffmpeg`, or the copy bundled with the
            // desktop app, named `vivavox-ffmpeg` so a Linux package does not
            // overwrite the system's /usr/bin/ffmpeg.
            let bundled = if cfg!(windows) {
                "vivavox-ffmpeg.exe"
            } else {
                "vivavox-ffmpeg"
            };
            for name in [exe_name, bundled] {
                let p = dir.join(name);
                if p.is_file() {
                    return Ok(p);
                }
            }
        }
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let p = dir.join(exe_name);
            if p.is_file() {
                return Ok(p);
            }
        }
    }
    bail!("ffmpeg not found: set ffmpeg_path in the config, put ffmpeg beside vivavox, or install it on PATH")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn part_names() {
        assert_eq!(
            part_path_for(Path::new("/a/b.wav")),
            PathBuf::from("/a/b.part.wav")
        );
    }

    #[test]
    fn wav_repair_fixes_sizes() {
        let dir = std::env::temp_dir().join(format!("vivavox-wav-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("x.wav");
        let mut v = Vec::new();
        v.extend_from_slice(b"RIFF");
        v.extend_from_slice(&0u32.to_le_bytes());
        v.extend_from_slice(b"WAVE");
        v.extend_from_slice(b"fmt ");
        v.extend_from_slice(&16u32.to_le_bytes());
        v.extend_from_slice(&[1, 0, 1, 0, 0x80, 0x3e, 0, 0, 0, 0x7d, 0, 0, 2, 0, 16, 0]);
        v.extend_from_slice(b"data");
        v.extend_from_slice(&0u32.to_le_bytes());
        v.extend_from_slice(&[0u8; 1000]);
        std::fs::write(&p, &v).unwrap();
        repair_wav(&p).unwrap();
        let r = std::fs::read(&p).unwrap();
        assert_eq!(
            u32::from_le_bytes(r[4..8].try_into().unwrap()) as usize,
            r.len() - 8
        );
        assert_eq!(u32::from_le_bytes(r[40..44].try_into().unwrap()), 1000);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
