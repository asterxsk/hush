use std::fs::{self, File};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use directories::BaseDirs;
use serde::Serialize;
use sha2::{Digest, Sha256};
use transcribe_engine::{Backend, Capabilities, Device, DeviceType, Model, ModelOptions, Role};

pub const RECOMMENDED_MODEL_FILENAME: &str = "fluid-speech-pro-Q8_0.gguf";
pub const RECOMMENDED_MODEL_DISPLAY: &str = "Fluid Speech Pro (Q8_0)";
pub const RECOMMENDED_MODEL_URL: &str =
    "https://huggingface.co/Straylight-dev/fluid-speech-pro-gguf/resolve/main/fluid-speech-pro-Q8_0.gguf";
pub const RECOMMENDED_MODEL_BYTES: u64 = 739_508_704;
pub const RECOMMENDED_MODEL_SHA256: &str =
    "c9bd4f57cebbaef056bb2bd69568e7897084e6ed70bf46c6834b7b4bbadc25d4";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelFormat {
    Gguf,
    LegacyGgml,
}

impl ModelFormat {
    pub fn label(self) -> &'static str {
        match self {
            Self::Gguf => "GGUF",
            Self::LegacyGgml => "GGML",
        }
    }
}

/// Speech-to-text (`TRANSCRIBE_ROLE_ASR`) `general.architecture` values
/// supported by the bundled `transcribe.cpp` v0.5.2 runtime. Non-ASR utility
/// architectures (VAD, diarization, turn, langid) and general LLM/vision/diffusion
/// architectures are intentionally excluded so shared folders remain safe.
const SUPPORTED_ASR_ARCHES: &[&str] = &[
    "parakeet",
    "cohere_asr",
    "canary",
    "canary_qwen",
    "qwen3_asr",
    "voxtral",
    "voxtral_realtime",
    "whisper",
    "moonshine",
    "moonshine_streaming",
    "sensevoice",
    "funasr_nano",
    "gigaam",
    "granite_speech",
    "granite_speech_nar",
    "granite_speech5_ctc",
    "medasr",
    "moss",
];

pub fn is_supported_asr_arch(arch: &str) -> bool {
    SUPPORTED_ASR_ARCHES.contains(&arch)
}

