import { RotateCcw } from "lucide-react";
import type React from "react";
import { useCallback, useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Kbd, KbdGroup } from "@/components/ui/kbd";
import { postIpc } from "@/lib/ipc";
import { formatShortcutParts } from "@/lib/languages";
import type { Platform } from "@/lib/types";
import { cn } from "@/lib/utils";

const MAX_SHORTCUT_KEYS = 3;

interface ShortcutRecorderProps {
  target: "transcribe" | "cancel";
  value: string;
  defaultValue: string;
  platform?: Platform;
  nativeCaptureActive?: boolean;
  capturePreview?: { target: "transcribe" | "cancel"; shortcut: string } | null;
  capturedShortcut: { target: "transcribe" | "cancel"; shortcut: string | null; nonce: number } | null;
  onReset: () => void;
}

// Ensures only one ShortcutRecorder captures at a time across the page.
let activeCaptureCancel: (() => void) | null = null;

interface ChordKey {
  id: string;
  soloToken: string;
  comboToken: string;
  modFamily: "ctrl" | "alt" | "shift" | "win" | null;
  sortRank: number;
}

function eventToChordKey(e: KeyboardEvent, platform: Platform): ChordKey | null {
  const winToken = platform === "macos" ? "cmd" : platform === "linux" ? "super" : "win";
  const winLeft = platform === "macos" ? "cmd_left" : "win_left";
  const winRight = platform === "macos" ? "cmd_right" : "win_right";

  switch (e.code) {
    case "ControlLeft":
      return { id: "ControlLeft", soloToken: "ctrl_left", comboToken: "ctrl", modFamily: "ctrl", sortRank: 0 };
    case "ControlRight":
      return { id: "ControlRight", soloToken: "ctrl_right", comboToken: "ctrl", modFamily: "ctrl", sortRank: 0 };
    case "AltLeft":
      return { id: "AltLeft", soloToken: "alt_left", comboToken: "alt", modFamily: "alt", sortRank: 1 };
    case "AltRight":
      return { id: "AltRight", soloToken: "alt_right", comboToken: "alt", modFamily: "alt", sortRank: 1 };
    case "ShiftLeft":
      return { id: "ShiftLeft", soloToken: "shift_left", comboToken: "shift", modFamily: "shift", sortRank: 2 };
    case "ShiftRight":
      return { id: "ShiftRight", soloToken: "shift_right", comboToken: "shift", modFamily: "shift", sortRank: 2 };
    case "MetaLeft":
    case "OSLeft":
      return { id: "MetaLeft", soloToken: winLeft, comboToken: winToken, modFamily: "win", sortRank: 3 };
    case "MetaRight":
    case "OSRight":
      return { id: "MetaRight", soloToken: winRight, comboToken: winToken, modFamily: "win", sortRank: 3 };
    default:
      break;
  }

  switch (e.key) {
    case "Control":
      return { id: "ControlLeft", soloToken: "ctrl_left", comboToken: "ctrl", modFamily: "ctrl", sortRank: 0 };
    case "Alt":
      return { id: "AltLeft", soloToken: "alt_left", comboToken: "alt", modFamily: "alt", sortRank: 1 };
    case "AltGraph":
      return { id: "AltRight", soloToken: "alt_right", comboToken: "alt", modFamily: "alt", sortRank: 1 };
    case "Shift":
      return { id: "ShiftLeft", soloToken: "shift_left", comboToken: "shift", modFamily: "shift", sortRank: 2 };
    case "Meta":
    case "OS":
      return { id: "MetaLeft", soloToken: winLeft, comboToken: winToken, modFamily: "win", sortRank: 3 };
    default:
      break;
  }

  const token = eventToShortcutToken(e);
  if (!token) return null;
  return {
    id: e.code || token,
    soloToken: token,
    comboToken: token,
    modFamily: null,
    sortRank: 4,
  };
}

function formatChordKeys(chord: ChordKey[]): string | null {
  if (chord.length === 0) return null;
  const ordered = [...chord].slice(0, MAX_SHORTCUT_KEYS).sort((a, b) => a.sortRank - b.sortRank);
  if (ordered.length === 1) {
    return ordered[0].soloToken;
  }
  const familyCounts = new Map<string, number>();
  for (const item of ordered) {
    if (item.modFamily) {
      familyCounts.set(item.modFamily, (familyCounts.get(item.modFamily) ?? 0) + 1);
    }
  }
  const parts: string[] = [];
  for (const item of ordered) {
    const tok =
      item.modFamily && (familyCounts.get(item.modFamily) ?? 0) > 1
        ? item.soloToken
        : item.comboToken;
    if (!parts.includes(tok)) {
      parts.push(tok);
    }
  }
  return parts.length > 0 ? parts.join("+") : null;
}

