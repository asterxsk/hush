use std::f32::consts::PI;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, Sample, SampleFormat, Stream, StreamConfig};
use hound::WavReader;
use serde::Serialize;
#[cfg(target_os = "windows")]
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
#[cfg(target_os = "windows")]
use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender};
#[cfg(target_os = "windows")]
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};

use crate::history::SAMPLE_RATE_HZ;
use crate::settings::SoundTheme;

const MARIMBA_START_WAV: &[u8] = include_bytes!("../assets/sounds/marimba_start.wav");
const MARIMBA_STOP_WAV: &[u8] = include_bytes!("../assets/sounds/marimba_stop.wav");
const POP_START_WAV: &[u8] = include_bytes!("../assets/sounds/pop_start.wav");
const POP_STOP_WAV: &[u8] = include_bytes!("../assets/sounds/pop_stop.wav");
const SOFT_START_WAV: &[u8] = include_bytes!("../assets/sounds/soft_start.wav");
const SOFT_STOP_WAV: &[u8] = include_bytes!("../assets/sounds/soft_stop.wav");
const TICK_START_WAV: &[u8] = include_bytes!("../assets/sounds/tick_start.wav");
const TICK_STOP_WAV: &[u8] = include_bytes!("../assets/sounds/tick_stop.wav");

#[derive(Debug, Clone, Serialize)]
pub struct InputDeviceInfo {
    pub name: String,
    pub channels: usize,
    pub is_default: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct OutputDeviceInfo {
    pub name: String,
    pub is_default: bool,
}

fn device_name(dev: &Device) -> Option<String> {
    dev.description()
        .ok()
        .map(|d| d.name().trim().to_string())
        .filter(|n| !n.is_empty())
}

pub fn list_input_devices() -> Vec<InputDeviceInfo> {
    let host = cpal::default_host();
    let default_name = host.default_input_device().and_then(|d| device_name(&d));
    let Ok(devices) = host.input_devices() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for dev in devices {
        let Some(name) = device_name(&dev) else {
            continue;
        };
        let channels = dev
            .default_input_config()
            .map(|c| c.channels() as usize)
            .unwrap_or(1)
            .max(1);
        let is_default = default_name.as_deref() == Some(name.as_str());
        if !out.iter().any(|x: &InputDeviceInfo| x.name == name) {
            out.push(InputDeviceInfo {
                name,
                channels,
                is_default,
            });
        }
    }
    out
}

pub fn list_output_devices() -> Vec<OutputDeviceInfo> {
    let host = cpal::default_host();
    let default_name = host.default_output_device().and_then(|d| device_name(&d));
    let Ok(devices) = host.output_devices() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for dev in devices {
        let Some(name) = device_name(&dev) else {
            continue;
        };
        let is_default = default_name.as_deref() == Some(name.as_str());
        if !out.iter().any(|x: &OutputDeviceInfo| x.name == name) {
            out.push(OutputDeviceInfo { name, is_default });
        }
    }
    out
}

fn find_input_device(preferred_name: Option<&str>) -> Option<Device> {
    let host = cpal::default_host();
    if let Some(target) = preferred_name
        && let Ok(mut devs) = host.input_devices()
        && let Some(found) = devs.find(|d| device_name(d).as_deref() == Some(target))
    {
        return Some(found);
    }
    host.default_input_device()
}

fn find_output_device(preferred_name: Option<&str>) -> Option<Device> {
    let host = cpal::default_host();
    if let Some(target) = preferred_name
        && let Ok(mut devs) = host.output_devices()
        && let Some(found) = devs.find(|d| device_name(d).as_deref() == Some(target))
    {
        return Some(found);
    }
    host.default_output_device()
}

struct SystemMuteGuard {
    muted_by_us: bool,
}

impl SystemMuteGuard {
    fn engage() -> Self {
        let muted = set_default_render_mute(true).unwrap_or(false);
        Self { muted_by_us: muted }
    }
}

impl Drop for SystemMuteGuard {
    fn drop(&mut self) {
        if self.muted_by_us {
            let _ = restore_default_render_unmute();
        }
    }
}

#[cfg(target_os = "windows")]
fn set_default_render_mute(target_mute: bool) -> Result<bool, ()> {
    unsafe {
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        let should_uninit = hr.is_ok();
        let res = (|| {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|_| ())?;
            let device = enumerator
                .GetDefaultAudioEndpoint(eRender, eConsole)
                .map_err(|_| ())?;
            let endpoint_vol: IAudioEndpointVolume =
                device.Activate(CLSCTX_ALL, None).map_err(|_| ())?;
            let already_muted = endpoint_vol.GetMute().map_err(|_| ())?.as_bool();
            if already_muted == target_mute {
                return Ok(false);
            }
            endpoint_vol
                .SetMute(target_mute, std::ptr::null())
                .map_err(|_| ())?;
            Ok(true)
        })();
        if should_uninit {
            CoUninitialize();
        }
        res
    }
}

