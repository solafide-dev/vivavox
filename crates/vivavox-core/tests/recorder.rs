mod common;
use common::*;
use std::time::Duration;
use vivavox_core::config::Format;
use vivavox_core::recorder::StopReason;

#[tokio::test]
async fn start_and_stop_are_idempotent() {
    let env = Env::new();
    let (_, started) = env.rec.start().await.unwrap();
    assert!(started);
    let first = env.rec.status().file.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let (s, started_again) = env.rec.start().await.unwrap();
    assert!(!started_again, "second start must do nothing");
    assert!(s.recording);
    assert_eq!(
        s.file.unwrap(),
        first,
        "second start must not open a new file"
    );

    let (_, fin) = env.rec.stop().await.unwrap();
    let fin = fin.expect("a recording finished");
    assert_eq!(fin.reason, StopReason::Requested);
    assert!(fin.path.exists());
    assert!(!env.rec.is_recording());

    let (s, fin2) = env.rec.stop().await.unwrap();
    assert!(fin2.is_none(), "stop while idle is a no-op");
    assert!(!s.recording);
    let files: Vec<_> = std::fs::read_dir(env.out()).unwrap().collect();
    assert_eq!(files.len(), 1);
}

#[tokio::test]
async fn produces_playable_files_in_every_format() {
    for (fmt, codec) in [
        (Format::Wav, "pcm_s16le"),
        (Format::Flac, "flac"),
        (Format::Mp3, "mp3"),
    ] {
        let env = Env::new();
        let mut c = env.rec.config();
        c.format = fmt;
        env.rec.set_config(c).unwrap();
        env.rec.start().await.unwrap();
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let (_, fin) = env.rec.stop().await.unwrap();
        let fin = fin.unwrap();
        assert!(fin.error.is_none(), "{:?}", fin.error);
        let probe = ffprobe(&fin.path);
        assert!(probe.contains(codec), "{fmt:?}: {probe}");
        assert!(probe.contains("sample_rate=16000"), "{probe}");
        let dur: f64 = probe
            .split("duration=")
            .nth(1)
            .and_then(|d| d.trim().parse().ok())
            .unwrap_or(0.0);
        assert!(dur > 0.8, "{fmt:?} duration {dur}: {probe}");
    }
}

#[tokio::test]
async fn stops_itself_at_max_length() {
    let env = Env::new();
    env.rec.set_max_override(Some(Duration::from_millis(1200)));
    env.rec.start().await.unwrap();
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert!(
        !env.rec.is_recording(),
        "should have stopped at the maximum length"
    );
    let last = env.rec.status().last_recording.unwrap();
    assert_eq!(last.reason, StopReason::MaxLength);
    assert!(last.path.exists());
}

#[tokio::test]
async fn refuses_to_start_without_disk_space() {
    let env = Env::new();
    let mut c = env.rec.config();
    c.min_free_mb = u64::MAX / 2 / 1024 / 1024;
    env.rec.set_config(c).unwrap();
    let e = env.rec.start().await.unwrap_err();
    assert!(format!("{e:#}").contains("not enough free space"));
    assert!(!env.rec.is_recording());
}

#[tokio::test]
async fn missing_device_is_an_error() {
    let env = Env::new();
    let mut c = env.rec.config();
    c.device = "fake-missing".into();
    env.rec.set_config(c).unwrap();
    assert!(env.rec.start().await.is_err());
    assert!(!env.rec.is_recording());
}

#[tokio::test]
async fn same_name_twice_does_not_overwrite() {
    let env = Env::new();
    let mut c = env.rec.config();
    c.filename_pattern = "fixed".into();
    env.rec.set_config(c).unwrap();
    for _ in 0..2 {
        env.rec.start().await.unwrap();
        tokio::time::sleep(Duration::from_millis(400)).await;
        env.rec.stop().await.unwrap();
    }
    assert!(env.out().join("fixed.wav").exists());
    assert!(env.out().join("fixed-2.wav").exists());
}

