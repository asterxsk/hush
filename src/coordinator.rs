use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use arboard::Clipboard;
use hush_core::cleanup::{
    CleanupError, CleanupInput, CleanupMode, CleanupProvider, CleanupProviderConfig,
    CleanupProviderId, CleanupService, CleanupStyle, CloudCleanupProvider, TEST_SAMPLE_TRANSCRIPT,
    TestProviderResult, fetch_provider_models, select_catalog_model,
    test_cleanup_provider_with_style,
};
use hush_core::cleanup_models::{
    CleanupModelInfo, RECOMMENDED_CLEANUP_MODEL_BYTES, RECOMMENDED_CLEANUP_MODEL_DISPLAY,
    RECOMMENDED_CLEANUP_MODEL_FILENAME, download_recommended_cleanup_model,
    recommended_cleanup_model_info, resolve_cleanup_model_path,
};
use hush_core::stt::{SttProvider, TranscriptSegment};
use serde::Serialize;
use tao::event_loop::EventLoopProxy;
use transcribe_engine::CancelToken;
use tray_icon::menu::MenuId;

use crate::audio::{
    AudioCapture, AudioStartState, HistoryAudioPlayer, InputDeviceInfo, OutputDeviceInfo,
    list_input_devices, list_output_devices, play_feedback_chime, play_feedback_chime_with_done,
};
use crate::audio_file::{
    SUPPORTED_AUDIO_EXTENSIONS, SUPPORTED_MEDIA_EXTENSIONS, SUPPORTED_VIDEO_EXTENSIONS,
    decode_audio_file_to_16k, decode_base64_bytes, is_supported_media_path,
};
use crate::autostart::set_autostart;
use crate::engine::{EngineCmd, EngineEvent, EngineHandle, ModelLoadState};
use crate::history::{HistoryEntry, HistoryStore, NewDictation, SAMPLE_RATE_HZ};
use crate::hotkey::{CaptureTarget, HotkeyEvent, HotkeyManager};
use crate::local_cleanup::LocalCleanupRunner;
use crate::models::{
    ComputeDeviceInfo, DiscoveredModel, DownloadProgress, RECOMMENDED_MODEL_BYTES,
    RECOMMENDED_MODEL_DISPLAY, RECOMMENDED_MODEL_FILENAME, copy_handy_model,
    detect_handy_fluid_model, download_recommended_model, list_compute_devices, pick_default_model,
    scan_models_dir,
};
use crate::overlay::{OverlayController, OverlayMode};
use crate::paste::{PasteOutcome, deliver_transcript};
use crate::paths::AppPaths;
use crate::secrets::{ApiKeyStatus, SecretStore};
use crate::settings::{ModelUnloadTimeout, Settings, ShortcutActivation};
use crate::text_cleanup::{apply_post_cleanup, clean_transcript};
use crate::tray::{TrayAction, TrayController, TrayIconStatus};
use crate::updater::{
    InstallOutcome, UpdateCheckResult, UpdateDownloadEvent, UpdatePhase, UpdateSnapshot,
    download_release, fetch_releases, is_newer_version, launch_installer,
};

#[derive(Debug)]
pub struct StartupDiscoveryData {
    pub scanned_dir: PathBuf,
    pub models: Vec<DiscoveredModel>,
    pub compute_devices: Vec<ComputeDeviceInfo>,
    pub input_devices: Vec<InputDeviceInfo>,
    pub output_devices: Vec<OutputDeviceInfo>,
    pub handy_model_path: Option<PathBuf>,
}

#[derive(Debug)]
pub struct CleanupDonePayload {
    pub request_id: u64,
    pub retranscribe_history_id: Option<String>,
    pub pcm_16k: Vec<f32>,
    pub duration_ms: u64,
    pub model_name: String,
    pub language: Option<String>,
    pub raw_text: String,
    pub cleaned_text: String,
    pub notice: Option<String>,
}

