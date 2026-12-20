//! Audio sources. The recorder only sees the AudioSource trait, so tests and
//! machines without a sound card can use FakeSource instead of a real device.

use anyhow::{anyhow, bail, Context, Result};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone, Serialize)]
pub struct DeviceInfo {
    pub name: String,
    pub is_default: bool,
    pub channels: Option<u16>,
    pub sample_rates: Vec<u32>,
}

#[derive(Debug, Clone)]
pub struct CaptureSpec {
    /// Empty means the default device.
    pub device: String,
    pub channels: u16,
    pub sample_rate: u32,
}

/// What a running capture sends to the recorder.
pub enum CaptureEvent {
    /// Interleaved samples, one f32 per sample, in -1.0..=1.0.
    Samples(Vec<f32>),
    Error(String),
}

/// A running capture. Dropping it stops the capture.
pub struct Capture {
    pub rx: Receiver<CaptureEvent>,
    // Not necessarily Send (macOS cpal streams are not); the capture stays on the thread that opened it.
    _guard: Box<dyn std::any::Any>,
}

pub trait AudioSource: Send + Sync {
    fn list_devices(&self) -> Result<Vec<DeviceInfo>>;
    fn start(&self, spec: &CaptureSpec) -> Result<Capture>;
    /// A short name for status output.
    fn kind(&self) -> &'static str;
}

/// Shared peak level (0.0..=1.0), stored as f32 bits.
#[derive(Clone, Default)]
pub struct LevelMeter(Arc<AtomicU32>);

impl LevelMeter {
    pub fn set(&self, v: f32) {
        self.0.store(v.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }
    pub fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }
}

pub fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0f32, |m, s| m.max(s.abs()))
}

// ---------------------------------------------------------------- real devices

pub struct CpalSource;

fn device_name(d: &cpal::Device) -> String {
    use cpal::traits::DeviceTrait;
    d.name().unwrap_or_else(|_| "unknown".into())
}

impl AudioSource for CpalSource {
    fn kind(&self) -> &'static str {
        "device"
    }

    fn list_devices(&self) -> Result<Vec<DeviceInfo>> {
        use cpal::traits::{DeviceTrait, HostTrait};
        let host = cpal::default_host();
        let default = host.default_input_device().map(|d| device_name(&d));
        let mut out = Vec::new();
        for d in host.input_devices().context("listing input devices")? {
            let name = device_name(&d);
            let mut channels = None;
            let mut rates = Vec::new();
            if let Ok(cfgs) = d.supported_input_configs() {
                for c in cfgs {
                    channels = Some(channels.unwrap_or(0).max(c.channels()));
                    for r in [
                        8_000, 16_000, 22_050, 32_000, 44_100, 48_000, 88_200, 96_000,
                    ] {
                        if c.min_sample_rate().0 <= r
                            && r <= c.max_sample_rate().0
                            && !rates.contains(&r)
                        {
                            rates.push(r);
                        }
                    }
                }
            }
            rates.sort_unstable();
            out.push(DeviceInfo {
                is_default: default.as_deref() == Some(name.as_str()),
                name,
                channels,
                sample_rates: rates,
            });
        }
        Ok(out)
    }

    fn start(&self, spec: &CaptureSpec) -> Result<Capture> {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        let host = cpal::default_host();
        let device = if spec.device.is_empty() {
            host.default_input_device()
                .ok_or_else(|| anyhow!("no default input device"))?
        } else {
            host.input_devices()?
                .find(|d| device_name(d) == spec.device)
                .ok_or_else(|| anyhow!("input device {:?} not found", spec.device))?
        };

        // Prefer a config with the requested rate and at least the requested channels.
        let mut chosen: Option<cpal::SupportedStreamConfig> = None;
        for c in device
            .supported_input_configs()
            .context("reading device formats")?
        {
            if c.channels() >= spec.channels
                && c.min_sample_rate().0 <= spec.sample_rate
                && spec.sample_rate <= c.max_sample_rate().0
            {
                let better = match &chosen {
                    None => true,
                    // fewer channels is closer to what was asked; float is preferred
                    Some(b) => {
                        c.channels() < b.channels()
                            || (c.channels() == b.channels()
                                && c.sample_format() == cpal::SampleFormat::F32
                                && b.sample_format() != cpal::SampleFormat::F32)
                    }
                };
                if better {
                    chosen = Some(c.with_sample_rate(cpal::SampleRate(spec.sample_rate)));
                }
            }
        }
        let supported = chosen.ok_or_else(|| {
            anyhow!(
                "device {:?} does not support {} Hz with {} channel(s); see GET /devices",
                device_name(&device),
                spec.sample_rate,
                spec.channels
            )
        })?;
        let in_channels = supported.channels() as usize;
        let out_channels = spec.channels as usize;
        let format = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();

        let (tx, rx) = sync_channel::<CaptureEvent>(64);
        let err_tx = tx.clone();
        let on_err = move |e: cpal::StreamError| {
            let _ = err_tx.try_send(CaptureEvent::Error(e.to_string()));
        };

        macro_rules! build {
            ($t:ty, $conv:expr) => {{
                let tx = tx.clone();
                device.build_input_stream(
                    &config,
                    move |data: &[$t], _: &cpal::InputCallbackInfo| {
                        let f: Vec<f32> = data.iter().map(|s| $conv(*s)).collect();
                        let _ = tx.try_send(CaptureEvent::Samples(convert_channels(
                            &f,
                            in_channels,
                            out_channels,
                        )));
                    },
                    on_err,
                    None,
                )
            }};
        }

        let stream = match format {
            cpal::SampleFormat::F32 => build!(f32, |s: f32| s),
            cpal::SampleFormat::I16 => build!(i16, |s: i16| s as f32 / 32768.0),
            cpal::SampleFormat::U16 => build!(u16, |s: u16| (s as f32 - 32768.0) / 32768.0),
            cpal::SampleFormat::I32 => build!(i32, |s: i32| s as f32 / 2147483648.0),
            other => bail!(
                "unsupported sample format {:?} on device {:?}",
                other,
                device_name(&device)
            ),
        }
        .context("opening the input stream")?;
        stream.play().context("starting the input stream")?;
        Ok(Capture {
            rx,
            _guard: Box::new(stream),
        })
    }
}

