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
    win_left: isMac ? "Left Cmd" : isLinux ? "Left Super" : "Left Win",
    win_right: isMac ? "Right Cmd" : isLinux ? "Right Super" : "Right Win",
    space: "Space",
    escape: "Esc",
    esc: "Esc",
    enter: "Enter",
    tab: "Tab",
    backspace: "Backspace",
    delete: "Del",
    insert: "Ins",
    capslock: "Caps",
    pause: "Pause",
    printscreen: "PrtSc",
    scrolllock: "ScrLk",
    numlock: "NumLk",
    pageup: "PgUp",
    pagedown: "PgDn",
    semicolon: ";",
    equal: "=",
    comma: ",",
    minus: "-",
    period: ".",
    slash: "/",
    backquote: "`",
    bracketleft: "[",
    backslash: "\\",
    bracketright: "]",
    quote: "'",
    intlbackslash: "\\",
    numpad0: "Num 0",
    numpad1: "Num 1",
    numpad2: "Num 2",
    numpad3: "Num 3",
    numpad4: "Num 4",
    numpad5: "Num 5",
    numpad6: "Num 6",
    numpad7: "Num 7",
    numpad8: "Num 8",
    numpad9: "Num 9",
    numpad_multiply: "Num *",
    numpad_add: "Num +",
    numpad_separator: "Num ,",
    numpad_subtract: "Num -",
    numpad_decimal: "Num .",
    numpad_divide: "Num /",
    menu: "Menu",
    apps: "Menu",
    contextmenu: "Menu",
    clear: "Clear",
    sleep: "Sleep",
    help: "Help",
    select: "Select",
    print: "Print",
    execute: "Exec",
    oem_8: "OEM 8",
    browser_back: "Back",
    browser_forward: "Fwd",
    browser_refresh: "Refresh",
    browser_stop: "Stop",
    browser_search: "Search",
    browser_favorites: "Favs",
    browser_home: "Home",
    vol_mute: "Mute",
    vol_down: "Vol -",
    vol_up: "Vol +",
    media_next: "Next",
    media_prev: "Prev",
    media_stop: "Stop",
    media_play: "Play",
    launch_mail: "Mail",
    launch_media: "Media",
    launch_app1: "App 1",
    launch_app2: "App 2",
  };
  return shortcut
    .split("+")
    .map((p) => p.trim().toLowerCase())
    .filter(Boolean)
    .map((part) => {
      if (part in labelMap) return labelMap[part];
      if (part.startsWith("vk_0x") || part.startsWith("kc_0x")) {
        return `Key ${part.slice(5).toUpperCase()}`;
      }
      return part.toUpperCase();
    });
}