#[derive(Debug, Clone, Serialize)]
pub struct DiscoveredModel {
    pub filename: String,
    pub path: PathBuf,
    pub display_name: String,
    pub arch: String,
    pub variant: String,
    pub format: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ComputeDeviceInfo {
    pub id: String,
    pub label: String,
    pub badge: String,
    pub is_gpu: bool,
}

#[derive(Clone)]
pub struct LoadedModel {
    pub path: PathBuf,
    pub filename: String,
    pub model: Model,
    pub capabilities: Capabilities,
    pub arch: String,
    pub device_label: String,
    pub is_gpu: bool,
}

pub fn device_stable_id(dev: &Device) -> String {
    if let Some(uuid) = &dev.device_uuid {
        return format!("uuid:{uuid}");
    }
    if let Some(id) = &dev.device_id {
        return format!("id:{}:{id}", dev.kind);
    }
    format!("name:{}:{}", dev.kind, dev.name)
}

pub fn device_is_gpu(dev: &Device) -> bool {
    matches!(dev.device_type, DeviceType::Gpu | DeviceType::Igpu)
        || matches!(
            dev.kind.as_str(),
            "vulkan" | "cuda" | "metal" | "rocm" | "sycl" | "gpu"
        )
}

fn gpu_priority_score(dev: &Device) -> (u8, u8, u64) {
    let type_rank = match dev.device_type {
        DeviceType::Gpu => 3,
        DeviceType::Igpu => 2,
        DeviceType::Cpu => 1,
        _ => 0,
    };
    let kind_rank = match dev.kind.as_str() {
        "cuda" => 5,
        "metal" => 4,
        "vulkan" => 3,
        "rocm" | "sycl" => 2,
        _ => 1,
    };
    (type_rank, kind_rank, dev.memory_total)
}

fn format_vram(bytes: u64) -> String {
    if bytes == 0 {
        return String::new();
    }
    let gb = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    if gb >= 1.0 {
        format!(" · {gb:.1} GB")
    } else {
        let mb = bytes as f64 / (1024.0 * 1024.0);
        format!(" · {mb:.0} MB")
    }
}

pub fn list_compute_devices() -> Vec<ComputeDeviceInfo> {
    let mut devices = transcribe_engine::devices();
    devices.retain(|d| d.device_type != DeviceType::Accel);
    devices.sort_by_key(|a| std::cmp::Reverse(gpu_priority_score(a)));

    let has_gpu = devices.iter().any(device_is_gpu);

    let mut choices = vec![ComputeDeviceInfo {
        id: "auto".to_string(),
        label: if has_gpu {
            "Auto (GPU preferred)".to_string()
        } else {
            "Auto (CPU)".to_string()
        },
        badge: if has_gpu { "Auto GPU" } else { "Auto CPU" }.to_string(),
        is_gpu: has_gpu,
    }];

    for dev in &devices {
        if dev.device_type == DeviceType::Cpu && dev.kind == "cpu" {
            continue;
        }
        let is_gpu = device_is_gpu(dev);
        let desc = if dev.description.trim().is_empty() {
            dev.name.trim()
        } else {
            dev.description.trim()
        };
        let kind_upper = dev.kind.to_ascii_uppercase();
        let vram = format_vram(dev.memory_total);
        choices.push(ComputeDeviceInfo {
            id: device_stable_id(dev),
            label: format!("{desc} ({kind_upper}{vram})"),
            badge: if is_gpu {
                kind_upper
            } else {
                "CPU".to_string()
            },
            is_gpu,
        });
    }

    choices.push(ComputeDeviceInfo {
        id: "cpu".to_string(),
        label: "CPU only (no GPU offload)".to_string(),
        badge: "CPU".to_string(),
        is_gpu: false,
    });

    choices
}

struct VoiceModelHeader {
    format: ModelFormat,
    arch: String,
    name: Option<String>,
    variant: String,
}

fn read_i32_le<R: Read>(r: &mut R) -> Option<i32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b).ok()?;
    Some(i32::from_le_bytes(b))
}

fn read_u32_le<R: Read>(r: &mut R) -> Option<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b).ok()?;
    Some(u32::from_le_bytes(b))
}

fn read_u64_le<R: Read>(r: &mut R) -> Option<u64> {
    let mut b = [0u8; 8];
    r.read_exact(&mut b).ok()?;
    Some(u64::from_le_bytes(b))
}