function eventToShortcutToken(e: KeyboardEvent): string | null {
  const { code } = e;
  if (code.startsWith("Key") && code.length === 4) {
    return code.slice(3).toLowerCase();
  }
  if (code.startsWith("Digit") && code.length === 6) {
    return code.slice(5);
  }
  if (/^F([1-9]|1[0-9]|2[0-4])$/.test(code)) {
    return code.toLowerCase();
  }
  if (/^Numpad[0-9]$/.test(code)) {
    return code.toLowerCase();
  }
  const codeMap: Record<string, string> = {
    Space: "space",
    Escape: "escape",
    Enter: "enter",
    NumpadEnter: "enter",
    Tab: "tab",
    Backspace: "backspace",
    Delete: "delete",
    Insert: "insert",
    Home: "home",
    End: "end",
    PageUp: "pageup",
    PageDown: "pagedown",
    ArrowUp: "up",
    ArrowDown: "down",
    ArrowLeft: "left",
    ArrowRight: "right",
    Pause: "pause",
    PrintScreen: "printscreen",
    ScrollLock: "scrolllock",
    NumLock: "numlock",
    CapsLock: "capslock",
    ContextMenu: "menu",
    Semicolon: "semicolon",
    Equal: "equal",
    Comma: "comma",
    Minus: "minus",
    Period: "period",
    Slash: "slash",
    Backquote: "backquote",
    BracketLeft: "bracketleft",
    Backslash: "backslash",
    BracketRight: "bracketright",
    Quote: "quote",
    IntlBackslash: "intlbackslash",
    NumpadMultiply: "numpad_multiply",
    NumpadAdd: "numpad_add",
    NumpadSubtract: "numpad_subtract",
    NumpadDecimal: "numpad_decimal",
    NumpadDivide: "numpad_divide",
    AudioVolumeMute: "vol_mute",
    AudioVolumeDown: "vol_down",
    AudioVolumeUp: "vol_up",
    MediaTrackNext: "media_next",
    MediaTrackPrevious: "media_prev",
    MediaStop: "media_stop",
    MediaPlayPause: "media_play",
    BrowserBack: "browser_back",
    BrowserForward: "browser_forward",
    BrowserRefresh: "browser_refresh",
    BrowserStop: "browser_stop",
    BrowserSearch: "browser_search",
    BrowserFavorites: "browser_favorites",
    BrowserHome: "browser_home",
  };
  if (code in codeMap) {
    return codeMap[code];
  }
  const key = e.key.toLowerCase();
  if (key.length === 1 && /^[a-z0-9]$/.test(key)) {
    return key;
  }
  return null;
}

