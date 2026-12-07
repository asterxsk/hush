import { CircleHelp } from "lucide-react";
import type React from "react";
import {
  Tooltip,
  TooltipPopup,
  TooltipProvider,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import { cn } from "@/lib/utils";

interface SettingsSectionProps {
  title: string;
  description?: string;
  action?: React.ReactNode;
  children: React.ReactNode;
}

export function SettingsSection({
  title,
  description,
  action,
  children,
}: SettingsSectionProps): React.ReactElement {
  return (
    <section className="space-y-2.5">
      <div className="flex items-end justify-between gap-4 px-1">
        <div className="space-y-0.5">
          <h2 className="font-semibold text-sm text-foreground">{title}</h2>
          {description && (
            <p className="text-xs text-muted-foreground">{description}</p>
          )}
        </div>
        {action}
      </div>
      <div className="overflow-hidden rounded-xl border border-border bg-card divide-y divide-border">
        {children}
      </div>
    </section>
  );
}

interface SettingRowProps {
  title: string;
  description?: string;
  hint?: string;
  stacked?: boolean;
  disabled?: boolean;
  children: React.ReactNode;
}

export function SettingRow({
  title,
  description,
  hint,
  stacked = false,
  disabled = false,
  children,
}: SettingRowProps): React.ReactElement {
  return (
    <div
      className={cn(
        "px-4 py-3 transition-opacity",
        stacked
          ? "flex flex-col gap-3"
          : "flex items-center justify-between gap-4",
        disabled && "opacity-55",
      )}
    >
      <div className="min-w-0 flex-1 space-y-0.5">
        <div className="flex items-center gap-1.5">
          <span className="font-medium text-sm text-foreground">{title}</span>
          {hint && (
            <TooltipProvider>
              <Tooltip>
                <TooltipTrigger
                  type="button"
                  aria-label={`More info about ${title}`}
                  className="inline-flex size-4 items-center justify-center rounded-full text-muted-foreground hover:text-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
                >
                  <CircleHelp className="size-3.5" />
                </TooltipTrigger>
                <TooltipPopup side="top" className="max-w-xs text-xs leading-relaxed">
                  {hint}
                </TooltipPopup>
              </Tooltip>
            </TooltipProvider>
          )}
        </div>
        {description && (
          <p className="text-xs leading-relaxed text-muted-foreground">
            {description}
          </p>
        )}
      </div>
      <div className={cn(stacked ? "w-full" : "shrink-0 flex items-center gap-2")}>
        {children}
      </div>
    </div>
  );
}