/// Maps interleaved audio with from channels to to channels:
/// same count passes through, more channels are mixed down to mono or take the
/// first channels, and mono is copied to every output channel.
pub fn convert_channels(input: &[f32], from: usize, to: usize) -> Vec<f32> {
    if from == to || from == 0 {
        return input.to_vec();
    }
    let frames = input.len() / from;
    let mut out = Vec::with_capacity(frames * to);
    for f in 0..frames {
        let frame = &input[f * from..(f + 1) * from];
        if to == 1 {
            out.push(frame.iter().sum::<f32>() / from as f32);
        } else if from == 1 {
            for _ in 0..to {
                out.push(frame[0]);
            }
        } else {
            for c in 0..to {
                out.push(frame[c.min(from - 1)]);
            }
        }
    }
    out
}

// ---------------------------------------------------------------- fake source

/// A source that makes a sine tone in real time. For tests and machines with no
/// sound card. Device name "fake-missing" fails, to exercise error paths.
pub struct FakeSource {
    pub frequency: f32,
    pub amplitude: f32,
}

impl Default for FakeSource {
    fn default() -> Self {
        Self {
            frequency: 440.0,
            amplitude: 0.5,
        }
    }
}

struct StopFlag(Arc<AtomicBool>);
impl Drop for StopFlag {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

impl AudioSource for FakeSource {
    fn kind(&self) -> &'static str {
        "fake"
    }

    fn list_devices(&self) -> Result<Vec<DeviceInfo>> {
        Ok(vec![DeviceInfo {
            name: "Fake tone".into(),
            is_default: true,
            channels: Some(2),
            sample_rates: vec![8_000, 16_000, 22_050, 32_000, 44_100, 48_000, 96_000],
        }])
    }

    fn start(&self, spec: &CaptureSpec) -> Result<Capture> {
        if spec.device == "fake-missing" {
            bail!("input device \"fake-missing\" not found");
        }
        let (tx, rx): (SyncSender<CaptureEvent>, _) = sync_channel(64);
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let (rate, channels, freq, amp) = (
            spec.sample_rate,
            spec.channels as usize,
            self.frequency,
            self.amplitude,
        );
        std::thread::spawn(move || {
            let chunk = (rate / 20) as usize; // 50 ms
            let mut n: u64 = 0;
            let start = std::time::Instant::now();
            while !flag.load(Ordering::SeqCst) {
                let mut buf = Vec::with_capacity(chunk * channels);
                for _ in 0..chunk {
                    let t = n as f32 / rate as f32;
                    let s = amp * (2.0 * std::f32::consts::PI * freq * t).sin();
                    for _ in 0..channels {
                        buf.push(s);
                    }
                    n += 1;
                }
                if tx.send(CaptureEvent::Samples(buf)).is_err() {
                    break;
                }
                let due = start + Duration::from_secs_f64(n as f64 / rate as f64);
                if let Some(wait) = due.checked_duration_since(std::time::Instant::now()) {
                    std::thread::sleep(wait);
                }
            }
        });
        Ok(Capture {
            rx,
            _guard: Box::new(StopFlag(stop)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_conversion() {
        let m = convert_channels(&[0.1, 0.3, 0.2, 0.4], 2, 1);
        assert!((m[0] - 0.2).abs() < 1e-6 && (m[1] - 0.3).abs() < 1e-6);
        assert_eq!(
            convert_channels(&[0.5, 0.6], 1, 2),
            vec![0.5, 0.5, 0.6, 0.6]
        );
        assert_eq!(convert_channels(&[0.5, 0.6], 2, 2), vec![0.5, 0.6]);
    }

    #[test]
    fn fake_source_produces_samples() {
        let s = FakeSource::default();
        let c = s
            .start(&CaptureSpec {
                device: String::new(),
                channels: 1,
                sample_rate: 8000,
            })
            .unwrap();
        match c.rx.recv_timeout(Duration::from_secs(2)).unwrap() {
            CaptureEvent::Samples(v) => assert_eq!(v.len(), 400),
            CaptureEvent::Error(e) => panic!("{e}"),
        }
    }
}
