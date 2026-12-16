import { invoke } from "@tauri-apps/api/core";

interface BufferEvent {
  additionalData?: { yeahshotFrame?: string };
  getBuffer(): ArrayBuffer;
}

interface Host {
  addEventListener(type: "sharedbufferreceived", fn: (event: BufferEvent) => void): void;
  releaseBuffer(buffer: ArrayBuffer): void;
}

const host = (window as Window & { chrome?: { webview?: Host } }).chrome?.webview;
const waiting = new Map<string, (buffer: ArrayBuffer | null) => void>();

// A delayed reply may arrive after cancellation or a transport fallback.
// Always release the mapping, even when there is no longer a consumer.
if (host?.releaseBuffer && host.addEventListener) {
  host.addEventListener("sharedbufferreceived", (event) => {
    const key = event.additionalData?.yeahshotFrame;
    if (typeof key !== "string") return;
    const buffer = event.getBuffer();
    try {
      waiting.get(key)?.(buffer);
    } finally {
      host.releaseBuffer(buffer);
    }
  });
}

function shared(id: number, length: number, signal: AbortSignal): Promise<ArrayBuffer | null> {
  if (!host?.releaseBuffer || !host.addEventListener || signal.aborted || waiting.has(String(id))) {
    return Promise.resolve(null);
  }
  return new Promise((resolve) => {
    const key = String(id);
    const cancel = () => finish(null);
    const timer = window.setTimeout(cancel, 250);
    function finish(buffer: ArrayBuffer | null) {
      if (waiting.get(key) !== finish) return;
      waiting.delete(key);
      window.clearTimeout(timer);
      signal.removeEventListener("abort", cancel);
      // Copy only valid pixels, synchronously before releaseBuffer. Nested
      // captures and the color picker outlive the read-only mapping.
      if (buffer && buffer.byteLength === length) {
        try {
          resolve(buffer.slice(0));
          return;
        } catch {
          // A failed allocation must not leave the waiter pending.
        }
      }
      resolve(null);
    }
    waiting.set(key, finish);
    signal.addEventListener("abort", cancel, { once: true });
    void invoke<boolean>("post_capture_frame", { sessionId: id })
      .then((posted) => { if (!posted) cancel(); }, cancel);
  });
}

export async function fetchFrame(id: number, length: number, signal: AbortSignal) {
  const buffer = await shared(id, length, signal);
  if (signal.aborted) throw new DOMException("Cancelled", "AbortError");
  if (buffer) return buffer;
  const response = await fetch(`http://capture.localhost/frame/${id}`, { cache: "no-store", signal });
  if (!response.ok) throw new Error(`HTTP ${response.status}`);
  return response.arrayBuffer();
}