#[test]
fn recovers_partial_wav_left_by_a_crash() {
    let env = Env::new();
    std::fs::create_dir_all(env.out()).unwrap();
    // a WAV whose header sizes were never written (as after a crash)
    let mut v = Vec::new();
    v.extend_from_slice(b"RIFF");
    v.extend_from_slice(&0u32.to_le_bytes());
    v.extend_from_slice(b"WAVEfmt ");
    v.extend_from_slice(&16u32.to_le_bytes());
    v.extend_from_slice(&[1, 0, 1, 0]);
    v.extend_from_slice(&16_000u32.to_le_bytes());
    v.extend_from_slice(&32_000u32.to_le_bytes());
    v.extend_from_slice(&[2, 0, 16, 0]);
    v.extend_from_slice(b"data");
    v.extend_from_slice(&0u32.to_le_bytes());
    v.extend_from_slice(&vec![0u8; 32_000]);
    std::fs::write(env.out().join("crash.part.wav"), v).unwrap();
    let got = env.rec.recover_partials();
    assert_eq!(got.len(), 1);
    assert!(env.out().join("crash.wav").exists());
    let probe = ffprobe(&env.out().join("crash.wav"));
    assert!(probe.contains("duration=1.0"), "{probe}");
}

fn duration(path: &std::path::Path) -> f64 {
    let probe = ffprobe(path);
    probe
        .split("duration=")
        .nth(1)
        .and_then(|d| d.trim().parse().ok())
        .unwrap_or_else(|| panic!("no duration: {probe}"))
}

async fn record_with(
    env: &Env,
    change: impl FnOnce(&mut vivavox_core::config::Config),
) -> vivavox_core::recorder::FinishedRecording {
    let mut c = env.rec.config();
    c.filename_pattern = "sermon".into();
    change(&mut c);
    env.rec.set_config(c).unwrap();
    env.rec.start().await.unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let (_, fin) = env.rec.stop().await.unwrap();
    let fin = fin.unwrap();
    assert!(fin.error.is_none(), "{:?}", fin.error);
    fin
}

#[tokio::test]
async fn cleanup_is_off_by_default() {
    let env = Env::new();
    let fin = record_with(&env, |_| {}).await;
    assert!(!fin.voice_cleanup);
    assert!(fin.raw_path.is_none());
    assert_eq!(env.rec.recordings().unwrap().len(), 1);
}

#[tokio::test]
async fn cleanup_keeps_the_raw_recording_in_every_format() {
    for fmt in [Format::Wav, Format::Flac, Format::Mp3] {
        let env = Env::new();
        let fin = record_with(&env, |c| {
            c.format = fmt;
            c.voice_cleanup = true;
        })
        .await;
        assert!(fin.voice_cleanup, "{:?}", fin.warning);
        assert!(fin.warning.is_none());
        let raw = fin.raw_path.expect("the raw recording is kept by default");
        assert_eq!(
            raw,
            env.out().join(format!("sermon-raw.{}", fmt.extension()))
        );
        assert_ne!(
            std::fs::read(&fin.path).unwrap(),
            std::fs::read(&raw).unwrap()
        );
        // The filters work at 48 kHz; the file must still be at the rate asked for.
        assert!(ffprobe(&fin.path).contains("sample_rate=16000"));
        let (clean, raw) = (duration(&fin.path), duration(&raw));
        assert!(raw > 0.8, "{raw}");
        assert!((clean - raw).abs() < 0.1, "{fmt:?}: {clean} and {raw}");
        assert_eq!(env.rec.recordings().unwrap().len(), 2, "no .part left");
    }
}

#[tokio::test]
async fn cleanup_without_keeping_raw_writes_one_file() {
    let env = Env::new();
    let fin = record_with(&env, |c| {
        c.voice_cleanup = true;
        c.keep_raw = false;
    })
    .await;
    assert!(fin.voice_cleanup);
    assert!(fin.raw_path.is_none());
    assert_eq!(env.rec.recordings().unwrap().len(), 1);
}

#[tokio::test]
async fn an_existing_raw_recording_is_not_overwritten() {
    let env = Env::new();
    std::fs::create_dir_all(env.out()).unwrap();
    std::fs::write(env.out().join("sermon-raw.wav"), b"earlier").unwrap();
    let fin = record_with(&env, |c| c.voice_cleanup = true).await;
    assert_eq!(fin.name, "sermon-2.wav");
    assert_eq!(fin.raw_path.unwrap(), env.out().join("sermon-2-raw.wav"));
    assert_eq!(
        std::fs::read(env.out().join("sermon-raw.wav")).unwrap(),
        b"earlier"
    );
}