fn read_gguf_string(r: &mut BufReader<File>) -> Option<String> {
    let len = read_u64_le(r)?;
    if len > 16 * 1024 {
        if len > 4 * 1024 * 1024 {
            return None;
        }
        let offset = i64::try_from(len).ok()?;
        r.seek_relative(offset).ok()?;
        return Some(String::new());
    }
    let mut buf = vec![0u8; len as usize];
    r.read_exact(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

fn skip_gguf_value(r: &mut BufReader<File>, vtype: u32, depth: usize) -> Option<()> {
    if depth > 4 {
        return None;
    }
    match vtype {
        0 | 1 | 7 => {
            r.seek_relative(1).ok()?;
        }
        2 | 3 => {
            r.seek_relative(2).ok()?;
        }
        4..=6 => {
            r.seek_relative(4).ok()?;
        }
        10..=12 => {
            r.seek_relative(8).ok()?;
        }
        8 => {
            let len = read_u64_le(r)?;
            if len > 16 * 1024 * 1024 {
                return None;
            }
            let offset = i64::try_from(len).ok()?;
            r.seek_relative(offset).ok()?;
        }
        9 => {
            let elem_type = read_u32_le(r)?;
            let count = read_u64_le(r)?;
            if count > 1_000_000 {
                return None;
            }
            match elem_type {
                0 | 1 | 7 => {
                    let offset = i64::try_from(count).ok()?;
                    r.seek_relative(offset).ok()?;
                }
                2 | 3 => {
                    let bytes = count.checked_mul(2)?;
                    let offset = i64::try_from(bytes).ok()?;
                    r.seek_relative(offset).ok()?;
                }
                4..=6 => {
                    let bytes = count.checked_mul(4)?;
                    let offset = i64::try_from(bytes).ok()?;
                    r.seek_relative(offset).ok()?;
                }
                10..=12 => {
                    let bytes = count.checked_mul(8)?;
                    let offset = i64::try_from(bytes).ok()?;
                    r.seek_relative(offset).ok()?;
                }
                8 => {
                    for _ in 0..count {
                        let len = read_u64_le(r)?;
                        if len > 16 * 1024 * 1024 {
                            return None;
                        }
                        let offset = i64::try_from(len).ok()?;
                        r.seek_relative(offset).ok()?;
                    }
                }
                _ => {
                    for _ in 0..count {
                        skip_gguf_value(r, elem_type, depth + 1)?;
                    }
                }
            }
        }
        _ => return None,
    }
    Some(())
}

fn inspect_gguf_voice_model(r: &mut BufReader<File>) -> Result<VoiceModelHeader, String> {
    let version = read_u32_le(r).ok_or_else(|| "Truncated GGUF version header.".to_string())?;
    if !(2..=3).contains(&version) {
        return Err(format!("Unsupported GGUF version {version}."));
    }
    let n_tensors = read_u64_le(r).ok_or_else(|| "Truncated GGUF tensor count.".to_string())?;
    if n_tensors == 0 {
        return Err("GGUF file contains no tensors.".to_string());
    }
    let n_kv = read_u64_le(r).ok_or_else(|| "Truncated GGUF metadata count.".to_string())?;

    let mut arch: Option<String> = None;
    let mut name: Option<String> = None;
    let mut variant: Option<String> = None;
    let mut has_stt_key = false;

    for _ in 0..n_kv.min(2048) {
        let Some(key) = read_gguf_string(r) else {
            break;
        };
        let Some(vtype) = read_u32_le(r) else {
            break;
        };
        if key.starts_with("stt.") {
            has_stt_key = true;
        }
        if vtype == 8 && key == "general.architecture" {
            let Some(val) = read_gguf_string(r) else {
                break;
            };
            let trimmed = val.trim();
            if trimmed.is_empty() {
                return Err("GGUF file has empty general.architecture metadata.".to_string());
            }
            if !is_supported_asr_arch(trimmed) {
                return Err(format!(
                    "Unsupported model architecture '{trimmed}' (not a voice/ASR model)."
                ));
            }
            arch = Some(trimmed.to_string());
        } else if vtype == 8 && key == "general.name" {
            let Some(val) = read_gguf_string(r) else {
                break;
            };
            if !val.trim().is_empty() {
                name = Some(val);
            }
        } else if vtype == 8 && key == "stt.variant" {
            let Some(val) = read_gguf_string(r) else {
                break;
            };
            if !val.trim().is_empty() {
                variant = Some(val);
            }
        } else if skip_gguf_value(r, vtype, 0).is_none() {
            break;
        }

        if arch.is_some() && name.is_some() && variant.is_some() && has_stt_key {
            break;
        }
    }

    let Some(arch) = arch else {
        return Err("GGUF file is missing general.architecture metadata.".to_string());
    };
    if !has_stt_key {
        return Err(format!(
            "GGUF model (arch: {arch}) is missing transcribe.cpp speech metadata."
        ));
    }

    Ok(VoiceModelHeader {
        format: ModelFormat::Gguf,
        arch,
        name,
        variant: variant.unwrap_or_default(),
    })
}

fn inspect_legacy_whisper_bin(r: &mut BufReader<File>) -> Result<VoiceModelHeader, String> {
    let err = || "File is not a supported legacy whisper.cpp voice model.".to_string();
    let n_vocab = read_i32_le(r).ok_or_else(err)?;
    let n_audio_ctx = read_i32_le(r).ok_or_else(err)?;
    let n_audio_state = read_i32_le(r).ok_or_else(err)?;
    let n_audio_head = read_i32_le(r).ok_or_else(err)?;
    let n_audio_layer = read_i32_le(r).ok_or_else(err)?;
    let n_text_ctx = read_i32_le(r).ok_or_else(err)?;
    let n_text_state = read_i32_le(r).ok_or_else(err)?;
    let n_text_head = read_i32_le(r).ok_or_else(err)?;
    let n_text_layer = read_i32_le(r).ok_or_else(err)?;
    let n_mels = read_i32_le(r).ok_or_else(err)?;
    let ftype = read_i32_le(r).ok_or_else(err)?;
    let filters_n_mel = read_i32_le(r).ok_or_else(err)?;
    let filters_n_fft = read_i32_le(r).ok_or_else(err)?;

    let valid = matches!(n_vocab, 51864..=51866)
        && (1..=4096).contains(&n_audio_ctx)
        && n_audio_state > 0
        && n_audio_head > 0
        && n_audio_state % n_audio_head == 0
        && (1..=64).contains(&n_audio_layer)
        && (1..=4096).contains(&n_text_ctx)
        && n_text_state > 0
        && n_text_head > 0
        && n_text_state % n_text_head == 0
        && (1..=64).contains(&n_text_layer)
        && matches!(n_mels, 80 | 128)
        && ftype >= 0
        && (ftype % 1000) <= 30
        && filters_n_mel == n_mels
        && filters_n_fft == 201;

    if !valid {
        return Err(err());
    }

    Ok(VoiceModelHeader {
        format: ModelFormat::LegacyGgml,
        arch: "whisper".to_string(),
        name: None,
        variant: String::new(),
    })
}

fn inspect_voice_model(path: &Path) -> Result<VoiceModelHeader, String> {
    let file = File::open(path).map_err(|e| format!("Could not open model file: {e}"))?;
    let mut r = BufReader::with_capacity(64 * 1024, file);
    let mut magic = [0u8; 4];
    r.read_exact(&mut magic)
        .map_err(|_| "File is too small to contain a valid model header.".to_string())?;

    if &magic == b"GGUF" {
        return inspect_gguf_voice_model(&mut r);
    }

    const LEGACY_GGML_MAGIC: u32 = 0x6767_6d6c;
    if u32::from_le_bytes(magic) == LEGACY_GGML_MAGIC {
        return inspect_legacy_whisper_bin(&mut r);
    }

    Err("Unrecognized model header (not a supported GGUF or whisper.cpp voice model).".to_string())
}

pub fn scan_models_dir(dir: &Path) -> Vec<DiscoveredModel> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };

    let mut models = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(filename) = path.file_name().and_then(|n| n.to_str()).map(String::from) else {
            continue;
        };
        let lower = filename.to_ascii_lowercase();
        if lower.ends_with(".part") || lower.starts_with("silero-vad") || lower.starts_with("silero_vad") {
            continue;
        }
        if !(lower.ends_with(".gguf") || lower.ends_with(".bin")) {
            continue;
        }
        let Ok(file_meta) = fs::metadata(&path) else {
            continue;
        };
        if !file_meta.is_file() || file_meta.len() < 1024 {
            continue;
        }
        let header = match inspect_voice_model(&path) {
            Ok(h) => h,
            Err(reason) => {
                tracing::debug!("Skipping non-voice model '{filename}': {reason}");
                continue;
            }
        };
        let display_name = header.name.unwrap_or_else(|| {
            path.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(&filename)
                .to_string()
        });

        models.push(DiscoveredModel {
            filename,
            path,
            display_name,
            arch: header.arch,
            variant: header.variant,
            format: header.format.label().to_string(),
            size_bytes: file_meta.len(),
        });
    }

    models.sort_by(|a, b| {
        let a_rec = a.filename.eq_ignore_ascii_case(RECOMMENDED_MODEL_FILENAME);
        let b_rec = b.filename.eq_ignore_ascii_case(RECOMMENDED_MODEL_FILENAME);
        b_rec
            .cmp(&a_rec)
            .then_with(|| a.display_name.to_ascii_lowercase().cmp(&b.display_name.to_ascii_lowercase()))
    });

    models
}

