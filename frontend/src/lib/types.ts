export type Platform = "windows" | "macos" | "linux";
export type ShortcutTarget = "transcribe" | "cancel";
export type ShortcutActivation = "toggle" | "push_to_talk" | "auto";
export type PasteMethod =
  | "ctrl_shift_v"
  | "ctrl_v"
  | "cmd_v"
  | "shift_insert"
  | "direct"
  | "clipboard_only";
export type ClipboardHandling = "dont_modify" | "copy";
export type AutoSubmitKey = "enter" | "ctrl_enter" | "shift_enter";
export type OverlayPosition = "bottom" | "top" | "none";
export type OverlayStyle = "waveform" | "compact" | "minimal";
export type ModelUnloadTimeout =
  | "immediately"
  | "min_2"
  | "min_5"
  | "min_10"
  | "min_30"
  | "never";
export type SoundTheme = "marimba" | "pop" | "soft" | "tick";
export type RecordingRetention =
  | "preserve_limit"
  | "forever"
  | "days_1"
  | "days_7"
  | "days_30"
  | "never";
export type ThemeMode = "dark" | "light" | "system";
export type LogLevel = "error" | "warn" | "info" | "debug";
export type SttProvider = "local" | "groq" | "grok";
export type CleanupMode = "off" | "rules" | "local" | "cloud";
export type CleanupTone = "neutral" | "casual" | "formal";
export type CleanupStyle = "preserve" | "custom";
export type CleanupProviderId = "groq" | "custom";
export type CleanupApiFormat = "openai" | "anthropic";

export interface CleanupProviderConfig {
  id: CleanupProviderId;
  enabled: boolean;
  model: string;
  api_format: CleanupApiFormat;
  base_url: string;
}

export interface CleanupSettings {
  mode: CleanupMode;
  local_model: string | null;
  providers: CleanupProviderConfig[];
  local_fallback: boolean;
  timeout_ms: number;
  tone: CleanupTone;
  style?: CleanupStyle;
  custom_prompt?: string;
}

export interface ApiKeyStatus {
  has_key: boolean;
  masked: string | null;
  storage: "keychain" | "file" | "none" | string;
}

export interface CleanupModelInfo {
  filename: string;
  display_name: string;
  publisher: string;
  license: string;
  url: string;
  size_bytes: number;
  sha256: string;
  installed: boolean;
  path: string | null;
}

export interface TestProviderResult {
  provider: string;
  ok: boolean;
  output: string | null;
  latency_ms: number;
  rate_limited: boolean;
  error: string | null;
  resolved_model?: string | null;
}

export interface HushSettings {
  transcribe_shortcut: string;
  cancel_shortcut: string;
  shortcut_activation: ShortcutActivation;
  models_dir: string;
  selected_model: string | null;
  compute_device: string;
  selected_language: string;
  spoken_languages: string[];
  translate_to_english: boolean;
  selected_microphone: string | null;
  selected_channel: number | null;
  mute_while_recording: boolean;
  audio_feedback: boolean;
  audio_feedback_volume: number;
  sound_theme: SoundTheme;
  selected_output_device: string | null;
  always_on_microphone: boolean;
  onboarding_completed: boolean;
  start_hidden: boolean;
  autostart_enabled: boolean;
  show_tray_icon: boolean;
  overlay_position: OverlayPosition;
  overlay_style: OverlayStyle;
  model_unload_timeout: ModelUnloadTimeout;
  paste_method: PasteMethod;
  clipboard_handling: ClipboardHandling;
  auto_submit: boolean;
  auto_submit_key: AutoSubmitKey;
  append_trailing_space: boolean;
  vad_enabled: boolean;
  long_form_chunking: boolean;
  filler_word_removal_enabled: boolean;
  custom_words: string[];
  word_correction_threshold: number;
  threads: number;
  history_limit: number;
  recording_retention_period: RecordingRetention;
  hold_threshold_ms: number;
  extra_recording_buffer_ms: number;
  paste_delay_ms: number;
  paste_delay_after_ms: number;
  theme: ThemeMode;
  log_level: LogLevel;
  stt_provider: SttProvider;
  cleanup: CleanupSettings;
}

export interface DiscoveredModel {
  filename: string;
  path: string;
  display_name: string;
  arch: string;
  variant: string;
  format: string;
  size_bytes: number;
}

