import { Minus, X } from "lucide-react";
import type React from "react";
import { postIpc } from "@/lib/ipc";

export function HushMark({ className = "size-5" }: { className?: string }): React.ReactElement {
  return (
    <svg
      aria-hidden="true"
      className={className}
      fill="none"
      viewBox="0 0 64 64"
    >
      <rect
        x="4"
        y="4"
        width="56"
        height="56"
        rx="16"
        className="fill-neutral-900 stroke-neutral-700/80 dark:fill-neutral-900 dark:stroke-neutral-700/60"
        strokeWidth="2.5"
      />
      <rect x="20" y="25" width="4" height="14" rx="2" className="fill-neutral-400" />
      <rect x="27" y="18" width="4" height="28" rx="2" className="fill-neutral-50" />
      <rect x="34" y="22" width="4" height="20" rx="2" className="fill-neutral-50" />
      <rect x="41" y="27" width="4" height="10" rx="2" className="fill-neutral-400" />
    </svg>
  );
}

interface TitleBarProps {
  title: string;
  rightSlot?: React.ReactNode;
  hideMinimize?: boolean;
}

export function TitleBar({
  title,
  rightSlot,
  hideMinimize = false,
}: TitleBarProps): React.ReactElement {
  return (
    <header className="flex h-10 shrink-0 items-center justify-between border-b border-border bg-sidebar/70 pl-3.5 pr-1 select-none">
      <div
        className="flex min-w-0 flex-1 items-center gap-2.5 h-full cursor-default"
        onMouseDown={(e) => {
          if (e.button === 0 && e.detail === 1) {
            postIpc("dragWindow");
          }
        }}
      >
        <HushMark className="size-5 shrink-0" />
        <span className="truncate font-semibold text-sm tracking-tight text-foreground">
          {title}
        </span>
      </div>

      <div className="flex items-center gap-1.5">
        {rightSlot}
        {!hideMinimize && (
          <button
            type="button"
            aria-label="Minimize window"
            onClick={() => postIpc("minimizeWindow")}
            className="inline-flex size-8 items-center justify-center rounded-md text-muted-foreground transition-colors hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          >
            <Minus className="size-3.5" />
          </button>
        )}
        <button
          type="button"
          aria-label="Close window"
          onClick={() => postIpc("closeWindow")}
          className="inline-flex size-8 items-center justify-center rounded-md text-muted-foreground transition-colors hover:bg-destructive/15 hover:text-destructive-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        >
          <X className="size-3.5" />
        </button>
      </div>
    </header>
  );
}
