import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ShortcutRecorder } from "./ShortcutRecorder";

let container: HTMLDivElement;
let root: Root;
const send = vi.fn((_message: string): void => {});
const props = {
  target: "transcribe" as const,
  value: "alt+space",
  defaultValue: "alt+space",
  nativeCaptureActive: true,
  capturedShortcut: null,
  onReset: () => {},
};

beforeEach(() => {
  vi.useFakeTimers();
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  send.mockReset();
  window.ipc = { postMessage: send };
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  act(() => root.render(<ShortcutRecorder {...props} />));
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
  delete window.ipc;
  vi.useRealTimers();
});

function start() {
  act(() => container.querySelector("button")!.click());
  expect(container.textContent).toContain("Press 1–3 keys");
  expect(messages()).toContainEqual({ action: "startShortcutCapture", target: "transcribe" });
}

function key(type: "keydown" | "keyup", code: string, keyValue = code, modifiers: KeyboardEventInit = {}) {
  act(() => window.dispatchEvent(new KeyboardEvent(type, {
    code, key: keyValue, bubbles: true, cancelable: true, ...modifiers,
  })));
}

function messages() {
  return send.mock.calls.map(([body]) => JSON.parse(body));
}

function expectCommit(shortcut: string) {
  act(() => vi.advanceTimersByTime(80));
  expect(messages().filter((msg) => msg.action === "commitShortcutCapture")).toEqual([
    { action: "commitShortcutCapture", target: "transcribe", shortcut },
  ]);
  expect(container.textContent).not.toContain("Press 1–3 keys");
}

// No native preview/completion arrives in these cases: the WebView must still save.
it("saves a single key on release when the native hook delivers nothing", () => {
  start();
  key("keydown", "KeyJ", "j");
  expect(messages()).toHaveLength(1);
  key("keyup", "KeyJ", "j");
  expectCommit("j");
});

it.each([
  ["alt", { altKey: true }],
  ["win", { metaKey: true }],
] as const)("recovers missing %s keydown from Space's modifier state", (modifier, flags) => {
  start();
  key("keydown", "Space", " ", flags);
  key("keyup", "Space", " ", flags);
  expectCommit(`${modifier}+space`);
});

it.each([
  ["AltLeft", "Alt", "alt"],
  ["MetaLeft", "Meta", "win"],
])("recovers a missing Space keydown after %s", (code, name, modifier) => {
  start();
  key("keydown", code, name);
  key("keyup", "Space", " ");
  expectCommit(`${modifier}+space`);
});

it.each(["alt_left", "win_left"])("combines native %s preview with WebView Space", (modifier) => {
  start();
  act(() => root.render(<ShortcutRecorder {...props} capturePreview={{
    target: "transcribe", shortcut: modifier,
  }} />));
  key("keydown", "Space", " ");
  key("keyup", "Space", " ");
  expectCommit(`${modifier.split("_")[0]}+space`);
});

it("does not let a partial native completion overwrite the WebView's modifier", () => {
  start();
  key("keydown", "AltLeft", "Alt");
  act(() => root.render(<ShortcutRecorder {...props} capturedShortcut={{
    target: "transcribe", shortcut: "space", nonce: 1,
  }} />));
  expectCommit("alt+space");
});

it("does not duplicate a modifier seen by both native and WebView capture", () => {
  start();
  key("keydown", "AltLeft", "Alt");
  act(() => root.render(<ShortcutRecorder {...props} capturePreview={{
    target: "transcribe", shortcut: "alt_left",
  }} />));
  key("keydown", "Space", " ", { altKey: true });
  key("keyup", "Space", " ", { altKey: true });
  expectCommit("alt+space");
});

it("saves a two-key chord on its first release and ignores remaining releases", () => {
  start();
  key("keydown", "ControlLeft", "Control");
  key("keydown", "KeyJ", "j");
  key("keyup", "KeyJ", "j");
  key("keyup", "ControlLeft", "Control");
  expectCommit("ctrl+j");
});

