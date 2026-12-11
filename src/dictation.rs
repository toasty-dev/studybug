use crate::config::DictationConfig;
use anyhow::{Context, Result, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, Stream, StreamConfig};
use futures_util::{SinkExt, StreamExt};
use std::fs;
use std::net::TcpStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::oneshot;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;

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
    pub fn source(&self) -> Arc<Mutex<Vec<f32>>> {
        Arc::clone(&self.samples)
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn channels(&self) -> u16 {
        self.channels
    }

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

pub enum StreamEvent {
    Partial(String),
    Finished(Result<String, String>),
}

pub struct StreamHandle {
    stop: Option<oneshot::Sender<bool>>,
}

impl StreamHandle {
    pub fn stop(mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(true);
        }
    }
}

impl Drop for StreamHandle {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(false);
        }
    }
}

pub fn ensure_server(config: &DictationConfig) -> Result<Option<Child>> {
    let Some(port) = stream_port(&config.stream_url) else {
        return Ok(None);
    };
    if TcpStream::connect_timeout(
        &format!("127.0.0.1:{port}")
            .parse()
            .context("invalid stream address")?,
        Duration::from_millis(200),
    )
    .is_ok()
    {
        return Ok(None);
    }
    if config.serve_command.trim().is_empty() {
        bail!("dictation stream server is not running and no serve_command is configured");
    }
    let command = config
        .serve_command
        .replace("{model}", &shell_quote(Path::new(&config.model)));
    let mut shell_command = shell(&command);
    shell_command.stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = shell_command
        .spawn()
        .with_context(|| format!("starting the Phonon server: {command}"))?;
    for _ in 0..20 {
        if TcpStream::connect_timeout(
            &format!("127.0.0.1:{port}")
                .parse()
                .context("invalid stream address")?,
            Duration::from_millis(100),
        )
        .is_ok()
        {
            return Ok(Some(child));
        }
        if let Some(status) = child.try_wait().context("checking the Phonon server")?
            && !status.success()
        {
            bail!("the Phonon server exited before it was ready");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(Some(child))
}

pub fn start_stream(
    config: &DictationConfig,
    source: Arc<Mutex<Vec<f32>>>,
    sample_rate: u32,
    channels: u16,
    events: impl Fn(StreamEvent) + Send + Sync + 'static,
) -> Result<StreamHandle> {
    if config.stream_url.trim().is_empty() {
        bail!("dictation stream_url is empty");
    }
    let url = config.stream_url.clone();
    let (stop_tx, stop_rx) = oneshot::channel();
    let handle = tokio::runtime::Handle::current();
    handle.spawn(async move {
        let result = run_stream(url, source, sample_rate, channels, stop_rx, &events).await;
        events(StreamEvent::Finished(result));
    });
    Ok(StreamHandle {
        stop: Some(stop_tx),
    })
}

async fn run_stream(
    url: String,
    source: Arc<Mutex<Vec<f32>>>,
    sample_rate: u32,
    channels: u16,
    mut stop_rx: oneshot::Receiver<bool>,
    events: &(impl Fn(StreamEvent) + Send + Sync + 'static),
) -> Result<String, String> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(600);
    let socket = loop {
        match connect_async(&url).await {
            Ok((socket, _)) => break socket,
            Err(_) if tokio::time::Instant::now() < deadline => {
                let wait = tokio::time::sleep(Duration::from_millis(500));
                tokio::select! {
                    () = wait => {}
                    signal = &mut stop_rx => {
                        return if signal.unwrap_or(false) {
                            Err("dictation stopped before the stream was ready".to_owned())
                        } else {
                            Ok(String::new())
                        };
                    }
                }
            }
            Err(error) => {
                return Err(format!("connecting to the Phonon stream: {error}"));
            }
        }
    };
    let (mut writer, mut reader) = socket.split();
    writer
        .send(Message::Text(
            r#"{"sample_rate":16000,"format":"pcm_f32le"}"#.into(),
        ))
        .await
        .map_err(|error| format!("starting the Phonon stream: {error}"))?;
    let mut sent = 0_usize;
    let mut finals = Vec::new();
    let mut done = None;
    let mut interval = tokio::time::interval(Duration::from_millis(120));
    loop {
        tokio::select! {
            _ = interval.tick() => {
                let snapshot = source.lock().map_or_else(|_| Vec::new(), |data| data.clone());
                let pcm = mono_16k(&snapshot, channels, sample_rate);
                if pcm.len() > sent {
                    let mut bytes = Vec::with_capacity((pcm.len() - sent) * 4);
                    for sample in &pcm[sent..] {
                        bytes.extend_from_slice(&sample.to_le_bytes());
                    }
                    sent = pcm.len();
                    if writer.send(Message::Binary(bytes.into())).await.is_err() {
                        break;
                    }
                }
            }
            signal = &mut stop_rx => {
                let finish = signal.unwrap_or(false);
                if !finish {
                    let _ = writer.close().await;
                    return Ok(String::new());
                }
                let _ = writer.send(Message::Text(r#"{"type":"end"}"#.into())).await;
                break;
            }
            message = reader.next() => {
                let Some(message) = message else { break; };
                let message = message.map_err(|error| format!("reading the Phonon stream: {error}"))?;
                if let Message::Text(text) = message {
                    handle_stream_message(&text, events, &mut finals, &mut done)?;
                }
            }
        }
    }
    let timeout = tokio::time::sleep(Duration::from_secs(10));
    tokio::pin!(timeout);
    loop {
        tokio::select! {
            () = &mut timeout => break,
            message = reader.next() => {
                let Some(message) = message else { break; };
                let Ok(message) = message else { break; };
                if let Message::Text(text) = message {
                    handle_stream_message(&text, events, &mut finals, &mut done)?;
                }
            }
        }
    }
    if let Some(text) = done {
        if text.trim().is_empty() {
            return Err("dictation returned no text".to_owned());
        }
        return Ok(text);
    }
    let text = finals.join(" ").trim().to_owned();
    if text.is_empty() {
        Err("dictation returned no text".to_owned())
    } else {
        Ok(text)
    }
}

fn live_transcript(finals: &[String], partial: &str) -> String {
    let mut text = String::new();
    for segment in finals
        .iter()
        .map(String::as_str)
        .chain(std::iter::once(partial))
    {
        let segment = segment.trim();
        if segment.is_empty() {
            continue;
        }
        if !text.is_empty() && !text.ends_with(char::is_whitespace) {
            text.push(' ');
        }
        text.push_str(segment);
    }
    text
}

fn handle_stream_message(
    text: &str,
    events: &(impl Fn(StreamEvent) + Send + Sync + 'static),
    finals: &mut Vec<String>,
    done: &mut Option<String>,
) -> Result<(), String> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|error| format!("invalid Phonon message: {error}"))?;
    match value.get("type").and_then(serde_json::Value::as_str) {
        Some("partial") => {
            if let Some(text) = value.get("text").and_then(serde_json::Value::as_str) {
                events(StreamEvent::Partial(live_transcript(finals, text)));
            }
        }
        Some("final") => {
            if let Some(text) = value.get("text").and_then(serde_json::Value::as_str)
                && !text.trim().is_empty()
            {
                finals.push(text.trim().to_owned());
                events(StreamEvent::Partial(live_transcript(finals, "")));
            }
        }
        Some("done") => {
            if let Some(text) = value.get("text").and_then(serde_json::Value::as_str) {
                *done = Some(text.to_owned());
                if !text.is_empty() {
                    events(StreamEvent::Partial(text.to_owned()));
                }
            }
        }
        Some("error") => {
            let message = value
                .get("message")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("unknown Phonon stream error");
            return Err(message.to_owned());
        }
        _ => {}
    }
    Ok(())
}

fn stream_port(url: &str) -> Option<u16> {
    let authority = url.split("://").nth(1)?.split('/').next()?;
    authority.rsplit_once(':')?.1.parse().ok()
}

fn mono_16k(samples: &[f32], channels: u16, sample_rate: u32) -> Vec<f32> {
    let mono = if channels <= 1 {
        samples.to_owned()
    } else {
        let channels = usize::from(channels);
        samples
            .chunks(channels)
            .map(|frame| frame.iter().sum::<f32>() / channels as f32)
            .collect()
    };
    resample(&mono, sample_rate, SAMPLE_RATE)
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
    let result = shell(&command).output().with_context(|| {
        format!(
            "starting the dictation engine; set [dictation].command or check the bundled Phonon wrapper (tried: {command})"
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

fn add_tools_path(command: &mut Command) {
    let Some(tools) = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(|parent| parent.join("tools")))
        .filter(|path| path.is_dir())
    else {
        return;
    };
    let mut paths = vec![tools];
    if let Some(current) = std::env::var_os("PATH") {
        paths.extend(std::env::split_paths(&current));
    }
    if let Ok(path) = std::env::join_paths(paths) {
        command.env("PATH", path);
    }
}

#[cfg(windows)]
fn shell(script: &str) -> Command {
    let mut command = Command::new("cmd");
    command.args(["/C", script]);
    add_tools_path(&mut command);
    command
}

#[cfg(not(windows))]
fn shell(script: &str) -> Command {
    let mut command = Command::new("sh");
    command.args(["-c", script]);
    add_tools_path(&mut command);
    command
}

#[cfg(windows)]
fn shell_quote(path: &Path) -> String {
    format!("\"{}\"", path.display().to_string().replace('"', "\"\""))
}

#[cfg(not(windows))]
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

    #[tokio::test]
    #[ignore = "requires a local Phonon server and STUDYBUG_PHONON_TEST_AUDIO"]
    async fn live_stream_smoke() {
        let path = std::env::var("STUDYBUG_PHONON_TEST_AUDIO").unwrap();
        let bytes = fs::read(path).unwrap();
        let (chunks, _) = bytes.as_chunks::<4>();
        let samples: Vec<f32> = chunks
            .iter()
            .map(|chunk| f32::from_le_bytes(*chunk))
            .collect();
        let source = Arc::new(Mutex::new(Vec::new()));
        let (tx, rx) = std::sync::mpsc::channel();
        let config = DictationConfig::default();
        let handle = start_stream(&config, Arc::clone(&source), 16_000, 1, move |event| {
            let _ = tx.send(event);
        })
        .unwrap();
        source.lock().unwrap().extend_from_slice(&samples);
        tokio::time::sleep(Duration::from_secs(3)).await;
        handle.stop();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        loop {
            if let Ok(event) = rx.try_recv() {
                match event {
                    StreamEvent::Partial(text) => eprintln!("partial: {text}"),
                    StreamEvent::Finished(Ok(text)) => {
                        assert_ne!(text.trim(), "");
                        return;
                    }
                    StreamEvent::Finished(Err(error)) => panic!("{error}"),
                }
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for the stream"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    #[test]
    fn live_transcript_keeps_finalized_segments() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut finals = Vec::new();
        let mut done = None;
        let events = move |event| {
            tx.send(event).unwrap();
        };
        handle_stream_message(
            r#"{"type":"partial","text":"Hello there."}"#,
            &events,
            &mut finals,
            &mut done,
        )
        .unwrap();
        handle_stream_message(
            r#"{"type":"final","text":"Hello there."}"#,
            &events,
            &mut finals,
            &mut done,
        )
        .unwrap();
        handle_stream_message(
            r#"{"type":"partial","text":"123 123"}"#,
            &events,
            &mut finals,
            &mut done,
        )
        .unwrap();
        let mut partials = Vec::new();
        while let Ok(event) = rx.try_recv() {
            if let StreamEvent::Partial(text) = event {
                partials.push(text);
            }
        }
        assert_eq!(
            partials.last().map(String::as_str),
            Some("Hello there. 123 123")
        );
    }

    #[test]
    fn runs_a_configured_transcription_command() {
        let config = DictationConfig {
            command: "echo hello from phonon".to_owned(),
            ..DictationConfig::default()
        };
        let text = transcribe(&[0.0; 320], &config).unwrap();
        assert_eq!(text, "hello from phonon");
    }
}
