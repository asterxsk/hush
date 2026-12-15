import {
  AlertTriangle,
  ArrowDown,
  ArrowUp,
  CheckCircle2,
  Cloud,
  Cpu,
  Download,
  ExternalLink,
  FlaskConical,
  GripVertical,
  KeyRound,
  RefreshCw,
  ShieldCheck,
  Sparkles,
  Trash2,
} from "lucide-react";
import type React from "react";
import { useEffect, useState } from "react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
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
import { Switch } from "@/components/ui/switch";
import { SettingRow, SettingsSection } from "@/components/SettingRow";
import { postIpc } from "@/lib/ipc";
import { formatBytes } from "@/lib/languages";
import type {
  CleanupApiFormat,
  CleanupMode,
  CleanupProviderConfig,
  CleanupProviderId,
  CleanupSettings,
  HushSettings,
  HushSnapshot,
} from "@/lib/types";
import { cn } from "@/lib/utils";

interface CleanupPageProps {
  snapshot: HushSnapshot;
  onPatchSettings: (patch: Partial<HushSettings>) => void;
}

const PROVIDER_META: Record<
  CleanupProviderId,
  {
    name: string;
    subtitle: string;
    keyUrl?: string;
    placeholder: string;
  }
> = {
  groq: {
    name: "Groq",
    subtitle: "Free tier · fast cloud cleanup · auto-selects qwen/qwen3.8-27b (or first catalog model)",
    keyUrl: "https://console.groq.com/keys",
    placeholder: "gsk_…",
  },
  custom: {
    name: "Custom Endpoint",
    subtitle: "OpenAI-compatible or Anthropic Messages API endpoint",
    placeholder: "sk-…",
  },
};

