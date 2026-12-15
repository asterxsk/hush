import { Check, ChevronsUpDown, Cog, Download, FileAudio, History, Info, SlidersHorizontal, Sparkles, X } from "lucide-react";
import type React from "react";
import { useCallback, useEffect, useRef, useState } from "react";
import { Alert, AlertAction, AlertDescription } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { TitleBar } from "@/components/HushBrand";
import { UpdatePromptModal } from "@/components/UpdatePromptModal";
import { postIpc, subscribeHushMessages } from "@/lib/ipc";
import { formatBytes } from "@/lib/languages";
import type {
  HushMessage,
  HushSettings,
  HushSnapshot,
  ShortcutTarget,
  ThemeMode,
} from "@/lib/types";
import { cn } from "@/lib/utils";
import { AboutPage } from "./AboutPage";
import { AdvancedPage } from "./AdvancedPage";
import { CleanupPage } from "./CleanupPage";
import { GeneralPage } from "./GeneralPage";
import { HistoryPage } from "./HistoryPage";
import { OnboardingView } from "./OnboardingView";
import { TranscribePage } from "./TranscribePage";

type NavTab = "general" | "transcribe" | "cleanup" | "history" | "advanced" | "about";

const NAV_ITEMS: { id: NavTab; label: string; icon: React.ComponentType<{ className?: string }> }[] = [
  { id: "general", label: "General", icon: SlidersHorizontal },
  { id: "transcribe", label: "Transcribe", icon: FileAudio },
  { id: "cleanup", label: "Cleanup", icon: Sparkles },
  { id: "history", label: "History", icon: History },
  { id: "advanced", label: "Advanced", icon: Cog },
  { id: "about", label: "About", icon: Info },
];

function applyTheme(theme: ThemeMode): void {
  const root = document.documentElement;
  if (theme === "dark") {
    root.classList.add("dark");
  } else if (theme === "light") {
    root.classList.remove("dark");
  } else {
    const prefersDark = window.matchMedia("(prefers-color-scheme: dark)").matches;
    root.classList.toggle("dark", prefersDark);
  }
}

