import { Download, FolderOpen, RefreshCw } from "lucide-react";
import type React from "react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Progress } from "@/components/ui/progress";
import {
  Select,
  SelectItem,
  SelectPopup,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { SettingRow, SettingsSection } from "@/components/SettingRow";
import { postIpc } from "@/lib/ipc";
import { formatBytes } from "@/lib/languages";
import type { DesktopRelease, HushSettings, HushSnapshot, ThemeMode } from "@/lib/types";

function formatShortDate(iso: string | null): string | null {
  if (!iso) return null;
  const parsed = new Date(iso);
  if (Number.isNaN(parsed.getTime())) return iso.slice(0, 10);
  return parsed.toLocaleDateString(undefined, {
    month: "short",
    day: "numeric",
    year: "numeric",
  });
}

function shortNotes(notes: string): string {
  return notes
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line.length > 0 && !line.startsWith("#"))
    .slice(0, 5)
    .join("\n")
    .replace(/[*_`]/g, "");
}

interface AboutPageProps {
  snapshot: HushSnapshot;
  onPatchSettings: (patch: Partial<HushSettings>) => void;
}

export function AboutPage({
  snapshot,
  onPatchSettings,
}: AboutPageProps): React.ReactElement {
  const { settings, paths, compute_devices, update } = snapshot;
  const platform = snapshot.platform ?? "windows";
  const osName = platform === "macos" ? "macOS" : platform === "linux" ? "Linux" : "Windows";
  const checking = update?.phase === "checking";
  const busy = Boolean(checking || update?.downloading);
  const selectedRelease: DesktopRelease | null = (() => {
    if (!update) return null;
    if (update.has_update && update.latest) return update.latest;
    const picked = update.releases.find((r) => r.version === update.selected_version);
    if (picked && picked.version !== update.installed) return picked;
    return null;
  })();

  const updatesSection = (
    <SettingsSection title="Updates">
      <SettingRow
        title={`Hush v${snapshot.version}`}
        description="Checks once when Hush opens. Never runs automatic interval checks in the background."
      >
        <Button
          variant="outline"
          size="sm"
          disabled={busy}
          onClick={() => postIpc("checkForUpdates")}
        >
          <RefreshCw className={`size-3.5 ${checking ? "animate-spin" : ""}`} />
          {checking ? "Checking…" : "Check for updates"}
        </Button>
      </SettingRow>

      {update?.message && (
        <div className="px-4 py-2.5 text-xs text-muted-foreground">
          {update.message}
        </div>
      )}

      {selectedRelease && (
        <div className="space-y-3 px-4 py-3.5">
          <div className="flex items-center justify-between gap-2">
            <div>
              <div className="flex items-center gap-2">
                <span className="text-sm font-medium text-foreground">
                  Version {selectedRelease.version}
                </span>
                {update?.has_update && update.latest?.version === selectedRelease.version && (
                  <Badge variant="success" size="sm">
                    New
                  </Badge>
                )}
              </div>
              <p className="mt-0.5 font-mono text-[11px] text-muted-foreground">
                {[
                  formatShortDate(selectedRelease.published_at),
                  selectedRelease.asset_bytes > 0 ? formatBytes(selectedRelease.asset_bytes) : null,
                  selectedRelease.asset_name || null,
                ]
                  .filter(Boolean)
                  .join(" · ") || "Published on GitHub"}
              </p>
            </div>
          </div>

          {shortNotes(selectedRelease.notes) && (
            <p className="whitespace-pre-line text-xs leading-relaxed text-muted-foreground">
              {shortNotes(selectedRelease.notes)}
            </p>
          )}

          {update?.downloading ? (
            <div className="space-y-2">
              <Progress value={Math.round((update.progress ?? 0) * 100)} />
              <div className="flex items-center justify-between text-xs text-muted-foreground">
                <span className="font-mono">
                  Downloading… {Math.round((update.progress ?? 0) * 100)}%
                  {update.total_bytes > 0
                    ? ` (${formatBytes(update.received_bytes)} / ${formatBytes(update.total_bytes)})`
                    : ""}
                </span>
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() => postIpc("cancelUpdateDownload")}
                >
                  Cancel
                </Button>
              </div>
            </div>
          ) : update?.downloaded_path &&
            update.downloaded_version === selectedRelease.version ? (
            <div className="flex items-center gap-2">
              <Button size="sm" onClick={() => postIpc("installUpdate")}>
                <Download className="size-3.5" />
                Install v{selectedRelease.version}
              </Button>
              <span className="text-xs text-muted-foreground">
                Verified and ready to install on {osName}.
              </span>
            </div>
          ) : (
            <Button
              size="sm"
              disabled={busy || !selectedRelease.asset_url}
              onClick={() =>
                postIpc("downloadUpdate", { version: selectedRelease.version })
              }
            >
              <Download className="size-3.5" />
              {selectedRelease.asset_url
                ? `Download v${selectedRelease.version}`
                : `No ${osName} package in this release`}
            </Button>
          )}
        </div>
      )}

      {update && update.releases.length > 0 && (
        <div className="divide-y divide-border/60 border-t border-border/60">
          {update.releases.slice(0, 8).map((release) => {
            const isInstalled = release.version === update.installed;
            const isSelected = selectedRelease?.version === release.version;
            return (
              <div
                key={release.tag}
                className="flex items-center justify-between gap-3 px-4 py-2.5"
              >
                <div className="min-w-0">
                  <div className="flex items-center gap-2">
                    <span className="font-mono text-xs font-medium text-foreground">
                      v{release.version}
                    </span>
                    {isInstalled && (
                      <Badge variant="success" size="sm">
                        Installed
                      </Badge>
                    )}
                    {!isInstalled && isSelected && (
                      <Badge variant="outline" size="sm">
                        Selected
                      </Badge>
                    )}
                  </div>
                  {release.published_at && (
                    <p className="text-[11px] text-muted-foreground">
                      {formatShortDate(release.published_at)}
                    </p>
                  )}
                </div>
                <Button
                  variant="ghost"
                  size="sm"
                  disabled={busy || !release.asset_url}
                  onClick={() =>
                    postIpc("downloadUpdate", { version: release.version })
                  }
                >
                  <Download className="size-3.5" />
                </Button>
              </div>
            );
          })}
        </div>
      )}
    </SettingsSection>
  );

  return (
    <div className="space-y-6 pb-4">
      {update?.has_update && updatesSection}

      <SettingsSection title="Appearance & Build">
        <SettingRow
          title="Theme"
          description={`Follow ${osName} appearance or pin dark or light mode.`}
        >
          <Select
            value={settings.theme}
            onValueChange={(value) => {
              if (value) {
                onPatchSettings({ theme: value as ThemeMode });
              }
            }}
          >
            <SelectTrigger className="w-36">
              <SelectValue>
                {settings.theme === "dark"
                  ? "Dark"
                  : settings.theme === "light"
                    ? "Light"
                    : "System"}
              </SelectValue>
            </SelectTrigger>
            <SelectPopup>
              <SelectItem value="dark">Dark</SelectItem>
              <SelectItem value="light">Light</SelectItem>
              <SelectItem value="system">System</SelectItem>
            </SelectPopup>
          </Select>
        </SettingRow>

        <SettingRow
          title="Hush Version"
          description="Native Rust local dictation powered by ggml and transcribe.cpp."
        >
          <span className="font-mono text-xs text-muted-foreground">
            v{snapshot.version}
          </span>
        </SettingRow>

        <SettingRow
          title="Inference Runtime"
          description="Bundled native transcribe.cpp dynamic backend engine."
        >
          <span className="font-mono text-xs text-muted-foreground">
            transcribe.cpp {snapshot.engine_version}
          </span>
        </SettingRow>

        <SettingRow
          title="Setup Guide"
          description="Re-open first-run onboarding to download or configure your speech model."
        >
          <Button
            variant="outline"
            size="sm"
            onClick={() => postIpc("reopenOnboarding")}
          >
            Open Onboarding
          </Button>
        </SettingRow>
      </SettingsSection>

      {!update?.has_update && updatesSection}

      <SettingsSection title="Detected Compute Backends">
        {compute_devices
          .filter((d) => d.id !== "auto")
          .map((dev) => (
            <SettingRow key={dev.id} title={dev.label}>
              <Badge variant={dev.is_gpu ? "info" : "outline"} size="sm">
                {dev.badge}
              </Badge>
            </SettingRow>
          ))}
      </SettingsSection>

      <SettingsSection title="Data & Diagnostics">
        <SettingRow title="App Data Directory" description={paths.app_data_dir}>
          <Button
            variant="outline"
            size="sm"
            onClick={() => postIpc("openFolder", { target: "appData" })}
          >
            <FolderOpen className="size-3.5" />
            Open
          </Button>
        </SettingRow>
        <SettingRow title="Models Directory" description={paths.models_dir}>
          <Button
            variant="outline"
            size="sm"
            onClick={() => postIpc("openFolder", { target: "models" })}
          >
            <FolderOpen className="size-3.5" />
            Open
          </Button>
        </SettingRow>
        <SettingRow title="Logs Directory" description={paths.logs_dir}>
          <Button
            variant="outline"
            size="sm"
            onClick={() => postIpc("openFolder", { target: "logs" })}
          >
            <FolderOpen className="size-3.5" />
            Open
          </Button>
        </SettingRow>
      </SettingsSection>

      <SettingsSection title="Acknowledgments">
        <SettingRow
          title="transcribe.cpp & ggml"
          description="High-performance local GGUF speech inference and Metal/Vulkan/CPU tensor kernels."
        >
          <Badge variant="outline" size="sm">
            MIT
          </Badge>
        </SettingRow>
        <SettingRow
          title="Fluid Speech Pro"
          description="0.6B Parakeet TDT v3 speech recognition model by FluidVoice Labs."
        >
          <Badge variant="outline" size="sm">
            CC BY 4.0
          </Badge>
        </SettingRow>
        <SettingRow
          title="ScribeKey Fast"
          description="350M English speech-to-text cleanup model by ScribeKey (based on LFM2.5-350M-Base)."
        >
          <Badge variant="outline" size="sm">
            LFM Open 1.0
          </Badge>
        </SettingRow>
        <SettingRow
          title="llama.cpp"
          description="Stripped local CPU GGUF runner powering offline transcript cleanup."
        >
          <Badge variant="outline" size="sm">
            MIT
          </Badge>
        </SettingRow>
        <SettingRow
          title="Silero VAD"
          description="Fast local voice activity detection filtering non-speech audio."
        >
          <Badge variant="outline" size="sm">
            MIT
          </Badge>
        </SettingRow>
        <SettingRow
          title="Handy Sound Assets"
          description="Marimba and Pop recording start/stop chimes from Handy."
        >
          <Badge variant="outline" size="sm">
            MIT
          </Badge>
        </SettingRow>
        <SettingRow
          title="Kenney Interface Sounds"
          description="Soft and Tick audio cues from Kenney Interface Sounds."
        >
          <Badge variant="outline" size="sm">
            CC0 1.0
          </Badge>
        </SettingRow>
      </SettingsSection>
    </div>
  );
}
