import {
  CheckCircle2,
  Cloud,
  Cpu,
  Download,
  ExternalLink,
  FolderOpen,
  HardDriveDownload,
  KeyRound,
  RefreshCw,
  Sparkles,
} from "lucide-react";
import type React from "react";
import { useState } from "react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Progress } from "@/components/ui/progress";
import { ScrollArea } from "@/components/ui/scroll-area";
import {
  Select,
  SelectItem,
  SelectPopup,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { TitleBar } from "@/components/HushBrand";
import { ModelStatsCard } from "@/components/ModelStatsCard";
import { SettingRow, SettingsSection } from "@/components/SettingRow";
import { ShortcutRecorder } from "@/components/ShortcutRecorder";
import { postIpc } from "@/lib/ipc";
import { formatBytes } from "@/lib/languages";
import type {
  HushSettings,
  HushSnapshot,
  ShortcutActivation,
} from "@/lib/types";
import { cn } from "@/lib/utils";

interface OnboardingViewProps {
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

export function OnboardingView({
  snapshot,
  capturePreview,
  capturedShortcut,
  onPatchSettings,
}: OnboardingViewProps): React.ReactElement {
  const [step, setStep] = useState<1 | 2>(1);
  const [groqKeyDraft, setGroqKeyDraft] = useState("");
  const { settings, models, compute_devices, download, cleanup_model, cleanup_download, api_keys } = snapshot;
  const platform = snapshot.platform ?? "windows";
  const osName = platform === "macos" ? "macOS" : platform === "linux" ? "Linux" : "Windows";
  const gpuBackend = platform === "macos" ? "Metal" : "Vulkan";
  const trayLabel = platform === "macos" ? "Menu Bar" : "System Tray";

  const hasModels = models.length > 0;
  const hasGroqKey = Boolean(api_keys?.groq?.has_key);
  const isGroqMode = settings.stt_provider === "groq";
  const activeModel =
    models.find((m) => m.filename === settings.selected_model) ?? models[0];

  const cleanupDlPct =
    cleanup_download.total_bytes > 0
      ? Math.min(
          100,
          Math.round(
            (cleanup_download.received_bytes / cleanup_download.total_bytes) *
              100,
          ),
        )
      : 0;

  const saveGroqKey = () => {
    const trimmed = groqKeyDraft.trim();
    if (!trimmed) return;
    postIpc("setProviderApiKey", { provider: "groq", apiKey: trimmed });
    setGroqKeyDraft("");
  };

  const transferPct =
    download.total_bytes > 0
      ? Math.min(
          100,
          Math.round((download.received_bytes / download.total_bytes) * 100),
        )
      : 0;

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden bg-background text-foreground">
      <TitleBar
        title="Hush Setup"
        rightSlot={
          <span className="mr-1 font-mono text-[11px] text-muted-foreground">
            v{snapshot.version}
          </span>
        }
      />

      <div className="flex items-center gap-3 border-b border-border bg-sidebar/60 px-6 py-2.5">
        <div
          className={cn(
            "flex items-center gap-2 text-xs font-medium",
            step === 1 ? "text-foreground" : "text-muted-foreground",
          )}
        >
          <span
            className={cn(
              "inline-flex size-5 items-center justify-center rounded-full text-[11px] font-semibold",
              step === 1
                ? "bg-primary text-primary-foreground"
                : "bg-emerald-500/20 text-emerald-400",
            )}
          >
            {step > 1 ? "✓" : "1"}
          </span>
          <span>Voice Model</span>
        </div>

        <div className="h-px w-8 bg-border" />

        <div
          className={cn(
            "flex items-center gap-2 text-xs font-medium",
            step === 2 ? "text-foreground" : "text-muted-foreground",
          )}
        >
          <span
            className={cn(
              "inline-flex size-5 items-center justify-center rounded-full text-[11px] font-semibold",
              step === 2
                ? "bg-primary text-primary-foreground"
                : "bg-muted text-muted-foreground",
            )}
          >
            2
          </span>
          <span>Quick Setup</span>
        </div>
      </div>

      <ScrollArea className="flex-1 min-h-0">
        <div className="mx-auto w-full max-w-2xl px-6 py-6 space-y-5">
          {step === 1 ? (
            <>
              <div className="space-y-1.5">
                <div className="flex items-center gap-2">
                  <h1 className="text-lg font-semibold tracking-tight text-foreground">
                    Choose how Hush runs — both options are free
                  </h1>
                </div>
                <p className="text-xs leading-relaxed text-muted-foreground">
                  Run 100% locally on your device (recommended for privacy and best accuracy), or use a free Groq API key with zero model download.
                </p>
              </div>

              <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                <button
                  type="button"
                  onClick={() => onPatchSettings({ stt_provider: "local" })}
                  className={cn(
                    "flex flex-col items-start gap-1.5 rounded-xl border p-3.5 text-left transition-colors",
                    !isGroqMode
                      ? "border-primary bg-primary/10"
                      : "border-border bg-card hover:bg-accent/50",
                  )}
                >
                  <div className="flex w-full items-center justify-between gap-2">
                    <span className="inline-flex items-center gap-1.5 text-sm font-medium text-foreground">
                      <Cpu className="size-4" />
                      Local Mode
                    </span>
                    <Badge variant="info" size="sm">
                      <Sparkles className="size-3" />
                      Recommended
                    </Badge>
                  </div>
                  <p className="text-xs text-muted-foreground">
                    Free &amp; 100% private. Fluid Speech Pro runs offline on your GPU/CPU with optional ScribeKey Fast local cleanup.
                  </p>
                </button>

                <button
                  type="button"
                  onClick={() =>
                    onPatchSettings({
                      stt_provider: "groq",
                      cleanup: { ...settings.cleanup, mode: "cloud" },
                    })
                  }
                  className={cn(
                    "flex flex-col items-start gap-1.5 rounded-xl border p-3.5 text-left transition-colors",
                    isGroqMode
                      ? "border-primary bg-primary/10"
                      : "border-border bg-card hover:bg-accent/50",
                  )}
                >
                  <div className="flex w-full items-center justify-between gap-2">
                    <span className="inline-flex items-center gap-1.5 text-sm font-medium text-foreground">
                      <Cloud className="size-4" />
                      Groq API Key
                    </span>
                    <Badge variant="outline" size="sm">
                      Free · No Card
                    </Badge>
                  </div>
                  <p className="text-xs text-muted-foreground">
                    Zero model download. Uses Groq&apos;s free tier (~8 hrs/day Whisper STT + free Llama 3.3 70B cleanup).
                  </p>
                </button>
              </div>

              {isGroqMode ? (
                <div className="rounded-xl border border-border bg-card p-4 space-y-3.5">
                  <div className="flex items-start justify-between gap-3">
                    <div className="space-y-0.5">
                      <div className="font-medium text-sm text-foreground">
                        Groq Free API Key
                      </div>
                      <div className="text-xs text-muted-foreground">
                        One free key from console.groq.com/keys powers both Whisper transcription and Llama 3.3 70B cleanup.
                      </div>
                    </div>
                    <Button
                      variant="outline"
                      size="sm"
                      onClick={() =>
                        postIpc("openExternalUrl", {
                          url: "https://console.groq.com/keys",
                        })
                      }
                    >
                      Get Free Key
                      <ExternalLink className="size-3.5" />
                    </Button>
                  </div>

                  <div className="flex items-center gap-2">
                    <Input
                      type="password"
                      value={groqKeyDraft}
                      onChange={(e) => setGroqKeyDraft(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") {
                          e.preventDefault();
                          saveGroqKey();
                        }
                      }}
                      placeholder={api_keys?.groq?.masked ?? "gsk_…"}
                      className="font-mono text-xs"
                    />
                    <Button
                      size="sm"
                      disabled={!groqKeyDraft.trim()}
                      onClick={saveGroqKey}
                    >
                      <KeyRound className="size-3.5" />
                      Save Key
                    </Button>
                  </div>

                  {hasGroqKey && (
                    <Alert variant="success">
                      <CheckCircle2 className="size-4" />
                      <AlertTitle>Groq API key saved securely</AlertTitle>
                      <AlertDescription>
                        Stored in your system credential store ({api_keys.groq.masked}). Ready for Whisper STT and cloud cleanup.
                      </AlertDescription>
                    </Alert>
                  )}
                </div>
              ) : (
                <>
                  <div className="rounded-xl border border-border bg-card p-4 space-y-4">
                <div className="flex items-start justify-between gap-3">
                  <div className="space-y-0.5">
                    <div className="font-medium text-sm text-foreground">
                      Fluid Speech Pro (Q8_0)
                    </div>
                    <div className="text-xs text-muted-foreground">
                      Parakeet TDT 0.6B v3 · GGUF · 25 European languages · CC BY 4.0
                    </div>
                  </div>
                  <Badge variant="outline" size="sm" className="font-mono tabular-nums">
                    {formatBytes(739_508_704)}
                  </Badge>
                </div>

                <ModelStatsCard currentPlatform={platform} compact />

                <div className="space-y-1.5">
                  <label className="text-xs font-medium text-muted-foreground">
                    Models Folder
                  </label>
                  <div className="flex items-center gap-2">
                    <Input
                      value={settings.models_dir}
                      readOnly
                      className="font-mono text-xs"
                    />
                    <Button
                      variant="outline"
                      size="sm"
                      disabled={download.active}
                      onClick={() => postIpc("pickModelsDir")}
                    >
                      <FolderOpen className="size-3.5" />
                      Browse
                    </Button>
                    <Button
                      variant="ghost"
                      size="icon-sm"
                      disabled={download.active}
                      title="Rescan models folder"
                      aria-label="Rescan models folder"
                      onClick={() => postIpc("rescanModels")}
                    >
                      <RefreshCw className="size-3.5" />
                    </Button>
                  </div>
                </div>

                {download.active && (
                  <div className="space-y-2 rounded-lg border border-border bg-background/60 p-3">
                    <div className="flex items-center justify-between gap-2 text-xs tabular-nums">
                      <span className="font-medium text-foreground">
                        {download.stage} — {formatBytes(download.received_bytes)}
                        {download.total_bytes > 0
                          ? ` / ${formatBytes(download.total_bytes)}`
                          : ""}
                      </span>
                      <span className="text-muted-foreground">
                        {download.bytes_per_sec > 0
                          ? `${formatBytes(download.bytes_per_sec)}/s · ${transferPct}%`
                          : `${transferPct}%`}
                      </span>
                    </div>
                    <Progress value={transferPct} />
                    <div className="flex justify-end">
                      <Button
                        variant="outline"
                        size="xs"
                        onClick={() => postIpc("cancelModelDownload")}
                      >
                        Cancel
                      </Button>
                    </div>
                  </div>
                )}

                {hasModels && !download.active && activeModel && (
                  <Alert variant="success">
                    <CheckCircle2 className="size-4" />
                    <AlertTitle>Model ready in your folder</AlertTitle>
                    <AlertDescription>
                      {activeModel.display_name} ({formatBytes(activeModel.size_bytes)})
                      {models.length > 1
                        ? ` · +${models.length - 1} more available`
                        : ""}
                    </AlertDescription>
                  </Alert>
                )}

                {download.error && !download.active && (
                  <Alert variant="error">
                    <AlertTitle>Transfer failed</AlertTitle>
                    <AlertDescription>{download.error}</AlertDescription>
                  </Alert>
                )}
              </div>

              <div className="rounded-xl border border-border bg-card p-4 space-y-3">
                <div className="flex items-start justify-between gap-3">
                  <div className="space-y-0.5">
                    <div className="flex items-center gap-2">
                      <span className="font-medium text-sm text-foreground">
                        Optional: {cleanup_model.display_name} Cleanup
                      </span>
                      <Badge variant="outline" size="sm">
                        {formatBytes(cleanup_model.size_bytes)}
                      </Badge>
                    </div>
                    <div className="text-xs text-muted-foreground">
                      by {cleanup_model.publisher} · Removes fillers, resolves self-corrections &amp; fixes punctuation offline on CPU (~155 ms).
                    </div>
                  </div>
                  {cleanup_model.installed ? (
                    <Badge variant="success" size="sm">
                      Installed
                    </Badge>
                  ) : (
                    <Button
                      variant="outline"
                      size="sm"
                      disabled={cleanup_download.active}
                      onClick={() => {
                        onPatchSettings({
                          cleanup: { ...settings.cleanup, mode: "local" },
                        });
                        postIpc("downloadCleanupModel");
                      }}
                    >
                      <Download className="size-3.5" />
                      Add Local Cleanup
                    </Button>
                  )}
                </div>
                {cleanup_download.active && (
                  <div className="space-y-1.5">
                    <div className="flex items-center justify-between text-xs text-muted-foreground tabular-nums">
                      <span>{cleanup_download.stage}</span>
                      <span>{cleanupDlPct}%</span>
                    </div>
                    <Progress value={cleanupDlPct} />
                  </div>
                )}
              </div>
                </>
              )}
            </>
          ) : (
            <>
              <div className="space-y-1.5">
                <h1 className="text-lg font-semibold tracking-tight text-foreground">
                  Quick preferences
                </h1>
                <p className="text-xs leading-relaxed text-muted-foreground">
                  Confirm your hotkey, GPU acceleration, and {osName} login
                  behavior. Everything remains editable in Settings later.
                </p>
              </div>

              <SettingsSection title="Shortcut & Hardware">
                <SettingRow
                  title="Global Dictation Shortcut"
                  description="Trigger voice capture from any application."
                >
                  <ShortcutRecorder
                    target="transcribe"
                    value={settings.transcribe_shortcut}
                    defaultValue="alt+space"
                    platform={platform}
                    nativeCaptureActive={snapshot.hotkey_hook_active ?? false}
                    capturePreview={capturePreview}
                    capturedShortcut={capturedShortcut}
                    onReset={() =>
                      onPatchSettings({ transcribe_shortcut: "alt+space" })
                    }
                  />
                </SettingRow>

                <SettingRow
                  title="Activation Mode"
                  description="Toggle taps once to start/stop; Auto lets you tap or hold."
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
                  title="Compute Device"
                  description={`Auto prefers your GPU via ${gpuBackend} and falls back to CPU.`}
                >
                  <Select
                    value={settings.compute_device}
                    onValueChange={(value) => {
                      if (value) {
                        onPatchSettings({ compute_device: value });
                      }
                    }}
                  >
                    <SelectTrigger className="w-60">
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
              </SettingsSection>

              <SettingsSection title={`Startup & ${trayLabel}`}>
                <SettingRow
                  title={`Start Hidden at ${osName} Login`}
                  description={`Launch Hush quietly to the ${trayLabel.toLowerCase()} whenever you sign in.`}
                >
                  <Switch
                    checked={settings.autostart_enabled && settings.start_hidden}
                    onCheckedChange={(checked) =>
                      onPatchSettings({
                        autostart_enabled: checked,
                        start_hidden: checked,
                      })
                    }
                  />
                </SettingRow>

                <SettingRow
                  title={`Show ${trayLabel} Icon`}
                  description="Keep quick status and model switching available at all times."
                >
                  <Switch
                    checked={settings.show_tray_icon}
                    onCheckedChange={(checked) =>
                      onPatchSettings({ show_tray_icon: checked })
                    }
                  />
                </SettingRow>
              </SettingsSection>
            </>
          )}
        </div>
      </ScrollArea>

      <footer className="flex items-center justify-between border-t border-border bg-sidebar/50 px-6 py-3.5">
        {step === 1 ? (
          <>
            <div className="flex items-center gap-2">
              <Button
                variant="ghost"
                disabled={download.active}
                onClick={() => setStep(2)}
              >
                Skip for now
              </Button>
              {snapshot.handy_model_path &&
                !snapshot.recommended_model_present &&
                !download.active && (
                  <Button
                    variant="outline"
                    size="sm"
                    onClick={() => postIpc("importHandyModel")}
                  >
                    <HardDriveDownload className="size-3.5" />
                    Copy from Handy
                  </Button>
                )}
            </div>

            {(isGroqMode ? hasGroqKey : hasModels) ? (
              <Button disabled={download.active} onClick={() => setStep(2)}>
                Continue
              </Button>
            ) : isGroqMode ? (
              <Button disabled={!groqKeyDraft.trim()} onClick={saveGroqKey}>
                <KeyRound className="size-3.5" />
                Save API Key
              </Button>
            ) : (
              <Button
                disabled={download.active}
                onClick={() => postIpc("downloadRecommendedModel")}
              >
                <Download className="size-3.5" />
                Download Q8 Model
              </Button>
            )}
          </>
        ) : (
          <>
            <Button variant="outline" onClick={() => setStep(1)}>
              Back
            </Button>
            <Button onClick={() => postIpc("completeOnboarding")}>
              Start Using Hush
            </Button>
          </>
        )}
      </footer>
    </div>
  );
}