pub fn pick_default_model(models: &[DiscoveredModel], current: Option<&str>) -> Option<String> {
    if let Some(cur) = current
        && let Some(found) = models.iter().find(|m| m.filename.eq_ignore_ascii_case(cur))
    {
        return Some(found.filename.clone());
    }
    models
        .iter()
        .find(|m| m.filename.eq_ignore_ascii_case(RECOMMENDED_MODEL_FILENAME))
        .or_else(|| models.first())
        .map(|m| m.filename.clone())
}

pub fn load_model_sync(path: &Path, compute_device: &str) -> Result<LoadedModel, String> {
    inspect_voice_model(path)
        .map_err(|reason| format!("Refused to load '{}': {reason}", path.display()))?;

    let model = if compute_device == "cpu" {
        Model::load_with(
            path,
            &ModelOptions {
                backend: Backend::Cpu,
                device: None,
                no_mmap: false,
            },
        )
        .map_err(|e| format!("Failed to load model on CPU: {e}"))?
    } else if compute_device != "auto" {
        let devices = transcribe_engine::devices();
        if let Some(dev) = devices
            .into_iter()
            .find(|d| d.device_type != DeviceType::Accel && device_stable_id(d) == compute_device)
        {
            Model::load_with(
                path,
                &ModelOptions {
                    backend: Backend::Auto,
                    device: Some(dev),
                    no_mmap: false,
                },
            )
            .map_err(|e| format!("Failed to load model on selected device: {e}"))?
        } else {
            load_auto_with_gpu_fallback(path)?
        }
    } else {
        load_auto_with_gpu_fallback(path)?
    };

    if !model.roles().contains(Role::Asr) {
        return Err(format!(
            "Model '{}' (arch: {}) does not support speech recognition.",
            path.display(),
            model.arch()
        ));
    }

    let capabilities = model
        .capabilities()
        .map_err(|e| format!("Could not read model capabilities: {e}"))?;
    let arch = model.arch();
    let backend = model.backend();
    let resolved_device = model.device().ok();
    let is_gpu = resolved_device
        .as_ref()
        .map(device_is_gpu)
        .unwrap_or_else(|| matches!(backend.as_str(), "vulkan" | "cuda" | "metal" | "rocm"));

    let device_label = match resolved_device {
        Some(dev) => {
            let desc = if dev.description.trim().is_empty() {
                dev.name.trim()
            } else {
                dev.description.trim()
            };
            if is_gpu {
                format!("{desc} ({})", backend.to_ascii_uppercase())
            } else {
                "CPU".to_string()
            }
        }
        None => backend.to_ascii_uppercase(),
    };

    let filename = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("model.gguf")
        .to_string();

    Ok(LoadedModel {
        path: path.to_path_buf(),
        filename,
        model,
        capabilities,
        arch,
        device_label,
        is_gpu,
    })
}

