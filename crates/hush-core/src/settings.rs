use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::cleanup::CleanupSettings;
use crate::stt::SttProvider;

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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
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
        Self {
            transcribe_shortcut: "alt+space".to_string(),
            cancel_shortcut: "escape".to_string(),
            shortcut_activation: ShortcutActivation::Toggle,
            models_dir: PathBuf::from("models"),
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
    pub fn mobile_defaults() -> Self {
        Self {
            compute_device: "cpu".into(),
            threads: std::thread::available_parallelism()
                .map_or(2, |n| n.get())
                .clamp(2, 6),
            ..Self::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_settings_match_expected_defaults() {
        let s = Settings::default();
        assert_eq!(s.overlay_style, OverlayStyle::Minimal);
        assert_eq!(s.model_unload_timeout, ModelUnloadTimeout::Immediately);
        assert_eq!(s.history_limit, 5);

        let m = Settings::mobile_defaults();
        assert_eq!(m.overlay_style, OverlayStyle::Minimal);
        assert_eq!(m.model_unload_timeout, ModelUnloadTimeout::Immediately);
        assert_eq!(m.history_limit, 5);
    }
}
