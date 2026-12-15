use std::f32::consts::PI;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    Device, DeviceDescription, DeviceType, ErrorKind, InterfaceType, Sample, SampleFormat, Stream,
    StreamConfig,
};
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
#[cfg(target_os = "windows")]
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST};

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

const LIVE_SAMPLE_EPSILON: f32 = 1e-8;
const STREAM_ACTIVATION_TIMEOUT: Duration = Duration::from_secs(5);
const FAST_MIC_READY_TIMEOUT: Duration = Duration::from_millis(1200);
const SLOW_MIC_READY_TIMEOUT: Duration = Duration::from_secs(10);
const STARTUP_WARMUP_TIMEOUT: Duration = Duration::from_secs(12);

#[cfg(target_os = "windows")]
fn boost_audio_thread_priority() {
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
    }
}

#[cfg(not(target_os = "windows"))]
fn boost_audio_thread_priority() {}

fn is_bluetooth_device_info(interface_type: InterfaceType, name: &str) -> bool {
    if interface_type == InterfaceType::Bluetooth {
        return true;
    }
    let lower = name.to_ascii_lowercase();
    lower.contains("hands-free")
        || lower.contains("hfp")
        || lower.contains("bluetooth")
        || lower.contains("ag audio")
}

fn is_virtual_or_ai_device_info(
    interface_type: InterfaceType,
    device_type: DeviceType,
    name: &str,
) -> bool {
    if interface_type == InterfaceType::Virtual || device_type == DeviceType::Virtual {
        return true;
    }
    let lower = name.to_ascii_lowercase();
    lower.contains("nvidia broadcast")
        || lower.contains("rtx voice")
        || lower.contains("krisp")
        || lower.contains("voicemeeter")
        || lower.contains("vb-audio")
        || lower.contains("sonar")
        || lower.contains("steelseries")
        || lower.contains("wavelink")
        || lower.contains("elgato wave")
        || lower.contains("ai microphone")
        || lower.contains("virtual")
        || lower.contains("broadcast")
}

fn is_bluetooth_device(desc: Option<&DeviceDescription>) -> bool {
    desc.is_some_and(|d| is_bluetooth_device_info(d.interface_type(), d.name()))
}

fn is_slow_warmup_device(desc: Option<&DeviceDescription>) -> bool {
    desc.is_some_and(|d| {
        is_bluetooth_device_info(d.interface_type(), d.name())
            || is_virtual_or_ai_device_info(d.interface_type(), d.device_type(), d.name())
    })
}

fn capture_ready_fallback_timeout(is_slow_device: bool) -> Duration {
    if is_slow_device {
        SLOW_MIC_READY_TIMEOUT
    } else {
        FAST_MIC_READY_TIMEOUT
    }
}

fn chime_lead_in_ms(desc: Option<&DeviceDescription>) -> usize {
    if is_slow_warmup_device(desc) {
        140
    } else {
        60
    }
}

