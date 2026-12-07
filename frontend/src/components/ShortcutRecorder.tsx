import { RotateCcw } from "lucide-react";
import type React from "react";
import { useCallback, useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Kbd, KbdGroup } from "@/components/ui/kbd";
import { postIpc } from "@/lib/ipc";
import { formatShortcutParts } from "@/lib/languages";
import type { Platform } from "@/lib/types";
import { cn } from "@/lib/utils";

interface ShortcutRecorderProps {
  target: "transcribe" | "cancel";
  value: string;
  defaultValue: string;
  platform?: Platform;
  capturedShortcut: { target: "transcribe" | "cancel"; shortcut: string | null; nonce: number } | null;
  onReset: () => void;
}

// Ensures only one ShortcutRecorder captures at a time across the page.
let activeCaptureCancel: (() => void) | null = null;

function soloModifierToken(code: string, key: string, platform: Platform): string | null {
  switch (code) {
    case "AltLeft":
      return "alt_left";
    case "AltRight":
      return "alt_right";
    case "ControlLeft":
      return "ctrl_left";
    case "ControlRight":
      return "ctrl_right";
    case "ShiftLeft":
      return "shift_left";
    case "ShiftRight":
      return "shift_right";
    case "MetaLeft":
    case "OSLeft":
      return platform === "macos" ? "cmd_left" : "win_left";
    case "MetaRight":
    case "OSRight":
      return platform === "macos" ? "cmd_right" : "win_right";
    default:
      break;
  }
  switch (key) {
    case "Alt":
      return "alt_left";
    case "AltGraph":
      return "alt_right";
    case "Control":
      return "ctrl_left";
    case "Shift":
      return "shift_left";
    case "Meta":
    case "OS":
      return platform === "macos" ? "cmd_left" : "win_left";
    default:
      return null;
  }
}

function isModifierEvent(e: KeyboardEvent): boolean {
  return (
    e.key === "Control" ||
    e.key === "Shift" ||
    e.key === "Alt" ||
    e.key === "AltGraph" ||
    e.key === "Meta" ||
    e.key === "OS" ||
    e.code === "ControlLeft" ||
    e.code === "ControlRight" ||
    e.code === "ShiftLeft" ||
    e.code === "ShiftRight" ||
    e.code === "AltLeft" ||
    e.code === "AltRight" ||
    e.code === "MetaLeft" ||
    e.code === "MetaRight" ||
    e.code === "OSLeft" ||
    e.code === "OSRight"
  );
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
  capturedShortcut,
  onReset,
}: ShortcutRecorderProps): React.ReactElement {
  const [capturing, setCapturing] = useState(false);
  const buttonRef = useRef<HTMLButtonElement | null>(null);
  const capturingRef = useRef(false);

  const stopLocalCapture = useCallback(() => {
    capturingRef.current = false;
    setCapturing(false);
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

    const heldMods = new Set<string>();
    let pendingSoloMod: { code: string; token: string } | null = null;
    let sawNonMod = false;

    const onKeyDown = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();

      if (e.key === "Escape" || e.code === "Escape") {
        cancelCapture();
        return;
      }

      if (isModifierEvent(e)) {
        const modId = e.code || e.key;
        const alreadyHeld = heldMods.has(modId);
        heldMods.add(modId);
        if (!alreadyHeld) {
          if (heldMods.size === 1) {
            const solo = soloModifierToken(e.code, e.key, platform);
            pendingSoloMod = solo ? { code: modId, token: solo } : null;
          } else {
            pendingSoloMod = null;
          }
        }
        return;
      }

      if (e.repeat) return;

      const token = eventToShortcutToken(e);
      if (!token) return;

      sawNonMod = true;
      pendingSoloMod = null;
      const parts: string[] = [];
      if (e.ctrlKey) parts.push("ctrl");
      if (e.altKey) parts.push("alt");
      if (e.shiftKey) parts.push("shift");
      if (e.metaKey) parts.push(platform === "macos" ? "cmd" : platform === "linux" ? "super" : "win");
      parts.push(token);
      commitCapture(parts.join("+"));
    };

    const onKeyUp = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();

      if (isModifierEvent(e)) {
        const modId = e.code || e.key;
        heldMods.delete(modId);
        if (!sawNonMod && pendingSoloMod && pendingSoloMod.code === modId) {
          const soloToken = pendingSoloMod.token;
          pendingSoloMod = null;
          commitCapture(soloToken);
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
  }, [capturing, platform, cancelCapture, commitCapture]);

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
    setCapturing(true);
    buttonRef.current?.blur();
    postIpc("startShortcutCapture", { target });
  };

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
            ? "border-ring bg-accent text-foreground animate-pulse"
            : "border-input bg-background/80 text-foreground hover:bg-accent/50",
        )}
        title={capturing ? "Press your desired key or shortcut (Esc to cancel)" : "Click to change shortcut"}
      >
        {capturing ? (
          <span className="text-muted-foreground">Press keys…</span>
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