export function App(): React.ReactElement {
  const [tab, setTab] = useState<NavTab>("general");
  const [snapshot, setSnapshot] = useState<HushSnapshot | null>(null);
  const [dismissedUpdateVersion, setDismissedUpdateVersion] = useState<string | null>(null);
  const [switcherOpen, setSwitcherOpen] = useState(false);
  const switcherRef = useRef<HTMLDivElement | null>(null);
  const captureNonceRef = useRef(0);
  const [capturePreview, setCapturePreview] = useState<{
    target: ShortcutTarget;
    shortcut: string;
  } | null>(null);
  const [capturedShortcut, setCapturedShortcut] = useState<{
    target: ShortcutTarget;
    shortcut: string | null;
    nonce: number;
  } | null>(null);

  useEffect(() => {
    const unsub = subscribeHushMessages<HushMessage>((msg) => {
      if (msg.type === "snapshot") {
        setSnapshot(msg.payload);
      } else if (msg.type === "shortcutCapturePreview") {
        setCapturePreview({
          target: msg.target,
          shortcut: msg.shortcut,
        });
      } else if (msg.type === "shortcutCaptured") {
        setCapturePreview(null);
        captureNonceRef.current += 1;
        setCapturedShortcut({
          target: msg.target,
          shortcut: msg.shortcut,
          nonce: captureNonceRef.current,
        });
      }
    });
    postIpc("snapshot");
    return unsub;
  }, []);

  useEffect(() => {
    const mode = snapshot?.settings.theme ?? "dark";
    applyTheme(mode);
    if (mode !== "system") return;
    const mql = window.matchMedia("(prefers-color-scheme: dark)");
    const listener = () => applyTheme("system");
    mql.addEventListener("change", listener);
    return () => mql.removeEventListener("change", listener);
  }, [snapshot?.settings.theme]);

  useEffect(() => {
    if (!switcherOpen) return;
    const onPointerDown = (e: MouseEvent) => {
      if (
        switcherRef.current &&
        e.target instanceof Node &&
        !switcherRef.current.contains(e.target)
      ) {
        setSwitcherOpen(false);
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setSwitcherOpen(false);
      }
    };
    window.addEventListener("mousedown", onPointerDown);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("mousedown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [switcherOpen]);

  const patchSettings = useCallback((patch: Partial<HushSettings>) => {
    setSnapshot((prev) =>
      prev ? { ...prev, settings: { ...prev.settings, ...patch } } : prev,
    );
    postIpc("updateSettings", { patch });
  }, []);

  const isCloudStt = (snapshot?.settings.stt_provider ?? "local") !== "local";
  const cloudSttKeyReady =
    snapshot?.settings.stt_provider === "groq"
      ? Boolean(snapshot.api_keys?.groq?.has_key)
      : snapshot?.settings.stt_provider === "grok"
        ? Boolean(snapshot.api_keys?.grok?.has_key)
        : false;

  const stageBadge = (() => {
    if (!snapshot) return null;
    switch (snapshot.dictation_stage) {
      case "recording":
        return <Badge variant="error" size="sm">Recording</Badge>;
      case "transcribing":
        return <Badge variant="info" size="sm">Transcribing</Badge>;
      case "pasting":
        return <Badge variant="info" size="sm">Pasting</Badge>;
      default:
        if (isCloudStt) {
          return cloudSttKeyReady ? (
            <Badge variant="success" size="sm">Ready</Badge>
          ) : (
            <Badge variant="warning" size="sm">API Key Needed</Badge>
          );
        }
        return snapshot.model_state.status === "ready" ? (
          <Badge variant="success" size="sm">Ready</Badge>
        ) : snapshot.model_state.status === "loading" ? (
          <Badge variant="info" size="sm">Loading</Badge>
        ) : snapshot.model_state.status === "unloaded" ? (
          <Badge variant="outline" size="sm">Standby</Badge>
        ) : (
          <Badge variant="warning" size="sm">No Model</Badge>
        );
    }
  })();

  const activeDeviceBadge = (() => {
    if (!snapshot) return "Initializing…";
    if (isCloudStt) {
      return cloudSttKeyReady ? "Cloud API" : "Add API key";
    }
    const { model_state } = snapshot;
    if (model_state.status === "ready") {
      return model_state.device_label ?? "Loaded";
    }
    if (model_state.status === "loading") {
      return "Loading weights…";
    }
    if (model_state.status === "unloaded") {
      return "Loads on dictate";
    }
    if (model_state.status === "error") {
      return "Load failed";
    }
    return "No model selected";
  })();

  const latestUpdate = snapshot?.update?.has_update ? snapshot.update.latest : null;
  const updatePromptModal =
    snapshot?.update &&
    latestUpdate &&
    dismissedUpdateVersion !== latestUpdate.version ? (
      <UpdatePromptModal
        update={snapshot.update}
        platform={snapshot.platform}
        onDismiss={() => setDismissedUpdateVersion(latestUpdate.version)}
        onViewReleases={
          snapshot.settings.onboarding_completed
            ? () => {
                setDismissedUpdateVersion(latestUpdate.version);
                setTab("about");
              }
            : undefined
        }
      />
    ) : null;

  if (snapshot && !snapshot.settings.onboarding_completed) {
    return (
      <>
        <OnboardingView
          snapshot={snapshot}
          capturePreview={capturePreview}
          capturedShortcut={capturedShortcut}
          onPatchSettings={patchSettings}
        />
        {updatePromptModal}
      </>
    );
  }

  const activeModelMeta = snapshot?.models.find(
    (m) => m.filename === snapshot.settings.selected_model,
  );
  const canSwitchModel = !isCloudStt && (snapshot?.models.length ?? 0) > 1;

  const titleBarRight = (
    <div className="flex items-center gap-2">
      {snapshot?.update?.has_update && snapshot.update.latest && (
        <button
          type="button"
          onClick={() => setTab("about")}
          className="inline-flex items-center gap-1.5 rounded-full border border-emerald-500/30 bg-emerald-500/12 px-2.5 py-0.5 text-[11px] font-medium text-emerald-500 transition-colors hover:bg-emerald-500/20 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        >
          <Download className="size-3" />
          <span>v{snapshot.update.latest.version}</span>
        </button>
      )}
      {stageBadge}
    </div>
  );

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden bg-background text-foreground">
      <TitleBar title="Hush" rightSlot={titleBarRight} />

      <div className="flex min-h-0 flex-1 overflow-hidden">
        <aside className="flex w-48 shrink-0 flex-col justify-between border-r border-border bg-sidebar p-2.5">
          <nav aria-label="Settings sections" className="space-y-1">
            {NAV_ITEMS.map((item) => {
              const Icon = item.icon;
              const active = tab === item.id;
              return (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => setTab(item.id)}
                  className={cn(
                    "flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left text-sm font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                    active
                      ? "bg-sidebar-accent text-sidebar-accent-foreground"
                      : "text-sidebar-foreground hover:bg-sidebar-accent/60 hover:text-sidebar-accent-foreground",
                  )}
                >
                  <Icon className="size-4 shrink-0" />
                  <span className="truncate">{item.label}</span>
                </button>
              );
            })}
          </nav>

          <div ref={switcherRef} className="relative">
            {switcherOpen && snapshot && canSwitchModel && (
              <div
                role="listbox"
                aria-label="Select speech model"
                className="absolute bottom-full left-0 right-0 z-50 mb-1.5 max-h-60 overflow-y-auto hush-scroll rounded-xl border border-border bg-popover p-1 text-popover-foreground shadow-lg"
              >
                {snapshot.models.map((m) => {
                  const selected = m.filename === snapshot.settings.selected_model;
                  return (
                    <button
                      key={m.filename}
                      type="button"
                      role="option"
                      aria-selected={selected}
                      onClick={() => {
                        patchSettings({ selected_model: m.filename });
                        setSwitcherOpen(false);
                      }}
                      className={cn(
                        "flex w-full items-center justify-between gap-2 rounded-lg px-2 py-1.5 text-left text-xs transition-colors hover:bg-accent hover:text-accent-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring",
                        selected && "bg-accent/70 font-medium text-foreground",
                      )}
                    >
                      <div className="min-w-0 flex-1">
                        <div className="truncate">{m.display_name}</div>
                        <div className="font-mono text-[10px] text-muted-foreground">
                          {formatBytes(m.size_bytes)}
                        </div>
                      </div>
                      {selected && <Check className="size-3.5 shrink-0 text-primary" />}
                    </button>
                  );
                })}
              </div>
            )}

            <button
              type="button"
              disabled={!canSwitchModel}
              aria-haspopup={canSwitchModel ? "listbox" : undefined}
              aria-expanded={canSwitchModel ? switcherOpen : undefined}
              onClick={() => {
                if (canSwitchModel) {
                  setSwitcherOpen((open) => !open);
                }
              }}
              className={cn(
                "w-full rounded-xl border border-sidebar-border bg-background/50 p-2.5 space-y-1 text-left transition-colors",
                canSwitchModel
                  ? "cursor-pointer hover:bg-sidebar-accent/70 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                  : "cursor-default",
              )}
            >
              <div className="flex items-center gap-2">
                <span
                  className={cn(
                    "size-2 shrink-0 rounded-full",
                    isCloudStt
                      ? cloudSttKeyReady
                        ? "bg-emerald-500"
                        : "bg-amber-500"
                      : snapshot?.model_state.status === "ready"
                        ? "bg-emerald-500"
                        : snapshot?.model_state.status === "loading"
                          ? "bg-blue-500 animate-pulse"
                          : snapshot?.model_state.status === "unloaded"
                            ? "bg-neutral-400"
                            : snapshot?.model_state.status === "error"
                              ? "bg-red-500"
                              : "bg-amber-500",
                  )}
                />
                <span className="min-w-0 flex-1 truncate text-xs font-medium text-foreground">
                  {isCloudStt
                    ? snapshot?.settings.stt_provider === "groq"
                      ? "Groq Whisper"
                      : "Grok STT"
                    : activeModelMeta?.display_name ??
                      snapshot?.settings.selected_model ??
                      "No model"}
                </span>
                {canSwitchModel && (
                  <ChevronsUpDown className="size-3.5 shrink-0 text-muted-foreground" />
                )}
              </div>
              <p className="truncate pl-4 text-[11px] text-muted-foreground">
                {activeDeviceBadge}
              </p>
            </button>
          </div>
        </aside>

        <main className="flex min-w-0 flex-1 flex-col overflow-hidden">
          {snapshot?.notice && (
            <div className="px-6 pt-4">
              <Alert
                variant={
                  snapshot.notice.kind === "error"
                    ? "error"
                    : snapshot.notice.kind === "warning"
                      ? "warning"
                      : snapshot.notice.kind === "success"
                        ? "success"
                        : "info"
                }
              >
                <AlertDescription>{snapshot.notice.message}</AlertDescription>
                <AlertAction>
                  <Button
                    variant="ghost"
                    size="icon-xs"
                    aria-label="Dismiss notification"
                    onClick={() => postIpc("dismissNotice")}
                  >
                    <X className="size-3.5" />
                  </Button>
                </AlertAction>
              </Alert>
            </div>
          )}

          <ScrollArea className="flex-1 min-h-0">
            <div className="mx-auto w-full max-w-3xl px-6 py-5">
              {!snapshot ? (
                <div className="py-12 text-center text-sm text-muted-foreground">
                  Starting Hush…
                </div>
              ) : tab === "general" ? (
                <GeneralPage
                  snapshot={snapshot}
                  capturePreview={capturePreview}
                  capturedShortcut={capturedShortcut}
                  onPatchSettings={patchSettings}
                />
              ) : tab === "transcribe" ? (
                <TranscribePage snapshot={snapshot} />
              ) : tab === "cleanup" ? (
                <CleanupPage
                  snapshot={snapshot}
                  onPatchSettings={patchSettings}
                />
              ) : tab === "history" ? (
                <HistoryPage snapshot={snapshot} />
              ) : tab === "advanced" ? (
                <AdvancedPage
                  snapshot={snapshot}
                  onPatchSettings={patchSettings}
                />
              ) : (
                <AboutPage
                  snapshot={snapshot}
                  onPatchSettings={patchSettings}
                />
              )}
            </div>
          </ScrollArea>
        </main>
      </div>
      {updatePromptModal}
    </div>
  );
}
