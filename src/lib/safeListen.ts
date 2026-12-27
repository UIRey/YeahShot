import { listen, type EventCallback, type UnlistenFn } from "@tauri-apps/api/event";

/**
 * Safe wrapper around Tauri's `listen` that degrades to a no-op unlisten
 * when running inside minimal headless browser test harnesses where
 * `window.__TAURI_INTERNALS__.transformCallback` is not stubbed.
 */
export function safeListen<T>(event: string, handler: EventCallback<T>): Promise<UnlistenFn> {
  const internals =
    typeof window !== "undefined"
      ? (window as unknown as { __TAURI_INTERNALS__?: { transformCallback?: unknown } })
          .__TAURI_INTERNALS__
      : undefined;
  if (!internals || typeof internals.transformCallback !== "function") {
    return Promise.resolve(() => {});
  }
  return listen<T>(event, handler).catch(() => () => {});
}
