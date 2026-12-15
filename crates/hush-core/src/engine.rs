use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;
use transcribe_engine::{
    Backend, CancelToken, Error as EngineError, Feature, Model, ModelOptions, RunOptions,
    SessionOptions, Task, TimestampKind, VadOptions, VadSessionOptions,
};

use crate::history::SAMPLE_RATE_HZ;
use crate::models::{LoadedModel, load_model_sync};
use crate::settings::{ModelUnloadTimeout, Settings};

#[derive(Debug, Clone, Serialize)]
pub struct ModelLoadState {
    pub status: String,
    pub filename: Option<String>,
    pub arch: Option<String>,
    pub device_label: Option<String>,
    pub is_gpu: bool,
    pub supports_translate: bool,
    pub supports_timestamps: bool,
    pub max_timestamp_kind: String,
    pub supported_languages: Vec<String>,
    pub error: Option<String>,
}

impl Default for ModelLoadState {
    fn default() -> Self {
        Self {
            status: "unset".to_string(),
            filename: None,
            arch: None,
            device_label: None,
            is_gpu: false,
            supports_translate: false,
            supports_timestamps: false,
            max_timestamp_kind: "none".to_string(),
            supported_languages: Vec::new(),
            error: None,
        }
    }
}

pub enum EngineCmd {
    LoadModel {
        path: PathBuf,
        compute_device: String,
    },
    EnsureLoadedForRecording {
        path: PathBuf,
        compute_device: String,
    },
    RecordingCancelled,
    UnloadModel,
    UpdateUnloadTimeout(ModelUnloadTimeout),
    Transcribe {
        request_id: u64,
        retranscribe_history_id: Option<String>,
        pcm_16k: Vec<f32>,
        duration_ms: u64,
        settings: Box<Settings>,
        model_path: Option<PathBuf>,
        cancel: CancelToken,
    },
    Shutdown,
}

pub enum EngineEvent {
    ModelLoading {
        filename: String,
    },
    ModelLoaded(ModelLoadState),
    ModelUnloaded,
    ModelError {
        filename: String,
        error: String,
    },
    TranscribeDone {
        request_id: u64,
        retranscribe_history_id: Option<String>,
        pcm_16k: Vec<f32>,
        duration_ms: u64,
        model_name: String,
        language: Option<String>,
        raw_text: String,
    },
    TranscribeCancelled {
        request_id: u64,
    },
    TranscribeFailed {
        request_id: u64,
        retranscribe_history_id: Option<String>,
        error: String,
    },
}

pub struct EngineHandle {
    tx: Sender<EngineCmd>,
    pub has_silero_vad: bool,
}