fn load_auto_with_gpu_fallback(path: &Path) -> Result<Model, String> {
    let mut gpu_devices: Vec<Device> = transcribe_engine::devices()
        .into_iter()
        .filter(device_is_gpu)
        .collect();
    gpu_devices.sort_by_key(|a| std::cmp::Reverse(gpu_priority_score(a)));

    for dev in gpu_devices {
        let label = if dev.description.is_empty() {
            dev.name.clone()
        } else {
            dev.description.clone()
        };
        match Model::load_with(
            path,
            &ModelOptions {
                backend: Backend::Auto,
                device: Some(dev),
                no_mmap: false,
            },
        ) {
            Ok(model) => return Ok(model),
            Err(err) => {
                tracing::warn!("GPU load attempt on '{label}' failed ({err}); falling back");
            }
        }
    }

    Model::load_with(
        path,
        &ModelOptions {
            backend: Backend::Cpu,
            device: None,
            no_mmap: false,
        },
    )
    .map_err(|e| format!("Failed to load model: {e}"))
}

pub fn detect_handy_fluid_model() -> Option<PathBuf> {
    let roaming = BaseDirs::new()?.data_dir().to_path_buf();
    let candidate = roaming
        .join("com.pais.handy")
        .join("models")
        .join(RECOMMENDED_MODEL_FILENAME);
    (candidate.is_file() && inspect_voice_model(&candidate).is_ok()).then_some(candidate)
}

