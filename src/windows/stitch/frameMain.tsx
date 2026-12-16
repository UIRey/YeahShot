import React, { useEffect, useState } from "react";
import ReactDOM from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { StitchStatusDto } from "@/lib/types";
import "@/styles/index.css";

interface NavHintPayload {
  active: boolean;
  aligned: boolean;
  dx: number;
  dy: number;
}

const StitchFrameApp: React.FC = () => {
  const [mode, setMode] = useState<"scroll1d" | "pan2d">("scroll1d");
  const [navHint, setNavHint] = useState<NavHintPayload | null>(null);

  useEffect(() => {
    let active = true;
    void invoke<StitchStatusDto | null>("get_stitch_status").then((st) => {
      if (active && st) setMode(st.mode);
    });
    const unlisten = listen<NavHintPayload>("stitch-nav-hint", (ev) => {
      if (active) setNavHint(ev.payload.active ? ev.payload : null);
    });
    return () => {
      active = false;
      void unlisten.then((fn) => fn());
    };
  }, []);

  const isPan = mode === "pan2d";
  const isAligned = !!navHint?.aligned;
  const borderColor = isAligned
    ? "border-emerald-300"
    : navHint
      ? "border-amber-300/95"
      : isPan
        ? "border-emerald-400/95"
        : "border-sky-400/95";
  const cornerColor = isAligned
    ? "border-emerald-200"
    : navHint
      ? "border-amber-200"
      : isPan
        ? "border-emerald-300"
        : "border-sky-300";

  // Edge beacon stays strictly on the 2px outer border (10px outside BitBlt capture region — zero pixel bleed!)
  const showTop = !!navHint && !isAligned && navHint.dy < -0.04;
  const showBottom = !!navHint && !isAligned && navHint.dy > 0.04;
  const showLeft = !!navHint && !isAligned && navHint.dx < -0.04;
  const showRight = !!navHint && !isAligned && navHint.dx > 0.04;

  return (
    // Zero inward glow/shadow so frame chrome stays strictly outside the capture rectangle (even at 200% DPI)
    <div
      className={`pointer-events-none relative h-screen w-screen rounded-[4px] border-2 border-dashed transition-colors ${borderColor}`}
    >
      {/* 4 crisp viewfinder L-corners flush to outer edge */}
      <span className={`absolute left-0 top-0 h-3.5 w-3.5 border-l-[3px] border-t-[3px] ${cornerColor}`} />
      <span className={`absolute right-0 top-0 h-3.5 w-3.5 border-r-[3px] border-t-[3px] ${cornerColor}`} />
      <span className={`absolute bottom-0 left-0 h-3.5 w-3.5 border-b-[3px] border-l-[3px] ${cornerColor}`} />
      <span className={`absolute bottom-0 right-0 h-3.5 w-3.5 border-b-[3px] border-r-[3px] ${cornerColor}`} />

      {/* Outer-edge directional beacons showing which side the locked gap lies on */}
      {showTop && (
        <span className="absolute left-1/2 top-0 h-[4px] w-16 -translate-x-1/2 animate-pulse rounded-full bg-rose-400" />
      )}
      {showBottom && (
        <span className="absolute bottom-0 left-1/2 h-[4px] w-16 -translate-x-1/2 animate-pulse rounded-full bg-rose-400" />
      )}
      {showLeft && (
        <span className="absolute left-0 top-1/2 h-16 w-[4px] -translate-y-1/2 animate-pulse rounded-full bg-rose-400" />
      )}
      {showRight && (
        <span className="absolute right-0 top-1/2 h-16 w-[4px] -translate-y-1/2 animate-pulse rounded-full bg-rose-400" />
      )}
    </div>
  );
};

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <StitchFrameApp />
  </React.StrictMode>
);
