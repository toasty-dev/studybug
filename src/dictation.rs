use crate::config::DictationConfig;
use anyhow::{Context, Result, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, Stream, StreamConfig};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};

const SAMPLE_RATE: u32 = 16_000;

pub struct Recorder {
    stream: Stream,
    samples: Arc<Mutex<Vec<f32>>>,
    sample_rate: u32,
    channels: u16,
}

pub fn start() -> Result<Recorder> {
    let host = cpal::default_host();
    let device = host
        .default_input_device()
        .context("no microphone input device was found")?;
    let supported = device
        .default_input_config()
        .context("reading the microphone configuration")?;
    let sample_format = supported.sample_format();
    let sample_rate = supported.sample_rate();
    let channels = supported.channels();
    let config: StreamConfig = supported.into();
    let samples = Arc::new(Mutex::new(Vec::new()));
    let target = Arc::clone(&samples);
    let error = |error| eprintln!("microphone error: {error}");
    let stream = match sample_format {
        SampleFormat::F32 => device.build_input_stream(
            config,
            move |data: &[f32], _| push(data, &target),
            error,
            None,
        )?,
        SampleFormat::I16 => device.build_input_stream(
            config,
            move |data: &[i16], _| push(data, &target),
            error,
            None,
        )?,
        SampleFormat::I32 => device.build_input_stream(
            config,
            move |data: &[i32], _| push(data, &target),
            error,
            None,
        )?,
        SampleFormat::U16 => device.build_input_stream(
            config,
            move |data: &[u16], _| push(data, &target),
            error,
            None,
        )?,
        other => bail!("microphone sample format {other} is not supported"),
    };
    stream.play().context("starting microphone capture")?;
    Ok(Recorder {
        stream,
        samples,
        sample_rate,
        channels,
    })
}

impl Recorder {
    pub fn stop(self) -> Vec<f32> {
        drop(self.stream);
        let samples = self
            .samples
            .lock()
            .map_or_else(|_| Vec::new(), |data| data.clone());
        let mono = if self.channels <= 1 {
            samples
        } else {
            let channels = usize::from(self.channels);
            samples
                .chunks(channels)
                .map(|frame| frame.iter().sum::<f32>() / channels as f32)
                .collect()
        };
        resample(&mono, self.sample_rate, SAMPLE_RATE)
    }
}

fn push<T: Sample>(data: &[T], target: &Arc<Mutex<Vec<f32>>>)
where
    f32: FromSample<T>,
{
    let Ok(mut samples) = target.lock() else {
        return;
    };
    samples.extend(data.iter().map(|sample| f32::from_sample(*sample)));
}

fn resample(samples: &[f32], from: u32, to: u32) -> Vec<f32> {
    if samples.is_empty() || from == 0 {
        return Vec::new();
    }
    if from == to {
        return samples.to_owned();
    }
    let ratio = f64::from(from) / f64::from(to);
    let length = (samples.len() as f64 / ratio).floor() as usize;
    let mut out = Vec::with_capacity(length);
    for index in 0..length {
        let position = index as f64 * ratio;
        let left = position.floor() as usize;
        let right = (left + 1).min(samples.len() - 1);
        let fraction = (position - left as f64) as f32;
        let value = samples[left] * (1.0 - fraction) + samples[right] * fraction;
        out.push(value);
    }
    out
}

pub fn transcribe(samples: &[f32], config: &DictationConfig) -> Result<String> {
    if samples.is_empty() {
        bail!("the recording was empty");
    }
    let path = std::env::temp_dir().join(format!(
        "studybug-dictation-{}-{}.wav",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |value| value.as_nanos())
    ));
    write_wav(&path, samples).context("writing the dictation recording")?;
    let command = config
        .command
        .replace("{audio}", &shell_quote(&path))
        .replace("{model}", &shell_quote(Path::new(&config.model)));
    let result = Command::new("sh")
        .args(["-c", &command])
        .output()
        .with_context(|| {
            format!(
                "starting the dictation engine; install Phonon or set [dictation].command (tried: {command})"
            )
        });
    let _ = fs::remove_file(&path);
    let output = result?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        bail!(
            "dictation engine failed: {}",
            if error.trim().is_empty() {
                "no error output".to_owned()
            } else {
                error.chars().take(500).collect()
            }
        );
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if text.is_empty() {
        bail!("dictation returned no text");
    }
    Ok(text)
}

fn shell_quote(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', "'\\''"))
}

fn write_wav(path: &Path, samples: &[f32]) -> Result<()> {
    let data_len = u32::try_from(samples.len().saturating_mul(2)).unwrap_or(u32::MAX);
    let mut bytes = Vec::with_capacity(44 + data_len as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&data_len.saturating_add(36).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16_u32.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    bytes.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    bytes.extend_from_slice(&2_u16.to_le_bytes());
    bytes.extend_from_slice(&16_u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_len.to_le_bytes());
    for sample in samples {
        let value = (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16;
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    fs::write(path, bytes).with_context(|| format!("writing {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resamples_to_sixteen_kilohertz() {
        let samples = vec![0.0; 48_000];
        let resampled = resample(&samples, 48_000, 16_000);
        assert!(resampled.len().abs_diff(16_000) <= 1);
    }

    #[test]
    fn runs_a_configured_transcription_command() {
        let config = DictationConfig {
            command: "printf 'hello from phonon'".to_owned(),
            ..DictationConfig::default()
        };
        let text = transcribe(&[0.0; 320], &config).unwrap();
        assert_eq!(text, "hello from phonon");
    }
}
