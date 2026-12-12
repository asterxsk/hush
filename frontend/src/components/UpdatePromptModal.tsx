import { Download, X } from "lucide-react";
import type React from "react";
import { useEffect } from "react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Progress } from "@/components/ui/progress";
import { postIpc } from "@/lib/ipc";
import { formatBytes } from "@/lib/languages";
import type { Platform, UpdateState } from "@/lib/types";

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

interface UpdatePromptModalProps {
  update: UpdateState;
  platform?: Platform;
  onDismiss: () => void;
  onViewReleases?: () => void;
}

export function UpdatePromptModal({
  update,
  platform = "windows",
  onDismiss,
  onViewReleases,
}: UpdatePromptModalProps): React.ReactElement | null {
  const latest = update.latest;

  useEffect(() => {
    if (!latest) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        onDismiss();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [latest, onDismiss]);

  if (!update.has_update || !latest) return null;

  const osName =
    platform === "macos" ? "macOS" : platform === "linux" ? "Linux" : "Windows";
  const meta = [
    formatShortDate(latest.published_at),
    latest.asset_bytes > 0 ? formatBytes(latest.asset_bytes) : null,
    latest.asset_name || null,
  ]
    .filter(Boolean)
    .join(" · ");
  const notes = shortNotes(latest.notes);
  const readyToInstall = Boolean(
    update.downloaded_path && update.downloaded_version === latest.version,
  );

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/55 p-4 backdrop-blur-[2px]"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) {
          onDismiss();
        }
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-labelledby="hush-update-dialog-title"
        className="w-full max-w-md rounded-2xl border border-border bg-card p-5 text-card-foreground shadow-2xl"
      >
        <div className="flex items-start justify-between gap-3">
          <div className="space-y-1">
            <div className="flex items-center gap-2">
              <h2
                id="hush-update-dialog-title"
                className="text-base font-semibold tracking-tight text-foreground"
              >
                Update available
              </h2>
              <Badge variant="success" size="sm">
                v{latest.version}
              </Badge>
            </div>
            <p className="text-xs text-muted-foreground">
              Hush v{latest.version} is available (you are on v{update.installed}).
            </p>
          </div>
          <Button
            variant="ghost"
            size="icon-xs"
            aria-label="Dismiss update dialog"
            onClick={onDismiss}
          >
            <X className="size-3.5" />
          </Button>
        </div>

        <div className="mt-4 space-y-3">
          {meta && (
            <p className="font-mono text-[11px] text-muted-foreground">{meta}</p>
          )}

          {notes && (
            <div className="max-h-40 overflow-y-auto rounded-xl border border-border/70 bg-background/60 p-3 text-xs leading-relaxed whitespace-pre-line text-muted-foreground">
              {notes}
            </div>
          )}

          {update.message && (
            <p className="text-xs text-amber-500">{update.message}</p>
          )}

          {update.downloading && (
            <div className="space-y-2 pt-1">
              <Progress value={Math.round((update.progress ?? 0) * 100)} />
              <div className="font-mono text-[11px] text-muted-foreground">
                Downloading… {Math.round((update.progress ?? 0) * 100)}%
                {update.total_bytes > 0
                  ? ` (${formatBytes(update.received_bytes)} / ${formatBytes(update.total_bytes)})`
                  : ""}
              </div>
            </div>
          )}

          {readyToInstall && !update.downloading && (
            <p className="text-xs text-emerald-500">
              Verified and ready to install on {osName}.
            </p>
          )}

          {!latest.asset_url && !update.downloading && !readyToInstall && (
            <p className="text-xs text-muted-foreground">
              No {osName} package is attached to this release yet.
            </p>
          )}
        </div>

        <div className="mt-5 flex items-center justify-end gap-2">
          {update.downloading ? (
            <>
              <Button
                variant="outline"
                size="sm"
                onClick={() => postIpc("cancelUpdateDownload")}
              >
                Cancel download
              </Button>
              <Button variant="ghost" size="sm" onClick={onDismiss}>
                Hide
              </Button>
            </>
          ) : readyToInstall ? (
            <>
              <Button variant="ghost" size="sm" onClick={onDismiss}>
                Later
              </Button>
              <Button size="sm" onClick={() => postIpc("installUpdate")}>
                <Download className="size-3.5" />
                Install v{latest.version}
              </Button>
            </>
          ) : latest.asset_url ? (
            <>
              <Button variant="ghost" size="sm" onClick={onDismiss}>
                Later
              </Button>
              <Button
                size="sm"
                onClick={() =>
                  postIpc("downloadUpdate", { version: latest.version })
                }
              >
                <Download className="size-3.5" />
                Update now
              </Button>
            </>
          ) : (
            <>
              <Button variant="ghost" size="sm" onClick={onDismiss}>
                Later
              </Button>
              {onViewReleases && (
                <Button size="sm" onClick={onViewReleases}>
                  View releases
                </Button>
              )}
            </>
          )}
        </div>
      </div>
    </div>
  );
}
