import {
  AlertTriangle,
  Captions,
  Check,
  ChevronDown,
  Clock,
  Copy,
  Download,
  FileAudio,
  FileText,
  Film,
  Loader2,
  RotateCw,
  Trash2,
  Upload,
  X,
} from "lucide-react";
import type React from "react";
import { useEffect, useMemo, useRef, useState } from "react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { SettingsSection } from "@/components/SettingRow";
import { postIpc } from "@/lib/ipc";
import { formatDuration } from "@/lib/languages";
import type {
  FileTranscriptionState,
  HushSnapshot,
  TranscriptSegment,
} from "@/lib/types";
import { cn } from "@/lib/utils";

interface TranscribePageProps {
  snapshot: HushSnapshot;
}

const AUDIO_FORMAT_BADGES = ["WAV", "MP3", "M4A", "FLAC", "OGG", "AAC", "AIFF"];
const VIDEO_FORMAT_BADGES = ["MP4", "MOV", "MKV", "WebM", "AVI", "WMV", "M4V"];

const SUPPORTED_EXTENSIONS = new Set([
  "wav",
  "mp3",
  "m4a",
  "aac",
  "flac",
  "ogg",
  "oga",
  "opus",
  "wma",
  "aiff",
  "aif",
  "mka",
  "mp4",
  "m4v",
  "mov",
  "mkv",
  "webm",
  "avi",
  "wmv",
  "flv",
  "ts",
  "mts",
  "m2ts",
  "mpeg",
  "mpg",
  "3gp",
  "ogv",
]);
const VIDEO_EXTENSIONS = new Set([
  "mp4",
  "m4v",
  "mov",
  "mkv",
  "webm",
  "avi",
  "wmv",
  "flv",
  "ts",
  "mts",
  "m2ts",
  "mpeg",
  "mpg",
  "3gp",
  "ogv",
]);
const MAX_DROP_BYTES = 50 * 1024 * 1024;

export function formatSegmentTime(ms: number): string {
  const clamped = Math.max(0, Math.floor(ms));
  const totalSec = Math.floor(clamped / 1000);
  const hours = Math.floor(totalSec / 3600);
  const mins = Math.floor((totalSec % 3600) / 60);
  const secs = totalSec % 60;
  const mm = String(mins).padStart(2, "0");
  const ss = String(secs).padStart(2, "0");
  if (hours > 0) {
    return `${String(hours).padStart(2, "0")}:${mm}:${ss}`;
  }
  return `${mm}:${ss}`;
}

export function formatSrtTime(ms: number): string {
  const clamped = Math.max(0, Math.floor(ms));
  const hours = Math.floor(clamped / 3_600_000);
  const mins = Math.floor((clamped % 3_600_000) / 60_000);
  const secs = Math.floor((clamped % 60_000) / 1000);
  const millis = clamped % 1000;
  return `${String(hours).padStart(2, "0")}:${String(mins).padStart(2, "0")}:${String(secs).padStart(2, "0")},${String(millis).padStart(3, "0")}`;
}

export function formatVttTime(ms: number): string {
  return formatSrtTime(ms).replace(",", ".");
}

export function formatTimestampedPlainText(segments: TranscriptSegment[]): string {
  return segments
    .map(
      (seg) =>
        `[${formatSegmentTime(seg.start_ms)} - ${formatSegmentTime(seg.end_ms)}] ${seg.text}`,
    )
    .join("\n");
}

export function formatSegmentsAsSrt(segments: TranscriptSegment[]): string {
  return segments
    .map(
      (seg, idx) =>
        `${idx + 1}\n${formatSrtTime(seg.start_ms)} --> ${formatSrtTime(seg.end_ms)}\n${seg.text}`,
    )
    .join("\n\n");
}

export function formatSegmentsAsVtt(segments: TranscriptSegment[]): string {
  const cues = segments
    .map(
      (seg) =>
        `${formatVttTime(seg.start_ms)} --> ${formatVttTime(seg.end_ms)}\n${seg.text}`,
    )
    .join("\n\n");
  return `WEBVTT\n\n${cues}`;
}

const DEFAULT_FILE_STATE: FileTranscriptionState = {
  status: "idle",
  file_name: null,
  file_path: null,
  duration_ms: null,
  model_name: null,
  language: null,
  supports_timestamps: false,
  segments: [],
  text: "",
  error: null,
};

