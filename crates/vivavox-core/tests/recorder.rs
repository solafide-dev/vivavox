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