#[cfg(target_os = "windows")]
fn restore_default_render_unmute() -> Result<(), ()> {
    unsafe {
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        let should_uninit = hr.is_ok();
        let res = (|| {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|_| ())?;
            let device = enumerator
                .GetDefaultAudioEndpoint(eRender, eConsole)
                .map_err(|_| ())?;
            let endpoint_vol: IAudioEndpointVolume =
                device.Activate(CLSCTX_ALL, None).map_err(|_| ())?;
            endpoint_vol.SetMute(false, std::ptr::null()).map_err(|_| ())
        })();
        if should_uninit {
            CoUninitialize();
        }
        res
    }
}

#[cfg(target_os = "macos")]
fn set_default_render_mute(target_mute: bool) -> Result<bool, ()> {
    use std::process::Command;

    let out = Command::new("osascript")
        .args(["-e", "output muted of (get volume settings)"])
        .output()
        .map_err(|_| ())?;
    if !out.status.success() {
        return Err(());
    }
    let already_muted = String::from_utf8_lossy(&out.stdout)
        .trim()
        .eq_ignore_ascii_case("true");
    if already_muted == target_mute {
        return Ok(false);
    }
    let script = if target_mute {
        "set volume with output muted"
    } else {
        "set volume without output muted"
    };
    let status = Command::new("osascript")
        .args(["-e", script])
        .status()
        .map_err(|_| ())?;
    if status.success() { Ok(true) } else { Err(()) }
}

