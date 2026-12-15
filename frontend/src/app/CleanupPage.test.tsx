import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { HushSnapshot } from "@/lib/types";
import { CleanupPage } from "./CleanupPage";

let container: HTMLDivElement;
let root: Root;

function makeSnapshot(mode: "off" | "rules" | "local" | "cloud"): HushSnapshot {
  return {
    version: "0.2.5",
    engine_version: "0.5.2",
    platform: "windows",
    settings: {
      transcribe_shortcut: "alt+space",
      cancel_shortcut: "escape",
      shortcut_activation: "toggle",
      models_dir: "models",
      selected_model: null,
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
        mode,
        local_model: null,
        providers: [
          {
            id: "groq",
            enabled: true,
            model: "",
            api_format: "openai",
            base_url: "",
          },
          {
            id: "custom",
            enabled: false,
            model: "",
            api_format: "openai",
            base_url: "",
          },
        ],
        local_fallback: true,
        timeout_ms: 8000,
        tone: "neutral",
        style: "preserve",
        custom_prompt: "",
      },
    },
    models: [],
    model_state: {
      status: "unset",
      filename: null,
      arch: null,
      device_label: null,
      is_gpu: false,
      supports_translate: false,
      supported_languages: [],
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
    download: {
      active: false,
      model_name: "",
      received_bytes: 0,
      total_bytes: 0,
      bytes_per_sec: 0,
      stage: "",
      error: null,
    },
    recommended_model_present: false,
    handy_model_path: null,
    api_keys: {
      groq: { has_key: false, masked: null, storage: "none" },
      custom: { has_key: false, masked: null, storage: "none" },
    },
    cleanup_model: {
      filename: "scribekey-cleanup-fast-350m-v1.1-Q8_0.gguf",
      display_name: "ScribeKey Fast (350M)",
      publisher: "ScribeKey",
      license: "LFM Open License v1.0",
      url: "https://huggingface.co/scribekey/scribekey-cleanup-fast-GGUF",
      size_bytes: 379_219_904,
      sha256: "2dfd",
      installed: false,
      path: null,
    },
    cleanup_binary_available: true,
    cleanup_download: {
      active: false,
      model_name: "ScribeKey Fast (350M)",
      received_bytes: 0,
      total_bytes: 379_219_904,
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
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
});

describe("CleanupPage", () => {
  it("shows ScribeKey Fast attribution in Local AI mode", () => {
    const onPatch = vi.fn();
    act(() =>
      root.render(
        <CleanupPage snapshot={makeSnapshot("local")} onPatchSettings={onPatch} />,
      ),
    );
    expect(container.textContent).toContain("ScribeKey Fast (350M)");
    expect(container.textContent).toContain("by ScribeKey");
  });

  it("shows only Groq and Custom Endpoint with no hardcoded default model and reorders providers", () => {
    const onPatch = vi.fn();
    act(() =>
      root.render(
        <CleanupPage snapshot={makeSnapshot("cloud")} onPatchSettings={onPatch} />,
      ),
    );
    expect(container.textContent).toContain("Groq");
    expect(container.textContent).toContain("Custom Endpoint");
    expect(container.textContent).not.toContain("Local AI Cleanup Model");
    expect(container.textContent).not.toContain("ScribeKey Fast (350M)");
    expect(container.textContent).not.toContain("Cerebras");
    expect(container.textContent).not.toContain("Google AI Studio");
    expect(container.textContent).not.toContain("llama-3.3-70b-versatile");
    expect(container.textContent).toContain("Save API key to fetch models");

    const moveUp = container.querySelector(
      'button[aria-label="Move Custom Endpoint up"]',
    ) as HTMLButtonElement | null;
    expect(moveUp).not.toBeNull();
    act(() => moveUp!.click());
    expect(onPatch).toHaveBeenCalledTimes(1);
    const patch = onPatch.mock.calls[0][0];
    expect(patch.cleanup.providers.map((p: { id: string }) => p.id)).toEqual([
      "custom",
      "groq",
    ]);
  });

  it("switches cleanup modes via mode buttons", () => {
    const onPatch = vi.fn();
    act(() =>
      root.render(
        <CleanupPage snapshot={makeSnapshot("off")} onPatchSettings={onPatch} />,
      ),
    );
    const localBtn = Array.from(container.querySelectorAll("button")).find(
      (b) => b.textContent?.includes("Local AI"),
    );
    expect(localBtn).toBeDefined();
    act(() => localBtn!.click());
    expect(onPatch).toHaveBeenCalledWith(
      expect.objectContaining({
        cleanup: expect.objectContaining({ mode: "local" }),
      }),
    );
  });

  it("shows Custom Prompt toggle without Prompt Mode or Prompt Enhancement", () => {
    const onPatch = vi.fn();
    act(() =>
      root.render(
        <CleanupPage snapshot={makeSnapshot("local")} onPatchSettings={onPatch} />,
      ),
    );
    expect(container.textContent).not.toContain("Prompt Mode");
    expect(container.textContent).not.toContain("Prompt Enhancement");
    expect(container.textContent).toContain("Custom Prompt");
    const toggle = container.querySelector('[role="switch"]') as HTMLElement | null;
    expect(toggle).not.toBeNull();
    act(() => toggle!.click());
    expect(onPatch).toHaveBeenCalledWith(
      expect.objectContaining({
        cleanup: expect.objectContaining({ style: "custom" }),
      }),
    );
  });

  it("switches to Custom Prompt and saves user instructions for local cleanup", () => {
    const onPatch = vi.fn();
    const snap = makeSnapshot("local");
    snap.settings.cleanup.style = "custom";
    act(() =>
      root.render(
        <CleanupPage snapshot={snap} onPatchSettings={onPatch} />,
      ),
    );
    expect(container.textContent).toContain("Custom Cleanup Instructions");
    const textarea = container.querySelector("textarea") as HTMLTextAreaElement | null;
    expect(textarea).not.toBeNull();
    act(() => {
      const setter = Object.getOwnPropertyDescriptor(
        window.HTMLTextAreaElement.prototype,
        "value",
      )?.set;
      setter?.call(textarea, "Keep technical acronyms uppercase.");
      textarea!.dispatchEvent(new Event("input", { bubbles: true }));
    });
    const saveBtn = Array.from(container.querySelectorAll("button")).find(
      (b) => b.textContent?.includes("Save Instructions"),
    );
    expect(saveBtn).toBeDefined();
    act(() => saveBtn!.click());
    expect(onPatch).toHaveBeenCalledWith(
      expect.objectContaining({
        cleanup: expect.objectContaining({
          custom_prompt: "Keep technical acronyms uppercase.",
        }),
      }),
    );
  });
});
