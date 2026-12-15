import {
  Download,
  ExternalLink,
  FolderOpen,
  KeyRound,
  Play,
  RefreshCw,
  Volume2,
  X,
} from "lucide-react";
import type React from "react";
import { useEffect, useState } from "react";
import { Alert, AlertAction, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Progress } from "@/components/ui/progress";
import {
  Select,
  SelectItem,
  SelectPopup,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Slider } from "@/components/ui/slider";
import { Switch } from "@/components/ui/switch";
import { ModelStatsCard } from "@/components/ModelStatsCard";
import { SettingRow, SettingsSection } from "@/components/SettingRow";
import { ShortcutRecorder } from "@/components/ShortcutRecorder";
import { postIpc } from "@/lib/ipc";
import {
  formatBytes,
  languageLabel,
  LANGUAGES,
} from "@/lib/languages";
import type {
  HushSettings,
  HushSnapshot,
  ShortcutActivation,
  SoundTheme,
  SttProvider,
} from "@/lib/types";

interface GeneralPageProps {
  snapshot: HushSnapshot;
  capturePreview: {
    target: "transcribe" | "cancel";
    shortcut: string;
  } | null;
  capturedShortcut: {
    target: "transcribe" | "cancel";
    shortcut: string | null;
    nonce: number;
  } | null;
  onPatchSettings: (patch: Partial<HushSettings>) => void;
}