#[cfg(target_os = "macos")]
fn restore_default_render_unmute() -> Result<(), ()> {
    let _ = set_default_render_mute(false)?;
    Ok(())
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn set_default_render_mute(target_mute: bool) -> Result<bool, ()> {
    use std::process::Command;

    // 1. PipeWire (wpctl)
    if let Ok(out) = Command::new("wpctl")
        .args(["get-volume", "@DEFAULT_AUDIO_SINK@"])
        .output()
        && out.status.success()
    {
        let already_muted = String::from_utf8_lossy(&out.stdout).contains("[MUTED]");
        if already_muted == target_mute {
            return Ok(false);
        }
        let val = if target_mute { "1" } else { "0" };
        let st = Command::new("wpctl")
            .args(["set-mute", "@DEFAULT_AUDIO_SINK@", val])
            .status()
            .map_err(|_| ())?;
        return if st.success() { Ok(true) } else { Err(()) };
    }

    // 2. PulseAudio (pactl)
    if let Ok(out) = Command::new("pactl")
        .args(["get-sink-mute", "@DEFAULT_SINK@"])
        .output()
        && out.status.success()
    {
        let already_muted = String::from_utf8_lossy(&out.stdout)
            .to_ascii_lowercase()
            .contains("yes");
        if already_muted == target_mute {
            return Ok(false);
        }
        let val = if target_mute { "1" } else { "0" };
        let st = Command::new("pactl")
            .args(["set-sink-mute", "@DEFAULT_SINK@", val])
            .status()
            .map_err(|_| ())?;
        return if st.success() { Ok(true) } else { Err(()) };
    }

    Err(())
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn restore_default_render_unmute() -> Result<(), ()> {
    let _ = set_default_render_mute(false)?;
    Ok(())
}

struct CaptureShared {
    recording: AtomicBool,
    samples: Mutex<Vec<f32>>,
    level_bits: Arc<AtomicU32>,
}

struct ActiveStream {
    _stream: Stream,
    sample_rate: u32,
    mic_name: Option<String>,
    channel: Option<usize>,
}

pub struct AudioCapture {
    shared: Arc<CaptureShared>,
    stream: Option<ActiveStream>,
    mute_guard: Option<SystemMuteGuard>,
}

impl AudioCapture {
    pub fn new(level_bits: Arc<AtomicU32>) -> Self {
        Self {
            shared: Arc::new(CaptureShared {
                recording: AtomicBool::new(false),
                samples: Mutex::new(Vec::new()),
                level_bits,
            }),
            stream: None,
            mute_guard: None,
        }
    }

    pub fn sync_warm_stream(
        &mut self,
        always_on: bool,
        mic_name: Option<&str>,
        channel: Option<usize>,
    ) {
        if self.shared.recording.load(Ordering::Relaxed) {
            return;
        }
        if always_on {
            let needs_rebuild = self.stream.as_ref().is_none_or(|s| {
                s.mic_name.as_deref() != mic_name || s.channel != channel
            });
            if needs_rebuild {
                self.stream = None;
                if let Ok(active) = build_capture_stream(
                    Arc::clone(&self.shared),
                    mic_name.map(String::from),
                    channel,
                ) {
                    let _ = active._stream.play();
                    self.stream = Some(active);
                }
            }
        } else {
            self.stream = None;
        }
    }

    pub fn start(
        &mut self,
        mic_name: Option<&str>,
        channel: Option<usize>,
        mute_system: bool,
    ) -> Result<(), String> {
        if let Ok(mut buf) = self.shared.samples.lock() {
            buf.clear();
        }
        self.shared
            .level_bits
            .store(0.0f32.to_bits(), Ordering::Relaxed);

        let needs_open = self.stream.as_ref().is_none_or(|s| {
            s.mic_name.as_deref() != mic_name || s.channel != channel
        });

        if needs_open {
            self.stream = None;
            let active = build_capture_stream(
                Arc::clone(&self.shared),
                mic_name.map(String::from),
                channel,
            )?;
            active
                ._stream
                .play()
                .map_err(|e| format!("Failed starting audio input stream: {e}"))?;
            self.stream = Some(active);
        }

        // Arm capture before muting system output so slow OS mute calls (osascript / wpctl / COM)
        // never drop the first syllables after pressing the hotkey.
        self.shared.recording.store(true, Ordering::SeqCst);
        if mute_system {
            self.mute_guard = Some(SystemMuteGuard::engage());
        }
        Ok(())
    }

    pub fn stop(&mut self, keep_warm: bool) -> Vec<f32> {
        self.shared.recording.store(false, Ordering::SeqCst);
        self.mute_guard = None;
        self.shared
            .level_bits
            .store(0.0f32.to_bits(), Ordering::Relaxed);

        let sample_rate = self
            .stream
            .as_ref()
            .map(|s| s.sample_rate)
            .unwrap_or(SAMPLE_RATE_HZ);

        if !keep_warm {
            self.stream = None;
        }

        let raw = if let Ok(mut buf) = self.shared.samples.lock() {
            std::mem::take(&mut *buf)
        } else {
            Vec::new()
        };

        resample_to_16k(&raw, sample_rate)
    }

    pub fn abort(&mut self, keep_warm: bool) {
        self.shared.recording.store(false, Ordering::SeqCst);
        self.mute_guard = None;
        self.shared
            .level_bits
            .store(0.0f32.to_bits(), Ordering::Relaxed);
        if let Ok(mut buf) = self.shared.samples.lock() {
            buf.clear();
        }
        if !keep_warm {
            self.stream = None;
        }
    }
}

fn build_capture_stream(
    shared: Arc<CaptureShared>,
    mic_name: Option<String>,
    channel: Option<usize>,
) -> Result<ActiveStream, String> {
    let device = find_input_device(mic_name.as_deref())
        .ok_or_else(|| "No microphone input device was found.".to_string())?;
    let supported = device
        .default_input_config()
        .map_err(|e| format!("Failed querying microphone format: {e}"))?;
    let sample_format = supported.sample_format();
    let config: StreamConfig = supported.config();
    let sample_rate = config.sample_rate;
    let channels = config.channels as usize;

    let err_fn = |err| {
        tracing::error!("Audio input stream error: {err}");
    };

    let stream = match sample_format {
        SampleFormat::F32 => {
            let sh = Arc::clone(&shared);
            device.build_input_stream(
                config,
                move |data: &[f32], _| push_samples(data, channels, channel, &sh),
                err_fn,
                None,
            )
        }
        SampleFormat::I16 => {
            let sh = Arc::clone(&shared);
            device.build_input_stream(
                config,
                move |data: &[i16], _| {
                    let floats: Vec<f32> = data.iter().map(|&s| f32::from_sample(s)).collect();
                    push_samples(&floats, channels, channel, &sh);
                },
                err_fn,
                None,
            )
        }
        SampleFormat::U16 => {
            let sh = Arc::clone(&shared);
            device.build_input_stream(
                config,
                move |data: &[u16], _| {
                    let floats: Vec<f32> = data.iter().map(|&s| f32::from_sample(s)).collect();
                    push_samples(&floats, channels, channel, &sh);
                },
                err_fn,
                None,
            )
        }
        SampleFormat::I32 => {
            let sh = Arc::clone(&shared);
            device.build_input_stream(
                config,
                move |data: &[i32], _| {
                    let floats: Vec<f32> = data.iter().map(|&s| f32::from_sample(s)).collect();
                    push_samples(&floats, channels, channel, &sh);
                },
                err_fn,
                None,
            )
        }
        other => {
            return Err(format!("Unsupported microphone sample format: {other:?}"));
        }
    }
    .map_err(|e| format!("Could not open microphone stream: {e}"))?;

    Ok(ActiveStream {
        _stream: stream,
        sample_rate,
        mic_name,
        channel,
    })
}

fn push_samples(
    interleaved: &[f32],
    channels: usize,
    selected_channel: Option<usize>,
    shared: &CaptureShared,
) {
    if !shared.recording.load(Ordering::Relaxed) {
        return;
    }
    let ch = channels.max(1);
    let mut sum_sq = 0.0f32;
    let mut count = 0usize;
    let mut locked = shared.samples.try_lock();

    if let Some(pick) = selected_channel.filter(|&c| c < ch) {
        for frame in interleaved.chunks(ch) {
            if let Some(&s) = frame.get(pick) {
                sum_sq += s * s;
                count += 1;
                if let Ok(buf) = &mut locked {
                    buf.push(s);
                }
            }
        }
    } else {
        for frame in interleaved.chunks(ch) {
            let avg = frame.iter().sum::<f32>() / frame.len().max(1) as f32;
            sum_sq += avg * avg;
            count += 1;
            if let Ok(buf) = &mut locked {
                buf.push(avg);
            }
        }
    }

    if count > 0 {
        let rms = (sum_sq / count as f32).sqrt();
        shared.level_bits.store(rms.to_bits(), Ordering::Relaxed);
    }
}

fn resample_to_16k(input: &[f32], src_rate: u32) -> Vec<f32> {
    if input.is_empty() {
        return Vec::new();
    }
    if src_rate == 0 || src_rate == SAMPLE_RATE_HZ {
        return input.to_vec();
    }

    let ratio = src_rate as f64 / SAMPLE_RATE_HZ as f64;
    let out_len = ((input.len() as f64) / ratio).floor() as usize;
    if out_len == 0 {
        return Vec::new();
    }

    let mut out = Vec::with_capacity(out_len);
    if ratio > 1.0 {
        // Windowed averaging when downsampling reduces aliasing cleanly for speech.
        let half_win = (ratio * 0.5).max(0.5);
        for i in 0..out_len {
            let center = i as f64 * ratio;
            let start = ((center - half_win).floor().max(0.0) as usize).min(input.len() - 1);
            let end = ((center + half_win).ceil() as usize).min(input.len());
            if end <= start {
                out.push(input[start]);
            } else {
                let sum: f32 = input[start..end].iter().sum();
                out.push(sum / (end - start) as f32);
            }
        }
    } else {
        for i in 0..out_len {
            let pos = i as f64 * ratio;
            let idx = (pos.floor() as usize).min(input.len() - 1);
            let next = (idx + 1).min(input.len() - 1);
            let frac = (pos - idx as f64) as f32;
            out.push(input[idx] * (1.0 - frac) + input[next] * frac);
        }
    }
    out
}

pub fn play_feedback_chime(
    theme: SoundTheme,
    is_start: bool,
    volume: f32,
    output_device: Option<String>,
) {
    let vol = volume.clamp(0.0, 1.0);
    if vol <= 0.001 {
        return;
    }
    thread::Builder::new()
        .name("hush-chime".to_string())
        .spawn(move || {
            let Some(dev) = find_output_device(output_device.as_deref()) else {
                return;
            };
            let Ok(supported) = dev.default_output_config() else {
                return;
            };
            let rate = supported.sample_rate();
            let pcm = decode_feedback_chime(theme, is_start, vol, rate);
            let _ = play_mono_blocking(&dev, supported, &pcm, &AtomicBool::new(false));
        })
        .ok();
}

fn feedback_wav_bytes(theme: SoundTheme, is_start: bool) -> &'static [u8] {
    match (theme, is_start) {
        (SoundTheme::Marimba, true) => MARIMBA_START_WAV,
        (SoundTheme::Marimba, false) => MARIMBA_STOP_WAV,
        (SoundTheme::Pop, true) => POP_START_WAV,
        (SoundTheme::Pop, false) => POP_STOP_WAV,
        (SoundTheme::Soft, true) => SOFT_START_WAV,
        (SoundTheme::Soft, false) => SOFT_STOP_WAV,
        (SoundTheme::Tick, true) => TICK_START_WAV,
        (SoundTheme::Tick, false) => TICK_STOP_WAV,
    }
}

fn decode_feedback_chime(
    theme: SoundTheme,
    is_start: bool,
    volume: f32,
    target_rate: u32,
) -> Vec<f32> {
    let bytes = feedback_wav_bytes(theme, is_start);
    let Ok(mut reader) = WavReader::new(Cursor::new(bytes)) else {
        return Vec::new();
    };
    let spec = reader.spec();
    let interleaved: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader
            .samples::<f32>()
            .filter_map(Result::ok)
            .map(|s| s.clamp(-1.0, 1.0))
            .collect(),
        hound::SampleFormat::Int => {
            let max_val = ((1i64 << spec.bits_per_sample.saturating_sub(1).clamp(1, 30)) - 1) as f32;
            reader
                .samples::<i32>()
                .filter_map(Result::ok)
                .map(|s| (s as f32 / max_val).clamp(-1.0, 1.0))
                .collect()
        }
    };
    if interleaved.is_empty() {
        return Vec::new();
    }

    let ch = (spec.channels as usize).max(1);
    let mut mono: Vec<f32> = if ch == 1 {
        interleaved
    } else {
        interleaved
            .chunks(ch)
            .map(|frame| frame.iter().sum::<f32>() / frame.len().max(1) as f32)
            .collect()
    };

    let gain = volume.clamp(0.0, 1.0);
    let len = mono.len();
    let fade_in = ((spec.sample_rate as usize * 3) / 1000).min(len / 4);
    let fade_out = ((spec.sample_rate as usize * 12) / 1000).min(len / 2);

    for (idx, sample) in mono.iter_mut().enumerate() {
        let mut s = *sample * gain;
        if fade_in > 0 && idx < fade_in {
            s *= (idx + 1) as f32 / fade_in as f32;
        }
        if fade_out > 0 && idx >= len - fade_out {
            let pos = idx - (len - fade_out);
            let frac = (pos + 1) as f32 / fade_out as f32;
            s *= 0.5 * (1.0 + (frac * PI).cos());
        }
        *sample = s;
    }

    if spec.sample_rate == 0 || target_rate == 0 {
        return mono;
    }
    resample_between(&mono, spec.sample_rate, target_rate)
}

