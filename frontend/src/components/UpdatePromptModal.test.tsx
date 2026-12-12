import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { DesktopRelease, UpdateState } from "@/lib/types";
import { UpdatePromptModal } from "./UpdatePromptModal";

let container: HTMLDivElement;
let root: Root;
const send = vi.fn((_message: string): void => {});

const sampleRelease: DesktopRelease = {
  version: "0.2.1",
  tag: "v0.2.1",
  published_at: "2026-12-12T10:00:00Z",
  notes: "## What's New\n- Update popup on all platforms\n- Hold pill for Accessibility settings",
  asset_name: "Hush-Setup-0.2.1.exe",
  asset_url: "https://example.com/Hush-Setup-0.2.1.exe",
  asset_bytes: 25 * 1024 * 1024,
  sha256: "abc123",
  html_url: "https://github.com/asterxsk/hush/releases/tag/v0.2.1",
};

function makeUpdate(overrides: Partial<UpdateState> = {}): UpdateState {
  return {
    phase: "available",
    installed: "0.2.0",
    has_update: true,
    latest: sampleRelease,
    releases: [sampleRelease],
    selected_version: "0.2.1",
    downloading: false,
    progress: 0,
    received_bytes: 0,
    total_bytes: sampleRelease.asset_bytes,
    downloaded_path: null,
    downloaded_version: null,
    message: null,
    ...overrides,
  };
}

function messages() {
  return send.mock.calls.map(([body]) => JSON.parse(body));
}

beforeEach(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  send.mockReset();
  window.ipc = { postMessage: send };
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
  delete window.ipc;
});

it("renders nothing when no update is available", () => {
  act(() =>
    root.render(
      <UpdatePromptModal
        update={makeUpdate({ has_update: false, phase: "current" })}
        onDismiss={() => {}}
      />,
    ),
  );
  expect(container.querySelector('[role="dialog"]')).toBeNull();
});

it("prompts to update and sends downloadUpdate when Update now is clicked", () => {
  const onDismiss = vi.fn();
  act(() =>
    root.render(
      <UpdatePromptModal update={makeUpdate()} onDismiss={onDismiss} />,
    ),
  );
  const dialog = container.querySelector('[role="dialog"]');
  expect(dialog).not.toBeNull();
  expect(dialog?.textContent).toContain("Update available");
  expect(dialog?.textContent).toContain("v0.2.1");
  expect(dialog?.textContent).toContain("v0.2.0");

  const updateBtn = Array.from(container.querySelectorAll("button")).find(
    (b) => b.textContent?.includes("Update now"),
  );
  expect(updateBtn).toBeDefined();
  act(() => updateBtn!.click());
  expect(messages()).toContainEqual({
    action: "downloadUpdate",
    version: "0.2.1",
  });
});

it("shows Install button once downloaded and triggers installUpdate", () => {
  act(() =>
    root.render(
      <UpdatePromptModal
        update={makeUpdate({
          downloaded_path: "C:\\tmp\\Hush-Setup-0.2.1.exe",
          downloaded_version: "0.2.1",
          progress: 1,
        })}
        onDismiss={() => {}}
      />,
    ),
  );
  const installBtn = Array.from(container.querySelectorAll("button")).find(
    (b) => b.textContent?.includes("Install v0.2.1"),
  );
  expect(installBtn).toBeDefined();
  act(() => installBtn!.click());
  expect(messages()).toContainEqual({ action: "installUpdate" });
});

it("dismisses when Later is clicked or Escape is pressed", () => {
  const onDismiss = vi.fn();
  act(() =>
    root.render(
      <UpdatePromptModal update={makeUpdate()} onDismiss={onDismiss} />,
    ),
  );
  const laterBtn = Array.from(container.querySelectorAll("button")).find(
    (b) => b.textContent?.trim() === "Later",
  );
  act(() => laterBtn!.click());
  expect(onDismiss).toHaveBeenCalledTimes(1);

  act(() =>
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" })),
  );
  expect(onDismiss).toHaveBeenCalledTimes(2);
});