export interface ComputeDeviceInfo {
  id: string;
  label: string;
  badge: string;
  is_gpu: boolean;
}

export interface InputDeviceInfo {
  name: string;
  channels: number;
  is_default: boolean;
}

export interface OutputDeviceInfo {
  name: string;
  is_default: boolean;
}

export interface HistoryEntry {
  id: string;
  created_at: string;
  duration_ms: number;
  model_name: string;
  language: string | null;
  text: string;
  raw_text?: string | null;
  audio_file: string | null;
  audio_exists: boolean;
  starred: boolean;
}

export interface DownloadState {
  active: boolean;
  model_name: string;
  received_bytes: number;
  total_bytes: number;
  bytes_per_sec: number;
  stage: string;
  error: string | null;
}

export type DictationStage =
  | "idle"
  | "recording"
  | "transcribing"
  | "pasting";

export interface ModelLoadState {
  status: "unset" | "loading" | "ready" | "unloaded" | "error";
  filename: string | null;
  arch: string | null;
  device_label: string | null;
  is_gpu: boolean;
  supports_translate: boolean;
  supports_timestamps?: boolean;
  max_timestamp_kind?: string;
  supported_languages: string[];
  error: string | null;
}

export interface TranscriptSegment {
  start_ms: number;
  end_ms: number;
  text: string;
}

export interface FileTranscriptionState {
  status: "idle" | "decoding" | "transcribing" | "done" | "error";
  file_name: string | null;
  file_path: string | null;
  duration_ms: number | null;
  model_name: string | null;
  language: string | null;
  supports_timestamps: boolean;
  segments: TranscriptSegment[];
  text: string;
  error: string | null;
}

export type UpdatePhase = "idle" | "checking" | "current" | "available" | "failed";

export interface DesktopRelease {
  version: string;
  tag: string;
  published_at: string | null;
  notes: string;
  asset_name: string;
  asset_url: string;
  asset_bytes: number;
  sha256: string | null;
  html_url: string;
}

export interface UpdateState {
  phase: UpdatePhase;
  installed: string;
  has_update: boolean;
  latest: DesktopRelease | null;
  releases: DesktopRelease[];
  selected_version: string | null;
  downloading: boolean;
  progress: number;
  received_bytes: number;
  total_bytes: number;
  downloaded_path: string | null;
  downloaded_version: string | null;
  message: string | null;
}

export interface HushSnapshot {
  version: string;
  engine_version: string;
  platform?: Platform;
  hotkey_hook_active?: boolean;
  settings: HushSettings;
  models: DiscoveredModel[];
  model_state: ModelLoadState;
  compute_devices: ComputeDeviceInfo[];
  input_devices: InputDeviceInfo[];
  output_devices: OutputDeviceInfo[];
  dictation_stage: DictationStage;
  vad_backend: "silero" | "rms";
  max_threads: number;
  history: HistoryEntry[];
  playing_history_id: string | null;
  retranscribing_id: string | null;
  file_transcription?: FileTranscriptionState;
  download: DownloadState;
  update?: UpdateState;
  recommended_model_present: boolean;
  handy_model_path: string | null;
  api_keys: Record<string, ApiKeyStatus>;
  cleanup_model: CleanupModelInfo;
  cleanup_binary_available: boolean;
  cleanup_download: DownloadState;
  provider_models: Record<string, string[]>;
  provider_models_loading: Record<string, boolean>;
  provider_models_error: Record<string, string>;
  cleanup_test_result: TestProviderResult | null;
  cleanup_testing_provider: string | null;
  notice: { kind: "info" | "warning" | "error" | "success"; message: string } | null;
  paths: {
    app_data_dir: string;
    models_dir: string;
    logs_dir: string;
    recordings_dir: string;
  };
}

export interface ShortcutCapturePreviewEvent {
  type: "shortcutCapturePreview";
  target: ShortcutTarget;
  shortcut: string;
}

export interface ShortcutCapturedEvent {
  type: "shortcutCaptured";
  target: ShortcutTarget;
  shortcut: string | null;
  cancelled: boolean;
}

export type HushMessage =
  | { type: "snapshot"; payload: HushSnapshot }
  | ShortcutCapturePreviewEvent
  | ShortcutCapturedEvent;
