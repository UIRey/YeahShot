import React, { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { GifEditor } from "./GifEditor";
import {
  Check,
  Film,
  Loader2,
  MousePointerClick,
  Pause,
  Play,
  Square,
  X,
} from "lucide-react";
import type { GifRecStatusDto } from "@/lib/types";

function formatTimer(ms: number): string {
  const totalTenths = Math.floor(ms / 100);
  const tenths = totalTenths % 10;
  const totalSecs = Math.floor(totalTenths / 10);
  const secs = totalSecs % 60;
  const mins = Math.floor(totalSecs / 60);
  return `${String(mins).padStart(2, "0")}:${String(secs).padStart(2, "0")}.${tenths}`;
}

function formatSize(bytes: number, estimatedKb: number): string {
  if (bytes > 0) {
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
    return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
  }
  if (estimatedKb < 1024) return `≈ ${estimatedKb} KB`;
  return `≈ ${(estimatedKb / 1024).toFixed(2)} MB`;
}

import { useCaptureHotkeys } from "@/lib/useCaptureHotkeys";

export const GifHudApp: React.FC = () => {
  useCaptureHotkeys();
  const [status, setStatus] = useState<GifRecStatusDto | null>(null);
  const [busy, setBusy] = useState(false);
  const locked = React.useRef(false);

  useEffect(() => {
    let active = true;
    void invoke<GifRecStatusDto | null>("get_gif_status").then((st) => {
      if (active && st) setStatus(st);
    });

    const unlistenPromise = listen<GifRecStatusDto>("gif-update", (ev) => {
      if (active) setStatus(ev.payload);
    });

    const onKeyDown = (e: KeyboardEvent) => {
      if (
        e.repeat ||
        locked.current ||
        e.isComposing ||
        (e.key !== "Escape" &&
          (e.target as HTMLElement).closest?.("input,select,button"))
      )
        return;
      // Let a focused toggle receive its native Space/Enter activation.
      if (
        e.target instanceof HTMLButtonElement &&
        e.target.hasAttribute("aria-pressed") &&
        (e.code === "Space" || e.key === "Enter")
      )
        return;
      if (e.key === "Escape") {
        e.preventDefault();
        void invoke("cancel_gif_session");
      } else if (e.code === "Space") {
        e.preventDefault();
        void invoke<GifRecStatusDto | null>("get_gif_status").then((st) => {
          if (!st) return;
          if (st.phase === "ready") {
            void invoke("begin_gif_recording");
          } else if (st.phase === "recording" || st.phase === "paused") {
            void invoke("toggle_gif_pause");
          }
        });
      } else if (e.key === "Enter") {
        e.preventDefault();
        void invoke<GifRecStatusDto | null>("get_gif_status").then((st) => {
          if (!st) return;
          if (st.phase === "recording" || st.phase === "paused") {
            void invoke("stop_gif_recording");
          }
        });
      }
    };
    window.addEventListener("keydown", onKeyDown);

    return () => {
      active = false;
      window.removeEventListener("keydown", onKeyDown);
      void unlistenPromise.then((fn) => fn());
    };
  }, []);

  const updateConfig = async (patch: {
    fps?: number;
    scalePreset?: string;
    showCursor?: boolean;
    streamRequested?: boolean;
  }) => {
    if (!status || status.phase !== "ready") return;
    await invoke<GifRecStatusDto | null>("update_gif_config", {
      fps: patch.fps ?? status.fps,
      scalePreset: patch.scalePreset ?? status.scalePreset,
      showCursor: patch.showCursor ?? status.showCursor,
      streamRequested: patch.streamRequested,
    });
  };

  const phase = status?.phase ?? "ready";
  const maxMs = (status?.maxDurationSecs ?? 60) * 1000;
  const timePct = Math.min(100, ((status?.elapsedMs ?? 0) / maxMs) * 100);

  return (
    <div className="ys-hud-shell flex h-screen w-screen flex-col overflow-hidden text-slate-100">
      {/* Draggable Header */}
      <div
        data-tauri-drag-region
        className="ys-hud-bar flex shrink-0 cursor-move items-center justify-between border-b px-3.5 py-2.5"
      >
        <div className="pointer-events-none flex items-center gap-2.5">
          <div
            className={`flex h-7 w-7 items-center justify-center rounded-xl border ${
              phase === "recording"
                ? "border-rose-400/45 bg-rose-500/20 text-rose-300"
                : phase === "paused"
                  ? "border-amber-400/45 bg-amber-500/20 text-amber-300"
                  : phase === "done"
                    ? "border-emerald-400/45 bg-emerald-500/20 text-emerald-300"
                    : "border-sky-400/40 bg-sky-500/20 text-sky-300"
            }`}
          >
            <Film className="h-3.5 w-3.5" strokeWidth={1.9} />
          </div>
          <div>
            <div className="flex items-center gap-1.5 text-xs font-semibold text-white">
              <span>{phase === "done" ? "编辑 GIF" : "录制 GIF"}</span>
              {phase === "recording" && (
                <span className="inline-flex items-center gap-1 rounded-full bg-rose-500/25 px-1.5 py-0.5 text-[9px] font-bold text-rose-200 ring-1 ring-rose-400/40">
                  <span className="h-1.5 w-1.5 animate-pulse rounded-full bg-rose-400" />
                  REC
                </span>
              )}
              {phase === "paused" && (
                <span className="rounded-full bg-amber-500/20 px-1.5 py-0.5 text-[9px] font-semibold text-amber-200 ring-1 ring-amber-400/40">
                  已暂停
                </span>
              )}
            </div>
            <div className="font-mono text-[10px] text-slate-400">
              {status
                ? `${status.width}×${status.height} px · ${status.fps} FPS`
                : "准备中…"}
            </div>
          </div>
        </div>

        <button
          type="button"
          onClick={() => void invoke("cancel_gif_session")}
          className="flex h-7 w-7 items-center justify-center rounded-xl text-rose-400 transition hover:bg-rose-500/20 hover:text-rose-200"
          disabled={busy}
          aria-label="取消录屏"
          title="取消录屏 (Esc)"
        >
          <X className="h-4 w-4" strokeWidth={2.1} />
        </button>
      </div>

      {/* Main Content */}
      <div className="flex flex-1 flex-col justify-between gap-3 overflow-auto p-3.5">
        {status?.error && (
          <div className="rounded-xl border border-rose-400/35 bg-rose-500/15 px-3 py-2 text-[11px] text-rose-200">
            {status.error}
          </div>
        )}

        {/* PHASE 1: READY — Pre-record Settings */}
        {phase === "ready" && status && (
          <>
            <div className="space-y-3">
              {/* FPS Picker */}
              <div className="prism-glass-card rounded-xl p-2.5">
                <div className="mb-1.5 flex items-center justify-between text-[11px] text-slate-300">
                  <span>录制帧率</span>
                  <span className="font-mono text-[10px] text-sky-300">
                    {status.fps} FPS
                  </span>
                </div>
                <div className="grid grid-cols-3 gap-1.5">
                  {([10, 15, 20] as const).map((fps) => (
                    <button
                      key={fps}
                      type="button"
                      onClick={() => void updateConfig({ fps })}
                      className={`rounded-lg py-1.5 text-[11px] font-medium transition ${
                        status.fps === fps
                          ? "bg-sky-500/25 text-sky-100 ring-1 ring-sky-400/50"
                          : "bg-white/[0.04] text-slate-400 hover:bg-white/[0.08] hover:text-slate-200"
                      }`}
                    >
                      {fps} FPS
                    </button>
                  ))}
                </div>
              </div>

              {/* Resolution Preset Picker */}
              <div className="prism-glass-card rounded-xl p-2.5">
                <div className="mb-1.5 flex items-center justify-between text-[11px] text-slate-300">
                  <span>输出尺寸</span>
                  <span className="font-mono text-[10px] text-slate-400">
                    {status.width}×{status.height}
                  </span>
                </div>
                <div className="grid grid-cols-3 gap-1.5">
                  {(
                    [
                      ["original", "原画 1:1"],
                      ["hd960", "长边 960"],
                      ["compact640", "长边 640"],
                    ] as const
                  ).map(([preset, label]) => (
                    <button
                      key={preset}
                      type="button"
                      onClick={() => void updateConfig({ scalePreset: preset })}
                      className={`rounded-lg py-1.5 text-[11px] font-medium transition ${
                        status.scalePreset === preset
                          ? "bg-sky-500/25 text-sky-100 ring-1 ring-sky-400/50"
                          : "bg-white/[0.04] text-slate-400 hover:bg-white/[0.08] hover:text-slate-200"
                      }`}
                    >
                      {label}
                    </button>
                  ))}
                </div>
              </div>

              <div className="grid grid-cols-2 gap-2">
                <button
                  type="button"
                  aria-pressed={status.showCursor}
                  title="录制鼠标指针与点击波纹"
                  onClick={() =>
                    void updateConfig({ showCursor: !status.showCursor })
                  }
                  className="flex items-center justify-center gap-1 rounded-xl border border-white/10 bg-white/[0.03] py-2 text-[11px] text-slate-300 hover:bg-white/[0.06] aria-pressed:border-sky-400/40 aria-pressed:bg-sky-500/15 aria-pressed:text-sky-100"
                >
                  <MousePointerClick className="h-3.5 w-3.5" />
                  指针与波纹
                  {status.showCursor && <Check className="h-3.5 w-3.5" />}
                </button>
                <button
                  type="button"
                  aria-pressed={status.streamEnabled}
                  disabled={!status.streamSupported}
                  title={
                    status.streamSupported
                      ? "减少录制时的内存占用和结束后的等待时间。"
                      : status.fps > 15
                        ? "节省内存支持 15 FPS 及以下"
                        : "请将长边设为 960 或 640 像素"
                  }
                  onClick={() =>
                    void updateConfig({
                      streamRequested: !status.streamEnabled,
                    })
                  }
                  className="flex items-center justify-center gap-1 rounded-xl border border-white/10 bg-white/[0.03] py-2 text-[11px] text-slate-300 enabled:hover:bg-white/[0.06] aria-pressed:border-sky-400/40 aria-pressed:bg-sky-500/15 aria-pressed:text-sky-100 disabled:opacity-50"
                >
                  节省内存
                  <span className="text-[10px]">
                    {status.streamSupported
                      ? ""
                      : status.fps > 15
                        ? "≤15 FPS"
                        : "请缩小"}
                  </span>
                  {status.streamEnabled && <Check className="h-3.5 w-3.5" />}
                </button>
              </div>
            </div>

            <button
              type="button"
              onClick={() => void invoke("begin_gif_recording")}
              className="flex w-full items-center justify-center gap-2 rounded-xl bg-gradient-to-r from-rose-500 to-pink-500 py-2.5 text-xs font-semibold text-white shadow-lg shadow-rose-500/25 transition hover:brightness-110"
            >
              <span className="h-2.5 w-2.5 rounded-full bg-white" />
              <span>开始录制 GIF (Space)</span>
            </button>
          </>
        )}

        {/* PHASE 2: RECORDING / PAUSED */}
        {(phase === "recording" || phase === "paused") && status && (
          <>
            <div className="prism-glass-card flex flex-1 flex-col items-center justify-center gap-3 rounded-xl p-4">
              <div className="flex items-baseline gap-2">
                <span className="font-mono text-3xl font-bold tracking-tight text-white">
                  {formatTimer(status.elapsedMs)}
                </span>
                <span className="font-mono text-xs text-slate-400">
                  / 01:00
                </span>
              </div>

              {/* Progress bar towards 60s safety limit */}
              <div className="h-1.5 w-full overflow-hidden rounded-full bg-white/10">
                <div
                  className={`h-full rounded-full transition-all duration-150 ${
                    phase === "recording" ? "bg-rose-400" : "bg-amber-400"
                  }`}
                  style={{ width: `${timePct}%` }}
                />
              </div>

              <div className="grid w-full grid-cols-3 gap-2 pt-1 text-center">
                <div className="rounded-lg bg-white/[0.04] py-1.5">
                  <div className="font-mono text-xs font-semibold text-slate-100">
                    {status.frameCount}
                  </div>
                  <div className="text-[10px] text-slate-400">有效帧</div>
                </div>
                <div className="rounded-lg bg-white/[0.04] py-1.5">
                  <div className="font-mono text-xs font-semibold text-sky-300">
                    {formatSize(0, status.estimatedKb)}
                  </div>
                  <div className="text-[10px] text-slate-400">预估体积</div>
                </div>
                <div className="rounded-lg bg-white/[0.04] py-1.5">
                  <div className="font-mono text-xs font-semibold text-slate-100">
                    {status.fps}
                  </div>
                  <div className="text-[10px] text-slate-400">
                    {status.streamEnabled ? "FPS · 节省内存" : "目标帧率"}
                  </div>
                </div>
              </div>

              <div className="text-[11px] text-slate-400">
                静止画面自动合并省体积 · 按 Enter 随时停止生成
              </div>
            </div>

            <div className="grid grid-cols-2 gap-2">
              <button
                type="button"
                onClick={() => void invoke("toggle_gif_pause")}
                className={`flex items-center justify-center gap-1.5 rounded-xl border py-2.5 text-xs font-medium transition ${
                  phase === "paused"
                    ? "border-amber-400/45 bg-amber-500/20 text-amber-200"
                    : "border-white/12 bg-white/[0.06] text-slate-100 hover:bg-white/[0.12]"
                }`}
              >
                {phase === "paused" ? (
                  <>
                    <Play className="h-3.5 w-3.5" />
                    <span>继续 (Space)</span>
                  </>
                ) : (
                  <>
                    <Pause className="h-3.5 w-3.5" />
                    <span>暂停 (Space)</span>
                  </>
                )}
              </button>

              <button
                type="button"
                onClick={() => void invoke("stop_gif_recording")}
                className="flex items-center justify-center gap-1.5 rounded-xl bg-sky-500 py-2.5 text-xs font-semibold text-white shadow-md transition hover:bg-sky-400"
              >
                <Square className="h-3.5 w-3.5 fill-current" />
                <span>停止并生成</span>
              </button>
            </div>
          </>
        )}

        {/* PHASE 3: ENCODING */}
        {phase === "encoding" && status && (
          <div className="prism-glass-card flex flex-1 flex-col items-center justify-center gap-3 rounded-xl p-5">
            <Loader2 className="h-7 w-7 animate-spin text-sky-400" />
            <div className="text-xs font-medium text-white">
              正在进行帧间差分压缩与调色板量化…
            </div>
            <div className="h-2 w-full overflow-hidden rounded-full bg-white/10">
              <div
                className="h-full rounded-full bg-gradient-to-r from-sky-400 to-cyan-300 transition-all duration-150"
                style={{ width: `${Math.max(4, status.encodeProgress)}%` }}
              />
            </div>
            <div className="font-mono text-[11px] text-sky-300">
              {status.encodeProgress}% · 共 {status.frameCount} 帧
            </div>
          </div>
        )}

        {phase === "done" && status && (
          <GifEditor
            key={status.previewVersion}
            status={status}
            lock={(b) => {
              locked.current = b;
              setBusy(b);
            }}
          />
        )}
      </div>
    </div>
  );
};
