import { useState, useEffect } from "react";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { LiquidGlassSurface } from "./LiquidGlassSurface";
type Frame = {
  rgba: Uint8ClampedArray;
  x: number;
  y: number;
  width: number;
  height: number;
  w: number;
  h: number;
};
export function FloatingGlass() {
  const [frame, set] = useState<Frame>(),
    [rect, move] = useState<{
      x: number;
      y: number;
      width: number;
      height: number;
    }>();
  useEffect(() => {
    const win = getCurrentWebviewWindow();
    let seq = 0,
      raf = 0,
      live = true;
    const update = () => {
      if (raf) return;
      raf = requestAnimationFrame(async () => {
        raf = 0;
        const p = await win.innerPosition();
        if (live)
          move({
            x: p.x,
            y: p.y,
            width: innerWidth * devicePixelRatio,
            height: innerHeight * devicePixelRatio,
          });
      });
    };
    const load = async () => {
      const id = ++seq;
      try {
        const r = await fetch(
          "http://capture.localhost/glass-backdrop/" +
            win.label +
            "/" +
            Date.now(),
          { cache: "no-store" },
        );
        if (!r.ok) throw Error();
        const n = (key: string) => Number(r.headers.get("X-" + key));
        const rgba = new Uint8ClampedArray(await r.arrayBuffer());
        if (live && seq === id) {
          set({
            rgba,
            x: n("Desk-Origin-X"),
            y: n("Desk-Origin-Y"),
            width: n("Desk-Width"),
            height: n("Desk-Height"),
            w: n("Img-Width"),
            h: n("Img-Height"),
          });
          update();
        }
      } catch {
        if (live && seq === id) set(undefined);
      }
    };
    const events = [
      win.onMoved(update),
      win.onResized(update),
      win.listen("glass-ready", load),
      win.listen("glass-reset", () => {
        seq++;
        set(undefined);
      }),
    ];
    void Promise.all(events).then(() => {
      if (live) void load();
    });
    return () => {
      live = false;
      cancelAnimationFrame(raf);
      events.forEach((p) => void p.then((f) => f()));
    };
  }, []);
  if (!frame || !rect) return null;
  return (
    <LiquidGlassSurface
      tier="L2"
      style={{
        position: "fixed",
        inset: 0,
        borderRadius: 16,
        pointerEvents: "none",
      }}
      className="ys-optical"
      bgRgba={frame.rgba}
      bgWidth={frame.w}
      bgHeight={frame.h}
      rect={{ ...rect, x: rect.x - frame.x, y: rect.y - frame.y }}
      viewportWidth={frame.width}
      viewportHeight={frame.height}
    >
      {null}
    </LiquidGlassSurface>
  );
}