export function ShortcutRecorder({
  target,
  value,
  defaultValue,
  platform = "windows",
  nativeCaptureActive = false,
  capturePreview = null,
  capturedShortcut,
  onReset,
}: ShortcutRecorderProps): React.ReactElement {
  const [capturing, setCapturing] = useState(false);
  const [localPreview, setLocalPreview] = useState<string | null>(null);
  const buttonRef = useRef<HTMLButtonElement | null>(null);
  const capturingRef = useRef(false);

  const stopLocalCapture = useCallback(() => {
    capturingRef.current = false;
    setCapturing(false);
    setLocalPreview(null);
  }, []);

  const cancelCapture = useCallback(() => {
    if (!capturingRef.current) return;
    stopLocalCapture();
    if (activeCaptureCancel === cancelCapture) {
      activeCaptureCancel = null;
    }
    postIpc("cancelShortcutCapture");
  }, [stopLocalCapture]);

  const commitCapture = useCallback(
    (shortcut: string) => {
      if (!capturingRef.current) return;
      stopLocalCapture();
      if (activeCaptureCancel === cancelCapture) {
        activeCaptureCancel = null;
      }
      postIpc("commitShortcutCapture", { target, shortcut });
    },
    [cancelCapture, stopLocalCapture, target],
  );

  useEffect(() => {
    if (!capturedShortcut) return;
    if (capturedShortcut.target === target && capturingRef.current) {
      stopLocalCapture();
      if (activeCaptureCancel === cancelCapture) {
        activeCaptureCancel = null;
      }
    }
  }, [capturedShortcut, target, stopLocalCapture, cancelCapture]);

  useEffect(() => {
    if (!capturing) return;

    const chord: ChordKey[] = [];
    let lastLeftCtrlTs = -1;
    let altGrPairedCtrl = false;

    const onKeyDown = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();

      // When the native OS keyboard hook is active (always on Windows, and on macOS/Linux
      // when permissions/X11 are available), let the native hook own shortcut capture so
      // OS-intercepted chords (Alt+Space, Win+Space, Win+J, Right Alt) never get truncated
      // by WebView2.
      if (nativeCaptureActive) {
        return;
      }

      if ((e.key === "Escape" || e.code === "Escape") && chord.length === 0) {
        cancelCapture();
        return;
      }

      const item = eventToChordKey(e, platform);
      if (!item) return;

      // Strip synthetic ControlLeft emitted by Windows AltGr layouts right before AltRight.
      if (item.id === "ControlLeft" && !chord.some((k) => k.id === "ControlLeft")) {
        lastLeftCtrlTs = e.timeStamp;
      } else if (
        item.id === "AltRight" &&
        (e.key === "AltGraph" || (lastLeftCtrlTs >= 0 && Math.abs(e.timeStamp - lastLeftCtrlTs) <= 15))
      ) {
        const idx = chord.findIndex((k) => k.id === "ControlLeft");
        if (idx >= 0) {
          chord.splice(idx, 1);
          altGrPairedCtrl = true;
        }
        lastLeftCtrlTs = -1;
      }

      if (chord.some((k) => k.id === item.id)) {
        return;
      }
      if (chord.length >= MAX_SHORTCUT_KEYS) {
        return;
      }

      chord.push(item);
      const formatted = formatChordKeys(chord);
      if (chord.length >= MAX_SHORTCUT_KEYS) {
        if (formatted) {
          commitCapture(formatted);
        }
      } else {
        setLocalPreview(formatted);
      }
    };

    const onKeyUp = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();

      if (nativeCaptureActive) {
        return;
      }

      const item = eventToChordKey(e, platform);
      if (!item) return;

      if (item.id === "ControlLeft" && altGrPairedCtrl) {
        altGrPairedCtrl = false;
        lastLeftCtrlTs = -1;
        return;
      }

      if (chord.length > 0 && chord.some((k) => k.id === item.id)) {
        const formatted = formatChordKeys(chord);
        if (formatted) {
          commitCapture(formatted);
        }
      }
    };

    const onMouseDown = (e: MouseEvent) => {
      if (buttonRef.current && e.target instanceof Node && !buttonRef.current.contains(e.target)) {
        cancelCapture();
      }
    };

    const onBlur = () => {
      cancelCapture();
    };

    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("keyup", onKeyUp, true);
    document.addEventListener("mousedown", onMouseDown, true);
    window.addEventListener("blur", onBlur);

    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("keyup", onKeyUp, true);
      document.removeEventListener("mousedown", onMouseDown, true);
      window.removeEventListener("blur", onBlur);
    };
  }, [capturing, nativeCaptureActive, platform, cancelCapture, commitCapture]);

  useEffect(() => {
    return () => {
      if (capturingRef.current) {
        capturingRef.current = false;
        if (activeCaptureCancel === cancelCapture) {
          activeCaptureCancel = null;
        }
        postIpc("cancelShortcutCapture");
      }
    };
  }, [cancelCapture]);

  const startCapture = () => {
    if (activeCaptureCancel && activeCaptureCancel !== cancelCapture) {
      activeCaptureCancel();
    }
    activeCaptureCancel = cancelCapture;
    capturingRef.current = true;
    setLocalPreview(null);
    setCapturing(true);
    buttonRef.current?.blur();
    postIpc("startShortcutCapture", { target });
  };

  const activePreviewShortcut = capturing
    ? (capturePreview && capturePreview.target === target ? capturePreview.shortcut : localPreview)
    : null;
  const previewParts = activePreviewShortcut
    ? formatShortcutParts(activePreviewShortcut, platform)
    : [];
  const parts = formatShortcutParts(value, platform);
  const isDefault = value.toLowerCase() === defaultValue.toLowerCase();

  return (
    <div className="flex items-center gap-1.5">
      <button
        ref={buttonRef}
        type="button"
        onClick={() => (capturing ? cancelCapture() : startCapture())}
        className={cn(
          "inline-flex h-8 min-w-36 items-center justify-center rounded-lg border px-2.5 text-xs font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
          capturing
            ? "border-ring bg-accent text-foreground"
            : "border-input bg-background/80 text-foreground hover:bg-accent/50",
        )}
        title={
          capturing
            ? "Press any 1–3 keys together (Esc to cancel)"
            : "Click to change shortcut (any 1–3 keys)"
        }
      >
        {capturing ? (
          previewParts.length > 0 ? (
            <KbdGroup>
              {previewParts.map((part, idx) => (
                <span key={`${part}-${idx}`} className="inline-flex items-center gap-1">
                  {idx > 0 && <span className="text-muted-foreground text-[11px]">+</span>}
                  <Kbd className="px-1.5 font-mono text-[11px]">{part}</Kbd>
                </span>
              ))}
              {previewParts.length < MAX_SHORTCUT_KEYS && (
                <span className="text-muted-foreground text-[11px] ml-0.5">+ …</span>
              )}
            </KbdGroup>
          ) : (
            <span className="text-muted-foreground animate-pulse">Press 1–3 keys…</span>
          )
        ) : parts.length > 0 ? (
          <KbdGroup>
            {parts.map((part, idx) => (
              <span key={`${part}-${idx}`} className="inline-flex items-center gap-1">
                {idx > 0 && <span className="text-muted-foreground text-[11px]">+</span>}
                <Kbd className="px-1.5 font-mono text-[11px]">{part}</Kbd>
              </span>
            ))}
          </KbdGroup>
        ) : (
          <span className="text-muted-foreground">Unassigned</span>
        )}
      </button>

      {!isDefault && (
        <Button
          variant="ghost"
          size="icon-sm"
          onClick={onReset}
          title={`Reset to ${formatShortcutParts(defaultValue, platform).join("+")}`}
          aria-label="Reset shortcut to default"
        >
          <RotateCcw className="size-3.5" />
        </Button>
      )}
    </div>
  );
}
