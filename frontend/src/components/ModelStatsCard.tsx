import { Cpu, Gauge, Target } from "lucide-react";
import type React from "react";
import { Badge } from "@/components/ui/badge";
import type { Platform } from "@/lib/types";

interface BenchmarkRow {
  platform: Platform;
  osLabel: string;
  hardware: string;
  cpuSpeed: string;
  gpuLabel: string;
  gpuSpeed: string;
}

const SPEED_BENCHMARKS: BenchmarkRow[] = [
  {
    platform: "windows",
    osLabel: "Windows",
    hardware: "Avg PC (6-core i5 / Ryzen 5 + RTX 3060 / RX 6600)",
    cpuSpeed: "~6–10× RT (1.0–1.6s)",
    gpuLabel: "Vulkan GPU",
    gpuSpeed: "~25–45× RT (0.22–0.40s)",
  },
  {
    platform: "linux",
    osLabel: "Linux",
    hardware: "Avg PC (6-core i5 / Ryzen 5 + RTX 3060 / RX 6600)",
    cpuSpeed: "~6–10× RT (1.0–1.6s)",
    gpuLabel: "Vulkan GPU",
    gpuSpeed: "~25–45× RT (0.22–0.40s)",
  },
  {
    platform: "macos",
    osLabel: "macOS",
    hardware: "Apple Silicon M3 (Unified Memory)",
    cpuSpeed: "~8–12× RT (0.8–1.2s)",
    gpuLabel: "Metal GPU",
    gpuSpeed: "~30–50× RT (0.20–0.33s)",
  },
];

interface ModelStatsCardProps {
  currentPlatform?: Platform;
  compact?: boolean;
}

export function ModelStatsCard({
  currentPlatform,
  compact = false,
}: ModelStatsCardProps): React.ReactElement {
  return (
    <div className="rounded-lg border border-border/80 bg-background/50 p-3 space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-1.5 text-xs font-medium text-foreground">
          <Target className="size-3.5 text-primary" />
          <span>Fluid Speech Pro (Q8_0) — Accuracy &amp; Speed</span>
        </div>
        <div className="flex flex-wrap items-center gap-1.5">
          <Badge variant="success" size="sm" className="font-mono tabular-nums">
            6.06% avg WER (~93.9% acc)
          </Badge>
          <Badge variant="outline" size="sm">
            #1 Open ASR &lt;1B
          </Badge>
        </div>
      </div>

      <div className="grid grid-cols-3 gap-2 text-center">
        <div className="rounded-md border border-border/60 bg-card/60 px-2 py-1.5">
          <div className="font-mono text-xs font-semibold text-foreground tabular-nums">
            1.70%
          </div>
          <div className="text-[10px] text-muted-foreground">VoxPopuli WER</div>
        </div>
        <div className="rounded-md border border-border/60 bg-card/60 px-2 py-1.5">
          <div className="font-mono text-xs font-semibold text-foreground tabular-nums">
            2.31%
          </div>
          <div className="text-[10px] text-muted-foreground">SPGISpeech WER</div>
        </div>
        <div className="rounded-md border border-border/60 bg-card/60 px-2 py-1.5">
          <div className="font-mono text-xs font-semibold text-foreground tabular-nums">
            9.83%
          </div>
          <div className="text-[10px] text-muted-foreground">Noisy Speech WER</div>
        </div>
      </div>

      <div className="space-y-1.5">
        <div className="flex items-center justify-between text-[11px] text-muted-foreground">
          <span className="inline-flex items-center gap-1 font-medium text-foreground/90">
            <Gauge className="size-3" />
            Estimated Speed (10s clip, transcribe.cpp Q8_0)
          </span>
          {!compact && (
            <span className="inline-flex items-center gap-1 font-mono text-[10px]">
              <Cpu className="size-3" />
              CPU only vs GPU
            </span>
          )}
        </div>

        <div className="overflow-hidden rounded-md border border-border/70">
          <table className="w-full text-left text-[11px]">
            <thead className="border-b border-border/70 bg-muted/40 text-[10px] uppercase tracking-wider text-muted-foreground">
              <tr>
                <th className="px-2.5 py-1.5 font-medium">Platform</th>
                <th className="px-2.5 py-1.5 font-medium">CPU Only</th>
                <th className="px-2.5 py-1.5 font-medium">GPU Accelerated</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-border/50">
              {SPEED_BENCHMARKS.map((row) => {
                const isCurrent = currentPlatform === row.platform;
                return (
                  <tr
                    key={row.platform}
                    className={isCurrent ? "bg-primary/5" : undefined}
                  >
                    <td className="px-2.5 py-1.5 align-top">
                      <div className="flex items-center gap-1.5 font-medium text-foreground">
                        <span>{row.osLabel}</span>
                        {isCurrent && (
                          <Badge variant="info" size="sm" className="h-4 px-1 text-[9px]">
                            This OS
                          </Badge>
                        )}
                      </div>
                      {!compact && (
                        <div className="text-[10px] text-muted-foreground">
                          {row.hardware}
                        </div>
                      )}
                    </td>
                    <td className="px-2.5 py-1.5 align-top font-mono text-[10.5px] text-muted-foreground tabular-nums">
                      {row.cpuSpeed}
                    </td>
                    <td className="px-2.5 py-1.5 align-top">
                      <div className="font-mono text-[10.5px] font-medium text-emerald-500 dark:text-emerald-400 tabular-nums">
                        {row.gpuSpeed}
                      </div>
                      <div className="text-[10px] text-muted-foreground">
                        {row.gpuLabel}
                      </div>
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>

        <p className="text-[10px] leading-snug text-muted-foreground">
          Accuracy from Hugging Face Open ASR Leaderboard (Parakeet TDT 0.6B v3, 25 European languages).
          Speed figures are typical reference estimates for a 10-second dictation on average hardware
          (6-core x86 CPU / mid-range Vulkan GPU on Windows &amp; Linux; Apple M3 CPU vs Metal on macOS).
        </p>
      </div>
    </div>
  );
}
