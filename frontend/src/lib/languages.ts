export interface LanguageOption {
  code: string;
  label: string;
}

export const LANGUAGES: LanguageOption[] = [
  { code: "en", label: "English" },
  { code: "es", label: "Spanish" },
  { code: "fr", label: "French" },
  { code: "de", label: "German" },
  { code: "it", label: "Italian" },
  { code: "pt", label: "Portuguese" },
  { code: "nl", label: "Dutch" },
  { code: "pl", label: "Polish" },
  { code: "ru", label: "Russian" },
  { code: "uk", label: "Ukrainian" },
  { code: "cs", label: "Czech" },
  { code: "sk", label: "Slovak" },
  { code: "hr", label: "Croatian" },
  { code: "sl", label: "Slovenian" },
  { code: "bg", label: "Bulgarian" },
  { code: "ro", label: "Romanian" },
  { code: "hu", label: "Hungarian" },
  { code: "el", label: "Greek" },
  { code: "fi", label: "Finnish" },
  { code: "sv", label: "Swedish" },
  { code: "da", label: "Danish" },
  { code: "et", label: "Estonian" },
  { code: "lv", label: "Latvian" },
  { code: "lt", label: "Lithuanian" },
  { code: "mt", label: "Maltese" },
  { code: "ja", label: "Japanese" },
  { code: "ko", label: "Korean" },
  { code: "zh", label: "Chinese" },
  { code: "hi", label: "Hindi" },
  { code: "ar", label: "Arabic" },
  { code: "tr", label: "Turkish" },
  { code: "vi", label: "Vietnamese" },
  { code: "id", label: "Indonesian" },
];

export function languageLabel(code: string): string {
  if (code === "auto") return "Auto-detect";
  return LANGUAGES.find((l) => l.code === code)?.label ?? code.toUpperCase();
}

export function formatBytes(bytes: number): string {
  if (bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB"];
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value >= 100 || unit <= 1 ? value.toFixed(0) : value.toFixed(1)} ${units[unit]}`;
}

export function formatDuration(ms: number): string {
  const totalSec = Math.max(0, Math.round(ms / 1000));
  const mins = Math.floor(totalSec / 60);
  const secs = totalSec % 60;
  if (mins === 0) return `${secs}s`;
  return `${mins}m ${secs.toString().padStart(2, "0")}s`;
}

export function formatTimestamp(iso: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  const now = new Date();
  const sameDay =
    date.getFullYear() === now.getFullYear() &&
    date.getMonth() === now.getMonth() &&
    date.getDate() === now.getDate();
  const timeStr = date.toLocaleTimeString([], {
    hour: "2-digit",
    minute: "2-digit",
  });
  if (sameDay) return `Today, ${timeStr}`;
  return `${date.toLocaleDateString([], { month: "short", day: "numeric" })}, ${timeStr}`;
}

export function formatShortcutParts(
  shortcut: string,
  platform: "windows" | "macos" | "linux" = "windows",
): string[] {
  if (!shortcut.trim()) return [];
  const isMac = platform === "macos";
  const isLinux = platform === "linux";
  const labelMap: Record<string, string> = {
    alt: isMac ? "Option" : "Alt",
    option: isMac ? "Option" : "Alt",
    alt_left: isMac ? "Left Option" : "Left Alt",
    alt_right: isMac ? "Right Option" : "Right Alt",
    ctrl: isMac ? "Control" : "Ctrl",
    ctrl_left: isMac ? "Left Control" : "Left Ctrl",
    ctrl_right: isMac ? "Right Control" : "Right Ctrl",
    shift: "Shift",
    shift_left: "Left Shift",
    shift_right: "Right Shift",
    win: isMac ? "Cmd" : isLinux ? "Super" : "Win",
    super: isMac ? "Cmd" : isLinux ? "Super" : "Win",
    cmd: isMac ? "Cmd" : isLinux ? "Super" : "Win",
    cmd_left: isMac ? "Left Cmd" : "Left Super",
    cmd_right: isMac ? "Right Cmd" : "Right Super",
    space: "Space",
    escape: "Esc",
    esc: "Esc",
    enter: "Enter",
    tab: "Tab",
    backspace: "Backspace",
    delete: "Del",
    insert: "Ins",
    capslock: "Caps",
  };
  return shortcut
    .split("+")
    .map((p) => p.trim().toLowerCase())
    .filter(Boolean)
    .map((part) => labelMap[part] ?? part.toUpperCase());
}