impl EngineHandle {
    pub fn spawn(
        vad_model_path: Option<PathBuf>,
        initial_timeout: ModelUnloadTimeout,
        event_tx: Sender<EngineEvent>,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel::<EngineCmd>();
        let has_silero_vad = vad_model_path.as_ref().is_some_and(|p| p.is_file());

        thread::Builder::new()
            .name("hush-engine".to_string())
            .spawn(move || {
                let vad_model = vad_model_path.and_then(|p| {
                    match Model::load_with(
                        &p,
                        &ModelOptions {
                            backend: Backend::Cpu,
                            device: None,
                            no_mmap: false,
                        },
                    ) {
                        Ok(m) => {
                            tracing::info!("Loaded Silero VAD model from {}", p.display());
                            Some(m)
                        }
                        Err(err) => {
                            tracing::warn!(
                                "Could not load Silero VAD model ({err}); using RMS VAD"
                            );
                            None
                        }
                    }
                });

                let mut loaded_asr: Option<(LoadedModel, String)> = None;
                let mut unload_timeout = initial_timeout;
                let mut last_used = Instant::now();
                let mut recording_active = false;

                loop {
                    match cmd_rx.recv_timeout(Duration::from_secs(5)) {
                        Ok(EngineCmd::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
                        Ok(EngineCmd::UpdateUnloadTimeout(t)) => {
                            unload_timeout = t;
                            if t == ModelUnloadTimeout::Immediately
                                && !recording_active
                                && loaded_asr.take().is_some()
                            {
                                let _ = event_tx.send(EngineEvent::ModelUnloaded);
                                wake();
                            }
                        }
                        Ok(EngineCmd::RecordingCancelled) => {
                            recording_active = false;
                            if unload_timeout == ModelUnloadTimeout::Immediately
                                && loaded_asr.take().is_some()
                            {
                                let _ = event_tx.send(EngineEvent::ModelUnloaded);
                                wake();
                            }
                        }
                        Ok(EngineCmd::UnloadModel) => {
                            if loaded_asr.take().is_some() {
                                let _ = event_tx.send(EngineEvent::ModelUnloaded);
                                wake();
                            }
                        }
                        Ok(EngineCmd::LoadModel {
                            path,
                            compute_device,
                        }) => {
                            if let Some((cur, cur_dev)) = &loaded_asr
                                && cur.path == path
                                && cur_dev == &compute_device
                            {
                                let _ =
                                    event_tx.send(EngineEvent::ModelLoaded(loaded_to_state(cur)));
                                wake();
                                continue;
                            }
                            loaded_asr = None;
                            let filename = path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("model")
                                .to_string();
                            let _ = event_tx.send(EngineEvent::ModelLoading {
                                filename: filename.clone(),
                            });
                            wake();

                            match load_model_sync(&path, &compute_device) {
                                Ok(model) => {
                                    let state = loaded_to_state(&model);
                                    loaded_asr = Some((model, compute_device));
                                    last_used = Instant::now();
                                    let _ = event_tx.send(EngineEvent::ModelLoaded(state));
                                }
                                Err(err) => {
                                    let _ = event_tx.send(EngineEvent::ModelError {
                                        filename,
                                        error: err,
                                    });
                                }
                            }
                            wake();
                        }
                        Ok(EngineCmd::EnsureLoadedForRecording {
                            path,
                            compute_device,
                        }) => {
                            recording_active = true;
                            let already = loaded_asr
                                .as_ref()
                                .is_some_and(|(m, d)| m.path == path && d == &compute_device);
                            if already {
                                last_used = Instant::now();
                                continue;
                            }
                            loaded_asr = None;
                            let filename = path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("model")
                                .to_string();
                            let _ = event_tx.send(EngineEvent::ModelLoading {
                                filename: filename.clone(),
                            });
                            wake();
                            match load_model_sync(&path, &compute_device) {
                                Ok(model) => {
                                    let state = loaded_to_state(&model);
                                    loaded_asr = Some((model, compute_device));
                                    last_used = Instant::now();
                                    let _ = event_tx.send(EngineEvent::ModelLoaded(state));
                                }
                                Err(err) => {
                                    let _ = event_tx.send(EngineEvent::ModelError {
                                        filename,
                                        error: err,
                                    });
                                }
                            }
                            wake();
                        }
                        Ok(EngineCmd::Transcribe {
                            request_id,
                            retranscribe_history_id,
                            pcm_16k,
                            duration_ms,
                            settings,
                            model_path,
                            cancel,
                        }) => {
                            recording_active = false;
                            if cancel.is_cancelled() {
                                let _ =
                                    event_tx.send(EngineEvent::TranscribeCancelled { request_id });
                                wake();
                                continue;
                            }

                            // Ensure model is loaded if unloaded/absent.
                            if let Some(path) = model_path.as_ref() {
                                let need_load = loaded_asr.as_ref().is_none_or(|(m, d)| {
                                    m.path != *path || d != &settings.compute_device
                                });
                                if need_load {
                                    let filename = path
                                        .file_name()
                                        .and_then(|n| n.to_str())
                                        .unwrap_or("model")
                                        .to_string();
                                    let _ = event_tx.send(EngineEvent::ModelLoading {
                                        filename: filename.clone(),
                                    });
                                    wake();
                                    match load_model_sync(path, &settings.compute_device) {
                                        Ok(model) => {
                                            let state = loaded_to_state(&model);
                                            loaded_asr =
                                                Some((model, settings.compute_device.clone()));
                                            let _ = event_tx.send(EngineEvent::ModelLoaded(state));
                                            wake();
                                        }
                                        Err(err) => {
                                            let _ = event_tx.send(EngineEvent::ModelError {
                                                filename,
                                                error: err.clone(),
                                            });
                                            let _ = event_tx.send(EngineEvent::TranscribeFailed {
                                                request_id,
                                                retranscribe_history_id,
                                                error: err,
                                            });
                                            wake();
                                            continue;
                                        }
                                    }
                                }
                            }

                            let Some((loaded, _)) = loaded_asr.as_ref() else {
                                let _ = event_tx.send(EngineEvent::TranscribeFailed {
                                    request_id,
                                    retranscribe_history_id,
                                    error: "No model is loaded.".to_string(),
                                });
                                wake();
                                continue;
                            };

                            let speech_pcm = if settings.vad_enabled {
                                extract_speech_pcm(&pcm_16k, vad_model.as_ref(), &cancel)
                            } else {
                                Some(pcm_16k.clone())
                            };

                            if cancel.is_cancelled() {
                                let _ =
                                    event_tx.send(EngineEvent::TranscribeCancelled { request_id });
                                wake();
                                continue;
                            }

                            let Some(filtered_pcm) = speech_pcm else {
                                // Pure silence / no speech detected.
                                let _ = event_tx.send(EngineEvent::TranscribeDone {
                                    request_id,
                                    retranscribe_history_id,
                                    pcm_16k,
                                    duration_ms,
                                    model_name: loaded.filename.clone(),
                                    language: None,
                                    raw_text: String::new(),
                                });
                                last_used = Instant::now();
                                if settings.model_unload_timeout == ModelUnloadTimeout::Immediately
                                {
                                    loaded_asr = None;
                                    let _ = event_tx.send(EngineEvent::ModelUnloaded);
                                }
                                wake();
                                continue;
                            };

                            let outcome =
                                run_asr_inference(loaded, &filtered_pcm, &settings, &cancel);
                            let model_name = loaded.filename.clone();
                            last_used = Instant::now();

                            if settings.model_unload_timeout == ModelUnloadTimeout::Immediately {
                                loaded_asr = None;
                                let _ = event_tx.send(EngineEvent::ModelUnloaded);
                            }

                            match outcome {
                                Ok((raw_text, language)) => {
                                    let _ = event_tx.send(EngineEvent::TranscribeDone {
                                        request_id,
                                        retranscribe_history_id,
                                        pcm_16k,
                                        duration_ms,
                                        model_name,
                                        language,
                                        raw_text,
                                    });
                                }
                                Err(InferErr::Cancelled) => {
                                    let _ = event_tx
                                        .send(EngineEvent::TranscribeCancelled { request_id });
                                }
                                Err(InferErr::Failed(error)) => {
                                    let _ = event_tx.send(EngineEvent::TranscribeFailed {
                                        request_id,
                                        retranscribe_history_id,
                                        error,
                                    });
                                }
                            }
                            wake();
                        }
                        Err(RecvTimeoutError::Timeout) => {
                            if !recording_active
                                && loaded_asr.is_some()
                                && let Some(dur) = unload_timeout.as_duration()
                                && last_used.elapsed() >= dur
                            {
                                loaded_asr = None;
                                let _ = event_tx.send(EngineEvent::ModelUnloaded);
                                wake();
                            }
                        }
                    }
                }
            })
            .expect("spawn hush-engine thread");

        Self {
            tx: cmd_tx,
            has_silero_vad,
        }
    }

    pub fn send(&self, cmd: EngineCmd) {
        let _ = self.tx.send(cmd);
    }
}

pub fn timestamp_kind_label(kind: TimestampKind) -> &'static str {
    match kind {
        TimestampKind::None => "none",
        TimestampKind::Auto => "auto",
        TimestampKind::Segment => "segment",
        TimestampKind::Word => "word",
        TimestampKind::Token => "token",
    }
}

