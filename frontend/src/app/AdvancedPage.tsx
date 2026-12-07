import { Plus, X } from "lucide-react";
import type React from "react";
import { useEffect, useState } from "react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectItem,
  SelectPopup,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Slider } from "@/components/ui/slider";
import { Switch } from "@/components/ui/switch";
import { SettingRow, SettingsSection } from "@/components/SettingRow";
import type {
  AutoSubmitKey,
  ClipboardHandling,
  HushSettings,
  HushSnapshot,
  LogLevel,
  ModelUnloadTimeout,
  OverlayPosition,
  OverlayStyle,
  PasteMethod,
  RecordingRetention,
} from "@/lib/types";

interface AdvancedPageProps {
  snapshot: HushSnapshot;
  onPatchSettings: (patch: Partial<HushSettings>) => void;
}

interface NumericInputProps {
  value: number;
  min: number;
  max: number;
  step?: number;
  className?: string;
  ariaLabel?: string;
  onCommit: (next: number) => void;
}

function NumericInput({
  value,
  min,
  max,
  step = 1,
  className,
  ariaLabel,
  onCommit,
}: NumericInputProps): React.ReactElement {
  const [draft, setDraft] = useState(String(value));
  const [focused, setFocused] = useState(false);

  useEffect(() => {
    if (!focused) {
      setDraft(String(value));
    }
  }, [value, focused]);

  const commit = () => {
    const parsed = Number.parseInt(draft, 10);
    if (Number.isNaN(parsed)) {
      setDraft(String(value));
      return;
    }
    const clamped = Math.max(min, Math.min(max, parsed));
    setDraft(String(clamped));
    if (clamped !== value) {
      onCommit(clamped);
    }
  };

  return (
    <Input
      type="number"
      min={min}
      max={max}
      step={step}
      aria-label={ariaLabel}
      value={draft}
      onFocus={() => setFocused(true)}
      onChange={(e) => setDraft(e.target.value)}
      onBlur={() => {
        setFocused(false);
        commit();
      }}
      onKeyDown={(e) => {
        if (e.key === "Enter") {
          e.currentTarget.blur();
        }
      }}
      className={className}
    />
  );
}

