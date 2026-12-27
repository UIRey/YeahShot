import { useEffect, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import { safeListen as listen } from "./safeListen";
import { formatKeyEventToShortcut } from "./shortcut";
import type { HotkeySettings, SettingsDto } from "./types";

function normalizeShortcut(raw?: string | null): string {
  if (!raw) return "";
  return raw
    .split("+")
    .map((p) => p.trim().toLowerCase())
    .filter(Boolean)
    .join("+");
}

/**
 * Window-level fallback hotkey listener for floating/auxiliary YeahShot windows
 * (TextFloat, Pin, StagedTray, Settings, Clipboard).
 *
 * When focus is inside a WebView2 window owned by YeahShot, if the OS-level hook did not
 * swallow the shortcut (e.g. `strict_hotkey_hook` disabled, WebView2 accelerator focus,
 * or Windows hook timeout), this bridge still intercepts the user's configured capture
 * shortcuts cleanly without double-firing (backend debounces within 220ms).
 */
export function useCaptureHotkeys(disabled = false): void {
  const hotkeysRef = useRef<HotkeySettings | null>(null);
  const disabledRef = useRef(disabled);
  disabledRef.current = disabled;

  useEffect(() => {
    if (
      typeof window === "undefined" ||
      !(window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__
    ) {
      return;
    }
    let active = true;
    const refresh = () => {
      void invoke<SettingsDto | null>("get_settings")
        .then((s) => {
          if (active && s?.hotkeys) hotkeysRef.current = s.hotkeys;
        })
        .catch(() => {});
    };
    refresh();
    const unlistenPromise = listen("settings-updated", () => {
      if (active) refresh();
    });

    const onKeyDown = (e: KeyboardEvent) => {
      if (disabledRef.current || e.isComposing || e.repeat) return;
      const target = e.target instanceof Element ? e.target : null;
      // Preserve typing/editing shortcuts but let function keys work in focused controls.
      if (target?.closest("input,textarea,select,[contenteditable=true]") &&
          !/^F(?:[1-9]|1\d|2[0-4])$/.test(e.key)) return;
      const hk = hotkeysRef.current;
      if (!hk) return;
      const pressed = normalizeShortcut(formatKeyEventToShortcut(e));
      if (!pressed) return;

      let mode: string | null = null;
      if (pressed === normalizeShortcut(hk.screenshotCapture)) {
        mode = "screenshot";
      } else if (pressed === normalizeShortcut(hk.translateCapture)) {
        mode = "translate";
      } else if (pressed === normalizeShortcut(hk.colorPicker)) {
        mode = "color_picker";
      } else if (pressed === normalizeShortcut(hk.repeatTranslate)) {
        mode = "repeat_translate";
      } else if (pressed === normalizeShortcut(hk.clipboardTranslate)) {
        mode = "clipboard_translate";
      } else if (pressed === normalizeShortcut(hk.clipboardHistory)) {
        mode = "clipboard_history";
      }

      if (mode) {
        e.preventDefault();
        e.stopPropagation();
        void invoke("capture_hotkey", { mode }).catch(err => console.warn("Capture shortcut failed", err));
      }
    };

    window.addEventListener("keydown", onKeyDown, true);
    return () => {
      active = false;
      window.removeEventListener("keydown", onKeyDown, true);
      void unlistenPromise.then((off) => off()).catch(() => {});
    };
  }, []);
}
