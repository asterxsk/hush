import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { FileTranscriptionState, HushSnapshot } from "@/lib/types";
import {
  formatSegmentsAsSrt,
  formatSegmentsAsVtt,
  formatSegmentTime,
  formatTimestampedPlainText,
  TranscribePage,
} from "./TranscribePage";

let container: HTMLDivElement;
let root: Root;

function makeSnapshot(fileState?: Partial<FileTranscriptionState>): HushSnapshot {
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
      vad_enabled: true,
      long_form_chunking: true,
      filler_word_removal_enabled: true,
      custom_words: [],
      word_correction_threshold: 0.18,
      threads: 0,
      history_limit: 5,
      recording_retention_period: "preserve_limit",
      hold_threshold_ms: 300,
      extra_recording_buffer_ms: 0,
      paste_delay_ms: 60,
      paste_delay_after_ms: 200,
      theme: "dark",
      log_level: "info",
      stt_provider: "local",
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
    },
    models: [
      {
        filename: "fluid-speech-pro-Q8_0.gguf",
        path: "models/fluid-speech-pro-Q8_0.gguf",
        display_name: "Fluid Speech Pro (Q8_0)",
        arch: "parakeet",
        variant: "tdt",
        format: "GGUF",
        size_bytes: 739_508_704,
      },
    ],
    model_state: {
      status: "ready",
      filename: "fluid-speech-pro-Q8_0.gguf",
      arch: "parakeet",
      device_label: "CPU",
      is_gpu: false,
      supports_translate: false,
      supports_timestamps: true,
      max_timestamp_kind: "word",
      supported_languages: ["en"],
      error: null,
    },
    compute_devices: [],
    input_devices: [],
    output_devices: [],
    dictation_stage: "idle",
    vad_backend: "silero",
    max_threads: 8,
    history: [],
    playing_history_id: null,
    retranscribing_id: null,
    file_transcription: {
      status: "idle",
      file_name: null,
      file_path: null,
      duration_ms: null,
      model_name: null,
      language: null,
      supports_timestamps: false,
      segments: [],
      text: "",
      error: null,
      ...fileState,
    },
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
      filename: "scribekey-cleanup-fast-350m-v1.1-Q8_0.gguf",
      display_name: "ScribeKey Fast (350M)",
      publisher: "ScribeKey",
      license: "LFM Open License v1.0",
      url: "",
      size_bytes: 379_219_904,
      sha256: "",
      installed: true,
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
      app_data_dir: "",
      models_dir: "",
      logs_dir: "",
      recordings_dir: "",
    },
  };
}

beforeEach(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  window.ipc = { postMessage: vi.fn() };
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
  delete window.ipc;
});

describe("TranscribePage", () => {
  it("supports audio and video files without transcript cleanup toggle and offers caption export menu", () => {
    const snap = makeSnapshot({
      status: "done",
      file_name: "demo.mp4",
      duration_ms: 12_500,
      model_name: "fluid-speech-pro-Q8_0.gguf",
      language: "en",
      supports_timestamps: true,
      segments: [
        { start_ms: 0, end_ms: 4200, text: "Hello everyone." },
        { start_ms: 4500, end_ms: 12_500, text: "Let's review the release." },
      ],
      text: "Hello everyone. Let's review the release.",
    });

    act(() => root.render(<TranscribePage snapshot={snap} />));

    expect(container.textContent).toContain("MP4");
    expect(container.textContent).toContain("MOV");
    expect(container.textContent).toContain("demo.mp4");
    expect(container.textContent).not.toContain("Apply Transcript Cleanup");

    const exportBtn = Array.from(container.querySelectorAll("button")).find(
      (b) => b.textContent?.includes("Export"),
    );
    expect(exportBtn).toBeDefined();
    act(() => exportBtn!.click());

    expect(container.textContent).toContain("Captions (.srt)");
    expect(container.textContent).toContain("Captions (.vtt)");
    expect(container.textContent).toContain("Timestamped Text (.txt)");
    expect(container.textContent).toContain("Plain Text (.txt)");
  });

  it("offers only plain text export when model does not support timestamps", () => {
    const snap = makeSnapshot({
      status: "done",
      file_name: "clip.wav",
      duration_ms: 4000,
      model_name: "plain-model.gguf",
      supports_timestamps: false,
      segments: [],
      text: "This is nominal transcript output.",
    });
    snap.model_state.supports_timestamps = false;

    act(() => root.render(<TranscribePage snapshot={snap} />));

    expect(container.textContent).toContain("Nominal");
    const exportBtn = Array.from(container.querySelectorAll("button")).find(
      (b) => b.textContent?.includes("Export"),
    );
    expect(exportBtn).toBeDefined();
    act(() => exportBtn!.click());

    expect(container.textContent).toContain("Plain Text (.txt)");
    expect(container.textContent).not.toContain("Captions (.srt)");
  });

  it("formats segment times, plain timestamped text, SRT, and WebVTT cleanly", () => {
    expect(formatSegmentTime(65_000)).toBe("01:05");
    expect(formatSegmentTime(3_661_000)).toBe("01:01:01");

    const segs = [
      { start_ms: 500, end_ms: 2250, text: "First line." },
      { start_ms: 3000, end_ms: 6000, text: "Second line." },
    ];
    expect(formatTimestampedPlainText(segs)).toBe(
      "[00:00 - 00:02] First line.\n[00:03 - 00:06] Second line.",
    );
    expect(formatSegmentsAsSrt(segs)).toBe(
      "1\n00:00:00,500 --> 00:00:02,250\nFirst line.\n\n2\n00:00:03,000 --> 00:00:06,000\nSecond line.",
    );
    expect(formatSegmentsAsVtt(segs)).toBe(
      "WEBVTT\n\n00:00:00.500 --> 00:00:02.250\nFirst line.\n\n00:00:03.000 --> 00:00:06.000\nSecond line.",
    );
  });
});