#[derive(Debug)]
pub enum UserEvent {
    Wake,
    Hotkey(HotkeyEvent),
    TrayClick,
    TrayMenu(MenuId),
    FinishDelayedStop(u64),
    AudioInputReady {
        session_id: u64,
        from_timeout: bool,
    },
    ChimeFinished {
        session_id: u64,
    },
    PlaybackEnded(String, u64),
    StartupDiscoveryDone(StartupDiscoveryData),
    ModelsDirPicked(Option<PathBuf>),
    ModelsScanned {
        dir: PathBuf,
        models: Vec<DiscoveredModel>,
        prefer: Option<String>,
    },
    AudioDevicesRefreshed {
        inputs: Vec<InputDeviceInfo>,
        outputs: Vec<OutputDeviceInfo>,
    },
    PasteFinished(PasteOutcome),
    CleanupDone(CleanupDonePayload),
    CleanupCancelled {
        request_id: u64,
    },
    ProviderModelsFetched {
        provider: String,
        result: Result<Vec<String>, String>,
    },
    CleanupTestDone(TestProviderResult),
    AudioFilePicked(Option<PathBuf>),
    FileDecoded {
        job_id: u64,
        result: Result<(Vec<f32>, u64), String>,
    },
    FileExported(Result<PathBuf, String>),
    UpdateCheckDone(UpdateCheckResult),
    ShowWindow,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DictationStage {
    Idle,
    Recording,
    Transcribing,
    Pasting,
}

#[derive(Debug, Clone, Serialize)]
pub struct DownloadSnapshot {
    pub active: bool,
    pub model_name: String,
    pub received_bytes: u64,
    pub total_bytes: u64,
    pub bytes_per_sec: u64,
    pub stage: String,
    pub error: Option<String>,
}

impl Default for DownloadSnapshot {
    fn default() -> Self {
        Self {
            active: false,
            model_name: RECOMMENDED_MODEL_DISPLAY.to_string(),
            received_bytes: 0,
            total_bytes: RECOMMENDED_MODEL_BYTES,
            bytes_per_sec: 0,
            stage: String::new(),
            error: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct NoticeSnapshot {
    pub kind: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PathsSnapshot {
    pub app_data_dir: String,
    pub models_dir: String,
    pub logs_dir: String,
    pub recordings_dir: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct FileTranscriptionSnapshot {
    pub status: String,
    pub file_name: Option<String>,
    pub file_path: Option<String>,
    pub duration_ms: Option<u64>,
    pub model_name: Option<String>,
    pub language: Option<String>,
    pub supports_timestamps: bool,
    pub segments: Vec<TranscriptSegment>,
    pub text: String,
    pub error: Option<String>,
}

impl Default for FileTranscriptionSnapshot {
    fn default() -> Self {
        Self {
            status: "idle".to_string(),
            file_name: None,
            file_path: None,
            duration_ms: None,
            model_name: None,
            language: None,
            supports_timestamps: false,
            segments: Vec::new(),
            text: String::new(),
            error: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct AppSnapshot {
    pub version: String,
    pub engine_version: String,
    pub platform: String,
    pub hotkey_hook_active: bool,
    pub settings: Settings,
    pub models: Vec<DiscoveredModel>,
    pub model_state: ModelLoadState,
    pub compute_devices: Vec<ComputeDeviceInfo>,
    pub input_devices: Vec<InputDeviceInfo>,
    pub output_devices: Vec<OutputDeviceInfo>,
    pub dictation_stage: DictationStage,
    pub vad_backend: String,
    pub max_threads: usize,
    pub history: Vec<HistoryEntry>,
    pub playing_history_id: Option<String>,
    pub retranscribing_id: Option<String>,
    pub file_transcription: FileTranscriptionSnapshot,
    pub download: DownloadSnapshot,
    pub update: UpdateSnapshot,
    pub recommended_model_present: bool,
    pub handy_model_path: Option<String>,
    pub api_keys: HashMap<String, ApiKeyStatus>,
    pub cleanup_model: CleanupModelInfo,
    pub cleanup_binary_available: bool,
    pub cleanup_download: DownloadSnapshot,
    pub provider_models: HashMap<String, Vec<String>>,
    pub provider_models_loading: HashMap<String, bool>,
    pub provider_models_error: HashMap<String, String>,
    pub cleanup_test_result: Option<TestProviderResult>,
    pub cleanup_testing_provider: Option<String>,
    pub notice: Option<NoticeSnapshot>,
    pub paths: PathsSnapshot,
}

pub enum CoordinatorCmd {
    PushSnapshot,
    QuitRequested,
    OpenSettings,
}

pub struct Coordinator {
    pub paths: AppPaths,
    pub settings: Settings,
    models: Vec<DiscoveredModel>,
    model_state: ModelLoadState,
    compute_devices: Vec<ComputeDeviceInfo>,
    input_devices: Vec<InputDeviceInfo>,
    output_devices: Vec<OutputDeviceInfo>,
    dictation_stage: DictationStage,
    history: HistoryStore,
    audio: AudioCapture,
    player: HistoryAudioPlayer,
    overlay: OverlayController,
    tray: Option<TrayController>,
    hotkey: HotkeyManager,
    engine: EngineHandle,
    engine_rx: Receiver<EngineEvent>,
    download_rx: Option<Receiver<DownloadProgress>>,
    download_cancel: Option<Arc<AtomicBool>>,
    download: DownloadSnapshot,
    update: UpdateSnapshot,
    update_download_rx: Option<Receiver<UpdateDownloadEvent>>,
    update_download_cancel: Option<Arc<AtomicBool>>,
    handy_model_path: Option<PathBuf>,
    picking_folder: bool,
    last_tray_signature: String,
    notice: Option<NoticeSnapshot>,
    preserve_notice_after_paste: bool,
    active_cancel: Option<CancelToken>,
    active_request_id: u64,
    recording_session_id: u64,
    recording_preload_session: u64,
    recording_audio_ready: bool,
    recording_model_path: Option<PathBuf>,
    mic_ready_cancel_tx: Option<Sender<()>>,
    startup_warmup_done: bool,
    recording_started_at: Option<Instant>,
    stopping_tail_pending: bool,
    retranscribing_id: Option<String>,
    secrets: SecretStore,
    cleanup_service: Arc<CleanupService>,
    local_cleanup: LocalCleanupRunner,
    cleanup_download_rx: Option<Receiver<hush_core::models::DownloadProgress>>,
    cleanup_download_cancel: Option<Arc<AtomicBool>>,
    cleanup_download: DownloadSnapshot,
    provider_models: HashMap<String, Vec<String>>,
    provider_models_loading: HashMap<String, bool>,
    provider_models_error: HashMap<String, String>,
    cleanup_test_result: Option<TestProviderResult>,
    cleanup_testing_provider: Option<String>,
    recording_app_name: Option<String>,
    picking_audio_file: bool,
    file_job_id: u64,
    file_cancel: Option<CancelToken>,
    file_transcription: FileTranscriptionSnapshot,
    proxy: EventLoopProxy<UserEvent>,
}

impl Coordinator {
    pub fn new(proxy: EventLoopProxy<UserEvent>) -> Self {
        let paths = AppPaths::resolve();
        let (settings, load_err) = Settings::load_or_default(&paths);
        let _ = paths.ensure_dirs(&settings.models_dir);

        if settings.onboarding_completed
            && let Err(err) = set_autostart(settings.autostart_enabled, settings.start_hidden)
        {
            tracing::warn!("Could not sync autostart entry: {err}");
        }

        let models = Vec::new();
        let compute_devices = vec![ComputeDeviceInfo {
            id: "auto".to_string(),
            label: "Auto (GPU preferred)".to_string(),
            badge: "Auto".to_string(),
            is_gpu: true,
        }];
        let input_devices = Vec::new();
        let output_devices = Vec::new();
        let history = HistoryStore::load(paths.history_file.clone(), paths.recordings_dir.clone());

        let level_bits = Arc::new(AtomicU32::new(0.0f32.to_bits()));
        let mut audio = AudioCapture::new(Arc::clone(&level_bits));
        audio.sync_warm_stream(
            settings.always_on_microphone,
            settings.selected_microphone.as_deref(),
            settings.selected_channel,
        );

        let overlay = OverlayController::spawn(level_bits);

        let (engine_tx, engine_rx) = mpsc::channel();
        let wake_proxy = proxy.clone();
        let engine = EngineHandle::spawn(
            AppPaths::bundled_vad_model_path(),
            settings.model_unload_timeout,
            engine_tx,
            move || {
                let _ = wake_proxy.send_event(UserEvent::Wake);
            },
        );

        let hk_proxy = proxy.clone();
        let hotkey = HotkeyManager::spawn(
            &settings.transcribe_shortcut,
            &settings.cancel_shortcut,
            move |ev| {
                let _ = hk_proxy.send_event(UserEvent::Hotkey(ev));
            },
        );

        let tray_proxy = proxy.clone();
        let menu_proxy = proxy.clone();
        TrayController::install_handlers(
            move || {
                let _ = tray_proxy.send_event(UserEvent::TrayClick);
            },
            move |id| {
                let _ = menu_proxy.send_event(UserEvent::TrayMenu(id));
            },
        );

        let can_copy = history.latest_text().is_some();
        let tray = TrayController::new(
            settings.show_tray_icon,
            &models,
            settings.selected_model.as_deref(),
            &settings.selected_language,
            can_copy,
            false,
            false,
        )
        .map_err(|err| tracing::warn!("{err}"))
        .ok();

        let notice = load_err.map(|message| NoticeSnapshot {
            kind: "warning".to_string(),
            message,
        });

        let secrets = SecretStore::new(paths.secrets_fallback_file.clone());
        let cleanup_download = DownloadSnapshot {
            active: false,
            model_name: RECOMMENDED_CLEANUP_MODEL_DISPLAY.to_string(),
            received_bytes: 0,
            total_bytes: RECOMMENDED_CLEANUP_MODEL_BYTES,
            bytes_per_sec: 0,
            stage: String::new(),
            error: None,
        };

        let mut coord = Self {
            paths,
            settings,
            models,
            model_state: ModelLoadState::default(),
            compute_devices,
            input_devices,
            output_devices,
            dictation_stage: DictationStage::Idle,
            history,
            audio,
            player: HistoryAudioPlayer::new(),
            overlay,
            tray,
            hotkey,
            engine,
            engine_rx,
            download_rx: None,
            download_cancel: None,
            download: DownloadSnapshot::default(),
            update: UpdateSnapshot::default(),
            update_download_rx: None,
            update_download_cancel: None,
            handy_model_path: None,
            picking_folder: false,
            last_tray_signature: String::new(),
            notice,
            preserve_notice_after_paste: false,
            active_cancel: None,
            active_request_id: 0,
            recording_session_id: 0,
            recording_preload_session: 0,
            recording_audio_ready: false,
            recording_model_path: None,
            mic_ready_cancel_tx: None,
            startup_warmup_done: false,
            recording_started_at: None,
            stopping_tail_pending: false,
            retranscribing_id: None,
            secrets,
            cleanup_service: Arc::new(CleanupService::new()),
            local_cleanup: LocalCleanupRunner::new(),
            cleanup_download_rx: None,
            cleanup_download_cancel: None,
            cleanup_download,
            provider_models: HashMap::new(),
            provider_models_loading: HashMap::new(),
            provider_models_error: HashMap::new(),
            cleanup_test_result: None,
            cleanup_testing_provider: None,
            recording_app_name: None,
            picking_audio_file: false,
            file_job_id: 0,
            file_cancel: None,
            file_transcription: FileTranscriptionSnapshot::default(),
            proxy: proxy.clone(),
        };

        let init_dir = coord.settings.models_dir.clone();
        let init_proxy = proxy;
        thread::Builder::new()
            .name("hush-init".to_string())
            .spawn(move || {
                let data = StartupDiscoveryData {
                    scanned_dir: init_dir.clone(),
                    models: scan_models_dir(&init_dir),
                    compute_devices: list_compute_devices(),
                    input_devices: list_input_devices(),
                    output_devices: list_output_devices(),
                    handy_model_path: detect_handy_fluid_model(),
                };
                let _ = init_proxy.send_event(UserEvent::StartupDiscoveryDone(data));
            })
            .ok();

        // Check for updates once when the app opens; never on periodic intervals.
        coord.start_update_check(true);

        // If any configured cloud cleanup provider has an API key saved (e.g. from a
        // previous session or fresh setup with no model selected yet), fetch its catalog
        // in the background so the model dropdown and auto-selection stay up to date.
        let providers_to_prefetch: Vec<&'static str> = coord
            .settings
            .cleanup
            .providers
            .iter()
            .filter(|p| {
                coord.secrets.get_key(p.id.secret_key_name()).is_some()
                    && (p.model.trim().is_empty()
                        || coord.settings.cleanup.mode == CleanupMode::Cloud)
            })
            .map(|p| p.id.secret_key_name())
            .collect();
        for provider_name in providers_to_prefetch {
            coord.start_fetch_provider_models(provider_name);
        }

        coord
    }

    pub fn on_startup_discovery_done(&mut self, data: StartupDiscoveryData) {
        self.compute_devices = data.compute_devices;
        self.input_devices = data.input_devices;
        self.output_devices = data.output_devices;
        self.handy_model_path = data.handy_model_path;

        if data.scanned_dir == self.settings.models_dir {
            self.models = data.models;
            let default_model =
                pick_default_model(&self.models, self.settings.selected_model.as_deref());
            if self.settings.selected_model != default_model {
                self.settings.selected_model = default_model;
                let _ = self.settings.save(&self.paths.settings_file);
            }
            if self.settings.selected_model.is_some() {
                self.clear_model_warning_notice();
            }
            self.trigger_initial_model_load();
        } else {
            self.sync_tray();
        }

        if !self.startup_warmup_done {
            self.startup_warmup_done = true;
            if !self.settings.always_on_microphone && self.dictation_stage == DictationStage::Idle {
                self.audio.spawn_startup_warmup(
                    self.settings.selected_microphone.clone(),
                    self.settings.selected_channel,
                );
            }
        }
    }

    fn trigger_initial_model_load(&mut self) {
        if let Some(path) = self.selected_model_path() {
            if self.settings.model_unload_timeout == ModelUnloadTimeout::Immediately {
                // Keep model ready to load on demand when set to Immediately, OR mark standby.
                self.model_state = ModelLoadState {
                    status: "unloaded".to_string(),
                    filename: self.settings.selected_model.clone(),
                    ..Default::default()
                };
            } else {
                self.engine.send(EngineCmd::LoadModel {
                    path,
                    compute_device: self.settings.compute_device.clone(),
                });
            }
        } else {
            self.model_state = ModelLoadState::default();
        }
        self.sync_tray();
    }

    fn selected_model_path(&self) -> Option<PathBuf> {
        if let Some(name) = self.settings.selected_model.as_deref() {
            if let Some(found) = self
                .models
                .iter()
                .find(|m| m.filename.eq_ignore_ascii_case(name))
            {
                return Some(found.path.clone());
            }
            // During startup discovery (before `self.models` is populated), resolve the saved model
            // directly on disk so pressing the hotkey immediately starts recording + loading.
            let direct = self.settings.models_dir.join(name);
            if direct.is_file() {
                return Some(direct);
            }
            return None;
        }
        if self.models.is_empty() {
            let recommended = self.settings.models_dir.join(RECOMMENDED_MODEL_FILENAME);
            if recommended.is_file() {
                return Some(recommended);
            }
        }
        None
    }

    pub fn poll_background(&mut self) -> bool {
        let mut changed = false;

        let engine_events: Vec<EngineEvent> = self.engine_rx.try_iter().collect();
        for ev in engine_events {
            changed = true;
            match ev {
                EngineEvent::ModelLoading { filename } => {
                    self.clear_model_warning_notice();
                    self.model_state.status = "loading".to_string();
                    self.model_state.filename = Some(filename);
                    self.model_state.error = None;
                    self.sync_overlay();
                }
                EngineEvent::ModelLoaded(state) => {
                    self.clear_model_warning_notice();
                    self.model_state = state;
                    self.sync_overlay();
                    self.sync_tray();
                }
                EngineEvent::ModelUnloaded => {
                    self.model_state.status = if self.settings.selected_model.is_some() {
                        "unloaded".to_string()
                    } else {
                        "unset".to_string()
                    };
                    self.model_state.device_label = None;
                    self.model_state.error = None;
                    self.sync_tray();
                }
                EngineEvent::ModelError { filename, error } => {
                    self.model_state = ModelLoadState {
                        status: "error".to_string(),
                        filename: Some(filename),
                        error: Some(error.clone()),
                        ..Default::default()
                    };
                    self.sync_overlay();
                    self.sync_tray();
                }
                EngineEvent::TranscribeDone {
                    request_id,
                    retranscribe_history_id,
                    pcm_16k,
                    duration_ms,
                    model_name,
                    language,
                    raw_text,
                } => {
                    if request_id != self.active_request_id {
                        continue;
                    }
                    if raw_text.trim().is_empty() {
                        self.active_cancel = None;
                        self.hotkey.set_cancel_armed(false);
                        if retranscribe_history_id.is_some() {
                            self.retranscribing_id = None;
                        }
                        self.dictation_stage = DictationStage::Idle;
                        self.sync_overlay();
                        self.sync_tray();
                        continue;
                    }

                    match self.settings.cleanup.mode {
                        CleanupMode::Off | CleanupMode::Rules => {
                            self.active_cancel = None;
                            self.hotkey.set_cancel_armed(false);
                            let cleaned = clean_transcript(&raw_text, &self.settings);
                            self.finish_transcript_delivery(CleanupDonePayload {
                                request_id,
                                retranscribe_history_id,
                                pcm_16k,
                                duration_ms,
                                model_name,
                                language,
                                raw_text,
                                cleaned_text: cleaned,
                                notice: None,
                            });
                        }
                        CleanupMode::Local | CleanupMode::Cloud => {
                            let cancel = self
                                .active_cancel
                                .clone()
                                .unwrap_or_else(CancelToken::new);
                            self.spawn_cleanup_stage(
                                request_id,
                                retranscribe_history_id,
                                pcm_16k,
                                duration_ms,
                                model_name,
                                language,
                                raw_text,
                                cancel,
                            );
                        }
                    }
                }
                EngineEvent::TranscribeCancelled { request_id } => {
                    if request_id == self.active_request_id {
                        self.active_cancel = None;
                        self.retranscribing_id = None;
                        self.dictation_stage = DictationStage::Idle;
                        self.hotkey.set_cancel_armed(false);
                        self.sync_overlay();
                        self.sync_tray();
                    }
                }
                EngineEvent::TranscribeFailed {
                    request_id,
                    retranscribe_history_id,
                    error,
                } => {
                    if request_id == self.active_request_id {
                        self.active_cancel = None;
                        if retranscribe_history_id.is_some() {
                            self.retranscribing_id = None;
                        }
                        self.dictation_stage = DictationStage::Idle;
                        self.hotkey.set_cancel_armed(false);
                        self.notice = Some(NoticeSnapshot {
                            kind: "error".to_string(),
                            message: error,
                        });
                        self.sync_overlay();
                        self.sync_tray();
                    }
                }
                EngineEvent::FileTranscribeDone {
                    job_id,
                    duration_ms,
                    model_name,
                    language,
                    raw_text,
                    supports_timestamps,
                    segments,
                } => {
                    if job_id != self.file_job_id {
                        continue;
                    }
                    self.file_cancel = None;
                    self.file_transcription.duration_ms = Some(duration_ms);
                    self.file_transcription.model_name = Some(model_name);
                    self.file_transcription.language = language;
                    self.file_transcription.supports_timestamps = supports_timestamps;
                    self.file_transcription.segments = segments;
                    self.file_transcription.text = raw_text.trim().to_string();
                    self.file_transcription.error = None;
                    self.file_transcription.status = "done".to_string();
                }
                EngineEvent::FileTranscribeCancelled { job_id } => {
                    if job_id == self.file_job_id {
                        self.file_cancel = None;
                        self.file_transcription.status = "idle".to_string();
                        self.file_transcription.error = None;
                    }
                }
                EngineEvent::FileTranscribeFailed { job_id, error } => {
                    if job_id == self.file_job_id {
                        self.file_cancel = None;
                        self.file_transcription.status = "error".to_string();
                        self.file_transcription.error = Some(error);
                    }
                }
            }
        }

        if let Some(rx) = &self.download_rx {
            let mut finished: Option<Result<PathBuf, String>> = None;
            for ev in rx.try_iter() {
                changed = true;
                match ev {
                    DownloadProgress::Tick {
                        received,
                        total,
                        bytes_per_sec,
                        stage,
                    } => {
                        self.download.active = true;
                        self.download.received_bytes = received;
                        self.download.total_bytes = total;
                        self.download.bytes_per_sec = bytes_per_sec;
                        self.download.stage = stage;
                        self.download.error = None;
                    }
                    DownloadProgress::Done(res) => {
                        finished = Some(res);
                    }
                }
            }
            if let Some(res) = finished {
                self.download_rx = None;
                self.download_cancel = None;
                self.download.active = false;
                match res {
                    Ok(path) => {
                        self.download.error = None;
                        self.download.stage = "Complete".to_string();
                        self.spawn_rescan_models(Some(
                            path.file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("fluid-speech-pro-Q8_0.gguf")
                                .to_string(),
                        ));
                    }
                    Err(err) => {
                        self.download.error = Some(err);
                    }
                }
            }
        }

        if let Some(rx) = &self.update_download_rx {
            let mut done = false;
            let events: Vec<UpdateDownloadEvent> = rx.try_iter().collect();
            for ev in events {
                changed = true;
                match ev {
                    UpdateDownloadEvent::Progress { received, total } => {
                        self.update.downloading = true;
                        self.update.received_bytes = received;
                        self.update.total_bytes = total;
                        self.update.progress = if total > 0 {
                            (received as f32 / total as f32).clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        self.update.message = None;
                    }
                    UpdateDownloadEvent::Finished { version, path } => {
                        self.update.downloading = false;
                        self.update.progress = 1.0;
                        self.update.downloaded_path = Some(path.display().to_string());
                        self.update.downloaded_version = Some(version);
                        self.update.message = None;
                        done = true;
                    }
                    UpdateDownloadEvent::Failed(msg) => {
                        self.update.downloading = false;
                        self.update.progress = 0.0;
                        self.update.downloaded_path = None;
                        self.update.downloaded_version = None;
                        self.update.message = Some(msg);
                        done = true;
                    }
                    UpdateDownloadEvent::Cancelled => {
                        self.update.downloading = false;
                        self.update.progress = 0.0;
                        self.update.message = Some("Update download cancelled.".to_string());
                        done = true;
                    }
                }
            }
            if done {
                self.update_download_rx = None;
                self.update_download_cancel = None;
            }
        }

        if let Some(rx) = &self.cleanup_download_rx {
            let mut finished: Option<Result<PathBuf, String>> = None;
            for ev in rx.try_iter() {
                changed = true;
                match ev {
                    hush_core::models::DownloadProgress::Tick {
                        received,
                        total,
                        bytes_per_sec,
                        stage,
                    } => {
                        self.cleanup_download.active = true;
                        self.cleanup_download.received_bytes = received;
                        self.cleanup_download.total_bytes = total;
                        self.cleanup_download.bytes_per_sec = bytes_per_sec;
                        self.cleanup_download.stage = stage;
                        self.cleanup_download.error = None;
                    }
                    hush_core::models::DownloadProgress::Done(res) => {
                        finished = Some(res);
                    }
                }
            }
            if let Some(res) = finished {
                self.cleanup_download_rx = None;
                self.cleanup_download_cancel = None;
                self.cleanup_download.active = false;
                match res {
                    Ok(path) => {
                        self.cleanup_download.error = None;
                        self.cleanup_download.stage = "Complete".to_string();
                        self.settings.cleanup.local_model = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .map(String::from)
                            .or_else(|| Some(RECOMMENDED_CLEANUP_MODEL_FILENAME.to_string()));
                        let _ = self.settings.save(&self.paths.settings_file);
                    }
                    Err(err) => {
                        self.cleanup_download.error = Some(err);
                    }
                }
            }
        }

        if self.dictation_stage == DictationStage::Idle {
            self.local_cleanup
                .maybe_unload_idle(self.settings.model_unload_timeout.as_duration());
        }

        changed
    }

    pub fn handle_hotkey(&mut self, ev: HotkeyEvent) -> Option<String> {
        match ev {
            HotkeyEvent::CapturePreview { target, shortcut } => {
                let payload = serde_json::json!({
                    "type": "shortcutCapturePreview",
                    "target": match target {
                        CaptureTarget::Transcribe => "transcribe",
                        CaptureTarget::Cancel => "cancel",
                    },
                    "shortcut": shortcut,
                });
                return Some(payload.to_string());
            }
            HotkeyEvent::Captured { target, shortcut } => {
                // The recorder merges native keys with WebView events before
                // commitShortcutCapture saves the completed chord. Persisting here
                // can save a partial Alt/Win/Space result before the other source arrives.
                let payload = serde_json::json!({
                    "type": "shortcutCaptured",
                    "target": match target {
                        CaptureTarget::Transcribe => "transcribe",
                        CaptureTarget::Cancel => "cancel",
                    },
                    "shortcut": shortcut,
                    "cancelled": shortcut.is_none(),
                });
                return Some(payload.to_string());
            }
            HotkeyEvent::CancelPressed => {
                self.cancel_active_dictation();
            }
            HotkeyEvent::TranscribeDown => match self.settings.shortcut_activation {
                ShortcutActivation::Toggle => {
                    if self.dictation_stage == DictationStage::Recording
                        && !self.stopping_tail_pending
                    {
                        self.begin_stop_recording();
                    } else if self.dictation_stage == DictationStage::Idle {
                        self.start_recording();
                    }
                }
                ShortcutActivation::PushToTalk | ShortcutActivation::Auto => {
                    if self.dictation_stage == DictationStage::Idle {
                        self.start_recording();
                    } else if self.settings.shortcut_activation == ShortcutActivation::Auto
                        && self.dictation_stage == DictationStage::Recording
                        && !self.stopping_tail_pending
                    {
                        self.begin_stop_recording();
                    }
                }
            },
            HotkeyEvent::TranscribeUp => {
                if self.dictation_stage != DictationStage::Recording || self.stopping_tail_pending {
                    return None;
                }
                match self.settings.shortcut_activation {
                    ShortcutActivation::Toggle => {}
                    ShortcutActivation::PushToTalk => {
                        self.begin_stop_recording();
                    }
                    ShortcutActivation::Auto => {
                        let held_ms = self
                            .recording_started_at
                            .map(|t| t.elapsed().as_millis() as u64)
                            .unwrap_or(0);
                        if held_ms >= self.settings.hold_threshold_ms {
                            self.begin_stop_recording();
                        }
                    }
                }
            }
        }
        None
    }

    pub fn handle_delayed_stop(&mut self, session_id: u64) {
        if session_id == self.recording_session_id
            && self.dictation_stage == DictationStage::Recording
            && self.stopping_tail_pending
        {
            self.stopping_tail_pending = false;
            self.finalize_recording_to_transcribe();
        }
    }

    pub fn handle_tray_action(&mut self, id: &MenuId) -> CoordinatorCmd {
        let Some(action) = self.tray.as_ref().and_then(|t| t.resolve_menu_id(id)) else {
            return CoordinatorCmd::PushSnapshot;
        };
        match action {
            TrayAction::OpenSettings => CoordinatorCmd::OpenSettings,
            TrayAction::CopyLast => {
                if let Some(text) = self.history.latest_text() {
                    let _ = Clipboard::new().and_then(|mut c| c.set_text(text.to_string()));
                }
                CoordinatorCmd::PushSnapshot
            }
            TrayAction::SelectModel(filename) => {
                self.select_model(filename);
                CoordinatorCmd::PushSnapshot
            }
            TrayAction::SelectLanguage(lang) => {
                self.settings.selected_language = lang;
                let _ = self.settings.save(&self.paths.settings_file);
                self.sync_tray();
                CoordinatorCmd::PushSnapshot
            }
            TrayAction::UnloadModel => {
                self.engine.send(EngineCmd::UnloadModel);
                CoordinatorCmd::PushSnapshot
            }
            TrayAction::CancelDictation => {
                self.cancel_active_dictation();
                CoordinatorCmd::PushSnapshot
            }
            TrayAction::Quit => CoordinatorCmd::QuitRequested,
        }
    }

    pub fn handle_ipc_command(&mut self, raw: &str) -> CoordinatorCmd {
        let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) else {
            return CoordinatorCmd::PushSnapshot;
        };
        let action = val["action"].as_str().unwrap_or("");
        match action {
            "snapshot" => {}
            "updateSettings" => {
                if let Some(patch) = val["patch"].as_object() {
                    self.apply_settings_patch(patch);
                }
            }
            "startShortcutCapture" => {
                let target = match val["target"].as_str() {
                    Some("cancel") => CaptureTarget::Cancel,
                    _ => CaptureTarget::Transcribe,
                };
                self.hotkey.start_capture(target);
            }
            "commitShortcutCapture" => {
                self.hotkey.stop_capture();
                let target = match val["target"].as_str() {
                    Some("cancel") => CaptureTarget::Cancel,
                    _ => CaptureTarget::Transcribe,
                };
                if let Some(sc) = val["shortcut"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    match target {
                        CaptureTarget::Transcribe => {
                            self.settings.transcribe_shortcut = sc.to_string();
                        }
                        CaptureTarget::Cancel => {
                            self.settings.cancel_shortcut = sc.to_string();
                        }
                    }
                    let _ = self.settings.save(&self.paths.settings_file);
                    self.hotkey.update_shortcuts(
                        &self.settings.transcribe_shortcut,
                        &self.settings.cancel_shortcut,
                    );
                }
            }
            "cancelShortcutCapture" => {
                self.hotkey.stop_capture();
            }
            "pickModelsDir" => {
                if !self.picking_folder {
                    self.picking_folder = true;
                    let initial_dir = self.settings.models_dir.clone();
                    let proxy = self.proxy.clone();
                    if thread::Builder::new()
                        .name("hush-folder-picker".to_string())
                        .spawn(move || {
                            let picked = rfd::FileDialog::new()
                                .set_directory(&initial_dir)
                                .pick_folder();
                            let _ = proxy.send_event(UserEvent::ModelsDirPicked(picked));
                        })
                        .is_err()
                    {
                        self.picking_folder = false;
                    }
                }
            }
            "rescanModels" => {
                self.spawn_rescan_models(None);
            }
            "downloadRecommendedModel" => {
                self.start_recommended_download();
            }
            "importHandyModel" => {
                self.start_handy_model_copy();
            }
            "cancelModelDownload" => {
                if let Some(cancel) = &self.download_cancel {
                    cancel.store(true, Ordering::Relaxed);
                }
            }
            "completeOnboarding" => {
                self.settings.onboarding_completed = true;
                let _ = self.settings.save(&self.paths.settings_file);
                if let Err(err) = set_autostart(
                    self.settings.autostart_enabled,
                    self.settings.start_hidden,
                ) {
                    tracing::warn!("Could not sync autostart entry: {err}");
                }
                if self.settings.selected_model.is_some() {
                    self.clear_model_warning_notice();
                }
                self.sync_tray();
            }
            "reopenOnboarding" => {
                self.settings.onboarding_completed = false;
                let _ = self.settings.save(&self.paths.settings_file);
            }
            "checkForUpdates" => {
                self.start_update_check(false);
            }
            "selectUpdateRelease" => {
                if let Some(version) = val["version"].as_str() {
                    if self.update.releases.iter().any(|r| r.version == version) {
                        self.update.selected_version = Some(version.to_string());
                        self.update.message = None;
                    }
                }
            }
            "downloadUpdate" => {
                let version = val["version"].as_str().map(str::to_string);
                self.start_update_download(version);
            }
            "cancelUpdateDownload" => {
                if let Some(cancel) = &self.update_download_cancel {
                    cancel.store(true, Ordering::Relaxed);
                }
            }
            "installUpdate" => {
                if let Some(path) = self.update.downloaded_path.clone() {
                    match launch_installer(std::path::Path::new(&path)) {
                        Ok(InstallOutcome::Launched {
                            should_quit,
                            message,
                        }) => {
                            self.update.message = message;
                            if should_quit {
                                return CoordinatorCmd::QuitRequested;
                            }
                        }
                        Err(err) => {
                            self.update.message = Some(err);
                        }
                    }
                }
            }
            "dismissNotice" => {
                self.notice = None;
            }
            "refreshAudioDevices" => {
                let proxy = self.proxy.clone();
                thread::Builder::new()
                    .name("hush-audio-refresh".to_string())
                    .spawn(move || {
                        let inputs = list_input_devices();
                        let outputs = list_output_devices();
                        let _ = proxy.send_event(UserEvent::AudioDevicesRefreshed {
                            inputs,
                            outputs,
                        });
                    })
                    .ok();
            }
            "previewSound" => {
                play_feedback_chime(
                    self.settings.sound_theme,
                    true,
                    self.settings.audio_feedback_volume,
                    self.settings.selected_output_device.clone(),
                );
            }
            "openFolder" => {
                let dir = match val["target"].as_str() {
                    Some("models") => self.settings.models_dir.clone(),
                    Some("recordings") => self.paths.recordings_dir.clone(),
                    Some("logs") => self.paths.logs_dir.clone(),
                    _ => self.paths.app_data_dir.clone(),
                };
                crate::platform_window::open_folder(&dir);
            }
            "copyHistoryEntry" => {
                if let Some(id) = val["id"].as_str()
                    && let Some(entry) = self.history.get(id)
                {
                    let _ = Clipboard::new().and_then(|mut c| c.set_text(entry.text.clone()));
                }
            }
            "toggleStarHistory" => {
                if let Some(id) = val["id"].as_str() {
                    self.history.toggle_star(id);
                }
            }
            "deleteHistoryEntry" => {
                if let Some(id) = val["id"].as_str() {
                    if self.player.playing_id.as_deref() == Some(id) {
                        self.player.stop();
                    }
                    self.history.delete_entry(id);
                    self.sync_tray();
                }
            }
            "playHistoryAudio" => {
                if let Some(id) = val["id"].as_str()
                    && let Some(wav_path) = self.history.audio_path(id)
                {
                    let proxy = self.proxy.clone();
                    let done_id = id.to_string();
                    if self
                        .player
                        .play(
                            id.to_string(),
                            wav_path,
                            self.settings.selected_output_device.clone(),
                            move |generation| {
                                let _ = proxy.send_event(UserEvent::PlaybackEnded(
                                    done_id,
                                    generation,
                                ));
                            },
                        )
                        .is_err()
                    {
                        self.player.stop();
                    }
                }
            }
            "stopHistoryAudio" => {
                self.player.stop();
            }
            "retranscribeHistory" => {
                if let Some(id) = val["id"].as_str() {
                    self.retranscribe_history_entry(id);
                }
            }
            "setProviderApiKey" => {
                if let (Some(provider), Some(key)) =
                    (val["provider"].as_str(), val["apiKey"].as_str())
                {
                    match self.secrets.set_key(provider, key) {
                        Ok(_) => {
                            self.provider_models_error.remove(provider);
                            self.clear_model_warning_notice();
                            if let Some(pid) = CleanupProviderId::parse(provider) {
                                self.cleanup_service.reset_provider_state(pid);
                                if pid == CleanupProviderId::Custom
                                    && let Some(cfg) = self
                                        .settings
                                        .cleanup
                                        .providers
                                        .iter_mut()
                                        .find(|p| p.id == pid)
                                    && !cfg.enabled
                                {
                                    cfg.enabled = true;
                                    let _ = self.settings.save(&self.paths.settings_file);
                                }
                                if !key.trim().is_empty() {
                                    self.start_fetch_provider_models(pid.secret_key_name());
                                }
                            }
                            self.sync_tray();
                        }
                        Err(err) => {
                            self.notice = Some(NoticeSnapshot {
                                kind: "error".to_string(),
                                message: err,
                            });
                        }
                    }
                }
            }
            "deleteProviderApiKey" => {
                if let Some(provider) = val["provider"].as_str() {
                    let _ = self.secrets.delete_key(provider);
                    if let Some(pid) = CleanupProviderId::parse(provider) {
                        self.cleanup_service.reset_provider_state(pid);
                        if let Some(cfg) = self
                            .settings
                            .cleanup
                            .providers
                            .iter_mut()
                            .find(|p| p.id == pid)
                        {
                            cfg.model.clear();
                            let _ = self.settings.save(&self.paths.settings_file);
                        }
                    }
                    self.provider_models.remove(provider);
                    self.provider_models_error.remove(provider);
                    self.sync_tray();
                }
            }
            "fetchProviderModels" => {
                if let Some(provider) = val["provider"].as_str() {
                    self.start_fetch_provider_models(provider);
                }
            }
            "testCleanupProvider" => {
                if let Some(provider) = val["provider"].as_str() {
                    self.start_test_cleanup_provider(provider);
                }
            }
            "downloadCleanupModel" => {
                self.start_cleanup_model_download();
            }
            "cancelCleanupModelDownload" => {
                if let Some(cancel) = &self.cleanup_download_cancel {
                    cancel.store(true, Ordering::Relaxed);
                }
            }
            "deleteCleanupModel" => {
                self.local_cleanup.unload();
                let path = self
                    .paths
                    .cleanup_models_dir
                    .join(RECOMMENDED_CLEANUP_MODEL_FILENAME);
                let _ = std::fs::remove_file(path);
                if self.settings.cleanup.mode == CleanupMode::Local {
                    self.settings.cleanup.mode = CleanupMode::Rules;
                    let _ = self.settings.save(&self.paths.settings_file);
                }
            }
            "openExternalUrl" => {
                if let Some(url) = val["url"].as_str() {
                    crate::platform_window::open_url(url);
                }
            }
            "pickAudioFile" => {
                if !self.picking_audio_file {
                    self.picking_audio_file = true;
                    let proxy = self.proxy.clone();
                    if thread::Builder::new()
                        .name("hush-audio-picker".to_string())
                        .spawn(move || {
                            let picked = rfd::FileDialog::new()
                                .add_filter("Audio & Video Files", SUPPORTED_MEDIA_EXTENSIONS)
                                .add_filter("Video Files", SUPPORTED_VIDEO_EXTENSIONS)
                                .add_filter("Audio Files", SUPPORTED_AUDIO_EXTENSIONS)
                                .pick_file();
                            let _ = proxy.send_event(UserEvent::AudioFilePicked(picked));
                        })
                        .is_err()
                    {
                        self.picking_audio_file = false;
                    }
                }
            }
            "transcribeAudioFile" => {
                let path = val["path"]
                    .as_str()
                    .map(PathBuf::from)
                    .or_else(|| self.file_transcription.file_path.as_deref().map(PathBuf::from));
                if let Some(p) = path {
                    self.start_file_transcription(p);
                }
            }
            "uploadAudioFileBytes" => {
                if let (Some(file_name), Some(data_b64)) =
                    (val["fileName"].as_str(), val["dataBase64"].as_str())
                {
                    self.start_uploaded_audio_transcription(
                        file_name.to_string(),
                        data_b64.to_string(),
                    );
                }
            }
            "cancelFileTranscription" => {
                self.cancel_file_transcription();
            }
            "clearFileTranscription" => {
                self.cancel_file_transcription();
                self.file_transcription = FileTranscriptionSnapshot::default();
            }
            "copyText" => {
                if let Some(text) = val["text"].as_str() {
                    let _ = Clipboard::new().and_then(|mut c| c.set_text(text.to_string()));
                }
            }
            "exportFileTranscript" => {
                if let Some(content) = val["content"].as_str() {
                    let format = val["format"].as_str().unwrap_or("txt").to_string();
                    let default_stem = self
                        .file_transcription
                        .file_name
                        .as_deref()
                        .and_then(|n| std::path::Path::new(n).file_stem())
                        .and_then(|s| s.to_str())
                        .unwrap_or("transcript")
                        .to_string();
                    let (ext, filter_name) = match format.as_str() {
                        "srt" => ("srt", "SubRip Captions"),
                        "vtt" => ("vtt", "WebVTT Captions"),
                        _ => ("txt", "Text File"),
                    };
                    let suggested = format!("{default_stem}.{ext}");
                    let content_owned = content.to_string();
                    let proxy = self.proxy.clone();
                    let _ = thread::Builder::new()
                        .name("hush-export-transcript".to_string())
                        .spawn(move || {
                            let Some(dest) = rfd::FileDialog::new()
                                .set_file_name(&suggested)
                                .add_filter(filter_name, &[ext])
                                .save_file()
                            else {
                                return;
                            };
                            let res = std::fs::write(&dest, content_owned.as_bytes())
                                .map(|()| dest)
                                .map_err(|e| format!("Failed saving transcript: {e}"));
                            let _ = proxy.send_event(UserEvent::FileExported(res));
                        });
                }
            }
            _ => {}
        }
        CoordinatorCmd::PushSnapshot
    }

    pub fn on_playback_ended(&mut self, id: &str, generation: u64) {
        if self.player.playing_id.as_deref() == Some(id)
            && self.player.playing_gen == generation
        {
            self.player.playing_id = None;
        }
    }

    pub fn on_models_dir_picked(&mut self, picked: Option<PathBuf>) {
        self.picking_folder = false;
        if let Some(dir) = picked {
            self.settings.models_dir = dir;
            let _ = std::fs::create_dir_all(&self.settings.models_dir);
            let _ = self.settings.save(&self.paths.settings_file);
            self.spawn_rescan_models(None);
        }
    }

    pub fn on_models_scanned(
        &mut self,
        dir: PathBuf,
        models: Vec<DiscoveredModel>,
        prefer: Option<String>,
    ) {
        if dir != self.settings.models_dir {
            return;
        }
        self.models = models;
        let candidate = prefer.or_else(|| self.settings.selected_model.clone());
        let chosen = pick_default_model(&self.models, candidate.as_deref());
        let changed = self.settings.selected_model != chosen;
        self.settings.selected_model = chosen;
        if changed {
            let _ = self.settings.save(&self.paths.settings_file);
        }

        if let Some(path) = self.selected_model_path() {
            self.clear_model_warning_notice();
            if changed
                || self.model_state.status == "unset"
                || self.model_state.status == "error"
            {
                self.model_state.status = "loading".to_string();
                self.model_state.filename = self.settings.selected_model.clone();
                self.model_state.error = None;
                self.engine.send(EngineCmd::LoadModel {
                    path,
                    compute_device: self.settings.compute_device.clone(),
                });
            }
        } else {
            self.engine.send(EngineCmd::UnloadModel);
            self.model_state = ModelLoadState::default();
        }
        self.sync_tray();
    }

    pub fn on_audio_devices_refreshed(
        &mut self,
        inputs: Vec<InputDeviceInfo>,
        outputs: Vec<OutputDeviceInfo>,
    ) {
        self.input_devices = inputs;
        self.output_devices = outputs;
    }

    pub fn on_paste_finished(&mut self, outcome: PasteOutcome) {
        match outcome {
            PasteOutcome::Pasted | PasteOutcome::CopiedOnly => {
                if self.preserve_notice_after_paste {
                    self.preserve_notice_after_paste = false;
                } else if matches!(
                    self.notice.as_ref().map(|n| n.kind.as_str()),
                    Some("warning" | "error")
                ) {
                    self.notice = None;
                }
            }
            PasteOutcome::BlockedElevated => {
                self.preserve_notice_after_paste = false;
                self.notice = Some(NoticeSnapshot {
                    kind: "warning".to_string(),
                    message: "Active window is running as Administrator — transcript saved to History.".to_string(),
                });
            }
            PasteOutcome::Failed(err) => {
                self.preserve_notice_after_paste = false;
                self.notice = Some(NoticeSnapshot {
                    kind: "error".to_string(),
                    message: err,
                });
            }
        }
        if self.dictation_stage == DictationStage::Pasting {
            self.dictation_stage = DictationStage::Idle;
        }
        self.sync_overlay();
        self.sync_tray();
    }

    fn clear_model_warning_notice(&mut self) {
        if matches!(
            self.notice.as_ref().map(|n| n.kind.as_str()),
            Some("warning" | "error")
        ) {
            self.notice = None;
        }
    }

    fn apply_settings_patch(&mut self, patch: &serde_json::Map<String, serde_json::Value>) {
        let prev = self.settings.clone();
        if let Err(err) = self.settings.apply_patch(patch) {
            self.notice = Some(NoticeSnapshot {
                kind: "error".to_string(),
                message: err,
            });
            return;
        }
        let mut rejected_model_selection = false;
        if self.settings.models_dir == prev.models_dir
            && patch.contains_key("selected_model")
            && let Some(ref requested) = self.settings.selected_model
            && !self
                .models
                .iter()
                .any(|m| m.filename.eq_ignore_ascii_case(requested))
        {
            self.notice = Some(NoticeSnapshot {
                kind: "warning".to_string(),
                message: format!(
                    "Ignored unrecognized or non-voice model selection '{requested}'."
                ),
            });
            self.settings.selected_model = prev.selected_model.clone();
            rejected_model_selection = true;
        }
        let _ = self.settings.save(&self.paths.settings_file);

        if self.settings.transcribe_shortcut != prev.transcribe_shortcut
            || self.settings.cancel_shortcut != prev.cancel_shortcut
        {
            self.hotkey.update_shortcuts(
                &self.settings.transcribe_shortcut,
                &self.settings.cancel_shortcut,
            );
        }

        if self.settings.models_dir != prev.models_dir {
            let _ = std::fs::create_dir_all(&self.settings.models_dir);
            self.spawn_rescan_models(None);
        } else if (self.settings.selected_model != prev.selected_model
            || self.settings.compute_device != prev.compute_device)
            && let Some(path) = self.selected_model_path()
        {
            self.clear_model_warning_notice();
            self.model_state.status = "loading".to_string();
            self.model_state.filename = self.settings.selected_model.clone();
            self.model_state.error = None;
            self.engine.send(EngineCmd::LoadModel {
                path,
                compute_device: self.settings.compute_device.clone(),
            });
        } else if !rejected_model_selection && self.settings.selected_model.is_some() {
            self.clear_model_warning_notice();
        }

        if self.settings.model_unload_timeout != prev.model_unload_timeout {
            self.engine
                .send(EngineCmd::UpdateUnloadTimeout(self.settings.model_unload_timeout));
        }

        if self.settings.autostart_enabled != prev.autostart_enabled
            || self.settings.start_hidden != prev.start_hidden
        {
            let _ = set_autostart(self.settings.autostart_enabled, self.settings.start_hidden);
        }

        if self.settings.show_tray_icon != prev.show_tray_icon
            && let Some(tray) = &self.tray
        {
            tray.set_visible(self.settings.show_tray_icon);
        }

        if self.settings.always_on_microphone != prev.always_on_microphone
            || self.settings.selected_microphone != prev.selected_microphone
            || self.settings.selected_channel != prev.selected_channel
        {
            self.audio.sync_warm_stream(
                self.settings.always_on_microphone,
                self.settings.selected_microphone.as_deref(),
                self.settings.selected_channel,
            );
            if !self.settings.always_on_microphone
                && self.dictation_stage == DictationStage::Idle
                && (self.settings.selected_microphone != prev.selected_microphone
                    || self.settings.selected_channel != prev.selected_channel)
            {
                self.audio.spawn_startup_warmup(
                    self.settings.selected_microphone.clone(),
                    self.settings.selected_channel,
                );
            }
        }

        if self.settings.history_limit != prev.history_limit
            || self.settings.recording_retention_period != prev.recording_retention_period
        {
            self.history.apply_retention(
                self.settings.history_limit,
                self.settings.recording_retention_period,
            );
        }

        if self.settings.cleanup != prev.cleanup {
            self.cleanup_service.reset_all();
            let prev_custom = prev
                .cleanup
                .providers
                .iter()
                .find(|p| p.id == CleanupProviderId::Custom);
            let next_custom = self
                .settings
                .cleanup
                .providers
                .iter()
                .find(|p| p.id == CleanupProviderId::Custom);
            if let (Some(old_c), Some(new_c)) = (prev_custom, next_custom)
                && (old_c.api_format != new_c.api_format || old_c.base_url != new_c.base_url)
            {
                self.provider_models.remove("custom");
                self.provider_models_error.remove("custom");
                if self.secrets.get_key("custom").is_some() {
                    self.start_fetch_provider_models("custom");
                }
            }
        }

        self.sync_overlay();
        self.sync_tray();
    }

    fn select_model(&mut self, filename: String) {
        self.settings.selected_model = Some(filename);
        let _ = self.settings.save(&self.paths.settings_file);
        if let Some(path) = self.selected_model_path() {
            self.clear_model_warning_notice();
            self.model_state.status = "loading".to_string();
            self.model_state.filename = self.settings.selected_model.clone();
            self.model_state.error = None;
            self.engine.send(EngineCmd::LoadModel {
                path,
                compute_device: self.settings.compute_device.clone(),
            });
        }
        self.sync_tray();
    }

    fn spawn_rescan_models(&mut self, prefer: Option<String>) {
        let dir = self.settings.models_dir.clone();
        let proxy = self.proxy.clone();
        thread::Builder::new()
            .name("hush-model-scan".to_string())
            .spawn(move || {
                let models = scan_models_dir(&dir);
                let _ = proxy.send_event(UserEvent::ModelsScanned {
                    dir,
                    models,
                    prefer,
                });
            })
            .ok();
    }

    fn spawn_model_transfer(
        &mut self,
        thread_name: &str,
        initial_stage: &str,
        worker: impl FnOnce(PathBuf, Arc<AtomicBool>, Box<dyn FnMut(DownloadProgress) + Send>)
            + Send
            + 'static,
    ) {
        if self.download_rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.download_rx = Some(rx);
        self.download_cancel = Some(Arc::clone(&cancel));
        self.download = DownloadSnapshot {
            active: true,
            stage: initial_stage.to_string(),
            ..Default::default()
        };

        let dir = self.settings.models_dir.clone();
        let proxy = self.proxy.clone();
        thread::Builder::new()
            .name(thread_name.to_string())
            .spawn(move || {
                let emit = Box::new(move |ev| {
                    let _ = tx.send(ev);
                    let _ = proxy.send_event(UserEvent::Wake);
                });
                worker(dir, cancel, emit);
            })
            .ok();
    }

    fn start_recommended_download(&mut self) {
        self.spawn_model_transfer(
            "hush-model-dl",
            "Connecting to Hugging Face…",
            move |dir, cancel, emit| {
                download_recommended_model(dir, cancel, emit);
            },
        );
    }

    fn start_handy_model_copy(&mut self) {
        let Some(src) = self.handy_model_path.clone() else {
            return;
        };
        self.spawn_model_transfer(
            "hush-model-copy",
            "Copying from Handy…",
            move |dir, cancel, emit| {
                copy_handy_model(src, dir, cancel, emit);
            },
        );
    }

    fn stt_api_key_for_active_provider(&self) -> Option<String> {
        match self.settings.stt_provider {
            SttProvider::Local => None,
            SttProvider::Groq => self.secrets.get_key("groq"),
            SttProvider::Grok => self.secrets.get_key("grok"),
        }
    }

    fn is_stt_ready(&self) -> bool {
        match self.settings.stt_provider {
            SttProvider::Local => self.selected_model_path().is_some(),
            SttProvider::Groq | SttProvider::Grok => {
                self.stt_api_key_for_active_provider().is_some()
            }
        }
    }

    fn start_recording(&mut self) {
        let model_path = match self.settings.stt_provider {
            SttProvider::Local => {
                let Some(path) = self.selected_model_path() else {
                    self.notice = Some(NoticeSnapshot {
                        kind: "warning".to_string(),
                        message: "No model selected. Choose or download a GGUF model in General."
                            .to_string(),
                    });
                    let _ = self.proxy.send_event(UserEvent::ShowWindow);
                    return;
                };
                Some(path)
            }
            SttProvider::Groq | SttProvider::Grok => {
                if self.stt_api_key_for_active_provider().is_none() {
                    self.notice = Some(NoticeSnapshot {
                        kind: "warning".to_string(),
                        message: format!(
                            "No {} API key configured. Add one in General settings.",
                            self.settings.stt_provider.display_name()
                        ),
                    });
                    let _ = self.proxy.send_event(UserEvent::ShowWindow);
                    return;
                }
                None
            }
        };

        self.player.stop();
        self.mic_ready_cancel_tx = None;
        self.recording_app_name = crate::platform_window::foreground_app_name();
        self.recording_session_id = self.recording_session_id.wrapping_add(1);
        let session_id = self.recording_session_id;

        let ready_proxy = self.proxy.clone();
        let start_state = match self.audio.start(
            self.settings.selected_microphone.as_deref(),
            self.settings.selected_channel,
            move || {
                let _ = ready_proxy.send_event(UserEvent::AudioInputReady {
                    session_id,
                    from_timeout: false,
                });
            },
        ) {
            Ok(state) => state,
            Err(err) => {
                self.notice = Some(NoticeSnapshot {
                    kind: "error".to_string(),
                    message: err,
                });
                return;
            }
        };

        self.recording_preload_session = 0;
        self.recording_model_path = model_path;
        self.recording_started_at = Some(Instant::now());
        self.stopping_tail_pending = false;
        self.dictation_stage = DictationStage::Recording;
        self.hotkey.set_cancel_armed(true);

        match start_state {
            AudioStartState::Ready => {
                self.recording_audio_ready = false;
                self.activate_recording_ready(session_id, false);
            }
            AudioStartState::Warming { fallback_timeout } => {
                self.recording_audio_ready = false;
                let (cancel_tx, cancel_rx) = mpsc::channel::<()>();
                self.mic_ready_cancel_tx = Some(cancel_tx);
                let timeout_proxy = self.proxy.clone();
                let _ = thread::Builder::new()
                    .name("hush-mic-ready-timeout".to_string())
                    .spawn(move || {
                        if matches!(
                            cancel_rx.recv_timeout(fallback_timeout),
                            Err(RecvTimeoutError::Timeout)
                        ) {
                            let _ = timeout_proxy.send_event(UserEvent::AudioInputReady {
                                session_id,
                                from_timeout: true,
                            });
                        }
                    });
                self.sync_overlay();
                self.sync_tray();
            }
        }
    }

    pub fn on_audio_input_ready(&mut self, session_id: u64, from_timeout: bool) {
        if session_id != self.recording_session_id
            || self.dictation_stage != DictationStage::Recording
            || self.recording_audio_ready
        {
            return;
        }
        self.activate_recording_ready(session_id, from_timeout);
    }

    fn activate_recording_ready(&mut self, session_id: u64, from_timeout: bool) {
        self.mic_ready_cancel_tx = None;
        if from_timeout {
            tracing::warn!(
                "Microphone did not produce non-zero audio before readiness timeout; continuing capture"
            );
            self.audio.mark_ready_fallback();
        }
        self.recording_audio_ready = true;

        // Kick off background ASR model loading now that live audio is flowing from the mic.
        if self.recording_preload_session == 0
            && let Some(model_path) = self.recording_model_path.clone()
        {
            let preload_session = self
                .engine
                .start_recording_preload(model_path.clone(), self.settings.compute_device.clone());
            self.recording_preload_session = preload_session;
            if self.model_state.status != "ready" {
                self.model_state.status = "loading".to_string();
                self.model_state.filename = model_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(String::from)
                    .or_else(|| self.settings.selected_model.clone());
                self.model_state.error = None;
            }
        }

        // If system mute is enabled and the start chime uses the default output device,
        // wait until the start chime finishes before muting so the cue remains audible.
        let defer_mute_for_chime = self.settings.mute_while_recording
            && self.settings.audio_feedback
            && self.settings.audio_feedback_volume > 0.001
            && self.settings.selected_output_device.is_none();

        if self.settings.audio_feedback {
            let mute_proxy = defer_mute_for_chime.then(|| self.proxy.clone());
            play_feedback_chime_with_done(
                self.settings.sound_theme,
                true,
                self.settings.audio_feedback_volume,
                self.settings.selected_output_device.clone(),
                move || {
                    if let Some(proxy) = mute_proxy {
                        let _ = proxy.send_event(UserEvent::ChimeFinished { session_id });
                    }
                },
            );
        }

        if self.settings.mute_while_recording && !defer_mute_for_chime {
            self.audio.engage_system_mute();
        }

        self.sync_overlay();
        self.sync_tray();
    }

    pub fn on_chime_finished(&mut self, session_id: u64) {
        if session_id == self.recording_session_id
            && self.dictation_stage == DictationStage::Recording
            && !self.stopping_tail_pending
            && self.settings.mute_while_recording
        {
            self.audio.engage_system_mute();
        }
    }

    fn begin_stop_recording(&mut self) {
        let tail_ms = self.settings.extra_recording_buffer_ms;
        if tail_ms > 0 && self.recording_audio_ready {
            self.stopping_tail_pending = true;
            let sid = self.recording_session_id;
            let proxy = self.proxy.clone();
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(tail_ms));
                let _ = proxy.send_event(UserEvent::FinishDelayedStop(sid));
            });
        } else {
            self.finalize_recording_to_transcribe();
        }
    }

    fn finalize_recording_to_transcribe(&mut self) {
        self.mic_ready_cancel_tx = None;
        let was_ready = self.recording_audio_ready;
        self.recording_audio_ready = false;
        self.recording_model_path = None;
        self.recording_session_id = self.recording_session_id.wrapping_add(1);

        let pcm_16k = self.audio.stop(self.settings.always_on_microphone);
        let has_usable_audio = pcm_16k.len() >= (SAMPLE_RATE_HZ as usize / 8);
        if self.settings.audio_feedback && (was_ready || has_usable_audio) {
            play_feedback_chime(
                self.settings.sound_theme,
                false,
                self.settings.audio_feedback_volume,
                self.settings.selected_output_device.clone(),
            );
        }

        let duration_ms = ((pcm_16k.len() as u128 * 1000) / SAMPLE_RATE_HZ as u128) as u64;
        if !has_usable_audio {
            self.engine.cancel_recording(self.recording_preload_session);
            self.recording_preload_session = 0;
            self.dictation_stage = DictationStage::Idle;
            self.hotkey.set_cancel_armed(false);
            self.sync_overlay();
            self.sync_tray();
            return;
        }
        self.recording_preload_session = 0;

        self.active_request_id = self.active_request_id.wrapping_add(1);
        let cancel = CancelToken::new();
        self.active_cancel = Some(cancel.clone());
        self.dictation_stage = DictationStage::Transcribing;
        self.hotkey.set_cancel_armed(true);

        self.engine.send(EngineCmd::Transcribe {
            request_id: self.active_request_id,
            retranscribe_history_id: None,
            pcm_16k,
            duration_ms,
            settings: Box::new(self.settings.clone()),
            model_path: self.selected_model_path(),
            stt_api_key: self.stt_api_key_for_active_provider(),
            cancel,
        });

        self.sync_overlay();
        self.sync_tray();
    }

    fn retranscribe_history_entry(&mut self, id: &str) {
        if self.dictation_stage != DictationStage::Idle || self.retranscribing_id.is_some() {
            return;
        }
        let model_path = if self.settings.stt_provider == SttProvider::Local {
            let Some(path) = self.selected_model_path() else {
                self.notice = Some(NoticeSnapshot {
                    kind: "warning".to_string(),
                    message: "Select a model before re-transcribing.".to_string(),
                });
                return;
            };
            Some(path)
        } else {
            if self.stt_api_key_for_active_provider().is_none() {
                self.notice = Some(NoticeSnapshot {
                    kind: "warning".to_string(),
                    message: format!(
                        "Configure your {} API key before re-transcribing.",
                        self.settings.stt_provider.display_name()
                    ),
                });
                return;
            }
            None
        };
        let pcm_16k = match self.history.load_pcm_16k(id) {
            Ok(p) => p,
            Err(err) => {
                self.notice = Some(NoticeSnapshot {
                    kind: "error".to_string(),
                    message: err,
                });
                return;
            }
        };
        let duration_ms = ((pcm_16k.len() as u128 * 1000) / SAMPLE_RATE_HZ as u128) as u64;
        self.active_request_id = self.active_request_id.wrapping_add(1);
        let cancel = CancelToken::new();
        self.active_cancel = Some(cancel.clone());
        self.retranscribing_id = Some(id.to_string());
        self.dictation_stage = DictationStage::Transcribing;
        self.hotkey.set_cancel_armed(true);

        self.engine.send(EngineCmd::Transcribe {
            request_id: self.active_request_id,
            retranscribe_history_id: Some(id.to_string()),
            pcm_16k,
            duration_ms,
            settings: Box::new(self.settings.clone()),
            model_path,
            stt_api_key: self.stt_api_key_for_active_provider(),
            cancel,
        });

        self.sync_overlay();
        self.sync_tray();
    }

    fn cancel_active_dictation(&mut self) {
        self.stopping_tail_pending = false;
        self.mic_ready_cancel_tx = None;
        self.recording_audio_ready = false;
        self.recording_model_path = None;
        self.retranscribing_id = None;
        if self.dictation_stage == DictationStage::Recording {
            self.recording_session_id = self.recording_session_id.wrapping_add(1);
            self.audio.abort(self.settings.always_on_microphone);
            self.engine.cancel_recording(self.recording_preload_session);
            self.recording_preload_session = 0;
        }
        if let Some(cancel) = self.active_cancel.take() {
            cancel.cancel();
        }
        self.dictation_stage = DictationStage::Idle;
        self.hotkey.set_cancel_armed(false);
        self.sync_overlay();
        self.sync_tray();
    }

    fn sync_overlay(&self) {
        let mode = match self.dictation_stage {
            DictationStage::Recording => {
                if self.recording_audio_ready {
                    OverlayMode::Recording
                } else {
                    OverlayMode::Preparing
                }
            }
            DictationStage::Transcribing | DictationStage::Pasting => {
                if self.model_state.status == "loading" {
                    OverlayMode::LoadingModel
                } else {
                    OverlayMode::Transcribing
                }
            }
            DictationStage::Idle => OverlayMode::Hidden,
        };
        self.overlay
            .update(mode, self.settings.overlay_position, self.settings.overlay_style);
    }

    fn sync_tray(&mut self) {
        let can_copy = self.history.latest_text().is_some();
        let can_unload = self.model_state.status == "ready";
        let can_cancel = self.dictation_stage != DictationStage::Idle;
        let icon_status = match self.dictation_stage {
            DictationStage::Recording => TrayIconStatus::Recording,
            DictationStage::Transcribing | DictationStage::Pasting => TrayIconStatus::Transcribing,
            DictationStage::Idle => {
                if !self.is_stt_ready()
                    || (self.settings.stt_provider == SttProvider::Local
                        && self.model_state.status == "error")
                {
                    TrayIconStatus::Warning
                } else {
                    TrayIconStatus::Idle
                }
            }
        };

        let mut sig = format!(
            "{}|{}|{}|{}|{}",
            self.settings.selected_model.as_deref().unwrap_or(""),
            self.settings.selected_language,
            can_copy,
            can_unload,
            can_cancel
        );
        for m in &self.models {
            sig.push('|');
            sig.push_str(&m.filename);
        }

        if let Some(tray) = &mut self.tray {
            tray.update_status(icon_status);
            if sig != self.last_tray_signature {
                tray.rebuild_menu(
                    &self.models,
                    self.settings.selected_model.as_deref(),
                    &self.settings.selected_language,
                    can_copy,
                    can_unload,
                    can_cancel,
                );
                self.last_tray_signature = sig;
            }
        }
    }

    pub fn snapshot_json(&self) -> String {
        let recommended_present = self
            .models
            .iter()
            .any(|m| m.filename.eq_ignore_ascii_case("fluid-speech-pro-Q8_0.gguf"));

        let snap = AppSnapshot {
            version: env!("CARGO_PKG_VERSION").to_string(),
            engine_version: transcribe_engine::version().to_string(),
            platform: if cfg!(target_os = "macos") {
                "macos"
            } else if cfg!(target_os = "linux") {
                "linux"
            } else {
                "windows"
            }
            .to_string(),
            hotkey_hook_active: self.hotkey.is_hook_active(),
            settings: self.settings.clone(),
            models: self.models.clone(),
            model_state: self.model_state.clone(),
            compute_devices: self.compute_devices.clone(),
            input_devices: self.input_devices.clone(),
            output_devices: self.output_devices.clone(),
            dictation_stage: self.dictation_stage,
            vad_backend: if self.engine.has_silero_vad {
                "silero".to_string()
            } else {
                "rms".to_string()
            },
            max_threads: num_cpus::get().max(1),
            history: self.history.entries().to_vec(),
            playing_history_id: self.player.playing_id.clone(),
            retranscribing_id: self.retranscribing_id.clone(),
            file_transcription: self.file_transcription.clone(),
            download: self.download.clone(),
            update: self.update.clone(),
            recommended_model_present: recommended_present,
            handy_model_path: self
                .handy_model_path
                .as_ref()
                .map(|p| p.display().to_string()),
            api_keys: self.secrets.all_statuses(),
            cleanup_model: recommended_cleanup_model_info(&self.paths.cleanup_models_dir),
            cleanup_binary_available: LocalCleanupRunner::binary_available(),
            cleanup_download: self.cleanup_download.clone(),
            provider_models: self.provider_models.clone(),
            provider_models_loading: self.provider_models_loading.clone(),
            provider_models_error: self.provider_models_error.clone(),
            cleanup_test_result: self.cleanup_test_result.clone(),
            cleanup_testing_provider: self.cleanup_testing_provider.clone(),
            notice: self.notice.clone(),
            paths: PathsSnapshot {
                app_data_dir: self.paths.app_data_dir.display().to_string(),
                models_dir: self.settings.models_dir.display().to_string(),
                logs_dir: self.paths.logs_dir.display().to_string(),
                recordings_dir: self.paths.recordings_dir.display().to_string(),
            },
        };

        serde_json::json!({
            "type": "snapshot",
            "payload": snap,
        })
        .to_string()
    }

    pub fn start_update_check(&mut self, silent_if_current: bool) {
        if self.update.phase == UpdatePhase::Checking {
            return;
        }
        self.update.phase = UpdatePhase::Checking;
        if !silent_if_current {
            self.update.message = None;
        }
        let installed = self.update.installed.clone();
        let proxy = self.proxy.clone();
        let _ = thread::Builder::new()
            .name("hush-update-check".to_string())
            .spawn(move || {
                let result = match fetch_releases(&installed) {
                    Ok(releases) => UpdateCheckResult::Ok {
                        releases,
                        silent_if_current,
                    },
                    Err(message) => UpdateCheckResult::Err {
                        message,
                        silent_if_current,
                    },
                };
                let _ = proxy.send_event(UserEvent::UpdateCheckDone(result));
            });
    }

    pub fn on_update_check_done(&mut self, result: UpdateCheckResult) -> bool {
        match result {
            UpdateCheckResult::Ok {
                releases,
                silent_if_current,
            } => {
                let latest = releases.first().cloned();
                let has_update = latest
                    .as_ref()
                    .map(|r| is_newer_version(&r.version, &self.update.installed))
                    .unwrap_or(false);
                if let Some(ref p) = self.update.downloaded_path
                    && !std::path::Path::new(p).is_file()
                {
                    self.update.downloaded_path = None;
                    self.update.downloaded_version = None;
                }
                self.update.phase = if has_update {
                    UpdatePhase::Available
                } else {
                    UpdatePhase::Current
                };
                self.update.has_update = has_update;
                self.update.selected_version = if has_update {
                    latest.as_ref().map(|r| r.version.clone())
                } else {
                    self.update
                        .selected_version
                        .clone()
                        .or_else(|| latest.as_ref().map(|r| r.version.clone()))
                };
                self.update.latest = latest;
                self.update.releases = releases;
                self.update.message = if has_update || silent_if_current {
                    None
                } else {
                    Some("No updates. You are on the latest build.".to_string())
                };
                silent_if_current && has_update
            }
            UpdateCheckResult::Err {
                message,
                silent_if_current,
            } => {
                if silent_if_current {
                    self.update.phase = UpdatePhase::Idle;
                } else {
                    self.update.phase = UpdatePhase::Failed;
                    self.update.message = Some(message);
                }
                false
            }
        }
    }

    fn start_update_download(&mut self, requested_version: Option<String>) {
        if self.update.downloading {
            return;
        }
        let target = requested_version
            .as_deref()
            .and_then(|v| self.update.releases.iter().find(|r| r.version == v))
            .or(self.update.latest.as_ref())
            .cloned();
        let Some(release) = target else {
            self.update.message = Some("Check for updates first to fetch the release list.".to_string());
            return;
        };
        if release.asset_url.is_empty() {
            self.update.message = Some("No installer is published for this operating system yet.".to_string());
            return;
        }

        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.update_download_rx = Some(rx);
        self.update_download_cancel = Some(Arc::clone(&cancel));
        self.update.selected_version = Some(release.version.clone());
        self.update.downloading = true;
        self.update.progress = 0.0;
        self.update.received_bytes = 0;
        self.update.total_bytes = release.asset_bytes;
        self.update.downloaded_path = None;
        self.update.downloaded_version = None;
        self.update.message = None;

        let updates_dir = self.paths.updates_dir.clone();
        let installed = self.update.installed.clone();
        let wake_proxy = self.proxy.clone();
        let _ = thread::Builder::new()
            .name("hush-update-download".to_string())
            .spawn(move || {
                download_release(&release, &updates_dir, &installed, &cancel, &tx, &move || {
                    let _ = wake_proxy.send_event(UserEvent::Wake);
                });
            });
    }

    pub fn on_cleanup_done(&mut self, done: CleanupDonePayload) {
        if done.request_id != self.active_request_id {
            return;
        }
        self.active_cancel = None;
        self.hotkey.set_cancel_armed(false);
        self.finish_transcript_delivery(done);
    }

    pub fn on_cleanup_cancelled(&mut self, request_id: u64) {
        if request_id != self.active_request_id {
            return;
        }
        self.active_cancel = None;
        self.retranscribing_id = None;
        self.dictation_stage = DictationStage::Idle;
        self.hotkey.set_cancel_armed(false);
        self.sync_overlay();
        self.sync_tray();
    }

    pub fn on_provider_models_fetched(
        &mut self,
        provider: String,
        result: Result<Vec<String>, String>,
    ) {
        self.provider_models_loading.insert(provider.clone(), false);
        match result {
            Ok(models) => {
                if let Some(pid) = CleanupProviderId::parse(&provider)
                    && let Some(cfg) = self
                        .settings
                        .cleanup
                        .providers
                        .iter_mut()
                        .find(|p| p.id == pid)
                    && let Some(chosen) = select_catalog_model(pid, &cfg.model, &models)
                    && cfg.model != chosen
                {
                    cfg.model = chosen;
                    let _ = self.settings.save(&self.paths.settings_file);
                }
                self.provider_models.insert(provider.clone(), models);
                self.provider_models_error.remove(&provider);
            }
            Err(err) => {
                self.provider_models_error.insert(provider, err);
            }
        }
    }

    pub fn on_cleanup_test_done(&mut self, result: TestProviderResult) {
        self.cleanup_testing_provider = None;
        if let Some(pid) = CleanupProviderId::parse(&result.provider) {
            if result.ok {
                self.cleanup_service.reset_provider_state(pid);
            }
            if let Some(ref resolved) = result.resolved_model
                && !resolved.trim().is_empty()
                && let Some(cfg) = self
                    .settings
                    .cleanup
                    .providers
                    .iter_mut()
                    .find(|p| p.id == pid)
                && cfg.model.trim().is_empty()
            {
                cfg.model = resolved.trim().to_string();
                let _ = self.settings.save(&self.paths.settings_file);
            }
        }
        self.cleanup_test_result = Some(result);
    }

    fn finish_transcript_delivery(&mut self, done: CleanupDonePayload) {
        if let Some(msg) = done.notice {
            self.notice = Some(NoticeSnapshot {
                kind: "warning".to_string(),
                message: msg,
            });
            self.preserve_notice_after_paste = true;
        } else {
            self.preserve_notice_after_paste = false;
        }

        let cleaned_trimmed = done.cleaned_text.trim().to_string();
        let raw_trimmed = done.raw_text.trim().to_string();
        let stored_raw = (!raw_trimmed.is_empty()).then_some(raw_trimmed);

        if let Some(hist_id) = done.retranscribe_history_id {
            self.retranscribing_id = None;
            self.history.update_text(
                &hist_id,
                cleaned_trimmed,
                stored_raw,
                done.model_name,
                done.language,
            );
            self.dictation_stage = DictationStage::Idle;
            self.sync_overlay();
            self.sync_tray();
            return;
        }

        if cleaned_trimmed.is_empty() {
            self.dictation_stage = DictationStage::Idle;
            self.sync_overlay();
            self.sync_tray();
            return;
        }

        self.history.add_dictation(NewDictation {
            pcm_16k: &done.pcm_16k,
            duration_ms: done.duration_ms,
            model_name: done.model_name,
            language: done.language,
            text: cleaned_trimmed,
            raw_text: stored_raw,
            retention: self.settings.recording_retention_period,
            history_limit: self.settings.history_limit,
        });

        self.dictation_stage = DictationStage::Pasting;
        self.sync_overlay();
        self.sync_tray();

        let settings_for_paste = self.settings.clone();
        let paste_proxy = self.proxy.clone();
        let text_for_paste = done.cleaned_text.clone();
        if thread::Builder::new()
            .name("hush-paste".to_string())
            .spawn(move || {
                let outcome = deliver_transcript(&text_for_paste, &settings_for_paste);
                let _ = paste_proxy.send_event(UserEvent::PasteFinished(outcome));
            })
            .is_err()
        {
            let outcome = deliver_transcript(&done.cleaned_text, &self.settings);
            self.on_paste_finished(outcome);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_cleanup_stage(
        &mut self,
        request_id: u64,
        retranscribe_history_id: Option<String>,
        pcm_16k: Vec<f32>,
        duration_ms: u64,
        model_name: String,
        language: Option<String>,
        raw_text: String,
        cancel: CancelToken,
    ) {
        let settings = self.settings.clone();
        let cleanup_models_dir = self.paths.cleanup_models_dir.clone();
        let secrets = self.secrets.clone();
        let cleanup_service = Arc::clone(&self.cleanup_service);
        let local_runner = self.local_cleanup.clone();
        let app_name = self.recording_app_name.clone();
        let proxy = self.proxy.clone();

        thread::Builder::new()
            .name("hush-cleanup-stage".to_string())
            .spawn(move || {
                let effective_lang = language
                    .clone()
                    .or_else(|| {
                        (settings.selected_language != "auto")
                            .then(|| settings.selected_language.clone())
                    });
                let effective_style = settings.cleanup.style;
                let input = CleanupInput {
                    transcript: raw_text.clone(),
                    app_name,
                    field_text: None,
                    language: effective_lang,
                    tone: settings.cleanup.tone,
                    style: effective_style,
                    custom_prompt: if effective_style == CleanupStyle::Custom {
                        (!settings.cleanup.custom_prompt.trim().is_empty())
                            .then(|| settings.cleanup.custom_prompt.clone())
                    } else {
                        None
                    },
                };
                let timeout = Duration::from_millis(settings.cleanup.timeout_ms.clamp(500, 30_000));
                let unload_immediately =
                    settings.model_unload_timeout == ModelUnloadTimeout::Immediately;
                let local_model_path = resolve_cleanup_model_path(
                    &cleanup_models_dir,
                    settings.cleanup.local_model.as_deref(),
                );

                let (cleaned_text, notice) = match settings.cleanup.mode {
                    CleanupMode::Local => {
                        if let Some(ref model_path) = local_model_path {
                            match local_runner.clean(
                                model_path,
                                &input,
                                settings.threads,
                                timeout.max(Duration::from_secs(12)),
                                unload_immediately,
                                &cancel,
                            ) {
                                Ok((cleaned, latency_ms)) => {
                                    tracing::info!("Local AI cleanup succeeded in {latency_ms} ms");
                                    (apply_post_cleanup(&cleaned, &settings), None)
                                }
                                Err(CleanupError::Cancelled) => {
                                    let _ = proxy.send_event(UserEvent::CleanupCancelled {
                                        request_id,
                                    });
                                    return;
                                }
                                Err(err) => {
                                    tracing::warn!(
                                        "Local AI cleanup failed ({}); using rules fallback",
                                        err.display_message()
                                    );
                                    (clean_transcript(&raw_text, &settings), None)
                                }
                            }
                        } else {
                            (clean_transcript(&raw_text, &settings), None)
                        }
                    }
                    CleanupMode::Cloud => {
                        let providers: Vec<Box<dyn CleanupProvider>> = settings
                            .cleanup
                            .providers
                            .iter()
                            .filter(|p| p.enabled)
                            .filter_map(|p| {
                                let key = secrets.get_key(p.id.secret_key_name())?;
                                Some(Box::new(CloudCleanupProvider::new(p.clone(), key))
                                    as Box<dyn CleanupProvider>)
                            })
                            .collect();

                        if providers.is_empty() {
                            tracing::warn!(
                                "Cloud cleanup mode is active, but no enabled provider has a saved API key"
                            );
                        }

                        match cleanup_service.run_cloud_with_providers(
                            &input,
                            &providers,
                            timeout,
                            &cancel,
                            settings.filler_word_removal_enabled,
                        ) {
                            Ok(outcome) => {
                                if let Some(ref err_detail) = outcome.last_error {
                                    tracing::warn!("Cloud cleanup error: {err_detail}");
                                }
                                if outcome.used_provider.as_deref() == Some("rules")
                                    && settings.cleanup.local_fallback
                                    && let Some(ref model_path) = local_model_path
                                {
                                    match local_runner.clean(
                                        model_path,
                                        &input,
                                        settings.threads,
                                        timeout.max(Duration::from_secs(12)),
                                        unload_immediately,
                                        &cancel,
                                    ) {
                                        Ok((local_cleaned, latency_ms)) => {
                                            tracing::info!(
                                                "Cloud cleanup fell back to local AI ({latency_ms} ms)"
                                            );
                                            (
                                                apply_post_cleanup(&local_cleaned, &settings),
                                                outcome.notice,
                                            )
                                        }
                                        Err(CleanupError::Cancelled) => {
                                            let _ = proxy.send_event(UserEvent::CleanupCancelled {
                                                request_id,
                                            });
                                            return;
                                        }
                                        Err(err) => {
                                            tracing::warn!(
                                                "Local cleanup fallback also failed ({}); using rules",
                                                err.display_message()
                                            );
                                            (
                                                apply_post_cleanup(&outcome.text, &settings),
                                                outcome.notice,
                                            )
                                        }
                                    }
                                } else {
                                    if let Some(ref used) = outcome.used_provider {
                                        tracing::info!("Transcript cleaned via provider '{used}'");
                                    }
                                    (apply_post_cleanup(&outcome.text, &settings), outcome.notice)
                                }
                            }
                            Err(CleanupError::Cancelled) => {
                                let _ = proxy
                                    .send_event(UserEvent::CleanupCancelled { request_id });
                                return;
                            }
                            Err(err) => {
                                tracing::warn!(
                                    "Cloud cleanup failed ({}); using rules fallback",
                                    err.display_message()
                                );
                                (clean_transcript(&raw_text, &settings), None)
                            }
                        }
                    }
                    CleanupMode::Off | CleanupMode::Rules => {
                        (clean_transcript(&raw_text, &settings), None)
                    }
                };

                let _ = proxy.send_event(UserEvent::CleanupDone(CleanupDonePayload {
                    request_id,
                    retranscribe_history_id,
                    pcm_16k,
                    duration_ms,
                    model_name,
                    language,
                    raw_text,
                    cleaned_text,
                    notice,
                }));
            })
            .ok();
    }

    fn start_cleanup_model_download(&mut self) {
        if self.cleanup_download_rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.cleanup_download_rx = Some(rx);
        self.cleanup_download_cancel = Some(Arc::clone(&cancel));
        self.cleanup_download = DownloadSnapshot {
            active: true,
            model_name: RECOMMENDED_CLEANUP_MODEL_DISPLAY.to_string(),
            received_bytes: 0,
            total_bytes: RECOMMENDED_CLEANUP_MODEL_BYTES,
            bytes_per_sec: 0,
            stage: "Connecting to Hugging Face…".to_string(),
            error: None,
        };

        let dir = self.paths.cleanup_models_dir.clone();
        let proxy = self.proxy.clone();
        thread::Builder::new()
            .name("hush-cleanup-dl".to_string())
            .spawn(move || {
                download_recommended_cleanup_model(dir, cancel, move |ev| {
                    let _ = tx.send(ev);
                    let _ = proxy.send_event(UserEvent::Wake);
                });
            })
            .ok();
    }

    fn start_fetch_provider_models(&mut self, provider_str: &str) {
        let Some(pid) = CleanupProviderId::parse(provider_str) else {
            return;
        };
        let key_name = pid.secret_key_name().to_string();
        let api_key = self.secrets.get_key(&key_name).unwrap_or_default();
        let cfg = self
            .settings
            .cleanup
            .providers
            .iter()
            .find(|p| p.id == pid)
            .cloned()
            .unwrap_or_else(|| CleanupProviderConfig {
                id: pid,
                ..CleanupProviderConfig::default()
            });
        self.provider_models_loading.insert(key_name.clone(), true);
        self.provider_models_error.remove(&key_name);
        let proxy = self.proxy.clone();
        thread::Builder::new()
            .name("hush-provider-models".to_string())
            .spawn(move || {
                let result = fetch_provider_models(&cfg, &api_key);
                let _ = proxy.send_event(UserEvent::ProviderModelsFetched {
                    provider: key_name,
                    result,
                });
            })
            .ok();
    }

    fn start_test_cleanup_provider(&mut self, provider_str: &str) {
        self.cleanup_testing_provider = Some(provider_str.to_string());
        self.cleanup_test_result = None;
        let proxy = self.proxy.clone();

        if provider_str == "local" {
            let local_runner = self.local_cleanup.clone();
            let model_path = resolve_cleanup_model_path(
                &self.paths.cleanup_models_dir,
                self.settings.cleanup.local_model.as_deref(),
            );
            let tone = self.settings.cleanup.tone;
            let style = self.settings.cleanup.style;
            let custom_prompt = (!self.settings.cleanup.custom_prompt.trim().is_empty())
                .then(|| self.settings.cleanup.custom_prompt.clone());
            let threads = self.settings.threads;
            let unload_immediately =
                self.settings.model_unload_timeout == ModelUnloadTimeout::Immediately;
            thread::Builder::new()
                .name("hush-test-local-cleanup".to_string())
                .spawn(move || {
                    let Some(path) = model_path else {
                        let _ = proxy.send_event(UserEvent::CleanupTestDone(TestProviderResult {
                            provider: "local".to_string(),
                            ok: false,
                            output: None,
                            latency_ms: 0,
                            rate_limited: false,
                            error: Some("Download ScribeKey Fast first.".to_string()),
                            resolved_model: None,
                        }));
                        return;
                    };
                    let input = CleanupInput {
                        transcript: TEST_SAMPLE_TRANSCRIPT.to_string(),
                        app_name: Some("Hush".to_string()),
                        field_text: None,
                        language: Some("en".to_string()),
                        tone,
                        style,
                        custom_prompt,
                    };
                    let res = match local_runner.clean(
                        &path,
                        &input,
                        threads,
                        Duration::from_secs(20),
                        unload_immediately,
                        &CancelToken::new(),
                    ) {
                        Ok((output, latency_ms)) => TestProviderResult {
                            provider: "local".to_string(),
                            ok: true,
                            output: Some(output),
                            latency_ms,
                            rate_limited: false,
                            error: None,
                            resolved_model: None,
                        },
                        Err(err) => TestProviderResult {
                            provider: "local".to_string(),
                            ok: false,
                            output: None,
                            latency_ms: 0,
                            rate_limited: false,
                            error: Some(err.display_message()),
                            resolved_model: None,
                        },
                    };
                    let _ = proxy.send_event(UserEvent::CleanupTestDone(res));
                })
                .ok();
            return;
        }

        let Some(pid) = CleanupProviderId::parse(provider_str) else {
            self.cleanup_testing_provider = None;
            return;
        };
        let api_key = self
            .secrets
            .get_key(pid.secret_key_name())
            .unwrap_or_default();
        let cfg = self
            .settings
            .cleanup
            .providers
            .iter()
            .find(|p| p.id == pid)
            .cloned()
            .unwrap_or_else(|| CleanupProviderConfig {
                id: pid,
                ..CleanupProviderConfig::default()
            });
        let timeout_ms = self.settings.cleanup.timeout_ms;
        let style = self.settings.cleanup.style;
        let custom_prompt = (!self.settings.cleanup.custom_prompt.trim().is_empty())
            .then(|| self.settings.cleanup.custom_prompt.clone());
        thread::Builder::new()
            .name("hush-test-cloud-cleanup".to_string())
            .spawn(move || {
                let res = test_cleanup_provider_with_style(
                    &cfg,
                    api_key,
                    timeout_ms,
                    style,
                    custom_prompt,
                );
                let _ = proxy.send_event(UserEvent::CleanupTestDone(res));
            })
            .ok();
    }

    pub fn on_audio_file_picked(&mut self, path: Option<PathBuf>) {
        self.picking_audio_file = false;
        if let Some(p) = path {
            self.start_file_transcription(p);
        }
    }

    fn validate_stt_ready_for_file(&mut self) -> Result<Option<PathBuf>, String> {
        match self.settings.stt_provider {
            SttProvider::Local => {
                let Some(path) = self.selected_model_path() else {
                    return Err(
                        "No model selected. Choose or download a voice model in General first."
                            .to_string(),
                    );
                };
                Ok(Some(path))
            }
            SttProvider::Groq | SttProvider::Grok => {
                if self.stt_api_key_for_active_provider().is_none() {
                    return Err(format!(
                        "No {} API key configured. Add one in General settings first.",
                        self.settings.stt_provider.display_name()
                    ));
                }
                Ok(None)
            }
        }
    }

    fn start_file_transcription(&mut self, path: PathBuf) {
        self.cancel_file_transcription();
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("media")
            .to_string();

        if !path.is_file() {
            self.file_transcription = FileTranscriptionSnapshot {
                status: "error".to_string(),
                file_name: Some(file_name),
                file_path: Some(path.display().to_string()),
                error: Some("Selected media file could not be found.".to_string()),
                ..Default::default()
            };
            return;
        }
        if !is_supported_media_path(&path) {
            self.file_transcription = FileTranscriptionSnapshot {
                status: "error".to_string(),
                file_name: Some(file_name),
                file_path: Some(path.display().to_string()),
                error: Some(
                    "Unsupported file format. Supported audio & video formats: MP4, MOV, MKV, WebM, AVI, WMV, WAV, MP3, M4A, FLAC, OGG, AAC, AIFF."
                        .to_string(),
                ),
                ..Default::default()
            };
            return;
        }

        if let Err(err) = self.validate_stt_ready_for_file() {
            self.file_transcription = FileTranscriptionSnapshot {
                status: "error".to_string(),
                file_name: Some(file_name),
                file_path: Some(path.display().to_string()),
                error: Some(err),
                ..Default::default()
            };
            return;
        }

        self.file_job_id = self.file_job_id.wrapping_add(1);
        let job_id = self.file_job_id;
        let cancel = CancelToken::new();
        self.file_cancel = Some(cancel.clone());
        self.file_transcription = FileTranscriptionSnapshot {
            status: "decoding".to_string(),
            file_name: Some(file_name),
            file_path: Some(path.display().to_string()),
            ..Default::default()
        };

        let proxy = self.proxy.clone();
        thread::Builder::new()
            .name("hush-audio-decode".to_string())
            .spawn(move || {
                let result = decode_audio_file_to_16k(&path, &cancel);
                let _ = proxy.send_event(UserEvent::FileDecoded { job_id, result });
            })
            .ok();
    }

    fn start_uploaded_audio_transcription(&mut self, file_name: String, data_b64: String) {
        self.cancel_file_transcription();
        if !is_supported_media_path(std::path::Path::new(&file_name)) {
            self.file_transcription = FileTranscriptionSnapshot {
                status: "error".to_string(),
                file_name: Some(file_name),
                error: Some(
                    "Unsupported file format. Supported audio & video formats: MP4, MOV, MKV, WebM, AVI, WMV, WAV, MP3, M4A, FLAC, OGG, AAC, AIFF."
                        .to_string(),
                ),
                ..Default::default()
            };
            return;
        }
        if let Err(err) = self.validate_stt_ready_for_file() {
            self.file_transcription = FileTranscriptionSnapshot {
                status: "error".to_string(),
                file_name: Some(file_name),
                error: Some(err),
                ..Default::default()
            };
            return;
        }

        self.file_job_id = self.file_job_id.wrapping_add(1);
        let job_id = self.file_job_id;
        let cancel = CancelToken::new();
        self.file_cancel = Some(cancel.clone());
        self.file_transcription = FileTranscriptionSnapshot {
            status: "decoding".to_string(),
            file_name: Some(file_name.clone()),
            file_path: None,
            ..Default::default()
        };

        let ext = std::path::Path::new(&file_name)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("wav")
            .to_ascii_lowercase();
        let proxy = self.proxy.clone();
        thread::Builder::new()
            .name("hush-audio-upload-decode".to_string())
            .spawn(move || {
                let result = (|| -> Result<(Vec<f32>, u64), String> {
                    let bytes = decode_base64_bytes(&data_b64)?;
                    let tmp_path = std::env::temp_dir().join(format!(
                        "hush-upload-{}-{job_id}.{ext}",
                        std::process::id()
                    ));
                    std::fs::write(&tmp_path, &bytes)
                        .map_err(|e| format!("Failed staging uploaded media file: {e}"))?;
                    let decoded = decode_audio_file_to_16k(&tmp_path, &cancel);
                    let _ = std::fs::remove_file(&tmp_path);
                    decoded
                })();
                let _ = proxy.send_event(UserEvent::FileDecoded { job_id, result });
            })
            .ok();
    }

    pub fn on_file_decoded(&mut self, job_id: u64, result: Result<(Vec<f32>, u64), String>) {
        if job_id != self.file_job_id {
            return;
        }
        match result {
            Ok((pcm_16k, duration_ms)) => {
                let model_path = match self.validate_stt_ready_for_file() {
                    Ok(p) => p,
                    Err(err) => {
                        self.file_cancel = None;
                        self.file_transcription.status = "error".to_string();
                        self.file_transcription.error = Some(err);
                        return;
                    }
                };
                let cancel = self.file_cancel.clone().unwrap_or_else(CancelToken::new);
                if cancel.is_cancelled() {
                    self.file_cancel = None;
                    self.file_transcription.status = "idle".to_string();
                    return;
                }
                self.file_transcription.status = "transcribing".to_string();
                self.file_transcription.duration_ms = Some(duration_ms);
                self.engine.send(EngineCmd::TranscribeFile {
                    job_id,
                    pcm_16k,
                    duration_ms,
                    settings: Box::new(self.settings.clone()),
                    model_path,
                    stt_api_key: self.stt_api_key_for_active_provider(),
                    cancel,
                });
            }
            Err(err) => {
                self.file_cancel = None;
                if err == "Cancelled" {
                    self.file_transcription.status = "idle".to_string();
                    self.file_transcription.error = None;
                } else {
                    self.file_transcription.status = "error".to_string();
                    self.file_transcription.error = Some(err);
                }
            }
        }
    }

    pub fn on_file_exported(&mut self, result: Result<PathBuf, String>) {
        match result {
            Ok(path) => {
                self.notice = Some(NoticeSnapshot {
                    kind: "success".to_string(),
                    message: format!("Exported to {}", path.display()),
                });
            }
            Err(err) => {
                self.notice = Some(NoticeSnapshot {
                    kind: "error".to_string(),
                    message: err,
                });
            }
        }
    }

    fn cancel_file_transcription(&mut self) {
        self.file_job_id = self.file_job_id.wrapping_add(1);
        if let Some(cancel) = self.file_cancel.take() {
            cancel.cancel();
        }
        if matches!(
            self.file_transcription.status.as_str(),
            "decoding" | "transcribing"
        ) {
            self.file_transcription.status = "idle".to_string();
        }
    }

    pub fn shutdown(&mut self) {
        self.cancel_active_dictation();
        self.cancel_file_transcription();
        self.audio.cancel_startup_warmup();
        if let Some(cancel) = &self.download_cancel {
            cancel.store(true, Ordering::Relaxed);
        }
        if let Some(cancel) = &self.cleanup_download_cancel {
            cancel.store(true, Ordering::Relaxed);
        }
        if let Some(cancel) = &self.update_download_cancel {
            cancel.store(true, Ordering::Relaxed);
        }
        self.local_cleanup.shutdown();
        self.player.stop();
        self.engine.send(EngineCmd::Shutdown);
    }
}
