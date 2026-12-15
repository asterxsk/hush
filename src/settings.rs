use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub use hush_core::cleanup::{CleanupMode, CleanupSettings, DEFAULT_CLEANUP_TIMEOUT_MS};
pub use hush_core::stt::SttProvider;

use crate::paths::AppPaths;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShortcutActivation {
    Toggle,
    PushToTalk,
    Auto,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PasteMethod {
    CtrlShiftV,
    CtrlV,
    CmdV,
    ShiftInsert,
    Direct,
    ClipboardOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipboardHandling {
    DontModify,
    Copy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoSubmitKey {
    Enter,
    CtrlEnter,
    ShiftEnter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlayPosition {
    Bottom,
    Top,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlayStyle {
    Waveform,
    Compact,
    Minimal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelUnloadTimeout {
    Immediately,
    Min2,
    Min5,
    Min10,
    Min30,
    Never,
}

impl ModelUnloadTimeout {
    pub fn as_duration(self) -> Option<std::time::Duration> {
        match self {
            Self::Immediately | Self::Never => None,
            Self::Min2 => Some(std::time::Duration::from_secs(120)),
            Self::Min5 => Some(std::time::Duration::from_secs(300)),
            Self::Min10 => Some(std::time::Duration::from_secs(600)),
            Self::Min30 => Some(std::time::Duration::from_secs(1800)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SoundTheme {
    Marimba,
    Pop,
    Soft,
    Tick,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordingRetention {
    PreserveLimit,
    Forever,
    Days1,
    Days7,
    Days30,
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    Dark,
    Light,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    Error,
    Warn,
    Info,
    Debug,
}

impl LogLevel {
    pub fn as_filter_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warn => "warn",
            Self::Info => "info",
            Self::Debug => "debug",
        }
    }
}

pub const CURRENT_SETTINGS_VERSION: u32 = 4;

fn default_legacy_settings_version() -> u32 {
    0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    #[serde(default = "default_legacy_settings_version")]
    pub settings_version: u32,
    pub transcribe_shortcut: String,
    pub cancel_shortcut: String,
    pub shortcut_activation: ShortcutActivation,
    pub models_dir: PathBuf,
    pub selected_model: Option<String>,
    pub compute_device: String,
    pub selected_language: String,
    pub spoken_languages: Vec<String>,
    pub translate_to_english: bool,
    pub selected_microphone: Option<String>,
    pub selected_channel: Option<usize>,
    pub mute_while_recording: bool,
    pub audio_feedback: bool,
    pub audio_feedback_volume: f32,
    pub sound_theme: SoundTheme,
    pub selected_output_device: Option<String>,
    pub always_on_microphone: bool,
    pub onboarding_completed: bool,
    pub start_hidden: bool,
    pub autostart_enabled: bool,
    pub show_tray_icon: bool,
    pub overlay_position: OverlayPosition,
    pub overlay_style: OverlayStyle,
    pub model_unload_timeout: ModelUnloadTimeout,
    pub paste_method: PasteMethod,
    pub clipboard_handling: ClipboardHandling,
    pub auto_submit: bool,
    pub auto_submit_key: AutoSubmitKey,
    pub append_trailing_space: bool,
    pub vad_enabled: bool,
    pub long_form_chunking: bool,
    pub filler_word_removal_enabled: bool,
    pub custom_words: Vec<String>,
    pub word_correction_threshold: f32,
    pub threads: usize,
    pub history_limit: usize,
    pub recording_retention_period: RecordingRetention,
    pub hold_threshold_ms: u64,
    pub extra_recording_buffer_ms: u64,
    pub paste_delay_ms: u64,
    pub paste_delay_after_ms: u64,
    pub theme: ThemeMode,
    pub log_level: LogLevel,
    pub stt_provider: SttProvider,
    pub cleanup: CleanupSettings,
}

impl Default for Settings {
    fn default() -> Self {
        let paths = AppPaths::resolve();
        Self {
            settings_version: CURRENT_SETTINGS_VERSION,
            transcribe_shortcut: "alt+space".to_string(),
            cancel_shortcut: "escape".to_string(),
            shortcut_activation: ShortcutActivation::Toggle,
            models_dir: paths.default_models_dir,
            selected_model: None,
            compute_device: "auto".to_string(),
            selected_language: "auto".to_string(),
            spoken_languages: vec!["en".to_string()],
            translate_to_english: false,
            selected_microphone: None,
            selected_channel: None,
            mute_while_recording: false,
            audio_feedback: true,
            audio_feedback_volume: 0.06,
            sound_theme: SoundTheme::Marimba,
            selected_output_device: None,
            always_on_microphone: false,
            onboarding_completed: false,
            start_hidden: true,
            autostart_enabled: true,
            show_tray_icon: true,
            overlay_position: OverlayPosition::Bottom,
            overlay_style: OverlayStyle::Minimal,
            model_unload_timeout: ModelUnloadTimeout::Immediately,
            paste_method: if cfg!(target_os = "macos") {
                PasteMethod::CmdV
            } else if cfg!(target_os = "windows") {
                PasteMethod::CtrlV
            } else {
                PasteMethod::CtrlShiftV
            },
            clipboard_handling: ClipboardHandling::DontModify,
            auto_submit: false,
            auto_submit_key: AutoSubmitKey::Enter,
            append_trailing_space: true,
            vad_enabled: true,
            long_form_chunking: true,
            filler_word_removal_enabled: true,
            custom_words: Vec::new(),
            word_correction_threshold: 0.18,
            threads: 0,
            history_limit: 5,
            recording_retention_period: RecordingRetention::PreserveLimit,
            hold_threshold_ms: 300,
            extra_recording_buffer_ms: 0,
            paste_delay_ms: 60,
            paste_delay_after_ms: 200,
            theme: ThemeMode::Dark,
            log_level: LogLevel::Info,
            stt_provider: SttProvider::Local,
            cleanup: CleanupSettings::default(),
        }
    }
}

impl Settings {
    pub fn load_or_default(paths: &AppPaths) -> (Self, Option<String>) {
        if !paths.settings_file.is_file() {
            return (Self::default(), None);
        }
        match fs::read_to_string(&paths.settings_file) {
            Ok(raw) => match serde_json::from_str::<Settings>(&raw) {
                Ok(mut s) => {
                    let migrated = s.migrate();
                    s.sanitize();
                    if migrated {
                        let _ = s.save(&paths.settings_file);
                    }
                    (s, None)
                }
                Err(err) => (
                    Self::default(),
                    Some(format!("Settings file could not be parsed ({err}); using defaults.")),
                ),
            },
            Err(err) => (
                Self::default(),
                Some(format!("Could not read settings ({err}); using defaults.")),
            ),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Failed creating config dir: {e}"))?;
        }
        let json =
            serde_json::to_string_pretty(self).map_err(|e| format!("Failed serializing settings: {e}"))?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json.as_bytes()).map_err(|e| format!("Failed writing settings: {e}"))?;
        if path.exists() {
            let _ = fs::remove_file(path);
        }
        fs::rename(&tmp, path).map_err(|e| format!("Failed replacing settings file: {e}"))
    }

    pub fn migrate(&mut self) -> bool {
        if self.settings_version >= CURRENT_SETTINGS_VERSION {
            return false;
        }
        // v0/v1 defaulted Windows to Ctrl+Shift+V (which apps like Discord ignore)
        // and used a 60ms post-paste delay (which raced with Electron clipboard reads).
        if self.settings_version < 2 {
            if cfg!(target_os = "windows") && self.paste_method == PasteMethod::CtrlShiftV {
                self.paste_method = PasteMethod::CtrlV;
            }
            if self.paste_delay_after_ms == 60 {
                self.paste_delay_after_ms = 200;
            }
        }
        // v2 defaulted cloud cleanup timeout to 4000ms, which can time out on longer
        // dictations or larger reasoning models.
        if self.settings_version < 3 && self.cleanup.timeout_ms == 4000 {
            self.cleanup.timeout_ms = DEFAULT_CLEANUP_TIMEOUT_MS;
        }
        self.settings_version = CURRENT_SETTINGS_VERSION;
        true
    }

    pub fn sanitize(&mut self) {
        if self.transcribe_shortcut.trim().is_empty() {
            self.transcribe_shortcut = "alt+space".to_string();
        }
        if self.cancel_shortcut.trim().is_empty() {
            self.cancel_shortcut = "escape".to_string();
        }
        if self.models_dir.as_os_str().is_empty() {
            self.models_dir = AppPaths::resolve().default_models_dir;
        }
        if self.spoken_languages.is_empty() {
            self.spoken_languages.push("en".to_string());
        }
        self.audio_feedback_volume = self.audio_feedback_volume.clamp(0.0, 1.0);
        self.word_correction_threshold = self.word_correction_threshold.clamp(0.05, 0.40);
        self.threads = self.threads.min(num_cpus::get().max(1));
        self.history_limit = self.history_limit.min(500);
        self.hold_threshold_ms = self.hold_threshold_ms.clamp(100, 1500);
        self.extra_recording_buffer_ms = self.extra_recording_buffer_ms.clamp(0, 1000);
        self.paste_delay_ms = self.paste_delay_ms.clamp(0, 500);
        self.paste_delay_after_ms = self.paste_delay_after_ms.clamp(0, 1000);
        self.cleanup.sanitize();
    }

    pub fn apply_patch(&mut self, patch: &serde_json::Map<String, serde_json::Value>) -> Result<(), String> {
        let mut current = serde_json::to_value(&*self).map_err(|e| e.to_string())?;
        let obj = current
            .as_object_mut()
            .ok_or_else(|| "Internal settings error".to_string())?;
        for (k, v) in patch {
            if obj.contains_key(k) {
                obj.insert(k.clone(), v.clone());
            }
        }
        let mut next: Settings = serde_json::from_value(current).map_err(|e| e.to_string())?;
        next.sanitize();
        *self = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_default_settings_match_expected_defaults() {
        let s = Settings::default();
        assert_eq!(s.overlay_style, OverlayStyle::Minimal);
        assert_eq!(s.model_unload_timeout, ModelUnloadTimeout::Immediately);
        assert_eq!(s.history_limit, 5);
        assert_eq!(s.paste_delay_after_ms, 200);
        assert_eq!(s.settings_version, CURRENT_SETTINGS_VERSION);
        #[cfg(target_os = "windows")]
        assert_eq!(s.paste_method, PasteMethod::CtrlV);
    }

    #[test]
    fn legacy_settings_migrate_windows_paste_method_once() {
        let legacy = r#"{"paste_method":"ctrl_shift_v","paste_delay_after_ms":60}"#;
        let mut parsed: Settings = serde_json::from_str(legacy).expect("parse legacy settings");
        assert_eq!(parsed.settings_version, 0);
        assert!(parsed.migrate());
        assert_eq!(parsed.settings_version, CURRENT_SETTINGS_VERSION);
        assert_eq!(parsed.paste_delay_after_ms, 200);
        #[cfg(target_os = "windows")]
        assert_eq!(parsed.paste_method, PasteMethod::CtrlV);

        // Explicit choice on current version is never overwritten.
        parsed.paste_method = PasteMethod::CtrlShiftV;
        assert!(!parsed.migrate());
        assert_eq!(parsed.paste_method, PasteMethod::CtrlShiftV);
    }
}
