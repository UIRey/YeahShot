import { invoke } from "@tauri-apps/api/core";

interface BufferEvent {
  additionalData?: { yeahshotFrame?: string; lease?: string };
  getBuffer(): ArrayBuffer;
}

interface Host {
  addEventListener(type: "sharedbufferreceived", fn: (event: BufferEvent) => void): void;
  releaseBuffer(buffer: ArrayBuffer): void;
}

const host = (window as Window & { chrome?: { webview?: Host } }).chrome?.webview;
const leased = new WeakSet<ArrayBuffer>();
const tokens = new WeakMap<ArrayBuffer, string>();
function release(buffer: ArrayBuffer) {
  host?.releaseBuffer(buffer);
  const token = tokens.get(buffer);
  tokens.delete(buffer);
  // Never recycle a mapping if the host did not detach the ArrayBuffer.
  if (token && buffer.byteLength === 0) {
    void invoke("release_capture_mapping", { token }).catch(() => {});
  }
}
const waiting = new Map<string, (buffer: ArrayBuffer | null) => void>();

// A delayed reply may arrive after cancellation or a transport fallback.
// Always release the mapping, even when there is no longer a consumer.
if (host?.releaseBuffer && host.addEventListener) {
  host.addEventListener("sharedbufferreceived", (event) => {
    const key = event.additionalData?.yeahshotFrame;
    if (typeof key !== "string") return;
    const buffer = event.getBuffer();
    if (event.additionalData?.lease) tokens.set(buffer, event.additionalData.lease);
    try {
      waiting.get(key)?.(buffer);
    } finally {
      if (!leased.has(buffer)) release(buffer);
    }
  });
}

function shared(id: number, length: number, signal: AbortSignal, borrow: boolean): Promise<ArrayBuffer | null> {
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
      // Borrowers retain the read-only mapping until the last layer using it retires.
      // Other callers always receive a private copy.
      if (buffer && buffer.byteLength === length) {
        try {
          if (borrow) {
            leased.add(buffer);
            signal.addEventListener("abort", () => {
              if (leased.delete(buffer)) release(buffer);
            }, {once: true});
            resolve(buffer);
          } else {
            resolve(buffer.slice(0));
          }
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

export async function fetchFrame(id: number, length: number, signal: AbortSignal, borrow = false) {
  const buffer = await shared(id, length, signal, borrow);
  if (signal.aborted) throw new DOMException("Cancelled", "AbortError");
  if (buffer) return buffer;
  const response = await fetch(`http://capture.localhost/frame/${id}`, { cache: "no-store", signal });
  if (!response.ok) throw new Error(`HTTP ${response.status}`);
  return response.arrayBuffer();
}