fn is_fatal_stream_error(kind: ErrorKind) -> bool {
    !matches!(
        kind,
        ErrorKind::Xrun | ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioStartState {
    /// Stream was already open and delivering live audio.
    Ready,
    /// Stream is warming up; `on_ready` will fire on the first live non-zero packet,
    /// or the caller should fall back to ready after `fallback_timeout`.
    Warming { fallback_timeout: Duration },
}

type ReadyCallback = Box<dyn FnOnce() + Send>;

struct CaptureShared {
    recording: AtomicBool,
    waiting_for_live: AtomicBool,
    ever_saw_live: AtomicBool,
    invalidated: AtomicBool,
    samples: Mutex<Vec<f32>>,
    ready_notify: Mutex<Option<ReadyCallback>>,
    level_bits: Arc<AtomicU32>,
}

struct ActiveStream {
    _stream: Stream,
    sample_rate: u32,
    mic_name: Option<String>,
    resolved_name: Option<String>,
    channel: Option<usize>,
    is_slow_device: bool,
}

pub struct AudioCapture {
    shared: Arc<CaptureShared>,
    stream: Option<ActiveStream>,
    mute_guard: Option<SystemMuteGuard>,
    warmup_cancel: Option<Arc<AtomicBool>>,
}

impl AudioCapture {
    pub fn new(level_bits: Arc<AtomicU32>) -> Self {
        Self {
            shared: Arc::new(CaptureShared {
                recording: AtomicBool::new(false),
                waiting_for_live: AtomicBool::new(false),
                ever_saw_live: AtomicBool::new(false),
                invalidated: AtomicBool::new(false),
                samples: Mutex::new(Vec::new()),
                ready_notify: Mutex::new(None),
                level_bits,
            }),
            stream: None,
            mute_guard: None,
            warmup_cancel: None,
        }
    }

    fn needs_reopen(&self, mic_name: Option<&str>, channel: Option<usize>) -> bool {
        if self.shared.invalidated.load(Ordering::Acquire) {
            return true;
        }
        let Some(s) = self.stream.as_ref() else {
            return true;
        };
        if s.mic_name.as_deref() != mic_name || s.channel != channel {
            return true;
        }
        if mic_name.is_none() {
            let current_default = cpal::default_host()
                .default_input_device()
                .and_then(|d| device_name(&d));
            if current_default != s.resolved_name {
                return true;
            }
        }
        false
    }

    pub fn spawn_startup_warmup(&mut self, mic_name: Option<String>, channel: Option<usize>) {
        if self.shared.recording.load(Ordering::Acquire) || self.stream.is_some() {
            return;
        }
        self.cancel_startup_warmup();
        let cancel = Arc::new(AtomicBool::new(false));
        self.warmup_cancel = Some(Arc::clone(&cancel));
        thread::Builder::new()
            .name("hush-audio-warmup".to_string())
            .spawn(move || {
                run_input_warmup_probe(mic_name, channel, cancel);
            })
            .ok();
    }

    pub fn cancel_startup_warmup(&mut self) {
        if let Some(cancel) = self.warmup_cancel.take() {
            cancel.store(true, Ordering::SeqCst);
        }
    }

    pub fn sync_warm_stream(
        &mut self,
        always_on: bool,
        mic_name: Option<&str>,
        channel: Option<usize>,
    ) {
        if self.shared.recording.load(Ordering::Acquire) {
            return;
        }
        if always_on {
            self.cancel_startup_warmup();
            if self.needs_reopen(mic_name, channel) {
                self.stream = None;
                self.shared.invalidated.store(false, Ordering::SeqCst);
                self.shared.ever_saw_live.store(false, Ordering::SeqCst);
                self.shared.waiting_for_live.store(false, Ordering::SeqCst);
                if let Ok(mut cb) = self.shared.ready_notify.lock() {
                    *cb = None;
                }
                if let Ok(active) = build_capture_stream(
                    Arc::clone(&self.shared),
                    mic_name.map(String::from),
                    channel,
                ) && active._stream.play().is_ok()
                {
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
        on_ready: impl FnOnce() + Send + 'static,
    ) -> Result<AudioStartState, String> {
        if let Ok(mut buf) = self.shared.samples.lock() {
            buf.clear();
        }
        self.shared
            .level_bits
            .store(0.0f32.to_bits(), Ordering::Relaxed);

        let needs_open = self.needs_reopen(mic_name, channel);

        if !needs_open && self.shared.ever_saw_live.load(Ordering::SeqCst) {
            self.shared.waiting_for_live.store(false, Ordering::SeqCst);
            if let Ok(mut cb) = self.shared.ready_notify.lock() {
                *cb = None;
            }
            self.shared.recording.store(true, Ordering::SeqCst);
            self.cancel_startup_warmup();
            return Ok(AudioStartState::Ready);
        }

        if needs_open {
            // Drop any dead/stale stream before resetting shared flags so its callback thread
            // has exited and cannot race the new stream's state.
            self.stream = None;
            self.shared.invalidated.store(false, Ordering::SeqCst);
            self.shared.ever_saw_live.store(false, Ordering::SeqCst);
        }

        if let Ok(mut cb) = self.shared.ready_notify.lock() {
            *cb = Some(Box::new(on_ready));
        }
        self.shared.waiting_for_live.store(true, Ordering::SeqCst);
        self.shared.recording.store(true, Ordering::SeqCst);

        if needs_open {
            let active = match build_capture_stream(
                Arc::clone(&self.shared),
                mic_name.map(String::from),
                channel,
            ) {
                Ok(a) => a,
                Err(err) => {
                    self.reset_recording_flags();
                    return Err(err);
                }
            };
            if let Err(e) = active._stream.play() {
                self.reset_recording_flags();
                return Err(format!("Failed starting audio input stream: {e}"));
            }
            self.stream = Some(active);
            // Cancel any in-flight startup warmup AFTER opening the recording stream so virtual
            // audio pipelines (e.g. NVIDIA Broadcast) never see active clients drop to zero.
            self.cancel_startup_warmup();
        }

        // If an already-open warm stream became live right as we armed waiting_for_live,
        // consume the callback and report Ready immediately.
        if !needs_open
            && self.shared.ever_saw_live.load(Ordering::SeqCst)
            && self.shared.waiting_for_live.swap(false, Ordering::SeqCst)
        {
            if let Ok(mut cb) = self.shared.ready_notify.lock() {
                *cb = None;
            }
            return Ok(AudioStartState::Ready);
        }

        let is_slow = self
            .stream
            .as_ref()
            .is_some_and(|s| s.is_slow_device);
        Ok(AudioStartState::Warming {
            fallback_timeout: capture_ready_fallback_timeout(is_slow),
        })
    }

    pub fn mark_ready_fallback(&mut self) {
        self.shared.waiting_for_live.store(false, Ordering::SeqCst);
        if let Ok(mut cb) = self.shared.ready_notify.lock() {
            *cb = None;
        }
    }

    pub fn engage_system_mute(&mut self) {
        if self.mute_guard.is_none() {
            self.mute_guard = Some(SystemMuteGuard::engage());
        }
    }

    fn reset_recording_flags(&self) {
        self.shared.recording.store(false, Ordering::SeqCst);
        self.shared.waiting_for_live.store(false, Ordering::SeqCst);
        if let Ok(mut cb) = self.shared.ready_notify.lock() {
            *cb = None;
        }
        self.shared
            .level_bits
            .store(0.0f32.to_bits(), Ordering::Relaxed);
    }

    pub fn stop(&mut self, keep_warm: bool) -> Vec<f32> {
        self.reset_recording_flags();
        self.mute_guard = None;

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
        self.reset_recording_flags();
        self.mute_guard = None;
        if let Ok(mut buf) = self.shared.samples.lock() {
            buf.clear();
        }
        if !keep_warm {
            self.stream = None;
        }
    }
}

impl Drop for AudioCapture {
    fn drop(&mut self) {
        self.cancel_startup_warmup();
    }
}

fn run_input_warmup_probe(
    mic_name: Option<String>,
    channel: Option<usize>,
    cancel: Arc<AtomicBool>,
) {
    if cancel.load(Ordering::Acquire) {
        return;
    }
    let Some(device) = find_input_device(mic_name.as_deref()) else {
        return;
    };
    let desc = device.description().ok();
    if is_bluetooth_device(desc.as_ref()) {
        tracing::debug!(
            "Skipping startup mic warm-up for Bluetooth input device {:?}",
            desc.as_ref().map(|d| d.name())
        );
        return;
    }

    let probe_shared = Arc::new(CaptureShared {
        recording: AtomicBool::new(false),
        waiting_for_live: AtomicBool::new(false),
        ever_saw_live: AtomicBool::new(false),
        invalidated: AtomicBool::new(false),
        samples: Mutex::new(Vec::new()),
        ready_notify: Mutex::new(None),
        level_bits: Arc::new(AtomicU32::new(0.0f32.to_bits())),
    });

    let Ok(active) = build_capture_stream_for_device(
        device,
        desc,
        Arc::clone(&probe_shared),
        mic_name,
        channel,
    ) else {
        return;
    };
    if active._stream.play().is_err() {
        return;
    }

    let started = Instant::now();
    while !cancel.load(Ordering::Acquire)
        && !probe_shared.ever_saw_live.load(Ordering::Acquire)
        && !probe_shared.invalidated.load(Ordering::Acquire)
        && started.elapsed() < STARTUP_WARMUP_TIMEOUT
    {
        thread::sleep(Duration::from_millis(30));
    }

    if probe_shared.ever_saw_live.load(Ordering::Acquire) {
        tracing::info!(
            "Audio input warm-up ready in {} ms ({})",
            started.elapsed().as_millis(),
            active.resolved_name.as_deref().unwrap_or("default")
        );
    }
    drop(active);
}

fn build_capture_stream(
    shared: Arc<CaptureShared>,
    mic_name: Option<String>,
    channel: Option<usize>,
) -> Result<ActiveStream, String> {
    let device = find_input_device(mic_name.as_deref())
        .ok_or_else(|| "No microphone input device was found.".to_string())?;
    let desc = device.description().ok();
    build_capture_stream_for_device(device, desc, shared, mic_name, channel)
}

fn build_capture_stream_for_device(
    device: Device,
    desc: Option<DeviceDescription>,
    shared: Arc<CaptureShared>,
    mic_name: Option<String>,
    channel: Option<usize>,
) -> Result<ActiveStream, String> {
    let resolved_name = desc
        .as_ref()
        .map(|d| d.name().trim().to_string())
        .filter(|n| !n.is_empty());
    let is_slow_device = is_slow_warmup_device(desc.as_ref());

    let supported = device
        .default_input_config()
        .map_err(|e| format!("Failed querying microphone format: {e}"))?;
    let sample_format = supported.sample_format();
    let config: StreamConfig = supported.config();
    let sample_rate = config.sample_rate;
    let channels = config.channels as usize;

    let err_shared = Arc::clone(&shared);
    let err_fn = move |err: cpal::Error| {
        if is_fatal_stream_error(err.kind()) {
            err_shared.invalidated.store(true, Ordering::Release);
        }
        tracing::error!("Audio input stream error: {err}");
    };

    let stream = match sample_format {
        SampleFormat::F32 => {
            let sh = Arc::clone(&shared);
            let mut boosted = false;
            device.build_input_stream(
                config,
                move |data: &[f32], _| {
                    if !boosted {
                        boost_audio_thread_priority();
                        boosted = true;
                    }
                    push_samples(data, channels, channel, &sh);
                },
                err_fn,
                Some(STREAM_ACTIVATION_TIMEOUT),
            )
        }
        SampleFormat::I16 => {
            let sh = Arc::clone(&shared);
            let mut boosted = false;
            device.build_input_stream(
                config,
                move |data: &[i16], _| {
                    if !boosted {
                        boost_audio_thread_priority();
                        boosted = true;
                    }
                    let floats: Vec<f32> = data.iter().map(|&s| f32::from_sample(s)).collect();
                    push_samples(&floats, channels, channel, &sh);
                },
                err_fn,
                Some(STREAM_ACTIVATION_TIMEOUT),
            )
        }
        SampleFormat::U16 => {
            let sh = Arc::clone(&shared);
            let mut boosted = false;
            device.build_input_stream(
                config,
                move |data: &[u16], _| {
                    if !boosted {
                        boost_audio_thread_priority();
                        boosted = true;
                    }
                    let floats: Vec<f32> = data.iter().map(|&s| f32::from_sample(s)).collect();
                    push_samples(&floats, channels, channel, &sh);
                },
                err_fn,
                Some(STREAM_ACTIVATION_TIMEOUT),
            )
        }
        SampleFormat::I32 => {
            let sh = Arc::clone(&shared);
            let mut boosted = false;
            device.build_input_stream(
                config,
                move |data: &[i32], _| {
                    if !boosted {
                        boost_audio_thread_priority();
                        boosted = true;
                    }
                    let floats: Vec<f32> = data.iter().map(|&s| f32::from_sample(s)).collect();
                    push_samples(&floats, channels, channel, &sh);
                },
                err_fn,
                Some(STREAM_ACTIVATION_TIMEOUT),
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
        resolved_name,
        channel,
        is_slow_device,
    })
}

fn has_live_audio(
    interleaved: &[f32],
    channels: usize,
    selected_channel: Option<usize>,
) -> bool {
    let ch = channels.max(1);
    if let Some(pick) = selected_channel.filter(|&c| c < ch) {
        interleaved
            .chunks(ch)
            .filter_map(|frame| frame.get(pick).copied())
            .any(|s| s.is_finite() && s.abs() > LIVE_SAMPLE_EPSILON)
    } else {
        interleaved.chunks(ch).any(|frame| {
            let avg = frame.iter().sum::<f32>() / frame.len().max(1) as f32;
            avg.is_finite() && avg.abs() > LIVE_SAMPLE_EPSILON
        })
    }
}

fn push_samples(
    interleaved: &[f32],
    channels: usize,
    selected_channel: Option<usize>,
    shared: &CaptureShared,
) {
    let is_recording = shared.recording.load(Ordering::Acquire);
    if !is_recording {
        if !shared.ever_saw_live.load(Ordering::Relaxed)
            && has_live_audio(interleaved, channels, selected_channel)
        {
            shared.ever_saw_live.store(true, Ordering::Release);
        }
        return;
    }

    if shared.waiting_for_live.load(Ordering::Acquire) {
        if !has_live_audio(interleaved, channels, selected_channel) {
            shared
                .level_bits
                .store(0.0f32.to_bits(), Ordering::Relaxed);
            return;
        }
        shared.ever_saw_live.store(true, Ordering::Release);
        if shared.waiting_for_live.swap(false, Ordering::SeqCst) {
            let notify = shared
                .ready_notify
                .lock()
                .ok()
                .and_then(|mut guard| guard.take());
            if let Some(cb) = notify {
                cb();
            }
        }
    } else if !shared.ever_saw_live.load(Ordering::Relaxed)
        && has_live_audio(interleaved, channels, selected_channel)
    {
        shared.ever_saw_live.store(true, Ordering::Release);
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

pub fn resample_to_16k(input: &[f32], src_rate: u32) -> Vec<f32> {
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

struct DecodedAudio {
    samples: Vec<f32>,
    channels: usize,
}

static ACTIVE_CHIME_STOP: OnceLock<Mutex<Option<Arc<AtomicBool>>>> = OnceLock::new();

fn claim_chime_stop_flag() -> Arc<AtomicBool> {
    let slot = ACTIVE_CHIME_STOP.get_or_init(|| Mutex::new(None));
    let next = Arc::new(AtomicBool::new(false));
    if let Ok(mut guard) = slot.lock()
        && let Some(prev) = guard.replace(Arc::clone(&next))
    {
        prev.store(true, Ordering::SeqCst);
    }
    next
}

pub fn play_feedback_chime(
    theme: SoundTheme,
    is_start: bool,
    volume: f32,
    output_device: Option<String>,
) {
    play_feedback_chime_with_done(theme, is_start, volume, output_device, || {});
}

pub fn play_feedback_chime_with_done(
    theme: SoundTheme,
    is_start: bool,
    volume: f32,
    output_device: Option<String>,
    on_done: impl FnOnce() + Send + 'static,
) {
    let vol = volume.clamp(0.0, 1.0);
    if vol <= 0.001 {
        on_done();
        return;
    }
    let stop = claim_chime_stop_flag();
    let done_slot = Arc::new(Mutex::new(Some(on_done)));
    let thread_done = Arc::clone(&done_slot);
    if thread::Builder::new()
        .name("hush-chime".to_string())
        .spawn(move || {
            if let Some(dev) = find_output_device(output_device.as_deref()) {
                let desc = dev.description().ok();
                let lead_in_ms = chime_lead_in_ms(desc.as_ref());
                if let Ok(supported) = dev.default_output_config() {
                    let rate = supported.sample_rate();
                    let audio = decode_feedback_chime(theme, is_start, vol, rate);
                    let _ = play_audio_blocking(&dev, supported, &audio, lead_in_ms, &stop);
                }
            }
            if let Ok(mut guard) = thread_done.lock()
                && let Some(cb) = guard.take()
            {
                drop(guard);
                cb();
            }
        })
        .is_err()
        && let Ok(mut guard) = done_slot.lock()
        && let Some(cb) = guard.take()
    {
        drop(guard);
        cb();
    }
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
) -> DecodedAudio {
    let bytes = feedback_wav_bytes(theme, is_start);
    let Ok(mut reader) = WavReader::new(Cursor::new(bytes)) else {
        return DecodedAudio {
            samples: Vec::new(),
            channels: 1,
        };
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
        return DecodedAudio {
            samples: Vec::new(),
            channels: 1,
        };
    }

    let src_ch = (spec.channels as usize).max(1);
    let (mut pcm, out_ch) = if src_ch == 1 || src_ch == 2 {
        (interleaved, src_ch)
    } else {
        let mono: Vec<f32> = interleaved
            .chunks(src_ch)
            .map(|frame| frame.iter().sum::<f32>() / frame.len().max(1) as f32)
            .collect();
        (mono, 1)
    };

    let gain = volume.clamp(0.0, 1.0);
    let frames = pcm.len() / out_ch;
    let fade_in = ((spec.sample_rate as usize * 3) / 1000).min(frames / 4);
    let fade_out = ((spec.sample_rate as usize * 12) / 1000).min(frames / 2);

    for frame_idx in 0..frames {
        let mut env = gain;
        if fade_in > 0 && frame_idx < fade_in {
            env *= (frame_idx + 1) as f32 / fade_in as f32;
        }
        if fade_out > 0 && frame_idx >= frames - fade_out {
            let pos = frame_idx - (frames - fade_out);
            let frac = (pos + 1) as f32 / fade_out as f32;
            env *= 0.5 * (1.0 + (frac * PI).cos());
        }
        let base = frame_idx * out_ch;
        for c in 0..out_ch {
            pcm[base + c] *= env;
        }
    }

    if spec.sample_rate == 0 || target_rate == 0 || spec.sample_rate == target_rate {
        return DecodedAudio {
            samples: pcm,
            channels: out_ch,
        };
    }
    let resampled = resample_interleaved_cubic(&pcm, out_ch, spec.sample_rate, target_rate);
    DecodedAudio {
        samples: resampled,
        channels: out_ch,
    }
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
                if let Some(dev) = find_output_device(output_device.as_deref()) {
                    let desc = dev.description().ok();
                    let lead_in_ms = chime_lead_in_ms(desc.as_ref());
                    if let Ok(supported) = dev.default_output_config() {
                        let out_rate = supported.sample_rate();
                        let resampled = resample_channel_cubic(&samples_16k, src_rate, out_rate);
                        let audio = DecodedAudio {
                            samples: resampled,
                            channels: 1,
                        };
                        let _ = play_audio_blocking(&dev, supported, &audio, lead_in_ms, &stop);
                    }
                }
                on_finished(generation);
            })
            .map_err(|e| e.to_string())?;

        Ok(())
    }
}

fn resample_channel_cubic(input: &[f32], from_rate: u32, to_rate: u32) -> Vec<f32> {
    if input.is_empty() || from_rate == 0 || to_rate == 0 || from_rate == to_rate {
        return input.to_vec();
    }
    let ratio = from_rate as f64 / to_rate as f64;
    let out_len = ((input.len() as f64) / ratio).floor() as usize;
    if out_len == 0 {
        return Vec::new();
    }
    let last = input.len() - 1;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 * ratio;
        let idx = (pos.floor() as usize).min(last);
        let t = (pos - idx as f64) as f32;
        let p0 = input[idx.saturating_sub(1)];
        let p1 = input[idx];
        let p2 = input[(idx + 1).min(last)];
        let p3 = input[(idx + 2).min(last)];
        // Catmull-Rom spline preserves high-frequency chime attack transients much more cleanly
        // than linear interpolation when upsampling 44.1 kHz assets to 48 kHz WASAPI endpoints.
        let t2 = t * t;
        let t3 = t2 * t;
        let sample = 0.5
            * ((2.0 * p1)
                + (-p0 + p2) * t
                + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
                + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3);
        out.push(sample.clamp(-1.0, 1.0));
    }
    out
}

fn resample_interleaved_cubic(
    input: &[f32],
    channels: usize,
    from_rate: u32,
    to_rate: u32,
) -> Vec<f32> {
    let ch = channels.max(1);
    if ch == 1 {
        return resample_channel_cubic(input, from_rate, to_rate);
    }
    let frames = input.len() / ch;
    let mut planes = Vec::with_capacity(ch);
    for c in 0..ch {
        let mut plane = Vec::with_capacity(frames);
        for f in 0..frames {
            plane.push(input[f * ch + c]);
        }
        planes.push(resample_channel_cubic(&plane, from_rate, to_rate));
    }
    let out_frames = planes.iter().map(Vec::len).min().unwrap_or(0);
    let mut out = Vec::with_capacity(out_frames * ch);
    for f in 0..out_frames {
        for plane in &planes {
            out.push(plane[f]);
        }
    }
    out
}

fn build_padded_output_frames(
    audio: &DecodedAudio,
    sample_rate: u32,
    lead_in_ms: usize,
) -> Vec<f32> {
    let src_ch = audio.channels.max(1);
    let src_frames = audio.samples.len() / src_ch;
    let lead_in_frames = (sample_rate as usize * lead_in_ms) / 1000;
    let tail_frames = (sample_rate as usize / 4).max(4000);
    let total_frames = lead_in_frames + src_frames + tail_frames;
    let mut padded = vec![0.0f32; total_frames * src_ch];
    let dst_start = lead_in_frames * src_ch;
    let copy_len = src_frames * src_ch;
    padded[dst_start..dst_start + copy_len].copy_from_slice(&audio.samples[..copy_len]);
    padded
}

fn play_audio_blocking(
    dev: &Device,
    supported: cpal::SupportedStreamConfig,
    audio: &DecodedAudio,
    lead_in_ms: usize,
    stop: &AtomicBool,
) -> Result<(), String> {
    if audio.samples.is_empty() {
        return Ok(());
    }
    let sample_format = supported.sample_format();
    let config = supported.config();
    let out_channels = config.channels as usize;
    let src_channels = audio.channels.max(1);
    let padded = build_padded_output_frames(audio, config.sample_rate, lead_in_ms);
    let total_frames = padded.len() / src_channels;
    let expected_ms = if config.sample_rate > 0 {
        ((total_frames as u128 * 1000) / config.sample_rate as u128) as u64
    } else {
        1000
    };
    let max_wait = Duration::from_millis(expected_ms.saturating_add(3000));

    let samples = Arc::new(padded);
    let cursor = Arc::new(AtomicUsize::new(0));
    let done = Arc::new(AtomicBool::new(false));

    let cur_c = Arc::clone(&cursor);
    let done_c = Arc::clone(&done);
    let smp_c = Arc::clone(&samples);

    let err_done = Arc::clone(&done);
    let err_fn = move |err: cpal::Error| {
        if is_fatal_stream_error(err.kind()) {
            err_done.store(true, Ordering::Release);
        }
        tracing::warn!("Audio output stream error: {err}");
    };

    let stream = match sample_format {
        SampleFormat::F32 => {
            let mut boosted = false;
            dev.build_output_stream(
                config,
                move |out: &mut [f32], _| {
                    if !boosted {
                        boost_audio_thread_priority();
                        boosted = true;
                    }
                    write_out(out, out_channels, &smp_c, src_channels, &cur_c, &done_c);
                },
                err_fn,
                Some(STREAM_ACTIVATION_TIMEOUT),
            )
        }
        SampleFormat::I16 => {
            let mut boosted = false;
            dev.build_output_stream(
                config,
                move |out: &mut [i16], _| {
                    if !boosted {
                        boost_audio_thread_priority();
                        boosted = true;
                    }
                    let mut tmp = vec![0.0f32; out.len()];
                    write_out(&mut tmp, out_channels, &smp_c, src_channels, &cur_c, &done_c);
                    for (dst, src) in out.iter_mut().zip(tmp) {
                        *dst = i16::from_sample(src);
                    }
                },
                err_fn,
                Some(STREAM_ACTIVATION_TIMEOUT),
            )
        }
        SampleFormat::U16 => {
            let mut boosted = false;
            dev.build_output_stream(
                config,
                move |out: &mut [u16], _| {
                    if !boosted {
                        boost_audio_thread_priority();
                        boosted = true;
                    }
                    let mut tmp = vec![0.0f32; out.len()];
                    write_out(&mut tmp, out_channels, &smp_c, src_channels, &cur_c, &done_c);
                    for (dst, src) in out.iter_mut().zip(tmp) {
                        *dst = u16::from_sample(src);
                    }
                },
                err_fn,
                Some(STREAM_ACTIVATION_TIMEOUT),
            )
        }
        SampleFormat::I32 => {
            let mut boosted = false;
            dev.build_output_stream(
                config,
                move |out: &mut [i32], _| {
                    if !boosted {
                        boost_audio_thread_priority();
                        boosted = true;
                    }
                    let mut tmp = vec![0.0f32; out.len()];
                    write_out(&mut tmp, out_channels, &smp_c, src_channels, &cur_c, &done_c);
                    for (dst, src) in out.iter_mut().zip(tmp) {
                        *dst = i32::from_sample(src);
                    }
                },
                err_fn,
                Some(STREAM_ACTIVATION_TIMEOUT),
            )
        }
        _ => return Err("Unsupported output format".to_string()),
    }
    .map_err(|e| e.to_string())?;

    let started = Instant::now();
    stream.play().map_err(|e| e.to_string())?;
    while !done.load(Ordering::Acquire)
        && !stop.load(Ordering::Acquire)
        && started.elapsed() < max_wait
    {
        thread::sleep(Duration::from_millis(18));
    }
    if !stop.load(Ordering::Acquire) {
        thread::sleep(Duration::from_millis(40));
    }
    Ok(())
}

fn write_out(
    out: &mut [f32],
    out_channels: usize,
    samples: &[f32],
    src_channels: usize,
    cursor_frame: &AtomicUsize,
    done: &AtomicBool,
) {
    let out_ch = out_channels.max(1);
    let src_ch = src_channels.max(1);
    let total_frames = samples.len() / src_ch;
    let mut frame_idx = cursor_frame.load(Ordering::Relaxed);

    for frame in out.chunks_mut(out_ch) {
        if frame_idx < total_frames {
            let base = frame_idx * src_ch;
            if src_ch == 1 {
                let s = samples[base];
                if out_ch <= 2 {
                    for slot in frame {
                        *slot = s;
                    }
                } else {
                    frame[0] = s;
                    frame[1] = s;
                    for slot in &mut frame[2..] {
                        *slot = 0.0;
                    }
                }
            } else if out_ch == 1 {
                frame[0] = 0.5 * (samples[base] + samples[base + 1]);
            } else {
                frame[0] = samples[base];
                frame[1] = samples[base + 1];
                for slot in &mut frame[2..] {
                    *slot = 0.0;
                }
            }
            frame_idx += 1;
        } else {
            done.store(true, Ordering::Release);
            for slot in frame {
                *slot = 0.0;
            }
        }
    }
    cursor_frame.store(frame_idx, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_shared(waiting_for_live: bool, recording: bool) -> Arc<CaptureShared> {
        Arc::new(CaptureShared {
            recording: AtomicBool::new(recording),
            waiting_for_live: AtomicBool::new(waiting_for_live),
            ever_saw_live: AtomicBool::new(false),
            invalidated: AtomicBool::new(false),
            samples: Mutex::new(Vec::new()),
            ready_notify: Mutex::new(None),
            level_bits: Arc::new(AtomicU32::new(0.0f32.to_bits())),
        })
    }

    #[test]
    fn warming_capture_drops_leading_zeros_and_keeps_first_live_packet() {
        let shared = test_shared(true, true);
        let ready_count = Arc::new(AtomicUsize::new(0));
        let ready_c = Arc::clone(&ready_count);
        *shared.ready_notify.lock().unwrap() = Some(Box::new(move || {
            ready_c.fetch_add(1, Ordering::SeqCst);
        }));

        // Pure-zero buffers from cold virtual mic (e.g. NVIDIA Broadcast initializing) must not
        // fire readiness or pollute recorded samples.
        push_samples(&[0.0; 128], 2, None, &shared);
        push_samples(&[0.0; 128], 2, None, &shared);
        assert_eq!(ready_count.load(Ordering::SeqCst), 0);
        assert!(shared.waiting_for_live.load(Ordering::SeqCst));
        assert!(!shared.ever_saw_live.load(Ordering::SeqCst));
        assert!(shared.samples.lock().unwrap().is_empty());

        // First live packet fires readiness once and keeps every sample from that packet onward.
        let live_packet = [0.0, 0.0, 0.002, 0.004, -0.01, -0.01];
        push_samples(&live_packet, 2, None, &shared);
        assert_eq!(ready_count.load(Ordering::SeqCst), 1);
        assert!(!shared.waiting_for_live.load(Ordering::SeqCst));
        assert!(shared.ever_saw_live.load(Ordering::SeqCst));
        assert_eq!(shared.samples.lock().unwrap().len(), 3);

        // Subsequent packets do not re-trigger readiness and continue appending.
        push_samples(&[0.05, 0.05, 0.0, 0.0], 2, None, &shared);
        assert_eq!(ready_count.load(Ordering::SeqCst), 1);
        assert_eq!(shared.samples.lock().unwrap().len(), 5);
    }

    #[test]
    fn idle_warm_stream_marks_live_without_recording_samples() {
        let shared = test_shared(false, false);
        push_samples(&[0.0; 32], 1, None, &shared);
        assert!(!shared.ever_saw_live.load(Ordering::SeqCst));

        push_samples(&[0.0, 0.0005, -0.0004], 1, None, &shared);
        assert!(shared.ever_saw_live.load(Ordering::SeqCst));
        assert!(shared.samples.lock().unwrap().is_empty());
    }

    #[test]
    fn device_classification_identifies_bluetooth_and_virtual_inputs() {
        assert!(is_bluetooth_device_info(
            InterfaceType::Bluetooth,
            "Headset (Noise Airwave Max XR Hands-Free)"
        ));
        assert!(is_bluetooth_device_info(
            InterfaceType::Unknown,
            "Headset (AirPods Hands-Free AG Audio)"
        ));
        assert!(!is_bluetooth_device_info(
            InterfaceType::Virtual,
            "Microphone (NVIDIA Broadcast)"
        ));
        assert!(is_virtual_or_ai_device_info(
            InterfaceType::Virtual,
            DeviceType::Microphone,
            "Microphone (NVIDIA Broadcast)"
        ));
        assert!(is_virtual_or_ai_device_info(
            InterfaceType::Usb,
            DeviceType::Microphone,
            "Microphone (Maono AI Microphone)"
        ));
        assert!(!is_virtual_or_ai_device_info(
            InterfaceType::Usb,
            DeviceType::Microphone,
            "Microphone (USB/XLR Condenser Mic A04 Gen2)"
        ));
    }

    #[test]
    fn chime_preserves_stereo_and_pads_lead_in_silence() {
        let decoded = decode_feedback_chime(SoundTheme::Marimba, true, 0.5, 48_000);
        assert_eq!(decoded.channels, 2);
        assert!(!decoded.samples.is_empty());

        let padded = build_padded_output_frames(&decoded, 48_000, 60);
        let lead_samples = (48_000 * 60 / 1000) * 2;
        assert!(padded[..lead_samples].iter().all(|&s| s == 0.0));
        assert!(padded[lead_samples..].iter().any(|&s| s.abs() > 0.01));
    }

    #[test]
    fn fatal_error_classification_ignores_transient_xrun() {
        assert!(!is_fatal_stream_error(ErrorKind::Xrun));
        assert!(!is_fatal_stream_error(ErrorKind::DeviceChanged));
        assert!(!is_fatal_stream_error(ErrorKind::RealtimeDenied));
        assert!(is_fatal_stream_error(ErrorKind::StreamInvalidated));
        assert!(is_fatal_stream_error(ErrorKind::DeviceNotAvailable));
    }

    #[test]
    fn fallback_timeout_arms_silent_capture_without_refiring_callback() {
        let mut capture = AudioCapture::new(Arc::new(AtomicU32::new(0.0f32.to_bits())));
        let ready_count = Arc::new(AtomicUsize::new(0));
        let ready_c = Arc::clone(&ready_count);
        *capture.shared.ready_notify.lock().unwrap() = Some(Box::new(move || {
            ready_c.fetch_add(1, Ordering::SeqCst);
        }));
        capture.shared.waiting_for_live.store(true, Ordering::SeqCst);
        capture.shared.recording.store(true, Ordering::SeqCst);

        // Before fallback, pure zeros are dropped.
        push_samples(&[0.0; 16], 1, None, &capture.shared);
        assert!(capture.shared.samples.lock().unwrap().is_empty());

        // After fallback timeout, silent samples are still recorded and callback does not refire.
        capture.mark_ready_fallback();
        push_samples(&[0.0; 16], 1, None, &capture.shared);
        assert_eq!(capture.shared.samples.lock().unwrap().len(), 16);
        assert_eq!(ready_count.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn stereo_write_out_preserves_channels_and_downmixes_only_for_mono_output() {
        let samples = [0.25f32, -0.5, 0.75, 0.25];
        let cursor = AtomicUsize::new(0);
        let done = AtomicBool::new(false);
        let mut stereo_out = [0.0f32; 4];
        write_out(&mut stereo_out, 2, &samples, 2, &cursor, &done);
        assert_eq!(stereo_out, [0.25, -0.5, 0.75, 0.25]);

        let cursor_mono = AtomicUsize::new(0);
        let done_mono = AtomicBool::new(false);
        let mut mono_out = [0.0f32; 2];
        write_out(&mut mono_out, 1, &samples, 2, &cursor_mono, &done_mono);
        assert!((mono_out[0] - (-0.125)).abs() < 1e-6);
        assert!((mono_out[1] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn cubic_resampler_scales_length_cleanly_for_44100_to_48000() {
        let src: Vec<f32> = (0..441)
            .map(|i| (2.0 * PI * 440.0 * i as f32 / 44_100.0).sin() * 0.5)
            .collect();
        let dst = resample_channel_cubic(&src, 44_100, 48_000);
        assert!((dst.len() as isize - 480).abs() <= 2);
        assert!(dst.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
    }
}