/// A clean-up that cannot run must not cost the recording.
#[tokio::test]
async fn records_without_cleanup_when_it_cannot_run() {
    let env = Env::new();
    // A folder where the model file belongs: it can be neither read nor written.
    std::fs::create_dir_all(env.dir.join("voice-cleanup.rnnn")).unwrap();
    let fin = record_with(&env, |c| c.voice_cleanup = true).await;
    assert!(!fin.voice_cleanup);
    assert!(fin.raw_path.is_none());
    assert!(fin.warning.unwrap().contains("without voice clean-up"));
    assert!(env.rec.status().last_error.is_some());
    assert!(duration(&fin.path) > 0.8);
}

async fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
    for _ in 0..100 {
        if ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("timed out waiting for {what}");
}

#[tokio::test]
async fn a_start_can_name_its_recording() {
    let env = Env::new();
    env.rec
        .start_named(Some("easter-{date}".into()))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
    let (_, fin) = env.rec.stop().await.unwrap();
    let name = fin.unwrap().name;
    assert!(
        name.starts_with("easter-20") && name.ends_with(".wav"),
        "{name}"
    );
    let e = env.rec.start_named(Some("a/b".into())).await.unwrap_err();
    assert!(format!("{e:#}").contains("name must not contain"), "{e:#}");
    assert!(!env.rec.is_recording());
}

#[tokio::test]
async fn the_level_shows_while_idle_only_when_someone_is_watching() {
    let env = Env::new();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!env.rec.status().monitoring, "nobody is watching");

    env.rec.listener_joined();
    wait_for("the level", || {
        let s = env.rec.status();
        s.monitoring && s.level > 0.1
    })
    .await;

    // Recording takes the input over, and gives it back afterwards.
    env.rec.start().await.unwrap();
    assert!(!env.rec.status().monitoring);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let (_, fin) = env.rec.stop().await.unwrap();
    assert!(fin.unwrap().error.is_none());
    wait_for("the level to come back", || env.rec.status().monitoring).await;

    let mut c = env.rec.config();
    c.monitor = false;
    env.rec.set_config(c).unwrap();
    wait_for("the level to go", || {
        let s = env.rec.status();
        !s.monitoring && s.level == 0.0
    })
    .await;

    let mut c = env.rec.config();
    c.monitor = true;
    env.rec.set_config(c).unwrap();
    wait_for("the level again", || env.rec.status().monitoring).await;
    env.rec.listener_left();
    wait_for("the input to be let go", || !env.rec.status().monitoring).await;
}

#[tokio::test]
async fn an_input_that_cannot_open_is_reported_while_idle() {
    let env = Env::new();
    let mut c = env.rec.config();
    c.device = "fake-missing".into();
    env.rec.set_config(c).unwrap();
    env.rec.listener_joined();
    wait_for("the input error", || {
        env.rec
            .status()
            .input_error
            .is_some_and(|e| e.contains("not found"))
    })
    .await;
    let mut c = env.rec.config();
    c.device = String::new();
    env.rec.set_config(c).unwrap();
    wait_for("the error to clear", || {
        let s = env.rec.status();
        s.input_error.is_none() && s.level > 0.1
    })
    .await;
    env.rec.listener_left();
}

#[tokio::test]
async fn chosen_inputs_are_the_ones_recorded() {
    // The fake device's input n is quieter by a factor of n; the tone peaks at 0.5.
    let env = Env::new();
    let mut c = env.rec.config();
    c.channels = 1;
    c.input_channels = vec![3];
    env.rec.set_config(c).unwrap();
    env.rec.start().await.unwrap();
    tokio::time::sleep(Duration::from_millis(600)).await;
    let level = env.rec.status().level;
    let (_, fin) = env.rec.stop().await.unwrap();
    assert!(fin.unwrap().error.is_none());
    assert!((level - 0.5 / 3.0).abs() < 0.02, "{level}");

    let mut c = env.rec.config();
    c.input_channels = vec![9];
    env.rec.set_config(c).unwrap();
    let e = env.rec.start().await.unwrap_err();
    assert!(format!("{e:#}").contains("only 4"), "{e:#}");
}

#[tokio::test]
async fn a_recording_whose_device_dies_is_closed_and_kept() {
    let env = Env::new();
    let mut c = env.rec.config();
    c.device = "fake-dies".into();
    env.rec.set_config(c).unwrap();
    env.rec.start().await.unwrap();
    wait_for("the recording to end by itself", || !env.rec.is_recording()).await;
    let s = env.rec.status();
    let last = s.last_recording.unwrap();
    assert_eq!(last.reason, StopReason::Error);
    assert!(last.error.unwrap().contains("died"));
    assert!(s.last_error.unwrap().contains("died"));
    assert!(duration(&last.path) > 0.2, "what was recorded is kept");
}