pub fn loaded_to_state(loaded: &LoadedModel) -> ModelLoadState {
    let max_ts = loaded.capabilities.max_timestamp_kind;
    ModelLoadState {
        status: "ready".to_string(),
        filename: Some(loaded.filename.clone()),
        arch: Some(loaded.arch.clone()),
        device_label: Some(loaded.device_label.clone()),
        is_gpu: loaded.is_gpu,
        supports_translate: loaded.capabilities.supports_translate,
        supports_timestamps: max_ts != TimestampKind::None,
        max_timestamp_kind: timestamp_kind_label(max_ts).to_string(),
        supported_languages: loaded.capabilities.languages.clone(),
        error: None,
    }
}

#[derive(Debug)]
pub enum InferErr {
    Cancelled,
    Failed(String),
}

pub fn run_asr_inference(
    loaded: &LoadedModel,
    pcm: &[f32],
    settings: &Settings,
    cancel: &CancelToken,
) -> Result<(String, Option<String>), InferErr> {
    if pcm.len() < (SAMPLE_RATE_HZ as usize / 10) {
        return Ok((String::new(), None));
    }

    let n_threads = if cfg!(target_os = "android") {
        let available = std::thread::available_parallelism()
            .map_or(2, |n| n.get())
            .clamp(2, 6);
        (if settings.threads == 0 {
            available
        } else {
            settings.threads.clamp(1, available)
        }) as i32
    } else if settings.threads == 0 {
        0
    } else {
        settings.threads.clamp(1, i32::MAX as usize) as i32
    };
    let mut session = loaded
        .model
        .session_with(&SessionOptions {
            n_threads,
            ..SessionOptions::default()
        })
        .map_err(|e| InferErr::Failed(e.to_string()))?;

    session.set_cancel_token(cancel);

    let caps = &loaded.capabilities;
    let language = if settings.selected_language == "auto" {
        None
    } else if caps.languages.is_empty()
        || caps
            .languages
            .iter()
            .any(|l| l.eq_ignore_ascii_case(&settings.selected_language))
    {
        Some(settings.selected_language.clone())
    } else {
        None
    };

    let task = if settings.translate_to_english && caps.supports_translate {
        Task::Translate
    } else {
        Task::Transcribe
    };

    let vocabulary = if loaded.model.supports(Feature::Vocabulary) {
        settings
            .custom_words
            .iter()
            .map(|w| w.trim().to_string())
            .filter(|w| !w.is_empty())
            .collect()
    } else {
        Vec::new()
    };

    let run_opts = RunOptions {
        task,
        timestamps: TimestampKind::None,
        language,
        vocabulary,
        ..RunOptions::default()
    };

    let max_ms = if caps.max_audio_ms > 0 {
        caps.max_audio_ms as u64
    } else {
        30_000
    };
    let safe_max_ms = max_ms.saturating_sub(500).max(5_000);
    let total_ms = ((pcm.len() as u128 * 1000) / SAMPLE_RATE_HZ as u128) as u64;

    let chunks = if settings.long_form_chunking && total_ms > safe_max_ms {
        split_long_audio(pcm, safe_max_ms, safe_max_ms.min(24_000))
    } else {
        let cap_samples = ms_to_samples(safe_max_ms).min(pcm.len());
        vec![(0, cap_samples)]
    };

    let mut texts = Vec::new();
    let mut detected_lang: Option<String> = None;

    for (start, end) in chunks {
        if cancel.is_cancelled() {
            return Err(InferErr::Cancelled);
        }
        if end.saturating_sub(start) < (SAMPLE_RATE_HZ as usize / 10) {
            continue;
        }
        match session.run(&pcm[start..end], &run_opts) {
            Ok(transcript) => {
                if detected_lang.is_none() {
                    detected_lang = transcript.language;
                }
                let trimmed = transcript.text.trim();
                if !trimmed.is_empty() {
                    texts.push(trimmed.to_string());
                }
            }
            Err(EngineError::Aborted { .. }) => return Err(InferErr::Cancelled),
            Err(EngineError::InputTooShort(_)) => {}
            Err(err) => return Err(InferErr::Failed(err.to_string())),
        }
    }

    Ok((texts.join(" "), detected_lang))
}

