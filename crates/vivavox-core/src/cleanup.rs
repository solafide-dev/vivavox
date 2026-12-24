//! The opt-in voice clean-up: an ffmpeg filter chain run while recording.

use anyhow::{bail, Context, Result};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The noise filter's trained model; see assets/README.md for where it is from.
const MODEL: &[u8] = include_bytes!("../assets/voice-cleanup.rnnn");
const MODEL_NAME: &str = "voice-cleanup.rnnn";

/// In order: cut rumble below the voice; take out background noise, leaving a
/// tenth of the original in so it sounds natural; gently even out loud and quiet;
/// and hold peaks below full scale (-1 dB). Nothing here raises the level: setting
/// the loudness is left to whatever uses the recording.
///
/// The model is named without a folder, and ffmpeg is run from the folder it is in,
/// because a Windows path (`C:\...`) needs fragile escaping inside a filter.
pub const FILTERS: &str = "highpass=f=80,\
    arnndn=m=voice-cleanup.rnnn:mix=0.9,\
    acompressor=threshold=0.1:ratio=2.5:attack=15:release=250:knee=4:makeup=1,\
    alimiter=limit=0.89:attack=5:release=50:level=disabled";

/// Puts the model in `dir` and runs a moment of silence through the filters, so a
/// problem (an ffmpeg without them, say) shows before the recording and not in it.
/// Returns the folder ffmpeg has to be run from.
pub fn prepare(ffmpeg: &Path, dir: &Path, sample_rate: u32, channels: u16) -> Result<PathBuf> {
    let dir = std::path::absolute(dir)?;
    let model = dir.join(MODEL_NAME);
    if std::fs::read(&model).ok().as_deref() != Some(MODEL) {
        std::fs::write(&model, MODEL).with_context(|| format!("writing {}", model.display()))?;
    }
    let mut cmd = Command::new(ffmpeg);
    cmd.current_dir(&dir)
        .args(["-hide_banner", "-loglevel", "error", "-f", "f32le"])
        .args(["-ar", &sample_rate.to_string()])
        .args(["-ac", &channels.to_string()])
        .args(["-i", "pipe:0", "-af", FILTERS, "-f", "null", "-"])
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
    let tenth_of_a_second = sample_rate as usize / 10 * channels as usize * 4;
    if let Some(mut stdin) = child.stdin.take() {
        // Fails when ffmpeg has already given up; its own message says why.
        let _ = stdin.write_all(&vec![0u8; tenth_of_a_second]);
    }
    let out = child.wait_with_output()?;
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(dir)
}