pub fn copy_handy_model(
    src: PathBuf,
    models_dir: PathBuf,
    cancel: Arc<AtomicBool>,
    mut on_progress: impl FnMut(DownloadProgress),
) {
    if let Err(err) = fs::create_dir_all(&models_dir) {
        on_progress(DownloadProgress::Done(Err(format!(
            "Could not create models folder: {err}"
        ))));
        return;
    }

    let mut reader = match File::open(&src) {
        Ok(f) => f,
        Err(err) => {
            on_progress(DownloadProgress::Done(Err(format!(
                "Could not open Handy model file: {err}"
            ))));
            return;
        }
    };

    let total = reader
        .metadata()
        .map(|m| m.len())
        .unwrap_or(RECOMMENDED_MODEL_BYTES);

    let mut magic = [0u8; 4];
    if let Err(err) = reader.read_exact(&mut magic) {
        on_progress(DownloadProgress::Done(Err(format!(
            "Failed reading Handy model header: {err}"
        ))));
        return;
    }
    if &magic != b"GGUF" {
        on_progress(DownloadProgress::Done(Err(
            "Selected Handy model does not have a valid GGUF header.".to_string(),
        )));
        return;
    }

    let final_path = models_dir.join(RECOMMENDED_MODEL_FILENAME);
    let part_path = models_dir.join(format!("{RECOMMENDED_MODEL_FILENAME}.part"));
    let _ = fs::remove_file(&part_path);

    let mut writer = match File::create(&part_path) {
        Ok(f) => f,
        Err(err) => {
            on_progress(DownloadProgress::Done(Err(format!(
                "Could not create temp model file: {err}"
            ))));
            return;
        }
    };

    if let Err(err) = writer.write_all(&magic) {
        drop(writer);
        let _ = fs::remove_file(&part_path);
        on_progress(DownloadProgress::Done(Err(format!(
            "Failed writing model header: {err}"
        ))));
        return;
    }

    let mut buf = vec![0u8; 128 * 1024];
    let mut copied: u64 = 4;
    let started = Instant::now();
    let mut last_emit = Instant::now();

    on_progress(DownloadProgress::Tick {
        received: copied,
        total,
        bytes_per_sec: 0,
        stage: "Copying from Handy".to_string(),
    });

    loop {
        if cancel.load(Ordering::Relaxed) {
            drop(writer);
            let _ = fs::remove_file(&part_path);
            on_progress(DownloadProgress::Done(Err("Copy cancelled.".to_string())));
            return;
        }

        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if let Err(err) = writer.write_all(&buf[..n]) {
                    drop(writer);
                    let _ = fs::remove_file(&part_path);
                    on_progress(DownloadProgress::Done(Err(format!(
                        "Failed copying model file: {err}"
                    ))));
                    return;
                }
                copied += n as u64;

                if last_emit.elapsed() >= Duration::from_millis(100) {
                    let secs = started.elapsed().as_secs_f64().max(0.05);
                    on_progress(DownloadProgress::Tick {
                        received: copied,
                        total,
                        bytes_per_sec: (copied as f64 / secs) as u64,
                        stage: "Copying from Handy".to_string(),
                    });
                    last_emit = Instant::now();
                }
            }
            Err(err) => {
                drop(writer);
                let _ = fs::remove_file(&part_path);
                on_progress(DownloadProgress::Done(Err(format!(
                    "Failed reading Handy model: {err}"
                ))));
                return;
            }
        }
    }

    if let Err(err) = writer.flush() {
        drop(writer);
        let _ = fs::remove_file(&part_path);
        on_progress(DownloadProgress::Done(Err(format!(
            "Failed flushing copied model: {err}"
        ))));
        return;
    }
    drop(writer);

    if final_path.exists() {
        let _ = fs::remove_file(&final_path);
    }
    if let Err(err) = fs::rename(&part_path, &final_path) {
        let _ = fs::remove_file(&part_path);
        on_progress(DownloadProgress::Done(Err(format!(
            "Failed finalizing copied model: {err}"
        ))));
        return;
    }

    on_progress(DownloadProgress::Done(Ok(final_path)));
}

#[derive(Debug, Clone)]
pub enum DownloadProgress {
    Tick {
        received: u64,
        total: u64,
        bytes_per_sec: u64,
        stage: String,
    },
    Done(Result<PathBuf, String>),
}