export function GeneralPage({
  snapshot,
  capturePreview,
  capturedShortcut,
  onPatchSettings,
}: GeneralPageProps): React.ReactElement {
  const { settings, models, model_state, compute_devices, input_devices, output_devices, download } =
    snapshot;
  const platform = snapshot.platform ?? "windows";
  const osName = platform === "macos" ? "macOS" : platform === "linux" ? "Linux" : "Windows";
  const fileManager = platform === "macos" ? "Finder" : platform === "linux" ? "File Manager" : "Explorer";
  const gpuBackend = platform === "macos" ? "Metal" : "Vulkan";

  const selectedInput = input_devices.find(
    (d) => d.name === settings.selected_microphone,
  ) ?? input_devices.find((d) => d.is_default);
  const channelCount = Math.max(1, selectedInput?.channels ?? 1);

  const availableLanguageOptions =
    model_state.supported_languages.length > 0
      ? LANGUAGES.filter((l) =>
          model_state.supported_languages.some(
            (m) => m.toLowerCase() === l.code.toLowerCase(),
          ),
        )
      : LANGUAGES;

  const toggleSpokenLanguage = (code: string) => {
    const exists = settings.spoken_languages.includes(code);
    const next = exists
      ? settings.spoken_languages.filter((c) => c !== code)
      : [...settings.spoken_languages, code];
    onPatchSettings({ spoken_languages: next.length > 0 ? next : ["en"] });
  };

  const [volumePct, setVolumePct] = useState(() =>
    Math.round(settings.audio_feedback_volume * 100),
  );
  const [sttKeyDraft, setSttKeyDraft] = useState("");
  const sttProvider: SttProvider = settings.stt_provider ?? "local";
  const sttKeyProvider = sttProvider === "groq" ? "groq" : sttProvider === "grok" ? "grok" : null;
  const sttKeyStatus = sttKeyProvider ? snapshot.api_keys?.[sttKeyProvider] : null;

  useEffect(() => {
    setVolumePct(Math.round(settings.audio_feedback_volume * 100));
  }, [settings.audio_feedback_volume]);

  const downloadPercent =
    download.total_bytes > 0
      ? Math.min(100, Math.round((download.received_bytes / download.total_bytes) * 100))
      : 0;

  return (
    <div className="space-y-6 pb-4">

      {sttProvider === "local" && model_state.status === "error" && model_state.error && (
        <Alert variant="error">
          <AlertTitle>Model failed to load</AlertTitle>
          <AlertDescription>{model_state.error}</AlertDescription>
        </Alert>
      )}

      {sttProvider === "local" && models.length === 0 && !download.active && (
        <Alert variant="info">
          <AlertTitle>No speech model found in your models folder</AlertTitle>
          <AlertDescription>
            Download Fluid Speech Pro (Q8_0, {formatBytes(739_508_704)}) from Hugging Face or select a folder containing supported GGUF or Whisper GGML voice models.
          </AlertDescription>
          <AlertAction>
            <Button
              size="sm"
              onClick={() => postIpc("downloadRecommendedModel")}
            >
              <Download className="size-3.5" />
              Download Q8_0
            </Button>
          </AlertAction>
        </Alert>
      )}

      {download.active && (
        <div className="rounded-xl border border-border bg-card p-4 space-y-2.5">
          <div className="flex items-center justify-between gap-3">
            <div className="space-y-0.5">
              <div className="text-sm font-medium text-foreground">
                Downloading {download.model_name}
              </div>
              <div className="text-xs text-muted-foreground tabular-nums">
                {download.stage} — {formatBytes(download.received_bytes)}
                {download.total_bytes > 0
                  ? ` / ${formatBytes(download.total_bytes)} (${downloadPercent}%)`
                  : ""}
                {download.bytes_per_sec > 0
                  ? ` · ${formatBytes(download.bytes_per_sec)}/s`
                  : ""}
              </div>
            </div>
            <Button
              variant="outline"
              size="sm"
              onClick={() => postIpc("cancelModelDownload")}
            >
              Cancel
            </Button>
          </div>
          <Progress value={downloadPercent} />
        </div>
      )}

      {download.error && !download.active && (
        <Alert variant="error">
          <AlertTitle>Download error</AlertTitle>
          <AlertDescription>{download.error}</AlertDescription>
        </Alert>
      )}

      <SettingsSection title="Shortcuts">
        <SettingRow
          title="Transcribe Shortcut"
          description="Global shortcut to start or stop dictation in any application."
        >
          <ShortcutRecorder
            target="transcribe"
            value={settings.transcribe_shortcut}
            defaultValue="alt+space"
            platform={platform}
            nativeCaptureActive={snapshot.hotkey_hook_active ?? false}
            capturePreview={capturePreview}
            capturedShortcut={capturedShortcut}
            onReset={() => onPatchSettings({ transcribe_shortcut: "alt+space" })}
          />
        </SettingRow>

        <SettingRow
          title="Activation Mode"
          description="Toggle presses once to start and again to stop. Auto holds to talk or taps to toggle."
        >
          <Select
            value={settings.shortcut_activation}
            onValueChange={(value) => {
              if (value) {
                onPatchSettings({
                  shortcut_activation: value as ShortcutActivation,
                });
              }
            }}
          >
            <SelectTrigger className="w-44">
              <SelectValue>
                {settings.shortcut_activation === "toggle"
                  ? "Toggle"
                  : settings.shortcut_activation === "push_to_talk"
                    ? "Push to Talk"
                    : "Auto (Tap / Hold)"}
              </SelectValue>
            </SelectTrigger>
            <SelectPopup>
              <SelectItem value="toggle">Toggle</SelectItem>
              <SelectItem value="push_to_talk">Push to Talk</SelectItem>
              <SelectItem value="auto">Auto (Tap / Hold)</SelectItem>
            </SelectPopup>
          </Select>
        </SettingRow>

        <SettingRow
          title="Cancel Shortcut"
          description="Aborts the active recording or transcription without pasting text."
        >
          <ShortcutRecorder
            target="cancel"
            value={settings.cancel_shortcut}
            defaultValue="escape"
            platform={platform}
            nativeCaptureActive={snapshot.hotkey_hook_active ?? false}
            capturePreview={capturePreview}
            capturedShortcut={capturedShortcut}
            onReset={() => onPatchSettings({ cancel_shortcut: "escape" })}
          />
        </SettingRow>
      </SettingsSection>

      <SettingsSection
        title="Model & Compute"
        description="Local transcribe.cpp GGUF/GGML inference (recommended) or optional cloud speech-to-text API."
      >
        <SettingRow
          title="Transcription Engine"
          description="Local stays 100% offline. Groq Whisper offers a free tier (~8 hrs audio/day, no card)."
        >
          <Select
            value={sttProvider}
            onValueChange={(value) => {
              if (value) {
                onPatchSettings({ stt_provider: value as SttProvider });
                setSttKeyDraft("");
              }
            }}
          >
            <SelectTrigger className="w-64">
              <SelectValue>
                {sttProvider === "local"
                  ? "Local Model (Recommended)"
                  : sttProvider === "groq"
                    ? "Groq Whisper (Free Tier)"
                    : "Grok STT (xAI · Paid)"}
              </SelectValue>
            </SelectTrigger>
            <SelectPopup>
              <SelectItem value="local">Local Model (Recommended)</SelectItem>
              <SelectItem value="groq">Groq Whisper (Free Tier)</SelectItem>
              <SelectItem value="grok">Grok STT (xAI · Paid)</SelectItem>
            </SelectPopup>
          </Select>
        </SettingRow>

        {sttKeyProvider && (
          <SettingRow
            title={sttProvider === "groq" ? "Groq API Key" : "xAI API Key"}
            description={
              sttProvider === "groq"
                ? "Shared with Groq Cloud Cleanup. Model: whisper-large-v3-turbo."
                : "Uses xAI Grok STT (grok-voice-transcribe-2.0, paid ~$0.10/hr)."
            }
            stacked
          >
            <div className="flex flex-wrap items-center gap-2">
              <Input
                type="password"
                value={sttKeyDraft}
                onChange={(e) => setSttKeyDraft(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && sttKeyDraft.trim()) {
                    e.preventDefault();
                    postIpc("setProviderApiKey", {
                      provider: sttKeyProvider,
                      apiKey: sttKeyDraft.trim(),
                    });
                    setSttKeyDraft("");
                  }
                }}
                placeholder={
                  sttKeyStatus?.masked ??
                  (sttProvider === "groq" ? "gsk_…" : "xai-…")
                }
                className="max-w-xs font-mono text-xs"
              />
              <Button
                variant="outline"
                size="sm"
                disabled={!sttKeyDraft.trim()}
                onClick={() => {
                  postIpc("setProviderApiKey", {
                    provider: sttKeyProvider,
                    apiKey: sttKeyDraft.trim(),
                  });
                  setSttKeyDraft("");
                }}
              >
                <KeyRound className="size-3.5" />
                Save
              </Button>
              <Button
                variant="ghost"
                size="sm"
                onClick={() =>
                  postIpc("openExternalUrl", {
                    url:
                      sttProvider === "groq"
                        ? "https://console.groq.com/keys"
                        : "https://console.x.ai",
                  })
                }
              >
                Get Key
                <ExternalLink className="size-3.5" />
              </Button>
              {sttKeyStatus?.has_key && (
                <Badge variant="success" size="sm">
                  Saved ({sttKeyStatus.masked})
                </Badge>
              )}
            </div>
          </SettingRow>
        )}

        {sttProvider === "local" && (
          <>
        <SettingRow
          title="Models Folder"
          description={settings.models_dir}
        >
          <div className="flex items-center gap-1.5">
            <Button
              variant="outline"
              size="sm"
              onClick={() => postIpc("pickModelsDir")}
            >
              <FolderOpen className="size-3.5" />
              Browse
            </Button>
            <Button
              variant="ghost"
              size="icon-sm"
              title={`Open models folder in ${fileManager}`}
              aria-label="Open models folder"
              onClick={() => postIpc("openFolder", { target: "models" })}
            >
              <FolderOpen className="size-3.5" />
            </Button>
            <Button
              variant="ghost"
              size="icon-sm"
              title="Rescan models folder"
              aria-label="Rescan models folder"
              onClick={() => postIpc("rescanModels")}
            >
              <RefreshCw className="size-3.5" />
            </Button>
          </div>
        </SettingRow>

        <SettingRow
          title="Active Model"
          description={
            model_state.status === "ready" && model_state.device_label
              ? `Loaded ${model_state.arch ?? "model"} on ${model_state.device_label}`
              : model_state.status === "loading"
                ? "Loading weights into memory…"
                : model_state.status === "unloaded"
                  ? "Unloaded until next dictation to save memory."
                  : "Supported voice models found in your models folder (chat and diffusion models are ignored)."
          }
        >
          <div className="flex items-center gap-2">
            <Select
              value={settings.selected_model ?? "__none__"}
              onValueChange={(value) => {
                if (value && value !== "__none__") {
                  onPatchSettings({ selected_model: value });
                }
              }}
              disabled={models.length === 0}
            >
              <SelectTrigger className="w-64">
                <SelectValue>
                  {settings.selected_model
                    ? models.find((m) => m.filename === settings.selected_model)
                        ?.display_name ?? settings.selected_model
                    : models.length === 0
                      ? "No models found"
                      : "Select model"}
                </SelectValue>
              </SelectTrigger>
              <SelectPopup>
                {models.map((m) => (
                  <SelectItem key={m.filename} value={m.filename}>
                    <div className="flex w-full items-center justify-between gap-3">
                      <span className="truncate">{m.display_name}</span>
                      <span className="shrink-0 font-mono text-[11px] text-muted-foreground">
                        {formatBytes(m.size_bytes)}
                      </span>
                    </div>
                  </SelectItem>
                ))}
              </SelectPopup>
            </Select>

            {!snapshot.recommended_model_present && !download.active && (
              <Button
                variant="outline"
                size="sm"
                onClick={() => postIpc("downloadRecommendedModel")}
                title="Download Fluid Speech Pro Q8_0 (705 MB) from Hugging Face"
              >
                <Download className="size-3.5" />
                Fluid Q8
              </Button>
            )}
          </div>
        </SettingRow>

        <SettingRow
          title="Compute Device"
          description={`Automatically selects your GPU via ${gpuBackend} when available, with CPU fallback.`}
        >
          <Select
            value={settings.compute_device}
            onValueChange={(value) => {
              if (value) {
                onPatchSettings({ compute_device: value });
              }
            }}
          >
            <SelectTrigger className="w-64">
              <SelectValue>
                {compute_devices.find((d) => d.id === settings.compute_device)
                  ?.label ?? "Auto (GPU preferred)"}
              </SelectValue>
            </SelectTrigger>
            <SelectPopup>
              {compute_devices.map((dev) => (
                <SelectItem key={dev.id} value={dev.id}>
                  {dev.label}
                </SelectItem>
              ))}
            </SelectPopup>
          </Select>
        </SettingRow>

        <div className="px-4 py-3">
          <ModelStatsCard currentPlatform={platform} />
        </div>
          </>
        )}
      </SettingsSection>

      <SettingsSection title="Language">
        <SettingRow
          title="Transcription Language"
          description="Leave on Auto-detect for multilingual models like Fluid Speech Pro."
        >
          <Select
            value={settings.selected_language}
            onValueChange={(value) => {
              if (value) {
                onPatchSettings({ selected_language: value });
              }
            }}
          >
            <SelectTrigger className="w-48">
              <SelectValue>{languageLabel(settings.selected_language)}</SelectValue>
            </SelectTrigger>
            <SelectPopup>
              <SelectItem value="auto">Auto-detect</SelectItem>
              {availableLanguageOptions.map((lang) => (
                <SelectItem key={lang.code} value={lang.code}>
                  {lang.label}
                </SelectItem>
              ))}
            </SelectPopup>
          </Select>
        </SettingRow>

        <SettingRow
          title="Preferred Languages"
          description="Hinted spoken languages used when filtering auto-detection candidates."
          stacked
        >
          <div className="flex flex-wrap items-center gap-1.5">
            {settings.spoken_languages.map((code) => (
              <Badge key={code} variant="secondary" className="gap-1 pr-1">
                <span>{languageLabel(code)}</span>
                {settings.spoken_languages.length > 1 && (
                  <button
                    type="button"
                    aria-label={`Remove ${languageLabel(code)}`}
                    onClick={() => toggleSpokenLanguage(code)}
                    className="rounded-xs p-0.5 hover:bg-accent"
                  >
                    <X className="size-3" />
                  </button>
                )}
              </Badge>
            ))}
            <Select
              value="__add__"
              onValueChange={(value) => {
                if (value && value !== "__add__") {
                  if (!settings.spoken_languages.includes(value)) {
                    onPatchSettings({
                      spoken_languages: [...settings.spoken_languages, value],
                    });
                  }
                }
              }}
            >
              <SelectTrigger size="sm" className="w-36">
                <SelectValue>Add language</SelectValue>
              </SelectTrigger>
              <SelectPopup>
                {LANGUAGES.filter(
                  (l) => !settings.spoken_languages.includes(l.code),
                ).map((l) => (
                  <SelectItem key={l.code} value={l.code}>
                    {l.label}
                  </SelectItem>
                ))}
              </SelectPopup>
            </Select>
          </div>
        </SettingRow>

        <SettingRow
          title="Translate to English"
          description={
            model_state.status === "ready" && !model_state.supports_translate
              ? "Not supported by the currently active model."
              : "Translate spoken audio into English during transcription."
          }
          disabled={
            model_state.status === "ready" && !model_state.supports_translate
          }
        >
          <Switch
            checked={settings.translate_to_english}
            disabled={
              model_state.status === "ready" && !model_state.supports_translate
            }
            onCheckedChange={(checked) =>
              onPatchSettings({ translate_to_english: checked })
            }
          />
        </SettingRow>
      </SettingsSection>

      <SettingsSection
        title="Audio"
        action={
          <Button
            variant="ghost"
            size="sm"
            onClick={() => postIpc("refreshAudioDevices")}
          >
            <RefreshCw className="size-3.5" />
            Refresh
          </Button>
        }
      >
        <SettingRow
          title="Microphone"
          description="Select the input device used for voice capture."
        >
          <Select
            value={settings.selected_microphone ?? "__default__"}
            onValueChange={(value) => {
              if (value !== null) {
                onPatchSettings({
                  selected_microphone: value === "__default__" ? null : value,
                  selected_channel: null,
                });
              }
            }}
          >
            <SelectTrigger className="w-60">
              <SelectValue>
                {settings.selected_microphone ?? "System Default"}
              </SelectValue>
            </SelectTrigger>
            <SelectPopup>
              <SelectItem value="__default__">System Default</SelectItem>
              {input_devices.map((dev) => (
                <SelectItem key={dev.name} value={dev.name}>
                  {dev.name}
                  {dev.is_default ? " (Default)" : ""}
                </SelectItem>
              ))}
            </SelectPopup>
          </Select>
        </SettingRow>

        <SettingRow
          title="Input Channel"
          description="Use Auto for standard mics, or pick a channel on multi-input interfaces."
        >
          <Select
            value={
              settings.selected_channel === null
                ? "auto"
                : String(settings.selected_channel)
            }
            onValueChange={(value) => {
              if (value !== null) {
                onPatchSettings({
                  selected_channel: value === "auto" ? null : Number(value),
                });
              }
            }}
          >
            <SelectTrigger className="w-44">
              <SelectValue>
                {settings.selected_channel === null
                  ? "Auto (Mix)"
                  : `Channel ${settings.selected_channel + 1}`}
              </SelectValue>
            </SelectTrigger>
            <SelectPopup>
              <SelectItem value="auto">Auto (Mix)</SelectItem>
              {Array.from({ length: channelCount }, (_, idx) => (
                <SelectItem key={idx} value={String(idx)}>
                  Channel {idx + 1}
                </SelectItem>
              ))}
            </SelectPopup>
          </Select>
        </SettingRow>

        <SettingRow
          title="Mute System Audio While Recording"
          description={`Temporarily mutes default ${osName} playback while recording and restores it on stop.`}
        >
          <Switch
            checked={settings.mute_while_recording}
            onCheckedChange={(checked) =>
              onPatchSettings({ mute_while_recording: checked })
            }
          />
        </SettingRow>

        <SettingRow
          title="Audio Feedback"
          description="Play subtle start and stop cues when recording begins and ends."
        >
          <Switch
            checked={settings.audio_feedback}
            onCheckedChange={(checked) =>
              onPatchSettings({ audio_feedback: checked })
            }
          />
        </SettingRow>

        <SettingRow
          title="Sound Theme"
          description="Tone profile used for start and stop chimes."
          disabled={!settings.audio_feedback}
        >
          <div className="flex items-center gap-1.5">
            <Select
              value={settings.sound_theme}
              disabled={!settings.audio_feedback}
              onValueChange={(value) => {
                if (value) {
                  onPatchSettings({ sound_theme: value as SoundTheme });
                }
              }}
            >
              <SelectTrigger className="w-36">
                <SelectValue>
                  {settings.sound_theme === "marimba"
                    ? "Marimba"
                    : settings.sound_theme === "pop"
                      ? "Pop"
                      : settings.sound_theme === "soft"
                        ? "Soft"
                        : "Tick"}
                </SelectValue>
              </SelectTrigger>
              <SelectPopup>
                <SelectItem value="marimba">Marimba</SelectItem>
                <SelectItem value="pop">Pop</SelectItem>
                <SelectItem value="soft">Soft</SelectItem>
                <SelectItem value="tick">Tick</SelectItem>
              </SelectPopup>
            </Select>
            <Button
              variant="outline"
              size="icon-sm"
              disabled={!settings.audio_feedback}
              title="Preview sound"
              aria-label="Preview feedback sound"
              onClick={() => postIpc("previewSound")}
            >
              <Play className="size-3.5" />
            </Button>
          </div>
        </SettingRow>

        <SettingRow
          title="Feedback Volume"
          description="Playback level for audio cues."
          disabled={!settings.audio_feedback}
        >
          <div className="flex w-64 items-center gap-3">
            <Volume2 className="size-3.5 shrink-0 text-muted-foreground" />
            <Slider
              min={0}
              max={100}
              step={1}
              disabled={!settings.audio_feedback}
              value={volumePct}
              onValueChange={(v) => {
                const raw = Array.isArray(v) ? v[0] : v;
                setVolumePct(Math.max(0, Math.min(100, raw)));
              }}
              onValueCommitted={(v) => {
                const raw = Array.isArray(v) ? v[0] : v;
                onPatchSettings({
                  audio_feedback_volume: Math.max(0, Math.min(1, raw / 100)),
                });
              }}
            />
            <span className="w-9 text-right font-mono text-xs text-muted-foreground tabular-nums">
              {volumePct}%
            </span>
          </div>
        </SettingRow>

        <SettingRow
          title="Output Device"
          description="Playback device used for feedback cues and history audio."
        >
          <Select
            value={settings.selected_output_device ?? "__default__"}
            onValueChange={(value) => {
              if (value !== null) {
                onPatchSettings({
                  selected_output_device:
                    value === "__default__" ? null : value,
                });
              }
            }}
          >
            <SelectTrigger className="w-60">
              <SelectValue>
                {settings.selected_output_device ?? "System Default"}
              </SelectValue>
            </SelectTrigger>
            <SelectPopup>
              <SelectItem value="__default__">System Default</SelectItem>
              {output_devices.map((dev) => (
                <SelectItem key={dev.name} value={dev.name}>
                  {dev.name}
                  {dev.is_default ? " (Default)" : ""}
                </SelectItem>
              ))}
            </SelectPopup>
          </Select>
        </SettingRow>
      </SettingsSection>
    </div>
  );
}
