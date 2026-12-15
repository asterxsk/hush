import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { HistoryEntry, HushSnapshot } from "@/lib/types";
import { HistoryPage } from "./HistoryPage";

let container: HTMLDivElement;
let root: Root;

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function makeSnapshot(history: HistoryEntry[]): HushSnapshot {
  return {
    version: "0.2.5",
    engine_version: "0.5.2",
    platform: "windows",
    settings: {
      transcribe_shortcut: "alt+space",
      cancel_shortcut: "escape",
      shortcut_activation: "toggle",
      models_dir: "models",
      selected_model: "fluid-speech-pro-Q8_0.gguf",
      compute_device: "auto",
      selected_language: "auto",
      spoken_languages: ["en"],
      translate_to_english: false,
      selected_microphone: null,
      selected_channel: null,
      mute_while_recording: false,
      audio_feedback: true,
      audio_feedback_volume: 0.06,
      sound_theme: "marimba",
      selected_output_device: null,
      always_on_microphone: false,
      onboarding_completed: true,
      start_hidden: true,
      autostart_enabled: true,
      show_tray_icon: true,
      overlay_position: "bottom",
      overlay_style: "minimal",
      model_unload_timeout: "immediately",
      paste_method: "ctrl_v",
      clipboard_handling: "dont_modify",
      auto_submit: false,
      auto_submit_key: "enter",
      append_trailing_space: true,
      extra_recording_buffer_ms: 0,
      hold_threshold_ms: 350,
      vad_enabled: true,
      custom_words: [],
      word_correction_threshold: 0.18,
      filler_word_removal_enabled: true,
      cleanup: {
        mode: "local",
        local_model: null,
        providers: [],
        local_fallback: true,
        timeout_ms: 8000,
        tone: "neutral",
        style: "preserve",
        custom_prompt: "",
      },
      recording_retention_period: "preserve_limit",
      history_limit: 5,
      theme: "dark",
      log_level: "info",
      stt_provider: "local",
      long_form_chunking: true,
      threads: 0,
      paste_delay_ms: 40,
      paste_delay_after_ms: 120,
    },
    models: [],
    model_state: {
      status: "ready",
      filename: "fluid-speech-pro-Q8_0.gguf",
      arch: "parakeet",
      device_label: "CPU",
      is_gpu: false,
      supports_translate: false,
      supported_languages: ["en"],
      error: null,
    },
    compute_devices: [],
    input_devices: [],
    output_devices: [],
    dictation_stage: "idle",
    vad_backend: "silero",
    max_threads: 8,
    history,
    playing_history_id: null,
    retranscribing_id: null,
    download: {
      active: false,
      model_name: "",
      received_bytes: 0,
      total_bytes: 0,
      bytes_per_sec: 0,
      stage: "",
      error: null,
    },
    recommended_model_present: true,
    handy_model_path: null,
    api_keys: {},
    cleanup_model: {
      filename: "scribekey-fast-350m-q4_k_m.gguf",
      display_name: "ScribeKey Fast (350M)",
      publisher: "ScribeKey",
      license: "Apache-2.0",
      url: "https://example.com/model.gguf",
      size_bytes: 256_000_000,
      sha256: "",
      installed: false,
      path: null,
    },
    cleanup_binary_available: true,
    cleanup_download: {
      active: false,
      model_name: "",
      received_bytes: 0,
      total_bytes: 0,
      bytes_per_sec: 0,
      stage: "",
      error: null,
    },
    provider_models: {},
    provider_models_loading: {},
    provider_models_error: {},
    cleanup_test_result: null,
    cleanup_testing_provider: null,
    notice: null,
    paths: {
      app_data_dir: "C:/Hush",
      models_dir: "C:/Hush/models",
      logs_dir: "C:/Hush/logs",
      recordings_dir: "C:/Hush/recordings",
    },
  };
}

describe("HistoryPage", () => {
  beforeEach(() => {
    container = document.createElement("div");
    document.body.appendChild(container);
    root = createRoot(container);
  });

  afterEach(() => {
    act(() => root.unmount());
    container.remove();
  });

  it("always shows the Show raw button for all transcriptions and toggles raw vs cleaned text", () => {
    const entries: HistoryEntry[] = [
      {
        id: "cleaned",
        created_at: "2026-12-15T10:00:00Z",
        duration_ms: 2100,
        model_name: "fluid-speech-pro-Q8_0.gguf",
        language: "en",
        text: "Meet on Wednesday at 5.",
        raw_text: "um meet on tuesday scratch that wednesday at five",
        audio_file: null,
        audio_exists: false,
        starred: false,
      },
      {
        id: "identical",
        created_at: "2026-12-15T10:05:00Z",
        duration_ms: 1200,
        model_name: "fluid-speech-pro-Q8_0.gguf",
        language: "en",
        text: "Hello world.",
        raw_text: "Hello world.",
        audio_file: null,
        audio_exists: false,
        starred: false,
      },
      {
        id: "legacy",
        created_at: "2026-12-15T10:10:00Z",
        duration_ms: 900,
        model_name: "fluid-speech-pro-Q8_0.gguf",
        language: "en",
        text: "Legacy transcript.",
        raw_text: null,
        audio_file: null,
        audio_exists: false,
        starred: false,
      },
    ];

    act(() => root.render(<HistoryPage snapshot={makeSnapshot(entries)} />));

    const rawButtons = Array.from(container.querySelectorAll("button")).filter(
      (btn) => btn.textContent?.trim() === "Show raw",
    );
    expect(rawButtons).toHaveLength(3);

    expect(container.textContent).toContain("Meet on Wednesday at 5.");
    act(() => rawButtons[0].click());
    expect(container.textContent).toContain(
      "um meet on tuesday scratch that wednesday at five",
    );
    expect(rawButtons[0].textContent?.trim()).toBe("Show cleaned");
  });
});