pub fn extract_speech_pcm(
    pcm: &[f32],
    vad_model: Option<&Model>,
    cancel: &CancelToken,
) -> Option<Vec<f32>> {
    if pcm.len() < (SAMPLE_RATE_HZ as usize / 5) {
        return None;
    }

    if let Some(model) = vad_model
        && let Ok(mut vad) = model.vad_session_with(&VadSessionOptions { n_threads: 2 })
    {
        vad.set_cancel_token(cancel);
        let opts = VadOptions {
            threshold: 0.45,
            neg_threshold: -1.0,
            min_speech_ms: 150,
            min_silence_ms: 150,
            speech_pad_ms: 120,
            max_speech_ms: 0,
        };
        if let Ok(res) = vad.run(pcm, &opts) {
            if res.segments.is_empty() {
                return None;
            }
            let mut out = Vec::with_capacity(pcm.len());
            let mut prev_end = 0usize;
            for seg in res.segments {
                let s = (seg.start_sample.max(0) as usize)
                    .min(pcm.len())
                    .max(prev_end);
                let e = (seg.end_sample.max(0) as usize).min(pcm.len());
                if e > s {
                    out.extend_from_slice(&pcm[s..e]);
                    prev_end = e;
                }
            }
            return (!out.is_empty()).then_some(out);
        }
    }

    if cancel.is_cancelled() {
        return None;
    }

    // Fallback RMS silence trim if Silero GGUF is unavailable.
    let frame = (SAMPLE_RATE_HZ as usize) / 50; // 20ms
    let mut active_start: Option<usize> = None;
    let mut active_end = 0usize;
    for (idx, chunk) in pcm.chunks(frame).enumerate() {
        let rms = (chunk.iter().map(|&s| s * s).sum::<f32>() / chunk.len().max(1) as f32).sqrt();
        if rms >= 0.008 {
            if active_start.is_none() {
                active_start = Some((idx * frame).saturating_sub(frame * 8));
            }
            active_end = ((idx + 1) * frame + frame * 12).min(pcm.len());
        }
    }
    let start = active_start?;
    if active_end <= start {
        return None;
    }
    Some(pcm[start..active_end].to_vec())
}