#[tokio::test]
async fn recordings_can_be_found_and_deleted_but_not_the_one_being_made() {
    use vivavox_core::recorder::FileError;
    let env = Env::new();
    let fin = record_with(&env, |c| c.voice_cleanup = true).await;
    assert!(matches!(
        env.rec.recording_path("nothing.wav"),
        Err(FileError::NotFound)
    ));
    for sneaky in ["../config.toml", "..\\config.toml", "/etc/passwd", ".wav"] {
        assert!(matches!(
            env.rec.recording_path(sneaky),
            Err(FileError::NotFound)
        ));
    }
    std::fs::write(env.out().join("notes.txt"), b"x").unwrap();
    assert!(matches!(
        env.rec.delete_recording("notes.txt"),
        Err(FileError::NotFound)
    ));
    assert_eq!(env.rec.recording_path(&fin.name).unwrap(), fin.path);

    env.rec.start().await.unwrap();
    let now = env.rec.status().file.unwrap();
    let now_name = now.file_name().unwrap().to_string_lossy().to_string();
    for busy in [
        now_name.clone(),
        now_name.replace(".wav", ".part.wav"),
        now_name.replace(".wav", "-raw.part.wav"),
    ] {
        assert!(
            matches!(env.rec.delete_recording(&busy), Err(FileError::Busy)),
            "{busy}"
        );
    }
    env.rec.delete_recording(&fin.name).unwrap();
    assert!(!fin.path.exists());
    env.rec.stop().await.unwrap();
    env.rec.delete_recording(&now_name).unwrap();
}

#[tokio::test]
async fn a_device_at_another_rate_still_gives_the_rate_asked_for() {
    use vivavox_core::source::{AudioSource, Capture, CaptureSpec, DeviceInfo, FakeSource};
    // A device that can only do 44.1 kHz, asked for 16 kHz.
    struct Cd(FakeSource);
    impl AudioSource for Cd {
        fn list_devices(&self) -> anyhow::Result<Vec<DeviceInfo>> {
            self.0.list_devices()
        }
        fn capture_rate(&self, _: &CaptureSpec) -> anyhow::Result<u32> {
            Ok(44_100)
        }
        fn start(&self, spec: &CaptureSpec) -> anyhow::Result<Capture> {
            let mut s = spec.clone();
            s.sample_rate = 44_100;
            self.0.start(&s)
        }
        fn kind(&self) -> &'static str {
            "fake"
        }
    }
    let env = Env::new();
    let rec = vivavox_core::recorder::Recorder::new(
        env.rec.config(),
        env.dir.join("config.toml"),
        std::sync::Arc::new(Cd(FakeSource::default())),
    );
    rec.start().await.unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let (_, fin) = rec.stop().await.unwrap();
    let fin = fin.unwrap();
    assert!(fin.error.is_none(), "{:?}", fin.error);
    assert!(ffprobe(&fin.path).contains("sample_rate=16000"));
    // Played at the wrong rate it would be 2.75 times as long.
    let d = duration(&fin.path);
    assert!((1.2..2.0).contains(&d), "{d}");
}

/// A settings file named without a folder (`--config my.toml`) once stopped the
/// clean-up from running, because the folder it keeps its model in had no name.
#[test]
fn a_bare_settings_file_name_is_given_its_folder() {
    let env = Env::new();
    let dir = env.dir.join("elsewhere");
    std::fs::create_dir_all(&dir).unwrap();
    let old = std::env::current_dir().unwrap();
    // Only this test changes the working folder, and only for these two lines.
    std::env::set_current_dir(&dir).unwrap();
    let built = vivavox_core::build(Some("my.toml".into()), vivavox_core::SourceKind::Fake);
    std::env::set_current_dir(old).unwrap();
    let (rec, path) = built.unwrap();
    assert!(path.is_absolute(), "{}", path.display());
    // Compared in their fullest form: the systems write the same folder differently.
    assert_eq!(
        rec.config_path().parent().unwrap().canonicalize().unwrap(),
        dir.canonicalize().unwrap()
    );
}
