declare global {
  interface Window {
    ipc?: {
      postMessage: (message: string) => void;
    };
    __hushReceive?: (payload: unknown) => void;
  }
}

export function postIpc(action: string, payload: Record<string, unknown> = {}): void {
  const body = JSON.stringify({ action, ...payload });
  if (window.ipc) {
    window.ipc.postMessage(body);
  }
}

export function subscribeHushMessages<T>(onMessage: (msg: T) => void): () => void {
  window.__hushReceive = (raw: unknown) => {
    try {
      const parsed = typeof raw === "string" ? (JSON.parse(raw) as T) : (raw as T);
      onMessage(parsed);
    } catch {
      // Ignore malformed IPC frames.
    }
  };
  return () => {
    if (window.__hushReceive) {
      delete window.__hushReceive;
    }
  };
}
