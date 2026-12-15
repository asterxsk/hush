import {
  Check,
  Copy,
  FolderOpen,
  Mic,
  Play,
  RotateCw,
  Search,
  Square,
  Star,
  Trash2,
} from "lucide-react";
import type React from "react";
import { useMemo, useState } from "react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Kbd, KbdGroup } from "@/components/ui/kbd";
import { postIpc } from "@/lib/ipc";
import {
  formatDuration,
  formatShortcutParts,
  formatTimestamp,
} from "@/lib/languages";
import type { HushSnapshot } from "@/lib/types";
import { cn } from "@/lib/utils";

interface HistoryPageProps {
  snapshot: HushSnapshot;
}

export function HistoryPage({ snapshot }: HistoryPageProps): React.ReactElement {
  const [query, setQuery] = useState("");
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [expandedIds, setExpandedIds] = useState<Record<string, boolean>>({});
  const [showRawIds, setShowRawIds] = useState<Record<string, boolean>>({});

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return snapshot.history;
    return snapshot.history.filter(
      (entry) =>
        entry.text.toLowerCase().includes(q) ||
        entry.model_name.toLowerCase().includes(q),
    );
  }, [snapshot.history, query]);

  const handleCopy = (id: string) => {
    postIpc("copyHistoryEntry", { id });
    setCopiedId(id);
    window.setTimeout(() => {
      setCopiedId((cur) => (cur === id ? null : cur));
    }, 1400);
  };

  const shortcutParts = formatShortcutParts(snapshot.settings.transcribe_shortcut);

  return (
    <div className="space-y-4 pb-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="relative flex-1 min-w-52 max-w-sm">
          <Search className="pointer-events-none absolute left-2.5 top-1/2 z-10 size-3.5 -translate-y-1/2 text-muted-foreground" />
          <Input
            type="search"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Filter transcripts…"
            className="pl-7"
          />
        </div>
        <div className="flex items-center gap-2">
          <span className="text-xs text-muted-foreground tabular-nums">
            {snapshot.history.length} saved
          </span>
          <Button
            variant="outline"
            size="sm"
            onClick={() => postIpc("openFolder", { target: "recordings" })}
          >
            <FolderOpen className="size-3.5" />
            Recordings
          </Button>
        </div>
      </div>

      {filtered.length === 0 ? (
        <div className="flex flex-col items-center justify-center rounded-2xl border border-dashed border-border py-14 px-6 text-center space-y-3">
          <div className="flex size-10 items-center justify-center rounded-full bg-muted text-muted-foreground">
            <Mic className="size-4" />
          </div>
          <div className="space-y-1">
            <p className="font-medium text-sm text-foreground">
              {snapshot.history.length === 0
                ? "No dictations recorded yet"
                : "No matching transcripts"}
            </p>
            <p className="text-xs text-muted-foreground max-w-sm">
              {snapshot.history.length === 0
                ? "Dictations appear here once transcribed so you can copy, replay, star, or re-run them."
                : "Try clearing the filter query."}
            </p>
          </div>
          {snapshot.history.length === 0 && shortcutParts.length > 0 && (
            <KbdGroup>
              {shortcutParts.map((part, idx) => (
                <span key={`${part}-${idx}`} className="inline-flex items-center gap-1">
                  {idx > 0 && <span className="text-xs text-muted-foreground">+</span>}
                  <Kbd>{part}</Kbd>
                </span>
              ))}
            </KbdGroup>
          )}
        </div>
      ) : (
        <div className="overflow-hidden rounded-xl border border-border bg-card divide-y divide-border">
          {filtered.map((entry) => {
            const isPlaying = snapshot.playing_history_id === entry.id;
            const isRetranscribing = snapshot.retranscribing_id === entry.id;
            const isExpanded = Boolean(expandedIds[entry.id]);
            const hasRaw = Boolean(entry.raw_text && entry.raw_text.trim() !== entry.text.trim());
            const showingRaw = hasRaw && Boolean(showRawIds[entry.id]);
            const displayedText = showingRaw ? (entry.raw_text ?? entry.text) : entry.text;
            const isLong = displayedText.length > 260 || displayedText.includes("\n");

            return (
              <div key={entry.id} className="px-4 py-3.5 space-y-2.5">
                <div className="flex items-center justify-between gap-3">
                  <div className="flex flex-wrap items-center gap-2 min-w-0">
                    <span className="text-xs font-medium text-muted-foreground tabular-nums">
                      {formatTimestamp(entry.created_at)}
                    </span>
                    <Badge variant="outline" size="sm" className="tabular-nums">
                      {formatDuration(entry.duration_ms)}
                    </Badge>
                    <Badge variant="secondary" size="sm">
                      {entry.model_name}
                    </Badge>
                    {entry.language && (
                      <Badge variant="outline" size="sm">
                        {entry.language.toUpperCase()}
                      </Badge>
                    )}
                  </div>

                  <div className="flex items-center gap-1 shrink-0">
                    <Button
                      variant="ghost"
                      size="icon-xs"
                      title={entry.starred ? "Unstar" : "Star to keep"}
                      aria-label={entry.starred ? "Unstar entry" : "Star entry"}
                      onClick={() => postIpc("toggleStarHistory", { id: entry.id })}
                    >
                      <Star
                        className={cn(
                          "size-3.5",
                          entry.starred && "fill-amber-400 text-amber-400",
                        )}
                      />
                    </Button>
                    <Button
                      variant="ghost"
                      size="icon-xs"
                      title="Copy transcript"
                      aria-label="Copy transcript"
                      onClick={() => handleCopy(entry.id)}
                    >
                      {copiedId === entry.id ? (
                        <Check className="size-3.5 text-success-foreground" />
                      ) : (
                        <Copy className="size-3.5" />
                      )}
                    </Button>
                    {entry.audio_exists && (
                      <>
                        <Button
                          variant="ghost"
                          size="icon-xs"
                          title={isPlaying ? "Stop audio" : "Play recording"}
                          aria-label={isPlaying ? "Stop audio" : "Play recording"}
                          onClick={() =>
                            postIpc(isPlaying ? "stopHistoryAudio" : "playHistoryAudio", {
                              id: entry.id,
                            })
                          }
                        >
                          {isPlaying ? (
                            <Square className="size-3.5" />
                          ) : (
                            <Play className="size-3.5" />
                          )}
                        </Button>
                        <Button
                          variant="ghost"
                          size="icon-xs"
                          disabled={Boolean(snapshot.retranscribing_id)}
                          title="Re-transcribe with active model"
                          aria-label="Re-transcribe recording"
                          onClick={() =>
                            postIpc("retranscribeHistory", { id: entry.id })
                          }
                        >
                          <RotateCw
                            className={cn(
                              "size-3.5",
                              isRetranscribing && "animate-spin",
                            )}
                          />
                        </Button>
                      </>
                    )}
                    <Button
                      variant="ghost"
                      size="icon-xs"
                      title="Delete entry"
                      aria-label="Delete entry"
                      onClick={() => postIpc("deleteHistoryEntry", { id: entry.id })}
                    >
                      <Trash2 className="size-3.5 text-muted-foreground hover:text-destructive-foreground" />
                    </Button>
                  </div>
                </div>

                <p
                  className={cn(
                    "selectable-text text-sm leading-relaxed text-foreground whitespace-pre-wrap break-words",
                    !isExpanded && isLong && "line-clamp-4",
                  )}
                >
                  {displayedText || (
                    <span className="italic text-muted-foreground">
                      (Empty transcript)
                    </span>
                  )}
                </p>

                <div className="flex items-center gap-3">
                  {isLong && (
                    <button
                      type="button"
                      onClick={() =>
                        setExpandedIds((prev) => ({
                          ...prev,
                          [entry.id]: !isExpanded,
                        }))
                      }
                      className="text-xs font-medium text-muted-foreground hover:text-foreground"
                    >
                      {isExpanded ? "Show less" : "Show more"}
                    </button>
                  )}
                  {hasRaw && (
                    <button
                      type="button"
                      onClick={() =>
                        setShowRawIds((prev) => ({
                          ...prev,
                          [entry.id]: !showingRaw,
                        }))
                      }
                      className="text-xs font-medium text-muted-foreground hover:text-foreground"
                    >
                      {showingRaw ? "Show cleaned" : "Show raw"}
                    </button>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
