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
    /// Which of the device's inputs to take, counted from 1. Empty means the first ones.
    pub input_channels: Vec<u16>,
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
    /// The sample rate `start` will deliver for this spec: the one asked for, or
    /// the nearest the device can do.
    fn capture_rate(&self, spec: &CaptureSpec) -> Result<u32> {
        Ok(spec.sample_rate)
    }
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

    fn capture_rate(&self, spec: &CaptureSpec) -> Result<u32> {
        let device = find_device(&spec.device)?;
        Ok(choose_format(&device, spec)?.sample_rate().0)
    }

    fn start(&self, spec: &CaptureSpec) -> Result<Capture> {
        use cpal::traits::{DeviceTrait, StreamTrait};
        let device = find_device(&spec.device)?;
        let supported = choose_format(&device, spec)?;
        let in_channels = supported.channels() as usize;
        let out_channels = spec.channels as usize;
        let picks = spec.input_channels.clone();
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
                        let _ = tx.try_send(CaptureEvent::Samples(route_channels(
                            &f,
                            in_channels,
                            &picks,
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

fn find_device(name: &str) -> Result<cpal::Device> {
    use cpal::traits::HostTrait;
    let host = cpal::default_host();
    if name.is_empty() {
        host.default_input_device()
            .ok_or_else(|| anyhow!("no default input device"))
    } else {
        host.input_devices()?
            .find(|d| device_name(d) == name)
            .ok_or_else(|| anyhow!("input device {name:?} not found"))
    }
}

/// One format a device offers, reduced to what the choice depends on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FormatOption {
    pub channels: u16,
    pub min_rate: u32,
    pub max_rate: u32,
    pub float: bool,
}

/// Picks the format closest to what was asked: index into `options`, and the
/// sample rate to open it at. A device with too few inputs for the ones named is
/// an error. Otherwise, in order: enough channels, the nearest sample rate, no
/// more channels than needed, float samples. A mono microphone asked for stereo,
/// or a device that cannot do the rate asked for, is still opened; the recorder
/// fits the audio to the file.
pub fn pick_format(
    options: &[FormatOption],
    channels: u16,
    sample_rate: u32,
    input_channels: &[u16],
) -> Result<(usize, u32)> {
    let need = input_channels.iter().copied().max().unwrap_or(channels);
    let most = options.iter().map(|o| o.channels).max().unwrap_or(0);
    if options.is_empty() {
        bail!("the device offers no input formats");
    }
    if !input_channels.is_empty() && most < need {
        bail!("input {need} was asked for, but the device has only {most}");
    }
    let key = |o: &FormatOption| {
        let rate = sample_rate.clamp(o.min_rate, o.max_rate);
        (
            o.channels < need,
            rate.abs_diff(sample_rate),
            o.channels.abs_diff(need),
            !o.float,
        )
    };
    let (i, o) = options
        .iter()
        .enumerate()
        .min_by_key(|(_, o)| key(o))
        .expect("not empty");
    Ok((i, sample_rate.clamp(o.min_rate, o.max_rate)))
}

fn choose_format(device: &cpal::Device, spec: &CaptureSpec) -> Result<cpal::SupportedStreamConfig> {
    use cpal::traits::DeviceTrait;
    let ranges: Vec<cpal::SupportedStreamConfigRange> = device
        .supported_input_configs()
        .context("reading device formats")?
        .filter(|c| {
            matches!(
                c.sample_format(),
                cpal::SampleFormat::F32
                    | cpal::SampleFormat::I16
                    | cpal::SampleFormat::U16
                    | cpal::SampleFormat::I32
            )
        })
        .collect();
    let options: Vec<FormatOption> = ranges
        .iter()
        .map(|c| FormatOption {
            channels: c.channels(),
            min_rate: c.min_sample_rate().0,
            max_rate: c.max_sample_rate().0,
            float: c.sample_format() == cpal::SampleFormat::F32,
        })
        .collect();
    let (i, rate) = pick_format(
        &options,
        spec.channels,
        spec.sample_rate,
        &spec.input_channels,
    )
    .with_context(|| format!("device {:?}", device_name(device)))?;
    Ok(ranges[i].with_sample_rate(cpal::SampleRate(rate)))
}

/// Takes the inputs named in `picks` (counted from 1) out of interleaved audio
/// with `from` channels, then fits them to `to` channels. With no picks, the
/// first channels are used.
pub fn route_channels(input: &[f32], from: usize, picks: &[u16], to: usize) -> Vec<f32> {
    if picks.is_empty() || from == 0 {
        return convert_channels(input, from, to);
    }
    let mut picked = Vec::with_capacity(input.len() / from * picks.len());
    for frame in input.chunks_exact(from) {
        for p in picks {
            picked.push(frame.get(*p as usize - 1).copied().unwrap_or(0.0));
        }
    }
    convert_channels(&picked, picks.len(), to)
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
/// sound card. Device name "fake-missing" fails, and "fake-dies" reports a device
/// error after half a second, to exercise error paths. It has
/// four inputs; when inputs are chosen by number, input n is quieter by a factor
/// of n, so a test can tell them apart.
pub const FAKE_INPUTS: u16 = 4;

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
            channels: Some(FAKE_INPUTS),
            sample_rates: vec![8_000, 16_000, 22_050, 32_000, 44_100, 48_000, 96_000],
        }])
    }

    fn start(&self, spec: &CaptureSpec) -> Result<Capture> {
        if spec.device == "fake-missing" {
            bail!("input device \"fake-missing\" not found");
        }
        let picks = spec.input_channels.clone();
        if let Some(most) = picks.iter().max().filter(|m| **m > FAKE_INPUTS) {
            bail!("input {most} was asked for, but the device has only {FAKE_INPUTS}");
        }
        let inputs = if picks.is_empty() {
            spec.channels as usize
        } else {
            FAKE_INPUTS as usize
        };
        let out_channels = spec.channels as usize;
        let dies = spec.device == "fake-dies";
        let (tx, rx): (SyncSender<CaptureEvent>, _) = sync_channel(64);
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let (rate, freq, amp) = (spec.sample_rate, self.frequency, self.amplitude);
        std::thread::spawn(move || {
            let chunk = (rate / 20) as usize; // 50 ms
            let mut n: u64 = 0;
            let start = std::time::Instant::now();
            while !flag.load(Ordering::SeqCst) {
                let mut buf = Vec::with_capacity(chunk * inputs);
                for _ in 0..chunk {
                    let t = n as f32 / rate as f32;
                    let s = amp * (2.0 * std::f32::consts::PI * freq * t).sin();
                    for c in 0..inputs {
                        buf.push(if picks.is_empty() {
                            s
                        } else {
                            s / (c + 1) as f32
                        });
                    }
                    n += 1;
                }
                if dies && start.elapsed() > Duration::from_millis(500) {
                    let _ = tx.send(CaptureEvent::Error("the fake device died".into()));
                    break;
                }
                let buf = route_channels(&buf, inputs, &picks, out_channels);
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
    fn routes_chosen_inputs() {
        // two frames of four inputs
        let x = [0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8];
        assert_eq!(route_channels(&x, 4, &[3], 1), vec![0.3, 0.7]);
        assert_eq!(route_channels(&x, 4, &[3], 2), vec![0.3, 0.3, 0.7, 0.7]);
        assert_eq!(route_channels(&x, 4, &[4, 2], 2), vec![0.4, 0.2, 0.8, 0.6]);
        let mix = route_channels(&x, 4, &[1, 3], 1);
        assert!((mix[0] - 0.2).abs() < 1e-6 && (mix[1] - 0.6).abs() < 1e-6);
        assert_eq!(route_channels(&x, 4, &[], 2), vec![0.1, 0.2, 0.5, 0.6]);
    }

    #[test]
    fn picks_the_closest_format() {
        let o = |channels, min_rate, max_rate, float| FormatOption {
            channels,
            min_rate,
            max_rate,
            float,
        };
        // exact match, float preferred
        let opts = [o(2, 44_100, 48_000, false), o(2, 44_100, 48_000, true)];
        assert_eq!(pick_format(&opts, 2, 48_000, &[]).unwrap(), (1, 48_000));
        // a mono microphone asked for stereo is still opened
        let mono = [o(1, 48_000, 48_000, false)];
        assert_eq!(pick_format(&mono, 2, 48_000, &[]).unwrap(), (0, 48_000));
        // a device that cannot do the rate gives its nearest
        let cd = [o(2, 44_100, 44_100, true)];
        assert_eq!(pick_format(&cd, 2, 48_000, &[]).unwrap(), (0, 44_100));
        // inputs 3 and 4 need the eight-input format, not the stereo one
        let desk = [o(2, 48_000, 48_000, true), o(8, 48_000, 48_000, true)];
        assert_eq!(pick_format(&desk, 2, 48_000, &[3, 4]).unwrap(), (1, 48_000));
        assert_eq!(pick_format(&desk, 2, 48_000, &[]).unwrap(), (0, 48_000));
        // an input the device does not have is an error
        let e = pick_format(&desk, 1, 48_000, &[9]).unwrap_err();
        assert!(e.to_string().contains("only 8"), "{e}");
    }

    #[test]
    fn fake_source_produces_samples() {
        let s = FakeSource::default();
        let c = s
            .start(&CaptureSpec {
                device: String::new(),
                channels: 1,
                sample_rate: 8000,
                input_channels: Vec::new(),
            })
            .unwrap();
        match c.rx.recv_timeout(Duration::from_secs(2)).unwrap() {
            CaptureEvent::Samples(v) => assert_eq!(v.len(), 400),
            CaptureEvent::Error(e) => panic!("{e}"),
        }
    }
}