export function AdvancedPage({
  snapshot,
  onPatchSettings,
}: AdvancedPageProps): React.ReactElement {
  const { settings } = snapshot;
  const platform = snapshot.platform ?? "windows";
  const isMac = platform === "macos";
  const osName = isMac ? "macOS" : platform === "linux" ? "Linux" : "Windows";
  const trayArea = isMac ? "macOS menu bar" : platform === "linux" ? "desktop system tray" : "Windows notification area";
  const [newWord, setNewWord] = useState("");
  const [thresholdPct, setThresholdPct] = useState(() =>
    Math.round(settings.word_correction_threshold * 100),
  );

  useEffect(() => {
    setThresholdPct(Math.round(settings.word_correction_threshold * 100));
  }, [settings.word_correction_threshold]);

  const addCustomWord = () => {
    const trimmed = newWord.trim();
    if (!trimmed) return;
    if (
      !settings.custom_words.some(
        (w) => w.toLowerCase() === trimmed.toLowerCase(),
      )
    ) {
      onPatchSettings({ custom_words: [...settings.custom_words, trimmed] });
    }
    setNewWord("");
  };

  const removeCustomWord = (word: string) => {
    onPatchSettings({
      custom_words: settings.custom_words.filter((w) => w !== word),
    });
  };

  return (
    <div className="space-y-6 pb-4">
      <SettingsSection title="Application">
        <SettingRow
          title="Start Hidden"
          description="Launch silently to the system tray without opening the settings window."
        >
          <Switch
            checked={settings.start_hidden}
            onCheckedChange={(checked) =>
              onPatchSettings({ start_hidden: checked })
            }
          />
        </SettingRow>

        <SettingRow
          title="Launch at Login"
          description={`Automatically start Hush when you sign in to ${osName}.`}
        >
          <Switch
            checked={settings.autostart_enabled}
            onCheckedChange={(checked) =>
              onPatchSettings({ autostart_enabled: checked })
            }
          />
        </SettingRow>

        <SettingRow
          title={isMac ? "Show Menu Bar Icon" : "Show Tray Icon"}
          description={`Display live status and quick controls in the ${trayArea}.`}
        >
          <Switch
            checked={settings.show_tray_icon}
            onCheckedChange={(checked) =>
              onPatchSettings({ show_tray_icon: checked })
            }
          />
        </SettingRow>

        <SettingRow
          title="Recording Overlay"
          description="Show a non-focus floating status pill while recording or transcribing."
        >
          <Select
            value={settings.overlay_position}
            onValueChange={(value) => {
              if (value) {
                onPatchSettings({
                  overlay_position: value as OverlayPosition,
                });
              }
            }}
          >
            <SelectTrigger className="w-40">
              <SelectValue>
                {settings.overlay_position === "bottom"
                  ? "Bottom"
                  : settings.overlay_position === "top"
                    ? "Top"
                    : "Hidden"}
              </SelectValue>
            </SelectTrigger>
            <SelectPopup>
              <SelectItem value="bottom">Bottom</SelectItem>
              <SelectItem value="top">Top</SelectItem>
              <SelectItem value="none">Hidden</SelectItem>
            </SelectPopup>
          </Select>
        </SettingRow>

        <SettingRow
          title="Overlay Style"
          description="Visual compactness of the recording indicator."
          disabled={settings.overlay_position === "none"}
        >
          <Select
            value={settings.overlay_style}
            disabled={settings.overlay_position === "none"}
            onValueChange={(value) => {
              if (value) {
                onPatchSettings({ overlay_style: value as OverlayStyle });
              }
            }}
          >
            <SelectTrigger className="w-40">
              <SelectValue>
                {settings.overlay_style === "waveform"
                  ? "Waveform"
                  : settings.overlay_style === "compact"
                    ? "Compact"
                    : "Minimal"}
              </SelectValue>
            </SelectTrigger>
            <SelectPopup>
              <SelectItem value="waveform">Waveform</SelectItem>
              <SelectItem value="compact">Compact</SelectItem>
              <SelectItem value="minimal">Minimal</SelectItem>
            </SelectPopup>
          </Select>
        </SettingRow>

        <SettingRow
          title="Model Unload Timeout"
          description="Free GPU/RAM weights after dictation ends; reloads automatically when you dictate."
        >
          <Select
            value={settings.model_unload_timeout}
            onValueChange={(value) => {
              if (value) {
                onPatchSettings({
                  model_unload_timeout: value as ModelUnloadTimeout,
                });
              }
            }}
          >
            <SelectTrigger className="w-44">
              <SelectValue>
                {settings.model_unload_timeout === "immediately"
                  ? "Immediately"
                  : settings.model_unload_timeout === "min_2"
                    ? "After 2 minutes"
                    : settings.model_unload_timeout === "min_5"
                      ? "After 5 minutes"
                      : settings.model_unload_timeout === "min_10"
                        ? "After 10 minutes"
                        : settings.model_unload_timeout === "min_30"
                          ? "After 30 minutes"
                          : "Never unload"}
              </SelectValue>
            </SelectTrigger>
            <SelectPopup>
              <SelectItem value="immediately">Immediately</SelectItem>
              <SelectItem value="min_2">After 2 minutes</SelectItem>
              <SelectItem value="min_5">After 5 minutes</SelectItem>
              <SelectItem value="min_10">After 10 minutes</SelectItem>
              <SelectItem value="min_30">After 30 minutes</SelectItem>
              <SelectItem value="never">Never unload</SelectItem>
            </SelectPopup>
          </Select>
        </SettingRow>
      </SettingsSection>

      <SettingsSection title="Output & Pasting">
        <SettingRow
          title="Paste Method"
          description={
            isMac
              ? "Choose Cmd+V for standard macOS apps, Cmd+Shift+V for plain-text paste, or Direct Type."
              : "Choose Ctrl+V for standard apps (Discord, browsers, editors), Ctrl+Shift+V for terminals, or Direct Type."
          }
        >
          <Select
            value={settings.paste_method}
            onValueChange={(value) => {
              if (value) {
                onPatchSettings({ paste_method: value as PasteMethod });
              }
            }}
          >
            <SelectTrigger className="w-48">
              <SelectValue>
                {settings.paste_method === "cmd_v"
                  ? "Cmd+V (⌘V)"
                  : settings.paste_method === "ctrl_shift_v"
                    ? isMac
                      ? "Cmd+Shift+V"
                      : "Ctrl+Shift+V"
                    : settings.paste_method === "ctrl_v"
                      ? isMac
                        ? "Cmd+V"
                        : "Ctrl+V"
                      : settings.paste_method === "shift_insert"
                        ? "Shift+Insert"
                        : settings.paste_method === "direct"
                          ? "Direct Type (Unicode)"
                          : "Clipboard Only"}
              </SelectValue>
            </SelectTrigger>
            <SelectPopup>
              {isMac && <SelectItem value="cmd_v">Cmd+V (⌘V)</SelectItem>}
              {!isMac && <SelectItem value="ctrl_v">Ctrl+V</SelectItem>}
              <SelectItem value="ctrl_shift_v">
                {isMac ? "Cmd+Shift+V" : "Ctrl+Shift+V"}
              </SelectItem>
              {!isMac && <SelectItem value="shift_insert">Shift+Insert</SelectItem>}
              <SelectItem value="direct">Direct Type (Unicode)</SelectItem>
              <SelectItem value="clipboard_only">Clipboard Only</SelectItem>
            </SelectPopup>
          </Select>
        </SettingRow>

        <SettingRow
          title="Clipboard Handling"
          description="Restore your previous clipboard contents right after pasting or keep the transcript copied."
        >
          <Select
            value={settings.clipboard_handling}
            onValueChange={(value) => {
              if (value) {
                onPatchSettings({
                  clipboard_handling: value as ClipboardHandling,
                });
              }
            }}
          >
            <SelectTrigger className="w-48">
              <SelectValue>
                {settings.clipboard_handling === "dont_modify"
                  ? "Don't Modify Clipboard"
                  : "Copy to Clipboard"}
              </SelectValue>
            </SelectTrigger>
            <SelectPopup>
              <SelectItem value="dont_modify">Don't Modify Clipboard</SelectItem>
              <SelectItem value="copy">Copy to Clipboard</SelectItem>
            </SelectPopup>
          </Select>
        </SettingRow>

        <SettingRow
          title="Auto Submit"
          description="Automatically press Enter after pasting text into the target app."
        >
          <div className="flex items-center gap-2">
            {settings.auto_submit && (
              <Select
                value={settings.auto_submit_key}
                onValueChange={(value) => {
                  if (value) {
                    onPatchSettings({
                      auto_submit_key: value as AutoSubmitKey,
                    });
                  }
                }}
              >
                <SelectTrigger className="w-32">
                  <SelectValue>
                    {settings.auto_submit_key === "enter"
                      ? "Enter"
                      : settings.auto_submit_key === "ctrl_enter"
                        ? isMac
                          ? "Cmd+Enter"
                          : "Ctrl+Enter"
                        : "Shift+Enter"}
                  </SelectValue>
                </SelectTrigger>
                <SelectPopup>
                  <SelectItem value="enter">Enter</SelectItem>
                  <SelectItem value="ctrl_enter">
                    {isMac ? "Cmd+Enter" : "Ctrl+Enter"}
                  </SelectItem>
                  <SelectItem value="shift_enter">Shift+Enter</SelectItem>
                </SelectPopup>
              </Select>
            )}
            <Switch
              checked={settings.auto_submit}
              onCheckedChange={(checked) =>
                onPatchSettings({ auto_submit: checked })
              }
            />
          </div>
        </SettingRow>

        <SettingRow
          title="Append Trailing Space"
          description="Add a trailing space after each dictation for continuous back-to-back sentences."
        >
          <Switch
            checked={settings.append_trailing_space}
            onCheckedChange={(checked) =>
              onPatchSettings({ append_trailing_space: checked })
            }
          />
        </SettingRow>
      </SettingsSection>

      <SettingsSection title="Transcription">
        <SettingRow
          title="Voice Activity Detection"
          description="Filters leading and trailing silence before running speech inference."
        >
          <div className="flex items-center gap-2">
            <Badge variant="outline" size="sm">
              {snapshot.vad_backend === "silero" ? "Silero VAD v6.2" : "RMS VAD"}
            </Badge>
            <Switch
              checked={settings.vad_enabled}
              onCheckedChange={(checked) =>
                onPatchSettings({ vad_enabled: checked })
              }
            />
          </div>
        </SettingRow>

        <SettingRow
          title="Long-Form Chunking"
          description="Splits recordings longer than the model's context window on natural speech pauses."
        >
          <Switch
            checked={settings.long_form_chunking}
            onCheckedChange={(checked) =>
              onPatchSettings({ long_form_chunking: checked })
            }
          />
        </SettingRow>

        <SettingRow
          title="Filler Word Removal"
          description="Strips standalone hesitation words such as um, uh, hmm, and er."
        >
          <Switch
            checked={settings.filler_word_removal_enabled}
            onCheckedChange={(checked) =>
              onPatchSettings({ filler_word_removal_enabled: checked })
            }
          />
        </SettingRow>

        <SettingRow
          title="Custom Words"
          description="Proper nouns, technical terms, and product names snapped via fuzzy matching."
          stacked
        >
          <div className="space-y-2.5">
            <div className="flex items-center gap-2">
              <Input
                value={newWord}
                onChange={(e) => setNewWord(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    addCustomWord();
                  }
                }}
                placeholder="Add word or name (e.g. Kubernetes, Rust, ggml)…"
                className="max-w-sm"
              />
              <Button variant="outline" size="sm" onClick={addCustomWord}>
                <Plus className="size-3.5" />
                Add
              </Button>
            </div>
            {settings.custom_words.length > 0 && (
              <div className="flex flex-wrap gap-1.5">
                {settings.custom_words.map((word) => (
                  <Badge key={word} variant="secondary" className="gap-1 pr-1">
                    <span>{word}</span>
                    <button
                      type="button"
                      aria-label={`Remove ${word}`}
                      onClick={() => removeCustomWord(word)}
                      className="rounded-xs p-0.5 hover:bg-accent"
                    >
                      <X className="size-3" />
                    </button>
                  </Badge>
                ))}
              </div>
            )}
          </div>
        </SettingRow>

        <SettingRow
          title="Word Correction Threshold"
          description="Maximum edit ratio allowed when correcting words toward your Custom Words list."
        >
          <div className="flex w-60 items-center gap-3">
            <Slider
              min={5}
              max={40}
              step={1}
              value={thresholdPct}
              onValueChange={(v) => {
                const raw = Array.isArray(v) ? v[0] : v;
                setThresholdPct(Math.max(5, Math.min(40, raw)));
              }}
              onValueCommitted={(v) => {
                const raw = Array.isArray(v) ? v[0] : v;
                onPatchSettings({
                  word_correction_threshold: Math.max(0.05, Math.min(0.4, raw / 100)),
                });
              }}
            />
            <span className="w-10 text-right font-mono text-xs text-muted-foreground tabular-nums">
              {(thresholdPct / 100).toFixed(2)}
            </span>
          </div>
        </SettingRow>

        <SettingRow
          title="CPU Threads"
          description="Threads used by ggml for CPU fallback or hybrid operations (0 = Auto)."
        >
          <div className="flex items-center gap-2">
            <NumericInput
              min={0}
              max={snapshot.max_threads}
              value={settings.threads}
              onCommit={(threads) => onPatchSettings({ threads })}
              className="w-24 text-center font-mono tabular-nums"
            />
            <span className="text-xs text-muted-foreground">
              / {snapshot.max_threads}
            </span>
          </div>
        </SettingRow>
      </SettingsSection>

      <SettingsSection title="History & Retention">
        <SettingRow
          title="History Limit"
          description="Maximum unstarred transcriptions to retain (0 keeps unlimited entries)."
        >
          <NumericInput
            min={0}
            max={500}
            value={settings.history_limit}
            onCommit={(history_limit) => onPatchSettings({ history_limit })}
            className="w-24 text-center font-mono tabular-nums"
          />
        </SettingRow>

        <SettingRow
          title="Recording Retention"
          description="How long saved WAV audio files are kept for playback or re-transcription."
        >
          <Select
            value={settings.recording_retention_period}
            onValueChange={(value) => {
              if (value) {
                onPatchSettings({
                  recording_retention_period: value as RecordingRetention,
                });
              }
            }}
          >
            <SelectTrigger className="w-48">
              <SelectValue>
                {settings.recording_retention_period === "preserve_limit"
                  ? "Match History Limit"
                  : settings.recording_retention_period === "forever"
                    ? "Keep Forever"
                    : settings.recording_retention_period === "days_1"
                      ? "24 Hours"
                      : settings.recording_retention_period === "days_7"
                        ? "7 Days"
                        : settings.recording_retention_period === "days_30"
                          ? "30 Days"
                          : "Never Save Audio"}
              </SelectValue>
            </SelectTrigger>
            <SelectPopup>
              <SelectItem value="preserve_limit">Match History Limit</SelectItem>
              <SelectItem value="forever">Keep Forever</SelectItem>
              <SelectItem value="days_1">24 Hours</SelectItem>
              <SelectItem value="days_7">7 Days</SelectItem>
              <SelectItem value="days_30">30 Days</SelectItem>
              <SelectItem value="never">Never Save Audio</SelectItem>
            </SelectPopup>
          </Select>
        </SettingRow>
      </SettingsSection>

      <SettingsSection title="Timing & Diagnostics">
        <SettingRow
          title="Auto Hold Threshold (ms)"
          description="Hold duration distinguishing a tap-toggle from hold-to-talk in Auto mode."
        >
          <NumericInput
            min={100}
            max={1500}
            step={50}
            value={settings.hold_threshold_ms}
            onCommit={(hold_threshold_ms) => onPatchSettings({ hold_threshold_ms })}
            className="w-24 text-center font-mono tabular-nums"
          />
        </SettingRow>

        <SettingRow
          title="Extra Recording Buffer (ms)"
          description="Brief tail capture kept after releasing the shortcut so trailing words aren't clipped."
        >
          <NumericInput
            min={0}
            max={1000}
            step={50}
            value={settings.extra_recording_buffer_ms}
            onCommit={(extra_recording_buffer_ms) =>
              onPatchSettings({ extra_recording_buffer_ms })
            }
            className="w-24 text-center font-mono tabular-nums"
          />
        </SettingRow>

        <SettingRow
          title="Paste Delay Before / After (ms)"
          description="Timing around clipboard write, synthetic keystroke injection, and clipboard restore."
        >
          <div className="flex items-center gap-2">
            <NumericInput
              min={0}
              max={500}
              step={10}
              ariaLabel="Paste delay before"
              value={settings.paste_delay_ms}
              onCommit={(paste_delay_ms) => onPatchSettings({ paste_delay_ms })}
              className="w-20 text-center font-mono tabular-nums"
            />
            <span className="text-xs text-muted-foreground">/</span>
            <NumericInput
              min={0}
              max={1000}
              step={10}
              ariaLabel="Paste delay after"
              value={settings.paste_delay_after_ms}
              onCommit={(paste_delay_after_ms) =>
                onPatchSettings({ paste_delay_after_ms })
              }
              className="w-20 text-center font-mono tabular-nums"
            />
          </div>
        </SettingRow>

        <SettingRow
          title="Always-On Microphone"
          description="Keep the audio input stream open between recordings for zero start latency."
        >
          <Switch
            checked={settings.always_on_microphone}
            onCheckedChange={(checked) =>
              onPatchSettings({ always_on_microphone: checked })
            }
          />
        </SettingRow>

        <SettingRow
          title="Log Level"
          description="Detail written to the local rolling log files."
        >
          <Select
            value={settings.log_level}
            onValueChange={(value) => {
              if (value) {
                onPatchSettings({ log_level: value as LogLevel });
              }
            }}
          >
            <SelectTrigger className="w-36">
              <SelectValue>
                {settings.log_level === "error"
                  ? "Error"
                  : settings.log_level === "warn"
                    ? "Warn"
                    : settings.log_level === "info"
                      ? "Info"
                      : "Debug"}
              </SelectValue>
            </SelectTrigger>
            <SelectPopup>
              <SelectItem value="error">Error</SelectItem>
              <SelectItem value="warn">Warn</SelectItem>
              <SelectItem value="info">Info</SelectItem>
              <SelectItem value="debug">Debug</SelectItem>
            </SelectPopup>
          </Select>
        </SettingRow>
      </SettingsSection>
    </div>
  );
}
