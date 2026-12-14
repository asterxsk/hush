use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use arboard::Clipboard;
use serde::Serialize;
use tao::event_loop::EventLoopProxy;
use transcribe_engine::CancelToken;
use tray_icon::menu::MenuId;

use crate::audio::{
    AudioCapture, AudioStartState, HistoryAudioPlayer, InputDeviceInfo, OutputDeviceInfo,
    list_input_devices, list_output_devices, play_feedback_chime, play_feedback_chime_with_done,
};
use crate::autostart::set_autostart;
use crate::engine::{EngineCmd, EngineEvent, EngineHandle, ModelLoadState};
use crate::history::{HistoryEntry, HistoryStore, NewDictation, SAMPLE_RATE_HZ};
use crate::hotkey::{CaptureTarget, HotkeyEvent, HotkeyManager};
use crate::models::{
    ComputeDeviceInfo, DiscoveredModel, DownloadProgress, RECOMMENDED_MODEL_BYTES,
    RECOMMENDED_MODEL_DISPLAY, RECOMMENDED_MODEL_FILENAME, copy_handy_model,
    detect_handy_fluid_model, download_recommended_model, list_compute_devices, pick_default_model,
    scan_models_dir,
};
use crate::overlay::{OverlayController, OverlayMode};
use crate::paste::{PasteOutcome, deliver_transcript};
use crate::paths::AppPaths;
use crate::settings::{ModelUnloadTimeout, Settings, ShortcutActivation};
use crate::text_cleanup::clean_transcript;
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
    pub download: DownloadSnapshot,
    pub update: UpdateSnapshot,
    pub recommended_model_present: bool,
    pub handy_model_path: Option<String>,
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
                    self.active_cancel = None;
                    self.hotkey.set_cancel_armed(false);

                    let cleaned = clean_transcript(&raw_text, &self.settings);

                    if let Some(hist_id) = retranscribe_history_id {
                        self.retranscribing_id = None;
                        self.history
                            .update_text(&hist_id, cleaned.trim().to_string(), model_name, language);
                        self.dictation_stage = DictationStage::Idle;
                        self.sync_overlay();
                        self.sync_tray();
                        continue;
                    }

                    if cleaned.trim().is_empty() {
                        self.dictation_stage = DictationStage::Idle;
                        self.sync_overlay();
                        self.sync_tray();
                        continue;
                    }

                    self.history.add_dictation(NewDictation {
                        pcm_16k: &pcm_16k,
                        duration_ms,
                        model_name,
                        language,
                        text: cleaned.trim().to_string(),
                        retention: self.settings.recording_retention_period,
                        history_limit: self.settings.history_limit,
                    });

                    self.dictation_stage = DictationStage::Pasting;
                    self.sync_overlay();
                    self.sync_tray();

                    let settings_for_paste = self.settings.clone();
                    let paste_proxy = self.proxy.clone();
                    let text_for_paste = cleaned.clone();
                    if thread::Builder::new()
                        .name("hush-paste".to_string())
                        .spawn(move || {
                            let outcome = deliver_transcript(&text_for_paste, &settings_for_paste);
                            let _ = paste_proxy.send_event(UserEvent::PasteFinished(outcome));
                        })
                        .is_err()
                    {
                        let outcome = deliver_transcript(&cleaned, &self.settings);
                        self.on_paste_finished(outcome);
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
                    if self.dictation_stage == DictationStage::Recording && !self.stopping_tail_pending {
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
                if matches!(
                    self.notice.as_ref().map(|n| n.kind.as_str()),
                    Some("warning" | "error")
                ) {
                    self.notice = None;
                }
            }
            PasteOutcome::BlockedElevated => {
                self.notice = Some(NoticeSnapshot {
                    kind: "warning".to_string(),
                    message: "Active window is running as Administrator — transcript saved to History.".to_string(),
                });
            }
            PasteOutcome::Failed(err) => {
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

    fn start_recording(&mut self) {
        let Some(model_path) = self.selected_model_path() else {
            self.notice = Some(NoticeSnapshot {
                kind: "warning".to_string(),
                message: "No model selected. Choose or download a GGUF model in General.".to_string(),
            });
            let _ = self.proxy.send_event(UserEvent::ShowWindow);
            return;
        };

        self.player.stop();
        self.mic_ready_cancel_tx = None;
        self.recording_session_id = self.recording_session_id.wrapping_add(1);
        let session_id = self.recording_session_id;

        // Open/arm the microphone BEFORE starting heavy GPU model loading so virtual/AI mics
        // (such as NVIDIA Broadcast) and cold drivers don't stall for 5-10s contending for the GPU.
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
        self.recording_model_path = Some(model_path);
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
            cancel,
        });

        self.sync_overlay();
        self.sync_tray();
    }

    fn retranscribe_history_entry(&mut self, id: &str) {
        if self.dictation_stage != DictationStage::Idle || self.retranscribing_id.is_some() {
            return;
        }
        let Some(model_path) = self.selected_model_path() else {
            self.notice = Some(NoticeSnapshot {
                kind: "warning".to_string(),
                message: "Select a model before re-transcribing.".to_string(),
            });
            return;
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
            model_path: Some(model_path),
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
                if self.settings.selected_model.is_none() || self.model_state.status == "error" {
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
            download: self.download.clone(),
            update: self.update.clone(),
            recommended_model_present: recommended_present,
            handy_model_path: self
                .handy_model_path
                .as_ref()
                .map(|p| p.display().to_string()),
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

    pub fn shutdown(&mut self) {
        self.cancel_active_dictation();
        self.audio.cancel_startup_warmup();
        if let Some(cancel) = &self.download_cancel {
            cancel.store(true, Ordering::Relaxed);
        }
        if let Some(cancel) = &self.update_download_cancel {
            cancel.store(true, Ordering::Relaxed);
        }
        self.player.stop();
        self.engine.send(EngineCmd::Shutdown);
    }
}