pub struct HistoryAudioPlayer {
    stop_flag: Arc<AtomicBool>,
    pub playing_id: Option<String>,
    pub playing_gen: u64,
}

impl HistoryAudioPlayer {
    pub fn new() -> Self {
        Self {
            stop_flag: Arc::new(AtomicBool::new(false)),
            playing_id: None,
            playing_gen: 0,
        }
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        self.playing_id = None;
        self.playing_gen = self.playing_gen.wrapping_add(1);
    }

    pub fn play(
        &mut self,
        id: String,
        wav_path: PathBuf,
        output_device: Option<String>,
        on_finished: impl FnOnce(u64) + Send + 'static,
    ) -> Result<(), String> {
        self.stop();
        let generation = self.playing_gen;
        let stop = Arc::new(AtomicBool::new(false));
        self.stop_flag = Arc::clone(&stop);
        self.playing_id = Some(id);

        let mut reader = WavReader::open(&wav_path).map_err(|e| e.to_string())?;
        let spec = reader.spec();
        let samples_16k: Vec<f32> = match spec.sample_format {
            hound::SampleFormat::Float => reader.samples::<f32>().filter_map(Result::ok).collect(),
            hound::SampleFormat::Int => reader
                .samples::<i16>()
                .filter_map(Result::ok)
                .map(|s| s as f32 / i16::MAX as f32)
                .collect(),
        };
        let src_rate = spec.sample_rate;

        thread::Builder::new()
            .name("hush-playback".to_string())
            .spawn(move || {
                if let Some(dev) = find_output_device(output_device.as_deref())
                    && let Ok(supported) = dev.default_output_config()
                {
                    let out_rate = supported.sample_rate();
                    let resampled = resample_between(&samples_16k, src_rate, out_rate);
                    let _ = play_mono_blocking(&dev, supported, &resampled, &stop);
                }
                on_finished(generation);
            })
            .map_err(|e| e.to_string())?;

        Ok(())
    }
}

