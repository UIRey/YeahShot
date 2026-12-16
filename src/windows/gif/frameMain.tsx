import React, { useEffect, useState } from "react";
import ReactDOM from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { GifRecPhase, GifRecStatusDto } from "@/lib/types";
import "@/styles/index.css";

const GifFrameApp: React.FC = () => {
  const [phase, setPhase] = useState<GifRecPhase>("ready");

  useEffect(() => {
    let active = true;
    void invoke<GifRecStatusDto | null>("get_gif_status").then((st) => {
      if (active && st) setPhase(st.phase);
    });
    const unlisten = listen<GifRecStatusDto>("gif-update", (ev) => {
      if (active) setPhase(ev.payload.phase);
    });
    return () => {
      active = false;
      void unlisten.then((fn) => fn());
    };
  }, []);

  const borderColor =
    phase === "recording"
      ? "border-rose-500/95"
      : phase === "paused"
        ? "border-amber-400/95"
        : phase === "done"
          ? "border-emerald-400/90"
          : "border-sky-400/95";

  const cornerColor =
    phase === "recording"
      ? "border-rose-400"
      : phase === "paused"
        ? "border-amber-300"
        : phase === "done"
          ? "border-emerald-300"
          : "border-sky-300";

  return (
    // Strictly outside the recording rectangle (window padded 10px outward) so border chrome never leaks into frames
    <div
      className={`pointer-events-none relative h-screen w-screen rounded-[4px] border-2 border-dashed transition-colors ${borderColor}`}
    >
      <span className={`absolute left-0 top-0 h-4 w-4 border-l-[3px] border-t-[3px] ${cornerColor}`} />
      <span className={`absolute right-0 top-0 h-4 w-4 border-r-[3px] border-t-[3px] ${cornerColor}`} />
      <span className={`absolute bottom-0 left-0 h-4 w-4 border-b-[3px] border-l-[3px] ${cornerColor}`} />
      <span className={`absolute bottom-0 right-0 h-4 w-4 border-b-[3px] border-r-[3px] ${cornerColor}`} />
    </div>
  );
};

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <GifFrameApp />
  </React.StrictMode>
);