fn ms_to_samples(ms: u64) -> usize {
    ((ms as u128 * SAMPLE_RATE_HZ as u128) / 1000) as usize
}

fn split_long_audio(pcm: &[f32], max_ms: u64, target_ms: u64) -> Vec<(usize, usize)> {
    let frame = (SAMPLE_RATE_HZ as usize) / 50;
    let num_frames = pcm.len().div_ceil(frame);
    let mut energies = Vec::with_capacity(num_frames);
    for chunk in pcm.chunks(frame) {
        let rms = (chunk.iter().map(|&s| s * s).sum::<f32>() / chunk.len().max(1) as f32).sqrt();
        energies.push(rms);
    }

    let max_frames = (ms_to_samples(max_ms) / frame).max(50);
    let target_frames = (ms_to_samples(target_ms) / frame).clamp(25, max_frames);
    let min_split = (target_frames * 55) / 100;

    let mut chunks = Vec::new();
    let mut cursor = 0usize;
    while cursor < num_frames {
        if num_frames - cursor <= max_frames {
            let s = (cursor * frame).min(pcm.len());
            chunks.push((s, pcm.len()));
            break;
        }
        let lo = (cursor + min_split.max(1)).min(num_frames - 1);
        let hi = (cursor + max_frames).min(num_frames - 1);
        let preferred = (cursor + target_frames).min(hi);

        let mut best_f = preferred;
        let mut best_score = f32::MAX;
        for (offset, &e) in energies[lo..=hi].iter().enumerate() {
            let f = lo + offset;
            let dist_penalty = ((f as isize - preferred as isize).abs() as f32) * 0.00005;
            let score = e + dist_penalty;
            if score < best_score {
                best_score = score;
                best_f = f;
            }
        }
        let s = (cursor * frame).min(pcm.len());
        let e = (best_f * frame).min(pcm.len());
        if e > s {
            chunks.push((s, e));
        }
        cursor = best_f.max(cursor + 1);
    }
    chunks
}