export function CleanupPage({
  snapshot,
  onPatchSettings,
}: CleanupPageProps): React.ReactElement {
  const {
    settings,
    api_keys,
    cleanup_model,
    cleanup_binary_available,
    cleanup_download,
    provider_models,
    provider_models_loading,
    provider_models_error,
    cleanup_test_result,
    cleanup_testing_provider,
  } = snapshot;
  const cleanup = settings.cleanup;
  const isCustomPrompt = cleanup.style === "custom";
  const isAiMode = cleanup.mode === "local" || cleanup.mode === "cloud";

  const customProvider = cleanup.providers.find((p) => p.id === "custom");
  const [keyDrafts, setKeyDrafts] = useState<Record<string, string>>({});
  const [customUrlDraft, setCustomUrlDraft] = useState(
    customProvider?.base_url ?? "",
  );
  const [customModelDraft, setCustomModelDraft] = useState(
    customProvider?.model ?? "",
  );
  const [customPromptDraft, setCustomPromptDraft] = useState(
    cleanup.custom_prompt ?? "",
  );
  const [dragIndex, setDragIndex] = useState<number | null>(null);

  useEffect(() => {
    setCustomUrlDraft(customProvider?.base_url ?? "");
  }, [customProvider?.base_url]);

  useEffect(() => {
    setCustomModelDraft(customProvider?.model ?? "");
  }, [customProvider?.model]);

  useEffect(() => {
    setCustomPromptDraft(cleanup.custom_prompt ?? "");
  }, [cleanup.custom_prompt]);

  const patchCleanup = (partial: Partial<CleanupSettings>) => {
    onPatchSettings({
      cleanup: { ...cleanup, ...partial },
    });
  };

  const updateProvider = (
    id: CleanupProviderId,
    partial: Partial<CleanupProviderConfig>,
  ) => {
    const next = cleanup.providers.map((p) =>
      p.id === id ? { ...p, ...partial } : p,
    );
    patchCleanup({ providers: next });
  };

  const reorderProviders = (from: number, to: number) => {
    if (from === to || from < 0 || to < 0) return;
    if (from >= cleanup.providers.length || to >= cleanup.providers.length) return;
    const next = [...cleanup.providers];
    const [moved] = next.splice(from, 1);
    next.splice(to, 0, moved);
    patchCleanup({ providers: next });
  };

  const saveKey = (provider: string) => {
    const draft = (keyDrafts[provider] ?? "").trim();
    if (!draft) return;
    if (provider === "custom") {
      const trimmedUrl = customUrlDraft.trim();
      if (trimmedUrl !== (customProvider?.base_url ?? "")) {
        updateProvider("custom", { base_url: trimmedUrl });
      }
    }
    postIpc("setProviderApiKey", { provider, apiKey: draft });
    setKeyDrafts((prev) => ({ ...prev, [provider]: "" }));
  };

  const commitCustomUrl = () => {
    const trimmed = customUrlDraft.trim();
    if (trimmed !== (customProvider?.base_url ?? "")) {
      updateProvider("custom", { base_url: trimmed });
    }
  };

  const commitCustomModel = () => {
    const trimmed = customModelDraft.trim();
    if (trimmed !== (customProvider?.model ?? "")) {
      updateProvider("custom", { model: trimmed });
    }
  };

  const commitCustomPrompt = () => {
    const trimmed = customPromptDraft.trim();
    if (trimmed !== (cleanup.custom_prompt ?? "")) {
      patchCleanup({ custom_prompt: trimmed });
    }
  };

  const dlPct =
    cleanup_download.total_bytes > 0
      ? Math.min(
          100,
          Math.round(
            (cleanup_download.received_bytes / cleanup_download.total_bytes) *
              100,
          ),
        )
      : 0;

  return (
    <div className="space-y-6 pb-4">
      <SettingsSection
        title="Transcript Cleanup"
        description="Removes fillers, resolves spoken self-corrections, fixes punctuation, and formats lists."
      >
        <SettingRow
          title="Cleanup Mode"
          description="Local AI runs completely offline on CPU. Cloud API uses your own API key with automatic fallback."
          stacked
        >
          <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
            {(
              [
                {
                  id: "off",
                  label: "Off",
                  sub: "Raw output",
                },
                {
                  id: "rules",
                  label: "Rules Only",
                  sub: "Instant regex",
                },
                {
                  id: "local",
                  label: "Local AI",
                  sub: "Recommended",
                },
                {
                  id: "cloud",
                  label: "Cloud API",
                  sub: "Groq / Custom",
                },
              ] as { id: CleanupMode; label: string; sub: string }[]
            ).map((opt) => {
              const active = cleanup.mode === opt.id;
              return (
                <button
                  key={opt.id}
                  type="button"
                  onClick={() => patchCleanup({ mode: opt.id })}
                  className={cn(
                    "flex flex-col items-start gap-0.5 rounded-lg border px-3 py-2 text-left transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                    active
                      ? "border-primary bg-primary/10 text-foreground"
                      : "border-border bg-background/50 text-muted-foreground hover:bg-accent/50 hover:text-foreground",
                  )}
                >
                  <span className="text-xs font-medium text-foreground">
                    {opt.label}
                  </span>
                  <span className="text-[11px] text-muted-foreground">
                    {opt.sub}
                  </span>
                </button>
              );
            })}
          </div>
        </SettingRow>

        <SettingRow
          title="Custom Prompt"
          description='By default, normal dictation runs quality-of-life cleanup that removes fillers, repeats, and self-corrections ("scratch that"), formats spoken lists, and fixes grammar while preserving your original phrasing and tone. Enable to supply your own instructions instead.'
          disabled={!isAiMode}
        >
          <Switch
            checked={isCustomPrompt}
            disabled={!isAiMode}
            onCheckedChange={(checked) =>
              patchCleanup({ style: checked ? "custom" : "preserve" })
            }
          />
        </SettingRow>

        {isCustomPrompt && (
          <SettingRow
            title="Custom Cleanup Instructions"
            description={
              cleanup.mode === "local"
                ? "Sent to the local cleanup model (ScribeKey Fast) to clean up transcripts. Asterisks and Markdown are automatically rejected."
                : "Sent to your cloud cleanup model to process transcripts. Asterisks and Markdown are automatically rejected."
            }
            disabled={!isAiMode}
            stacked
          >
            <div className="space-y-2">
              <textarea
                value={customPromptDraft}
                disabled={!isAiMode}
                maxLength={2000}
                rows={4}
                onChange={(e) => setCustomPromptDraft(e.target.value)}
                onBlur={commitCustomPrompt}
                placeholder="e.g. Fix grammar and punctuation, keep technical jargon intact, and format steps as a numbered list."
                className="w-full resize-y rounded-lg border border-input bg-background/80 px-3 py-2 text-xs leading-relaxed text-foreground placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-60"
              />
              <div className="flex items-center justify-between gap-2">
                <span className="text-[11px] text-muted-foreground tabular-nums">
                  {customPromptDraft.length} / 2000 characters
                </span>
                <div className="flex items-center gap-1.5">
                  {customPromptDraft.length > 0 && (
                    <Button
                      variant="ghost"
                      size="xs"
                      disabled={!isAiMode}
                      onClick={() => {
                        setCustomPromptDraft("");
                        patchCleanup({ custom_prompt: "" });
                      }}
                    >
                      Clear
                    </Button>
                  )}
                  <Button
                    variant="outline"
                    size="xs"
                    disabled={
                      !isAiMode ||
                      customPromptDraft.trim() === (cleanup.custom_prompt ?? "")
                    }
                    onClick={commitCustomPrompt}
                  >
                    Save Instructions
                  </Button>
                </div>
              </div>
            </div>
          </SettingRow>
        )}
      </SettingsSection>

      {cleanup.mode === "local" && (
        <SettingsSection
          title="Local AI Cleanup Model"
          description="Runs privately on your CPU using Hush's stripped llama.cpp cleanup worker — zero network calls."
        >
          <div className="p-4 space-y-3.5">
            <div className="flex flex-wrap items-start justify-between gap-3">
              <div className="space-y-1">
                <div className="flex items-center gap-2">
                  <Cpu className="size-4 text-muted-foreground" />
                  <span className="text-sm font-medium text-foreground">
                    {cleanup_model.display_name}
                  </span>
                  <Badge variant="info" size="sm">
                    <Sparkles className="size-3" />
                    Recommended
                  </Badge>
                  {cleanup_model.installed && (
                    <Badge variant="success" size="sm">
                      Installed
                    </Badge>
                  )}
                </div>
                <p className="text-xs text-muted-foreground">
                  by {cleanup_model.publisher} · {formatBytes(cleanup_model.size_bytes)} · English · {cleanup_model.license}
                </p>
                <p className="text-[11px] text-muted-foreground">
                  Purpose-built 350M dictation cleanup model (~155 ms CPU). Non-English speech automatically uses the instant rules pass.
                </p>
              </div>

              <div className="flex items-center gap-2">
                {cleanup_model.installed ? (
                  <>
                    <Button
                      variant="outline"
                      size="sm"
                      disabled={
                        !cleanup_binary_available ||
                        cleanup_testing_provider === "local"
                      }
                      onClick={() =>
                        postIpc("testCleanupProvider", { provider: "local" })
                      }
                    >
                      <FlaskConical className="size-3.5" />
                      {cleanup_testing_provider === "local" ? "Testing…" : "Test"}
                    </Button>
                    <Button
                      variant="ghost"
                      size="icon-sm"
                      title="Delete local cleanup model"
                      aria-label="Delete local cleanup model"
                      onClick={() => postIpc("deleteCleanupModel")}
                    >
                      <Trash2 className="size-3.5 text-muted-foreground hover:text-destructive-foreground" />
                    </Button>
                  </>
                ) : (
                  <Button
                    size="sm"
                    disabled={cleanup_download.active}
                    onClick={() => postIpc("downloadCleanupModel")}
                  >
                    <Download className="size-3.5" />
                    Download ({formatBytes(cleanup_model.size_bytes)})
                  </Button>
                )}
              </div>
            </div>

            {!cleanup_binary_available && (
              <Alert variant="warning">
                <AlertTriangle className="size-4" />
                <AlertTitle>Local cleanup worker binary not found</AlertTitle>
                <AlertDescription>
                  Build or bundle hush-cleanup to run ScribeKey Fast locally. Rules cleanup will be used as fallback.
                </AlertDescription>
              </Alert>
            )}

            {cleanup_download.active && (
              <div className="space-y-2 rounded-lg border border-border bg-background/60 p-3">
                <div className="flex items-center justify-between gap-2 text-xs tabular-nums">
                  <span className="font-medium text-foreground">
                    {cleanup_download.stage} — {formatBytes(cleanup_download.received_bytes)}
                    {cleanup_download.total_bytes > 0
                      ? ` / ${formatBytes(cleanup_download.total_bytes)}`
                      : ""}
                  </span>
                  <span className="text-muted-foreground">
                    {cleanup_download.bytes_per_sec > 0
                      ? `${formatBytes(cleanup_download.bytes_per_sec)}/s · ${dlPct}%`
                      : `${dlPct}%`}
                  </span>
                </div>
                <Progress value={dlPct} />
                <div className="flex justify-end">
                  <Button
                    variant="outline"
                    size="xs"
                    onClick={() => postIpc("cancelCleanupModelDownload")}
                  >
                    Cancel
                  </Button>
                </div>
              </div>
            )}

            {cleanup_download.error && !cleanup_download.active && (
              <Alert variant="error">
                <AlertTitle>Cleanup model download failed</AlertTitle>
                <AlertDescription>{cleanup_download.error}</AlertDescription>
              </Alert>
            )}

            {cleanup_test_result && cleanup_test_result.provider === "local" && (
              <Alert variant={cleanup_test_result.ok ? "success" : "error"}>
                {cleanup_test_result.ok ? (
                  <CheckCircle2 className="size-4" />
                ) : (
                  <AlertTriangle className="size-4" />
                )}
                <AlertTitle>
                  {cleanup_test_result.ok
                    ? `Local test passed (${cleanup_test_result.latency_ms} ms)`
                    : "Local test failed"}
                </AlertTitle>
                <AlertDescription>
                  {cleanup_test_result.ok
                    ? cleanup_test_result.output
                    : cleanup_test_result.error}
                </AlertDescription>
              </Alert>
            )}
          </div>
        </SettingsSection>
      )}

      {cleanup.mode === "cloud" && (
        <>
          <SettingsSection
            title="Cloud Providers & Fallback Chain"
            description="Providers run in order. Save an API key to fetch available models from the provider's catalog automatically."
          >
            <div className="divide-y divide-border">
              {cleanup.providers.map((provider, idx) => {
                const meta = PROVIDER_META[provider.id];
                if (!meta) return null;
                const keyStatus = api_keys[provider.id];
                const fetchedModels = provider_models[provider.id] ?? [];
                const loadingModels = Boolean(provider_models_loading[provider.id]);
                const modelsError = provider_models_error[provider.id];
                const modelOptions = Array.from(
                  new Set([provider.model, ...fetchedModels]),
                ).filter(Boolean);
                const isCustom = provider.id === "custom";
                const apiFormat: CleanupApiFormat =
                  provider.api_format ?? "openai";
                const keyPlaceholder =
                  isCustom && apiFormat === "anthropic"
                    ? "sk-ant-…"
                    : meta.placeholder;
                const urlPlaceholder =
                  apiFormat === "anthropic"
                    ? "https://api.anthropic.com/v1"
                    : "https://api.openai.com/v1";
                const isTesting = cleanup_testing_provider === provider.id;
                const testResult =
                  cleanup_test_result?.provider === provider.id
                    ? cleanup_test_result
                    : null;

                return (
                  <div
                    key={provider.id}
                    draggable
                    onDragStart={() => setDragIndex(idx)}
                    onDragOver={(e) => e.preventDefault()}
                    onDrop={() => {
                      if (dragIndex !== null) {
                        reorderProviders(dragIndex, idx);
                        setDragIndex(null);
                      }
                    }}
                    onDragEnd={() => setDragIndex(null)}
                    className={cn(
                      "p-4 space-y-3 transition-colors",
                      dragIndex === idx && "opacity-60",
                    )}
                  >
                    <div className="flex items-start justify-between gap-3">
                      <div className="flex items-start gap-2.5 min-w-0">
                        <GripVertical className="mt-0.5 size-4 shrink-0 cursor-grab text-muted-foreground" />
                        <div className="space-y-0.5 min-w-0">
                          <div className="flex flex-wrap items-center gap-2">
                            <Cloud className="size-3.5 text-muted-foreground" />
                            <span className="text-sm font-medium text-foreground">
                              {idx + 1}. {meta.name}
                            </span>
                            {keyStatus?.has_key && (
                              <Badge variant="success" size="sm">
                                <ShieldCheck className="size-3" />
                                {keyStatus.storage === "keychain"
                                  ? "Keychain"
                                  : "Saved"}
                              </Badge>
                            )}
                          </div>
                          <p className="text-xs text-muted-foreground">
                            {meta.subtitle}
                          </p>
                        </div>
                      </div>

                      <div className="flex items-center gap-1.5 shrink-0">
                        <Button
                          variant="ghost"
                          size="icon-xs"
                          disabled={idx === 0}
                          title="Move up"
                          aria-label={`Move ${meta.name} up`}
                          onClick={() => reorderProviders(idx, idx - 1)}
                        >
                          <ArrowUp className="size-3.5" />
                        </Button>
                        <Button
                          variant="ghost"
                          size="icon-xs"
                          disabled={idx === cleanup.providers.length - 1}
                          title="Move down"
                          aria-label={`Move ${meta.name} down`}
                          onClick={() => reorderProviders(idx, idx + 1)}
                        >
                          <ArrowDown className="size-3.5" />
                        </Button>
                        <Switch
                          checked={provider.enabled}
                          onCheckedChange={(checked) =>
                            updateProvider(provider.id, { enabled: checked })
                          }
                        />
                      </div>
                    </div>

                    {isCustom && (
                      <div className="grid gap-3 sm:grid-cols-2">
                        <div className="space-y-1.5">
                          <label className="text-xs font-medium text-muted-foreground">
                            API Format
                          </label>
                          <Select
                            value={apiFormat}
                            onValueChange={(value) => {
                              if (value === "openai" || value === "anthropic") {
                                updateProvider("custom", {
                                  api_format: value,
                                  model: "",
                                });
                              }
                            }}
                          >
                            <SelectTrigger className="w-full text-xs">
                              <SelectValue>
                                {apiFormat === "anthropic"
                                  ? "Anthropic Messages API"
                                  : "OpenAI-compatible"}
                              </SelectValue>
                            </SelectTrigger>
                            <SelectPopup>
                              <SelectItem value="openai">
                                OpenAI-compatible
                              </SelectItem>
                              <SelectItem value="anthropic">
                                Anthropic Messages API
                              </SelectItem>
                            </SelectPopup>
                          </Select>
                        </div>

                        <div className="space-y-1.5">
                          <label className="text-xs font-medium text-muted-foreground">
                            Base URL
                          </label>
                          <Input
                            type="url"
                            value={customUrlDraft}
                            onChange={(e) => setCustomUrlDraft(e.target.value)}
                            onBlur={commitCustomUrl}
                            onKeyDown={(e) => {
                              if (e.key === "Enter") {
                                e.preventDefault();
                                commitCustomUrl();
                              }
                            }}
                            placeholder={urlPlaceholder}
                            className="font-mono text-xs"
                          />
                        </div>
                      </div>
                    )}

                    <div className="grid gap-3 sm:grid-cols-2">
                      <div className="space-y-1.5">
                        <div className="flex items-center justify-between gap-2">
                          <label className="text-xs font-medium text-muted-foreground">
                            API Key
                          </label>
                          {meta.keyUrl && (
                            <button
                              type="button"
                              onClick={() =>
                                postIpc("openExternalUrl", {
                                  url: meta.keyUrl!,
                                })
                              }
                              className="inline-flex items-center gap-1 text-[11px] font-medium text-primary hover:underline"
                            >
                              Get free key
                              <ExternalLink className="size-3" />
                            </button>
                          )}
                        </div>
                        <div className="flex items-center gap-1.5">
                          <Input
                            type="password"
                            value={keyDrafts[provider.id] ?? ""}
                            onChange={(e) =>
                              setKeyDrafts((prev) => ({
                                ...prev,
                                [provider.id]: e.target.value,
                              }))
                            }
                            onKeyDown={(e) => {
                              if (e.key === "Enter") {
                                e.preventDefault();
                                saveKey(provider.id);
                              }
                            }}
                            placeholder={keyStatus?.masked ?? keyPlaceholder}
                            className="font-mono text-xs"
                          />
                          <Button
                            variant="outline"
                            size="sm"
                            disabled={!(keyDrafts[provider.id] ?? "").trim()}
                            onClick={() => saveKey(provider.id)}
                          >
                            <KeyRound className="size-3.5" />
                            Save
                          </Button>
                          {keyStatus?.has_key && (
                            <Button
                              variant="ghost"
                              size="icon-sm"
                              title="Remove saved API key"
                              aria-label={`Remove ${meta.name} API key`}
                              onClick={() =>
                                postIpc("deleteProviderApiKey", {
                                  provider: provider.id,
                                })
                              }
                            >
                              <Trash2 className="size-3.5 text-muted-foreground hover:text-destructive-foreground" />
                            </Button>
                          )}
                        </div>
                      </div>

                      <div className="space-y-1.5">
                        <div className="flex items-center justify-between gap-2">
                          <label className="text-xs font-medium text-muted-foreground">
                            Model
                          </label>
                          <button
                            type="button"
                            disabled={!keyStatus?.has_key || loadingModels}
                            onClick={() => {
                              if (isCustom) commitCustomUrl();
                              postIpc("fetchProviderModels", {
                                provider: provider.id,
                              });
                            }}
                            className="inline-flex items-center gap-1 text-[11px] font-medium text-muted-foreground hover:text-foreground disabled:opacity-50"
                          >
                            <RefreshCw
                              className={cn(
                                "size-3",
                                loadingModels && "animate-spin",
                              )}
                            />
                            {loadingModels ? "Fetching…" : "Fetch models"}
                          </button>
                        </div>
                        <div className="flex items-center gap-1.5">
                          {modelOptions.length > 0 ? (
                            <Select
                              value={provider.model || "__none__"}
                              onValueChange={(value) => {
                                if (value && value !== "__none__") {
                                  updateProvider(provider.id, { model: value });
                                }
                              }}
                            >
                              <SelectTrigger className="flex-1 min-w-0 font-mono text-xs">
                                <SelectValue>
                                  {provider.model || "Select a model"}
                                </SelectValue>
                              </SelectTrigger>
                              <SelectPopup>
                                {modelOptions.map((m) => (
                                  <SelectItem key={m} value={m}>
                                    <span className="font-mono text-xs">{m}</span>
                                  </SelectItem>
                                ))}
                              </SelectPopup>
                            </Select>
                          ) : isCustom && keyStatus?.has_key ? (
                            <Input
                              value={customModelDraft}
                              onChange={(e) =>
                                setCustomModelDraft(e.target.value)
                              }
                              onBlur={commitCustomModel}
                              onKeyDown={(e) => {
                                if (e.key === "Enter") {
                                  e.preventDefault();
                                  commitCustomModel();
                                }
                              }}
                              placeholder={
                                loadingModels
                                  ? "Fetching catalog…"
                                  : "Fetch catalog or enter model ID"
                              }
                              className="flex-1 min-w-0 font-mono text-xs"
                            />
                          ) : (
                            <div className="flex h-8 flex-1 min-w-0 items-center rounded-lg border border-border bg-muted/30 px-3 text-xs text-muted-foreground truncate">
                              {!keyStatus?.has_key
                                ? "Save API key to fetch models"
                                : loadingModels
                                  ? "Fetching models…"
                                  : "Click Fetch models"}
                            </div>
                          )}
                          <Button
                            variant="outline"
                            size="sm"
                            disabled={!keyStatus?.has_key || isTesting}
                            onClick={() => {
                              if (isCustom) {
                                commitCustomUrl();
                                commitCustomModel();
                              }
                              postIpc("testCleanupProvider", {
                                provider: provider.id,
                              });
                            }}
                          >
                            <FlaskConical className="size-3.5" />
                            {isTesting ? "Testing…" : "Test"}
                          </Button>
                        </div>
                        {modelsError && (
                          <p className="text-[11px] text-destructive-foreground">
                            {modelsError}
                          </p>
                        )}
                      </div>
                    </div>

                    {testResult && (
                      <Alert
                        variant={
                          testResult.ok
                            ? "success"
                            : testResult.rate_limited
                              ? "warning"
                              : "error"
                        }
                      >
                        <AlertTitle>
                          {testResult.ok
                            ? `Success (${testResult.latency_ms} ms)`
                            : testResult.rate_limited
                              ? `Rate limited (${testResult.latency_ms} ms)`
                              : `Error (${testResult.latency_ms} ms)`}
                        </AlertTitle>
                        <AlertDescription className="whitespace-pre-wrap">
                          {testResult.ok ? testResult.output : testResult.error}
                        </AlertDescription>
                      </Alert>
                    )}
                  </div>
                );
              })}
            </div>
          </SettingsSection>

          <SettingsSection title="Reliability & Fallback">
            <SettingRow
              title="Fall Back to Local"
              description="If all cloud providers fail or time out, fall back to ScribeKey Fast (if downloaded) or instant rules cleanup."
            >
              <Switch
                checked={cleanup.local_fallback}
                onCheckedChange={(checked) =>
                  patchCleanup({ local_fallback: checked })
                }
              />
            </SettingRow>
          </SettingsSection>
        </>
      )}
    </div>
  );
}
