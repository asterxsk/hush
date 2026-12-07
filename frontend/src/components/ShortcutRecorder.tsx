import { RotateCcw } from "lucide-react";
import type React from "react";
import { useEffect, useState } from "react";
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

export function ShortcutRecorder({
  target,
  value,
  defaultValue,
  platform = "windows",
  capturedShortcut,
  onReset,
}: ShortcutRecorderProps): React.ReactElement {
  const [capturing, setCapturing] = useState(false);

  useEffect(() => {
    if (!capturedShortcut) return;
    if (capturedShortcut.target === target) {
      setCapturing(false);
    }
  }, [capturedShortcut, target]);

  const startCapture = () => {
    setCapturing(true);
    postIpc("startShortcutCapture", { target });
  };

  const cancelCapture = () => {
    setCapturing(false);
    postIpc("cancelShortcutCapture");
  };

  const parts = formatShortcutParts(value, platform);
  const isDefault = value.toLowerCase() === defaultValue.toLowerCase();

  return (
    <div className="flex items-center gap-1.5">
      <button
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