it("saves a three-key chord immediately on the third keydown", () => {
  start();
  key("keydown", "ControlLeft", "Control");
  key("keydown", "ShiftLeft", "Shift");
  key("keydown", "KeyJ", "j");
  expectCommit("ctrl+shift+j");
});

it("captures Alt+Space locally if it reaches the WebView", () => {
  start();
  key("keydown", "AltLeft", "Alt");
  key("keydown", "Space", " ");
  key("keyup", "Space", " ");
  expectCommit("alt+space");
});

it("strips the synthetic Ctrl paired with Right Alt", () => {
  start();
  key("keydown", "ControlLeft", "Control");
  key("keydown", "AltRight", "AltGraph");
  key("keyup", "ControlLeft", "Control");
  key("keyup", "AltRight", "AltGraph");
  expectCommit("alt_right");
});

it("replaces a synthetic native Ctrl preview when native capture recognizes AltGr", () => {
  start();
  act(() => root.render(<ShortcutRecorder {...props} capturePreview={{
    target: "transcribe", shortcut: "ctrl_left",
  }} />));
  act(() => root.render(<ShortcutRecorder {...props} capturePreview={{
    target: "transcribe", shortcut: "alt_right",
  }} capturedShortcut={{
    target: "transcribe", shortcut: "alt_right", nonce: 1,
  }} />));
  expectCommit("alt_right");
});

it("does not treat an inferred left Alt as separate from native right Alt", () => {
  start();
  key("keydown", "Space", " ", { altKey: true });
  act(() => root.render(<ShortcutRecorder {...props} capturedShortcut={{
    target: "transcribe", shortcut: "alt_right+space", nonce: 1,
  }} />));
  expectCommit("alt+space");
});

it("saves a native completion exactly once", () => {
  start();
  act(() => root.render(<ShortcutRecorder {...props} capturedShortcut={{
    target: "transcribe", shortcut: "win+j", nonce: 1,
  }} />));
  key("keyup", "KeyJ", "j");
  expectCommit("win+j");
});

it.each(["alt_left", "win_left"])("waits for Space keyup after native %s completion", (modifier) => {
  start();
  act(() => root.render(<ShortcutRecorder {...props} capturedShortcut={{
    target: "transcribe", shortcut: modifier, nonce: 1,
  }} />));
  expect(messages().some((msg) => msg.action === "commitShortcutCapture")).toBe(false);
  key("keyup", "Space", " ");
  expectCommit(`${modifier.split("_")[0]}+space`);
});

it("cancels on Escape without saving", () => {
  start();
  key("keydown", "Escape", "Escape");
  expect(messages()).toContainEqual({ action: "cancelShortcutCapture" });
  expect(messages().some((msg) => msg.action === "commitShortcutCapture")).toBe(false);
});

it("keeps a partially recorded chord across snapshot rerenders", () => {
  start();
  key("keydown", "ControlLeft", "Control");
  act(() => root.render(<ShortcutRecorder {...props} />));
  key("keydown", "KeyJ", "j");
  key("keyup", "KeyJ", "j");
  expectCommit("ctrl+j");
});

it("cancels a pending native completion when the recorder unmounts", () => {
  start();
  act(() => root.render(<ShortcutRecorder {...props} capturedShortcut={{
    target: "transcribe", shortcut: "alt+space", nonce: 1,
  }} />));
  act(() => root.render(null));
  act(() => vi.advanceTimersByTime(80));
  expect(messages()).toContainEqual({ action: "cancelShortcutCapture" });
  expect(messages().some((msg) => msg.action === "commitShortcutCapture")).toBe(false);
});

it("does not lose native completion when a duplicate WebView keydown arrives", () => {
  start();
  key("keydown", "Space", " ", { altKey: true });
  act(() => root.render(<ShortcutRecorder {...props} capturedShortcut={{
    target: "transcribe", shortcut: "alt+space", nonce: 1,
  }} />));
  key("keydown", "Space", " ", { altKey: true, repeat: true });
  expectCommit("alt+space");
});

it("recognizes Space when the OS event has no physical code", () => {
  start();
  key("keyup", "", " ", { metaKey: true });
  expectCommit("win+space");
});