pub fn download_recommended_model(
    models_dir: PathBuf,
    cancel: Arc<AtomicBool>,
    mut on_progress: impl FnMut(DownloadProgress),
) {
    if let Err(err) = fs::create_dir_all(&models_dir) {
        on_progress(DownloadProgress::Done(Err(format!(
            "Could not create models folder: {err}"
        ))));
        return;
    }

    let final_path = models_dir.join(RECOMMENDED_MODEL_FILENAME);
    let part_path = models_dir.join(format!("{RECOMMENDED_MODEL_FILENAME}.part"));
    let _ = fs::remove_file(&part_path);

    let agent = ureq::Agent::config_builder()
        .timeout_global(None)
        .timeout_connect(Some(Duration::from_secs(20)))
        .build()
        .new_agent();

    let resp = match agent.get(RECOMMENDED_MODEL_URL).call() {
        Ok(r) => r,
        Err(err) => {
            on_progress(DownloadProgress::Done(Err(format!(
                "Download request failed: {err}"
            ))));
            return;
        }
    };

    let total = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(RECOMMENDED_MODEL_BYTES);

    let mut file = match File::create(&part_path) {
        Ok(f) => f,
        Err(err) => {
            on_progress(DownloadProgress::Done(Err(format!(
                "Could not create temp model file: {err}"
            ))));
            return;
        }
    };

    let mut reader = resp.into_body().into_reader();
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 128 * 1024];
    let mut received: u64 = 0;
    let started = Instant::now();
    let mut last_emit = Instant::now();

    on_progress(DownloadProgress::Tick {
        received: 0,
        total,
        bytes_per_sec: 0,
        stage: "Downloading from Hugging Face".to_string(),
    });

    loop {
        if cancel.load(Ordering::Relaxed) {
            drop(file);
            let _ = fs::remove_file(&part_path);
            on_progress(DownloadProgress::Done(Err("Download cancelled.".to_string())));
            return;
        }

        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if let Err(err) = file.write_all(&buf[..n]) {
                    drop(file);
                    let _ = fs::remove_file(&part_path);
                    on_progress(DownloadProgress::Done(Err(format!(
                        "Failed writing model file: {err}"
                    ))));
                    return;
                }
                hasher.update(&buf[..n]);
                received += n as u64;

                if last_emit.elapsed() >= Duration::from_millis(120) {
                    let secs = started.elapsed().as_secs_f64().max(0.05);
                    let bps = (received as f64 / secs) as u64;
                    on_progress(DownloadProgress::Tick {
                        received,
                        total,
                        bytes_per_sec: bps,
                        stage: "Downloading from Hugging Face".to_string(),
                    });
                    last_emit = Instant::now();
                }
            }
            Err(err) => {
                drop(file);
                let _ = fs::remove_file(&part_path);
                on_progress(DownloadProgress::Done(Err(format!(
                    "Download interrupted: {err}"
                ))));
                return;
            }
        }
    }

    if let Err(err) = file.flush() {
        drop(file);
        let _ = fs::remove_file(&part_path);
        on_progress(DownloadProgress::Done(Err(format!(
            "Failed flushing model file: {err}"
        ))));
        return;
    }
    drop(file);

    on_progress(DownloadProgress::Tick {
        received,
        total,
        bytes_per_sec: 0,
        stage: "Verifying SHA-256".to_string(),
    });

    let digest = format!("{:x}", hasher.finalize());
    if digest != RECOMMENDED_MODEL_SHA256 {
        let _ = fs::remove_file(&part_path);
        on_progress(DownloadProgress::Done(Err(format!(
            "Checksum mismatch (got {digest}, expected {RECOMMENDED_MODEL_SHA256})."
        ))));
        return;
    }

    if final_path.exists() {
        let _ = fs::remove_file(&final_path);
    }
    if let Err(err) = fs::rename(&part_path, &final_path) {
        let _ = fs::remove_file(&part_path);
        on_progress(DownloadProgress::Done(Err(format!(
            "Failed finalizing model file: {err}"
        ))));
        return;
    }

    on_progress(DownloadProgress::Done(Ok(final_path)));
}