fn resample_between(input: &[f32], from_rate: u32, to_rate: u32) -> Vec<f32> {
    if input.is_empty() || from_rate == to_rate {
        return input.to_vec();
    }
    let ratio = from_rate as f64 / to_rate as f64;
    let out_len = ((input.len() as f64) / ratio).floor() as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 * ratio;
        let idx = (pos.floor() as usize).min(input.len() - 1);
        let next = (idx + 1).min(input.len() - 1);
        let frac = (pos - idx as f64) as f32;
        out.push(input[idx] * (1.0 - frac) + input[next] * frac);
    }
    out
}

fn play_mono_blocking(
    dev: &Device,
    supported: cpal::SupportedStreamConfig,
    mono: &[f32],
    stop: &AtomicBool,
) -> Result<(), String> {
    if mono.is_empty() {
        return Ok(());
    }
    let sample_format = supported.sample_format();
    let config = supported.config();
    let channels = config.channels as usize;
    let tail_silence = (config.sample_rate as usize / 4).max(4000);
    let mut padded = Vec::with_capacity(mono.len() + tail_silence);
    padded.extend_from_slice(mono);
    padded.resize(mono.len() + tail_silence, 0.0);
    let samples = Arc::new(padded);
    let cursor = Arc::new(AtomicU32::new(0));
    let done = Arc::new(AtomicBool::new(false));

    let cur_c = Arc::clone(&cursor);
    let done_c = Arc::clone(&done);
    let smp_c = Arc::clone(&samples);

    let err_fn = |_| {};
    let stream = match sample_format {
        SampleFormat::F32 => dev.build_output_stream(
            config,
            move |out: &mut [f32], _| write_out(out, channels, &smp_c, &cur_c, &done_c),
            err_fn,
            None,
        ),
        SampleFormat::I16 => dev.build_output_stream(
            config,
            move |out: &mut [i16], _| {
                let mut tmp = vec![0.0f32; out.len()];
                write_out(&mut tmp, channels, &smp_c, &cur_c, &done_c);
                for (dst, src) in out.iter_mut().zip(tmp) {
                    *dst = i16::from_sample(src);
                }
            },
            err_fn,
            None,
        ),
        SampleFormat::U16 => dev.build_output_stream(
            config,
            move |out: &mut [u16], _| {
                let mut tmp = vec![0.0f32; out.len()];
                write_out(&mut tmp, channels, &smp_c, &cur_c, &done_c);
                for (dst, src) in out.iter_mut().zip(tmp) {
                    *dst = u16::from_sample(src);
                }
            },
            err_fn,
            None,
        ),
        _ => return Err("Unsupported output format".to_string()),
    }
    .map_err(|e| e.to_string())?;

    stream.play().map_err(|e| e.to_string())?;
    while !done.load(Ordering::Relaxed) && !stop.load(Ordering::Relaxed) {
        thread::sleep(Duration::from_millis(18));
    }
    if !stop.load(Ordering::Relaxed) {
        thread::sleep(Duration::from_millis(40));
    }
    Ok(())
}

fn write_out(
    out: &mut [f32],
    channels: usize,
    samples: &[f32],
    cursor: &AtomicU32,
    done: &AtomicBool,
) {
    let ch = channels.max(1);
    let mut pos = cursor.load(Ordering::Relaxed) as usize;
    for frame in out.chunks_mut(ch) {
        let s = if pos < samples.len() {
            let v = samples[pos];
            pos += 1;
            v
        } else {
            done.store(true, Ordering::Relaxed);
            0.0
        };
        for slot in frame {
            *slot = s;
        }
    }
    cursor.store(pos as u32, Ordering::Relaxed);
}