export function TranscribePage({
  snapshot,
}: TranscribePageProps): React.ReactElement {
  const fileState = snapshot.file_transcription ?? DEFAULT_FILE_STATE;
  const { settings, model_state, models } = snapshot;

  const [isDragging, setIsDragging] = useState(false);
  const [dropError, setDropError] = useState<string | null>(null);
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const [viewMode, setViewMode] = useState<"timestamps" | "plain">("timestamps");
  const [exportOpen, setExportOpen] = useState(false);
  const exportRef = useRef<HTMLDivElement | null>(null);

  const hasTimestamps =
    fileState.supports_timestamps && fileState.segments.length > 0;

  useEffect(() => {
    setViewMode(hasTimestamps ? "timestamps" : "plain");
  }, [hasTimestamps, fileState.file_name, fileState.status]);

  useEffect(() => {
    if (!exportOpen) return;
    const onPointerDown = (e: MouseEvent) => {
      if (
        exportRef.current &&
        e.target instanceof Node &&
        !exportRef.current.contains(e.target)
      ) {
        setExportOpen(false);
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setExportOpen(false);
      }
    };
    window.addEventListener("mousedown", onPointerDown);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("mousedown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [exportOpen]);

  const isBusy =
    fileState.status === "decoding" || fileState.status === "transcribing";

  const isCloudStt = settings.stt_provider !== "local";
  const sttReady = isCloudStt
    ? settings.stt_provider === "groq"
      ? Boolean(snapshot.api_keys?.groq?.has_key)
      : Boolean(snapshot.api_keys?.grok?.has_key)
    : Boolean(settings.selected_model);

  const activeModelDisplay = isCloudStt
    ? settings.stt_provider === "groq"
      ? "Groq Whisper (whisper-large-v3-turbo)"
      : "Grok STT (grok-voice-transcribe-2.0)"
    : models.find((m) => m.filename === settings.selected_model)?.display_name ??
      settings.selected_model ??
      "No model selected";

  const timestampSupportLabel = (() => {
    if (settings.stt_provider === "groq") {
      return { supported: true, label: "Timestamps supported" };
    }
    if (settings.stt_provider === "grok") {
      return { supported: null, label: "Timestamps if returned by API" };
    }
    if (model_state.status === "ready") {
      return model_state.supports_timestamps
        ? { supported: true, label: "Timestamps supported" }
        : { supported: false, label: "No timestamps (nominal output)" };
    }
    return {
      supported: null,
      label: "Includes timestamps if model supports them",
    };
  })();

  const formattedTimestampedText = useMemo(
    () => formatTimestampedPlainText(fileState.segments),
    [fileState.segments],
  );

  const srtContent = useMemo(
    () => formatSegmentsAsSrt(fileState.segments),
    [fileState.segments],
  );

  const vttContent = useMemo(
    () => formatSegmentsAsVtt(fileState.segments),
    [fileState.segments],
  );

  const activeCopyText =
    viewMode === "timestamps" && hasTimestamps
      ? formattedTimestampedText
      : fileState.text;

  const isVideoFile = Boolean(
    fileState.file_name &&
      VIDEO_EXTENSIONS.has(
        fileState.file_name.split(".").pop()?.toLowerCase() ?? "",
      ),
  );

  const handleCopy = (key: string, text: string) => {
    if (!text.trim()) return;
    postIpc("copyText", { text });
    setCopiedKey(key);
    window.setTimeout(() => {
      setCopiedKey((cur) => (cur === key ? null : cur));
    }, 1500);
  };

  const handleExport = (format: "srt" | "vtt" | "txt_timestamps" | "txt") => {
    setExportOpen(false);
    if (format === "srt") {
      postIpc("exportFileTranscript", { format: "srt", content: srtContent });
    } else if (format === "vtt") {
      postIpc("exportFileTranscript", { format: "vtt", content: vttContent });
    } else if (format === "txt_timestamps") {
      postIpc("exportFileTranscript", {
        format: "txt",
        content: formattedTimestampedText,
      });
    } else {
      postIpc("exportFileTranscript", { format: "txt", content: fileState.text });
    }
  };

  const handleBrowse = () => {
    if (isBusy) return;
    setDropError(null);
    postIpc("pickAudioFile");
  };

  const handleDropFile = (file: File) => {
    setDropError(null);
    const ext = file.name.split(".").pop()?.toLowerCase() ?? "";
    if (!SUPPORTED_EXTENSIONS.has(ext)) {
      setDropError(
        `Unsupported format ".${ext || "unknown"}". Supported audio and video formats: ${[...AUDIO_FORMAT_BADGES, ...VIDEO_FORMAT_BADGES].join(", ")}.`,
      );
      return;
    }
    if (file.size > MAX_DROP_BYTES) {
      setDropError(
        "Files larger than 50 MB should be selected by clicking the dropzone so they stream directly from disk.",
      );
      return;
    }
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result !== "string") {
        setDropError("Could not read dropped media file.");
        return;
      }
      const commaIdx = reader.result.indexOf(",");
      const dataBase64 =
        commaIdx >= 0 ? reader.result.slice(commaIdx + 1) : reader.result;
      postIpc("uploadAudioFileBytes", {
        fileName: file.name,
        dataBase64,
      });
    };
    reader.onerror = () => {
      setDropError("Could not read dropped media file.");
    };
    reader.readAsDataURL(file);
  };

  return (
    <div className="space-y-6 pb-4">
      <SettingsSection
        title="Transcribe Audio & Video"
        description="Upload an audio or video file to generate captions and transcripts with your active speech engine. Video files automatically use their audio track."
      >
        <div className="p-4 space-y-4">
          <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
            <div className="flex flex-wrap items-center gap-2">
              <span className="text-muted-foreground">Active engine:</span>
              <Badge variant="secondary" size="sm">
                {activeModelDisplay}
              </Badge>
              <Badge
                variant={
                  timestampSupportLabel.supported === true ? "info" : "outline"
                }
                size="sm"
              >
                <Clock className="size-3" />
                {timestampSupportLabel.label}
              </Badge>
            </div>
          </div>

          {!sttReady && (
            <Alert variant="warning">
              <AlertTriangle className="size-4" />
              <AlertTitle>Speech engine not ready</AlertTitle>
              <AlertDescription>
                {isCloudStt
                  ? `Add your ${settings.stt_provider === "groq" ? "Groq" : "xAI"} API key in General settings before transcribing files.`
                  : "Select or download a voice model in General settings before transcribing files."}
              </AlertDescription>
            </Alert>
          )}

          <div
            role="button"
            tabIndex={isBusy ? -1 : 0}
            aria-label="Upload audio or video file for transcription"
            onClick={handleBrowse}
            onKeyDown={(e) => {
              if (!isBusy && (e.key === "Enter" || e.key === " ")) {
                e.preventDefault();
                handleBrowse();
              }
            }}
            onDragOver={(e) => {
              e.preventDefault();
              if (!isBusy) setIsDragging(true);
            }}
            onDragLeave={(e) => {
              e.preventDefault();
              setIsDragging(false);
            }}
            onDrop={(e) => {
              e.preventDefault();
              setIsDragging(false);
              if (isBusy) return;
              const file = e.dataTransfer.files?.[0];
              if (file) {
                handleDropFile(file);
              }
            }}
            className={cn(
              "flex flex-col items-center justify-center gap-3 rounded-xl border-2 border-dashed px-6 py-9 text-center transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
              isBusy
                ? "cursor-not-allowed border-border bg-muted/20 opacity-65"
                : isDragging
                  ? "cursor-pointer border-primary bg-primary/8"
                  : "cursor-pointer border-border bg-background/40 hover:border-primary/60 hover:bg-accent/30",
            )}
          >
            <div className="flex size-11 items-center justify-center rounded-full bg-muted text-foreground">
              {isBusy ? (
                <Loader2 className="size-5 animate-spin text-primary" />
              ) : (
                <Upload className="size-5" />
              )}
            </div>

            <div className="space-y-1">
              <p className="text-sm font-medium text-foreground">
                {isBusy
                  ? fileState.status === "decoding"
                    ? `Extracting audio from ${fileState.file_name ?? "file"}…`
                    : `Transcribing ${fileState.file_name ?? "file"}…`
                  : "Drop an audio or video file here, or click to browse"}
              </p>
              <p className="text-xs text-muted-foreground">
                {isBusy && fileState.duration_ms
                  ? `Audio length: ${formatDuration(fileState.duration_ms)}`
                  : "Extracts the audio track locally to 16 kHz mono and includes timestamps when supported."}
              </p>
            </div>

            {!isBusy ? (
              <div className="flex flex-wrap items-center justify-center gap-1.5 pt-1 max-w-lg">
                {[...VIDEO_FORMAT_BADGES, ...AUDIO_FORMAT_BADGES].map((fmt) => (
                  <Badge
                    key={fmt}
                    variant="outline"
                    size="sm"
                    className="font-mono text-[10px]"
                  >
                    {fmt}
                  </Badge>
                ))}
              </div>
            ) : (
              <Button
                variant="outline"
                size="sm"
                onClick={(e) => {
                  e.stopPropagation();
                  postIpc("cancelFileTranscription");
                }}
              >
                <X className="size-3.5" />
                Cancel
              </Button>
            )}
          </div>

          {dropError && (
            <Alert variant="error">
              <AlertTriangle className="size-4" />
              <AlertTitle>Could not load file</AlertTitle>
              <AlertDescription>{dropError}</AlertDescription>
            </Alert>
          )}

          {fileState.status === "error" && fileState.error && (
            <Alert variant="error">
              <AlertTriangle className="size-4" />
              <AlertTitle>Transcription failed</AlertTitle>
              <AlertDescription>{fileState.error}</AlertDescription>
            </Alert>
          )}
        </div>
      </SettingsSection>

      {fileState.status === "done" && (
        <SettingsSection
          title="Transcript & Captions"
          description={
            hasTimestamps
              ? "Timestamped captions generated by the active model."
              : "Nominal transcript output (timestamps were not provided by this model)."
          }
          action={
            <div className="flex flex-wrap items-center gap-1.5">
              {fileState.file_path && (
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() =>
                    postIpc("transcribeAudioFile", {
                      path: fileState.file_path,
                    })
                  }
                >
                  <RotateCw className="size-3.5" />
                  Re-run
                </Button>
              )}
              <Button
                variant="ghost"
                size="sm"
                onClick={() => postIpc("clearFileTranscription")}
              >
                <Trash2 className="size-3.5" />
                Clear
              </Button>
            </div>
          }
        >
          <div className="p-4 space-y-3.5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex flex-wrap items-center gap-2 min-w-0">
                {isVideoFile ? (
                  <Film className="size-4 shrink-0 text-muted-foreground" />
                ) : (
                  <FileAudio className="size-4 shrink-0 text-muted-foreground" />
                )}
                <span className="truncate text-sm font-medium text-foreground">
                  {fileState.file_name ?? "Media file"}
                </span>
                {fileState.duration_ms !== null && (
                  <Badge variant="outline" size="sm" className="tabular-nums">
                    {formatDuration(fileState.duration_ms)}
                  </Badge>
                )}
                {fileState.model_name && (
                  <Badge variant="secondary" size="sm">
                    {fileState.model_name}
                  </Badge>
                )}
                {fileState.language && (
                  <Badge variant="outline" size="sm">
                    {fileState.language.toUpperCase()}
                  </Badge>
                )}
                {hasTimestamps ? (
                  <Badge variant="info" size="sm">
                    <Clock className="size-3" />
                    {fileState.segments.length} segments
                  </Badge>
                ) : (
                  <Badge variant="outline" size="sm">
                    Nominal
                  </Badge>
                )}
              </div>

              <div className="flex flex-wrap items-center gap-1.5">
                {hasTimestamps && (
                  <div className="inline-flex rounded-lg border border-border bg-muted/40 p-0.5">
                    <button
                      type="button"
                      onClick={() => setViewMode("timestamps")}
                      className={cn(
                        "rounded-md px-2 py-1 text-xs font-medium transition-colors",
                        viewMode === "timestamps"
                          ? "bg-background text-foreground shadow-xs"
                          : "text-muted-foreground hover:text-foreground",
                      )}
                    >
                      Timestamps
                    </button>
                    <button
                      type="button"
                      onClick={() => setViewMode("plain")}
                      className={cn(
                        "rounded-md px-2 py-1 text-xs font-medium transition-colors",
                        viewMode === "plain"
                          ? "bg-background text-foreground shadow-xs"
                          : "text-muted-foreground hover:text-foreground",
                      )}
                    >
                      Plain
                    </button>
                  </div>
                )}

                <Button
                  variant="outline"
                  size="sm"
                  disabled={!activeCopyText.trim()}
                  onClick={() => handleCopy("main", activeCopyText)}
                >
                  {copiedKey === "main" ? (
                    <Check className="size-3.5 text-success-foreground" />
                  ) : (
                    <Copy className="size-3.5" />
                  )}
                  {copiedKey === "main" ? "Copied" : "Copy"}
                </Button>

                <div ref={exportRef} className="relative">
                  <Button
                    variant="outline"
                    size="sm"
                    disabled={!activeCopyText.trim()}
                    aria-haspopup="menu"
                    aria-expanded={exportOpen}
                    onClick={() => setExportOpen((open) => !open)}
                  >
                    <Download className="size-3.5" />
                    Export
                    <ChevronDown className="size-3.5 opacity-70" />
                  </Button>

                  {exportOpen && (
                    <div
                      role="menu"
                      aria-label="Export transcript format"
                      className="absolute right-0 top-full z-50 mt-1.5 w-56 rounded-xl border border-border bg-popover p-1 text-popover-foreground shadow-lg"
                    >
                      {hasTimestamps && (
                        <>
                          <button
                            type="button"
                            role="menuitem"
                            onClick={() => handleExport("srt")}
                            className="flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left text-xs transition-colors hover:bg-accent hover:text-accent-foreground"
                          >
                            <Captions className="size-3.5 shrink-0 text-primary" />
                            <div className="min-w-0">
                              <div className="font-medium">Captions (.srt)</div>
                              <div className="text-[10px] text-muted-foreground">
                                SubRip subtitle format
                              </div>
                            </div>
                          </button>
                          <button
                            type="button"
                            role="menuitem"
                            onClick={() => handleExport("vtt")}
                            className="flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left text-xs transition-colors hover:bg-accent hover:text-accent-foreground"
                          >
                            <Captions className="size-3.5 shrink-0 text-primary" />
                            <div className="min-w-0">
                              <div className="font-medium">Captions (.vtt)</div>
                              <div className="text-[10px] text-muted-foreground">
                                WebVTT subtitle format
                              </div>
                            </div>
                          </button>
                          <button
                            type="button"
                            role="menuitem"
                            onClick={() => handleExport("txt_timestamps")}
                            className="flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left text-xs transition-colors hover:bg-accent hover:text-accent-foreground"
                          >
                            <Clock className="size-3.5 shrink-0 text-muted-foreground" />
                            <div className="min-w-0">
                              <div className="font-medium">
                                Timestamped Text (.txt)
                              </div>
                              <div className="text-[10px] text-muted-foreground">
                                Lines prefixed with time ranges
                              </div>
                            </div>
                          </button>
                        </>
                      )}
                      <button
                        type="button"
                        role="menuitem"
                        onClick={() => handleExport("txt")}
                        className="flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left text-xs transition-colors hover:bg-accent hover:text-accent-foreground"
                      >
                        <FileText className="size-3.5 shrink-0 text-muted-foreground" />
                        <div className="min-w-0">
                          <div className="font-medium">Plain Text (.txt)</div>
                          <div className="text-[10px] text-muted-foreground">
                            Transcript without timestamps
                          </div>
                        </div>
                      </button>
                    </div>
                  )}
                </div>
              </div>
            </div>

            {!fileState.text.trim() && !hasTimestamps ? (
              <p className="py-6 text-center text-sm italic text-muted-foreground">
                No speech was detected in this file.
              </p>
            ) : viewMode === "timestamps" && hasTimestamps ? (
              <div className="max-h-96 overflow-y-auto hush-scroll rounded-lg border border-border bg-background/50 divide-y divide-border">
                {fileState.segments.map((seg, idx) => (
                  <div
                    key={`${seg.start_ms}-${seg.end_ms}-${idx}`}
                    className="flex items-start gap-3 px-3.5 py-2.5 text-sm"
                  >
                    <span className="mt-0.5 shrink-0 rounded-md bg-muted px-2 py-0.5 font-mono text-[11px] text-muted-foreground tabular-nums">
                      {formatSegmentTime(seg.start_ms)} –{" "}
                      {formatSegmentTime(seg.end_ms)}
                    </span>
                    <p className="selectable-text min-w-0 flex-1 leading-relaxed text-foreground whitespace-pre-wrap break-words">
                      {seg.text}
                    </p>
                  </div>
                ))}
              </div>
            ) : (
              <div className="max-h-96 overflow-y-auto hush-scroll rounded-lg border border-border bg-background/50 p-3.5">
                <p className="selectable-text text-sm leading-relaxed text-foreground whitespace-pre-wrap break-words">
                  {fileState.text}
                </p>
              </div>
            )}
          </div>
        </SettingsSection>
      )}
    </div>
  );
}
