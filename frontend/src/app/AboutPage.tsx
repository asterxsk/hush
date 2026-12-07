import { FolderOpen } from "lucide-react";
import type React from "react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectItem,
  SelectPopup,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { SettingRow, SettingsSection } from "@/components/SettingRow";
import { postIpc } from "@/lib/ipc";
import type { HushSettings, HushSnapshot, ThemeMode } from "@/lib/types";

interface AboutPageProps {
  snapshot: HushSnapshot;
  onPatchSettings: (patch: Partial<HushSettings>) => void;
}

export function AboutPage({
  snapshot,
  onPatchSettings,
}: AboutPageProps): React.ReactElement {
  const { settings, paths, compute_devices } = snapshot;
  const platform = snapshot.platform ?? "windows";
  const osName = platform === "macos" ? "macOS" : platform === "linux" ? "Linux" : "Windows";

  return (
    <div className="space-y-6 pb-4">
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
