import {Assist} from "./Assist";
import React, { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { emit, listen } from "@tauri-apps/api/event";
import { save as saveDialog } from "@tauri-apps/plugin-dialog";
import {
  AlertTriangle,
  Camera,
  CheckCircle2,
  Copy,
  Crop,
  Crosshair,
  Download,
  FlaskConical,
  FolderDown,
  HardDriveDownload,
  Map,
  Maximize2,
  Pause,
  Pin,
  Play,
  ScrollText,
  Undo2,
  X,
} from "lucide-react";
import type { StitchStatusDto } from "@/lib/types";

interface HoleNavGuide {
  holeIdx: number;
  total: number;
  holeCx: number;
  holeCy: number;
  vpCx: number;
  vpCy: number;
  dx: number;
  dy: number;
  aligned: boolean;
  distScreens: number;
  dragArrow: string;
  dragText: string;
}

function computeDragCompass(dragX: number, dragY: number): { arrow: string; label: string } {
  const deg = (Math.atan2(dragY, dragX) * 180) / Math.PI;
  if (deg >= -22.5 && deg < 22.5) return { arrow: "→", label: "向右" };
  if (deg >= 22.5 && deg < 67.5) return { arrow: "↘", label: "向右下" };
  if (deg >= 67.5 && deg < 112.5) return { arrow: "↓", label: "向下" };
  if (deg >= 112.5 && deg < 157.5) return { arrow: "↙", label: "向左下" };
  if (deg >= 157.5 || deg < -157.5) return { arrow: "←", label: "向左" };
  if (deg >= -157.5 && deg < -112.5) return { arrow: "↖", label: "向左上" };
  if (deg >= -112.5 && deg < -67.5) return { arrow: "↑", label: "向上" };
  return { arrow: "↗", label: "向右上" };
}

function getPreviewUrl(ver: number): string {
  const isWin = navigator.userAgent.includes("Windows");
  return isWin
    ? `http://capture.localhost/stitch-preview/${ver}`
    : `capture://localhost/stitch-preview/${ver}`;
}

import { useCaptureHotkeys } from "@/lib/useCaptureHotkeys";

export const StitchHudApp: React.FC = () => {
  useCaptureHotkeys();
  const [status, setStatus] = useState<StitchStatusDto | null>(null);
  const [busy, setBusy] = useState(false);
  const [autoCrop, setAutoCrop] = useState(true);
  const [experimentalSeam, setExperimentalSeam] = useState(false);
  const [savingReplay, setSavingReplay] = useState(false);
  const [replayNotice, setReplayNotice] = useState<string | null>(null);
  const [lockedHoleIdx, setLockedHoleIdx] = useState<number | null>(null);
  const [allClearToast, setAllClearToast] = useState(false);
  const [exportError, setExportError] = useState<string | null>(null);
  const [exportSuccess, setExportSuccess] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    void invoke<StitchStatusDto | null>("get_stitch_status").then((st) => {
      if (active && st) setStatus(st);
    });

    const unlistenPromise = listen<StitchStatusDto>("stitch-update", (ev) => {
      if (active) setStatus(ev.payload);
    });

    // Fallback sync every 350ms so minimap & metrics stay 100% live even under rapid scrolling
    const pollId = window.setInterval(() => {
      void invoke<StitchStatusDto | null>("get_stitch_status")
        .then((st) => {
          if (!active || !st) return;
          setStatus((prev) =>
            !prev ||
            prev.previewVersion !== st.previewVersion ||
            prev.paused !== st.paused ||
            prev.hint !== st.hint
              ? st
              : prev
          );
        })
        .catch(() => {});
    }, 350);

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        void invoke("cancel_stitch");
      } else if (e.code === "Space") {
        e.preventDefault();
        void invoke("toggle_stitch_pause");
      }
    };
    window.addEventListener("keydown", onKeyDown);

    return () => {
      active = false;
      window.clearInterval(pollId);
      window.removeEventListener("keydown", onKeyDown);
      void unlistenPromise.then((fn) => fn());
    };
  }, []);

  const isPan = status?.mode === "pan2d";
  const holeMarkers = status?.holeMarkers ?? [];
  const navigableHoles = useMemo(() => {
    const severe = holeMarkers.filter((h) => !h.repairable);
    return severe.length > 0 ? severe : holeMarkers;
  }, [holeMarkers]);
  const unrepairedHoles = holeMarkers.filter((h) => !h.repairable).length;
  const showGapWarning =
    isPan &&
    autoCrop &&
    !!status &&
    status.frameCount >= 2 &&
    (status.badRatioPct > 1.0 || unrepairedHoles > 0);

  // Auto-clear lock & celebrate once all navigable gaps are filled
  useEffect(() => {
    if (lockedHoleIdx !== null && navigableHoles.length === 0) {
      setLockedHoleIdx(null);
      setAllClearToast(true);
      const t = window.setTimeout(() => setAllClearToast(false), 2600);
      return () => window.clearTimeout(t);
    }
    if (lockedHoleIdx !== null && lockedHoleIdx >= navigableHoles.length) {
      setLockedHoleIdx(0);
    }
  }, [lockedHoleIdx, navigableHoles.length]);

  const navGuide = useMemo<HoleNavGuide | null>(() => {
    if (!isPan || !status || lockedHoleIdx === null || navigableHoles.length === 0) return null;
    const idx = Math.min(lockedHoleIdx, navigableHoles.length - 1);
    const h = navigableHoles[idx];
    const holeCx = h.normX + h.normW * 0.5;
    const holeCy = h.normY + h.normH * 0.5;
    const vpW = Math.max(status.vpNormW, 0.02);
    const vpH = Math.max(status.vpNormH, 0.02);
    const vpCx = status.vpNormX + vpW * 0.5;
    const vpCy = status.vpNormY + vpH * 0.5;

    // Non-overshooting target viewport center:
    // Prefer keeping the viewport strictly inside the existing crop box (or stitched canvas)
    // whenever doing so still covers the entire hole with an 8% inner clean margin, so
    // patching a near-edge gap NEVER drags the user past the boundary to create new edge gaps!
    const safeInsetX = h.normW < vpW * 0.8 ? vpW * 0.08 : 0;
    const safeInsetY = h.normH < vpH * 0.8 ? vpH * 0.08 : 0;
    const holeMinCx = h.normX + h.normW + safeInsetX - vpW * 0.5;
    const holeMaxCx = h.normX - safeInsetX + vpW * 0.5;
    const holeMinCy = h.normY + h.normH + safeInsetY - vpH * 0.5;
    const holeMaxCy = h.normY - safeInsetY + vpH * 0.5;

    const boundX0 = autoCrop && status.cropNormW > 0 ? status.cropNormX : 0;
    const boundY0 = autoCrop && status.cropNormH > 0 ? status.cropNormY : 0;
    const boundX1 = autoCrop && status.cropNormW > 0 ? status.cropNormX + status.cropNormW : 1;
    const boundY1 = autoCrop && status.cropNormH > 0 ? status.cropNormY + status.cropNormH : 1;

    const canvasMinCx = boundX0 + vpW * 0.5;
    const canvasMaxCx = boundX1 - vpW * 0.5;
    const canvasMinCy = boundY0 + vpH * 0.5;
    const canvasMaxCy = boundY1 - vpH * 0.5;

    let targetVpCx = holeCx;
    if (canvasMinCx <= canvasMaxCx) {
      const clampedToCanvas = Math.max(canvasMinCx, Math.min(canvasMaxCx, holeCx));
      targetVpCx =
        holeMinCx <= holeMaxCx
          ? Math.max(holeMinCx, Math.min(holeMaxCx, clampedToCanvas))
          : holeCx;
    }
    let targetVpCy = holeCy;
    if (canvasMinCy <= canvasMaxCy) {
      const clampedToCanvas = Math.max(canvasMinCy, Math.min(canvasMaxCy, holeCy));
      targetVpCy =
        holeMinCy <= holeMaxCy
          ? Math.max(holeMinCy, Math.min(holeMaxCy, clampedToCanvas))
          : holeCy;
    }

    const dx = targetVpCx - vpCx;
    const dy = targetVpCy - vpCy;
    const screensX = dx / vpW;
    const screensY = dy / vpH;
    const distScreens = Math.hypot(screensX, screensY);

    // Consider aligned as soon as the entire hole sits comfortably inside the viewport's inner clean zone
    const holeCoveredInVp =
      h.normX >= status.vpNormX + safeInsetX &&
      h.normX + h.normW <= status.vpNormX + vpW - safeInsetX &&
      h.normY >= status.vpNormY + safeInsetY &&
      h.normY + h.normH <= status.vpNormY + vpH - safeInsetY;
    const aligned = holeCoveredInVp || (Math.abs(screensX) <= 0.2 && Math.abs(screensY) <= 0.2);

    // Map drag direction is opposite to the target offset from current viewport center!
    const { arrow, label } = computeDragCompass(-dx, -dy);
    return {
      holeIdx: idx,
      total: navigableHoles.length,
      holeCx,
      holeCy,
      vpCx,
      vpCy,
      dx,
      dy,
      aligned,
      distScreens,
      dragArrow: arrow,
      dragText: aligned
        ? "已对准缺口！停顿 0.5 秒或点「补拍」"
        : `${arrow} 按住${label}拖动约 ${Math.max(0.2, distScreens).toFixed(1)} 屏`,
    };
  }, [isPan, autoCrop, status, lockedHoleIdx, navigableHoles]);

  // Sync outer viewfinder edge beacon on `stitch-frame` window
  useEffect(() => {
    if (navGuide) {
      void emit("stitch-nav-hint", {
        active: true,
        aligned: navGuide.aligned,
        dx: navGuide.dx,
        dy: navGuide.dy,
      });
    } else {
      void emit("stitch-nav-hint", { active: false, aligned: false, dx: 0, dy: 0 });
    }
  }, [navGuide]);

  const cycleLockedHole = () => {
    if (navigableHoles.length === 0) return;
    setLockedHoleIdx((prev) => (prev === null ? 0 : (prev + 1) % navigableHoles.length));
  };

  const handleFinish = async (action: "copy" | "save" | "saveAs" | "pin") => {
    if (busy) return;
    setBusy(true);
    setExportError(null);
    try {
      let customPath: string | null = null;
      let targetAction = action;
      if (action === "saveAs") {
        const picked = await saveDialog({
          defaultPath: `YeahShot_${isPan ? "Panorama" : "Scroll"}_${Date.now()}.png`,
          filters: [{ name: "PNG 图像", extensions: ["png"] }],
        });
        if (!picked) {
          setBusy(false);
          return;
        }
        customPath = picked;
        targetAction = "save";
      }
      const res = await invoke<string>("finish_stitch", {
        action: targetAction,
        customPath,
        autoCrop: isPan ? autoCrop : false,
        experimentalSeam: isPan ? experimentalSeam : false,
      });
      if (targetAction === "save") {
        const shortName = res.split(/[\\/]/).pop() || res;
        setExportSuccess(`✓ 已保存：${shortName}`);
      } else if (targetAction === "copy") {
        setExportSuccess(`✓ ${res}`);
      } else {
        setExportSuccess("✓ 已钉选到桌面");
      }
    } catch (err) {
      console.error("Finish stitch failed:", err);
      setExportError(`导出失败：${String(err)}`);
      setBusy(false);
    }
  };

  const handleSaveReplay = async () => {
    if (savingReplay || !status || status.frameCount < 2) return;
    setSavingReplay(true);
    setReplayNotice(null);
    try {
      await invoke<string>("save_stitch_recording", { autoCrop });
      setReplayNotice("已保存对比图和原始截图");
      window.setTimeout(() => setReplayNotice(null), 3500);
    } catch (err) {
      console.error("Save stitch recording failed:", err);
      setReplayNotice("保存回放包失败");
    } finally {
      setSavingReplay(false);
    }
  };

  return (
    <div className="ys-hud-shell flex h-screen w-screen flex-col overflow-hidden text-slate-100">
      {/* Draggable Header */}
      <div
        data-tauri-drag-region
        className="ys-hud-bar flex shrink-0 cursor-move items-center justify-between border-b px-3.5 py-2.5"
      >
        <div className="pointer-events-none flex items-center gap-2">
          <div className="flex h-7 w-7 items-center justify-center rounded-xl border border-sky-400/35 bg-sky-500/20 text-sky-300">
            {isPan ? <Map className="h-3.5 w-3.5" /> : <ScrollText className="h-3.5 w-3.5" />}
          </div>
          <div>
            <div className="text-xs font-semibold text-white">
              {isPan ? "全景截图" : "滚动截图"}
            </div>
            <div className="font-mono text-[10px] text-slate-400">
              {status
                ? isPan && autoCrop && status.cropWidth > 0 && status.frameCount >= 2
                  ? `裁齐 ${status.cropWidth}×${status.cropHeight} (${Math.round(status.cropAreaPct)}%) · ${status.frameCount} 帧`
                  : `${status.canvasWidth} × ${status.canvasHeight} px · ${status.frameCount} 帧`
                : "准备就绪…"}
            </div>
          </div>
        </div>

        <button
          type="button"
          onClick={() => void invoke("cancel_stitch")}
          className="rounded-lg p-1 text-slate-400 transition hover:bg-rose-500/20 hover:text-rose-300"
          title="取消拼接 (Esc)"
        >
          <X className="h-4 w-4" />
        </button>
      </div>

      {/* Live Fog-of-War Panorama Minimap */}
      <div className="flex flex-1 flex-col gap-2 overflow-auto p-3">
        <div className="group relative flex min-h-[152px] flex-1 items-center justify-center overflow-hidden rounded-xl border border-white/10 bg-[#101112] p-2">
          {status ? (
            <div className="relative inline-flex max-h-full max-w-full items-center justify-center">
              <img
                src={getPreviewUrl(status.previewVersion)}
                alt="实时全景小地图"
                className="max-h-[235px] max-w-[300px] rounded object-contain shadow-lg"
                draggable={false}
              />

              {/* Live Maximum Inscribed Rectangle preview overlay (golden dashed frame) */}
              {isPan && autoCrop && status.frameCount >= 2 && status.cropNormW > 0 && (
                <div
                  className="pointer-events-none absolute rounded-[2px] border-[1.5px] border-dashed border-amber-300/95 shadow-[0_0_8px_rgba(251,191,36,0.45)]"
                  style={{
                    left: `${status.cropNormX * 100}%`,
                    top: `${status.cropNormY * 100}%`,
                    width: `${status.cropNormW * 100}%`,
                    height: `${status.cropNormH * 100}%`,
                  }}
                />
              )}

              {/* Live Interior Hole Markers (clickable to lock radar navigation!) */}
              {isPan &&
                holeMarkers.map((h, idx) => {
                  const navIdx = navigableHoles.indexOf(h);
                  const isLocked = navIdx >= 0 && navGuide?.holeIdx === navIdx;
                  return (
                    <button
                      key={idx}
                      type="button"
                      onClick={() => {
                        if (navIdx >= 0) setLockedHoleIdx(navIdx);
                      }}
                      title="定位缺口"
                      className={`absolute z-[15] rounded-[2px] border transition ${
                        isLocked
                          ? "z-20 scale-110 border-2 border-yellow-300 bg-rose-500/55 shadow-[0_0_12px_rgba(253,224,71,0.95)]"
                          : h.repairable
                            ? "border-amber-400/90 bg-amber-400/25 hover:bg-amber-400/45"
                            : "animate-pulse border-rose-400 bg-rose-500/35 shadow-[0_0_6px_rgba(244,63,94,0.8)] hover:bg-rose-500/60"
                      }`}
                      style={{
                        left: `${h.normX * 100}%`,
                        top: `${h.normY * 100}%`,
                        width: `${Math.max(h.normW * 100, 3.5)}%`,
                        height: `${Math.max(h.normH * 100, 3.5)}%`,
                      }}
                    />
                  );
                })}

              {/* Target Radar Line from current viewport center to locked hole */}
              {isPan && navGuide && (
                <svg
                  viewBox="0 0 100 100"
                  preserveAspectRatio="none"
                  className="pointer-events-none absolute inset-0 z-10 h-full w-full overflow-visible"
                >
                  <line
                    x1={navGuide.vpCx * 100}
                    y1={navGuide.vpCy * 100}
                    x2={navGuide.holeCx * 100}
                    y2={navGuide.holeCy * 100}
                    stroke={navGuide.aligned ? "#34D399" : "#FDE047"}
                    strokeWidth="1.6"
                    strokeDasharray="3 2"
                  />
                  <circle
                    cx={navGuide.holeCx * 100}
                    cy={navGuide.holeCy * 100}
                    r="3.2"
                    fill="none"
                    stroke={navGuide.aligned ? "#34D399" : "#FDE047"}
                    strokeWidth="1.4"
                  />
                </svg>
              )}

              {/* Live viewport locator box inside the stitched panorama */}
              <div
                className={`pointer-events-none absolute rounded-[2px] border-2 ${
                  isPan
                    ? "border-emerald-400 bg-emerald-400/12 shadow-[0_0_8px_rgba(16,185,129,0.75)]"
                    : "border-sky-400 bg-sky-400/12 shadow-[0_0_8px_rgba(56,189,248,0.75)]"
                }`}
                style={{
                  left: `${status.vpNormX * 100}%`,
                  top: `${status.vpNormY * 100}%`,
                  width: `${status.vpNormW * 100}%`,
                  height: `${status.vpNormH * 100}%`,
                }}
              />
            </div>
          ) : (
            <span className="text-xs text-slate-500">正在准备…</span>
          )}

          {status&&<Assist status={status} busy={busy}/>}
          {/* Legend pill at bottom-right of minimap for Pan2d */}
          {isPan && status && status.frameCount >= 2 && (
            <div className="pointer-events-none absolute bottom-1.5 right-2 flex items-center gap-2 rounded-md bg-slate-950/75 px-1.5 py-0.5 text-[9px] text-slate-300 backdrop-blur-sm">
              <span className="flex items-center gap-1">
                <span className="inline-block h-2 w-2 rounded-[1px] border border-emerald-400" />
                取景
              </span>
              {autoCrop && (
                <span className="flex items-center gap-1">
                  <span className="inline-block h-2 w-2 rounded-[1px] border border-dashed border-amber-300" />
                  裁齐框
                </span>
              )}
              {holeMarkers.length > 0 && (
                <span className="flex items-center gap-1">
                  <span className="inline-block h-2 w-2 rounded-[1px] bg-rose-500/80" />
                  缺口
                </span>
              )}
            </div>
          )}

          {status?.paused && (
            <div className="absolute inset-0 flex items-center justify-center bg-slate-950/60 backdrop-blur-[2px]">
              <span className="rounded-full border border-amber-400/40 bg-amber-500/20 px-3 py-1 text-xs font-medium text-amber-200">
                已暂停，按空格继续
              </span>
            </div>
          )}
        </div>

        {/* Live Status / Interactive Gap Navigation Radar */}
        {navGuide ? (
          <div
            className={`flex items-center justify-between gap-1.5 rounded-lg border px-2.5 py-1.5 text-[11px] ${
              navGuide.aligned
                ? "border-emerald-400/45 bg-emerald-500/20 text-emerald-100"
                : "border-amber-300/45 bg-amber-500/18 text-amber-100"
            }`}
          >
            <button
              type="button"
              onClick={cycleLockedHole}
              className="flex min-w-0 flex-1 items-center gap-1.5 text-left"
              title="点击切换下一个缺口"
            >
              {navGuide.aligned ? (
                <CheckCircle2 className="h-3.5 w-3.5 shrink-0 text-emerald-300" />
              ) : (
                <Crosshair className="h-3.5 w-3.5 shrink-0 text-amber-300" />
              )}
              <span className="truncate font-medium">
                [{navGuide.holeIdx + 1}/{navGuide.total}] {navGuide.dragText}
              </span>
            </button>
            <button
              type="button"
              onClick={() => setLockedHoleIdx(null)}
              className="rounded p-0.5 text-slate-300 hover:bg-white/10 hover:text-white"
              title="关闭缺口定位"
            >
              <X className="h-3 w-3" />
            </button>
          </div>
        ) : allClearToast ? (
          <div className="flex items-center justify-center gap-1.5 rounded-lg border border-emerald-400/40 bg-emerald-500/18 px-2.5 py-1.5 text-[11px] font-medium text-emerald-200">
            <CheckCircle2 className="h-3.5 w-3.5 shrink-0" />
            <span>裁齐区域缺口已全部补齐！可直接导出</span>
          </div>
        ) : showGapWarning ? (
          <button
            type="button"
            onClick={cycleLockedHole}
            className="flex w-full items-center justify-between gap-1.5 rounded-lg border border-rose-400/40 bg-rose-500/16 px-2.5 py-1.5 text-[11px] text-rose-100 transition hover:bg-rose-500/26"
            title="查看补拍方向"
          >
            <span className="flex min-w-0 items-center gap-1.5">
              <AlertTriangle className="h-3.5 w-3.5 shrink-0 text-rose-300" />
              <span className="truncate">
                {unrepairedHoles > 0
                  ? `发现 ${unrepairedHoles} 处文字/路网缺口`
                  : `裁齐框内缺口 ${status!.badRatioPct.toFixed(1)}%`}
              </span>
            </span>
            <span className="flex shrink-0 items-center gap-1 rounded-md bg-rose-500/30 px-1.5 py-0.5 text-[10px] font-semibold text-white">
              <Crosshair className="h-3 w-3" />
              定位补拍
            </span>
          </button>
        ) : (
          <div className="truncate rounded-lg border border-white/[0.06] bg-white/[0.03] px-2.5 py-1.5 text-center text-[11px] text-slate-300">
            {status?.hint ||
              (isPan
                ? "按住鼠标拖动地图/画布，松手停顿片刻更清晰"
                : "在取景框内向下滚动滚轮即可自动拼接长图")}
          </div>
        )}

        {/* Export Mode Toggle (Pan2d only): Auto-Crop Clean Rectangle vs Full Transparent Silhouette */}
        {isPan && (
          <div className="flex flex-col gap-1.5">
            <div className="grid grid-cols-2 gap-1 rounded-xl border border-white/10 bg-white/[0.03] p-1 text-[11px]">
              <button
                type="button"
                onClick={() => setAutoCrop(true)}
                className={`flex items-center justify-center gap-1 rounded-lg py-1 font-medium transition ${
                  autoCrop
                    ? "bg-amber-400/20 text-amber-200 shadow-sm ring-1 ring-amber-300/45"
                    : "text-slate-400 hover:bg-white/[0.05] hover:text-slate-200"
                }`}
                title="裁掉不规则边缘"
              >
                <Crop className="h-3.5 w-3.5" />
                <span>裁齐矩形</span>
              </button>
              <button
                type="button"
                onClick={() => setAutoCrop(false)}
                className={`flex items-center justify-center gap-1 rounded-lg py-1 font-medium transition ${
                  !autoCrop
                    ? "bg-emerald-500/20 text-emerald-200 shadow-sm ring-1 ring-emerald-400/45"
                    : "text-slate-400 hover:bg-white/[0.05] hover:text-slate-200"
                }`}
                title="保留全部内容，空白处透明"
              >
                <Maximize2 className="h-3.5 w-3.5" />
                <span>完整轮廓</span>
              </button>
            </div>

            {/* Experimental v2.3 Block-MRF Low-Gradient Seam Toggle + A/B Replay Exporter */}
            <div className="flex items-center gap-1.5 text-[11px]">
              <button
                type="button"
                onClick={() => setExperimentalSeam((v) => !v)}
                className={`flex flex-1 items-center justify-center gap-1 rounded-xl border py-1 font-medium transition ${
                  experimentalSeam
                    ? "border-violet-400/55 bg-violet-500/20 text-violet-200"
                    : "border-white/10 bg-white/[0.03] text-slate-400 hover:bg-white/[0.07] hover:text-slate-200"
                }`}
                title="减轻拼接处的错位和色差"
              >
                <FlaskConical className="h-3.5 w-3.5" />
                <span>{experimentalSeam ? "优化接缝 ✓" : "优化接缝"}</span>
              </button>

              <button
                type="button"
                onClick={() => void handleSaveReplay()}
                disabled={savingReplay || !status || status.frameCount < 2}
                className="flex shrink-0 items-center justify-center gap-1 rounded-xl border border-white/10 bg-white/[0.04] px-2.5 py-1 text-slate-300 transition hover:bg-white/[0.1] disabled:opacity-35"
                title="保存两种拼接效果和原始截图"
              >
                <HardDriveDownload className="h-3.5 w-3.5 text-sky-300" />
                <span>{savingReplay ? "导出中…" : "导出对比图"}</span>
              </button>
            </div>
            {isPan && autoCrop && status && status.frameCount >= 2 && status.cropAreaPct < 40 && (
              <div className="rounded-lg border border-amber-400/30 bg-amber-500/12 px-2 py-1 text-center text-[10px] text-amber-200">
                裁齐后仅保留 {Math.round(status.cropAreaPct)}%，将导出完整图片
              </div>
            )}
            {exportSuccess && (
              <div className="rounded-lg border border-emerald-400/45 bg-emerald-500/20 px-2 py-1 text-center text-[11px] font-medium text-emerald-100">
                {exportSuccess}
              </div>
            )}
            {exportError && (
              <div className="rounded-lg border border-rose-400/40 bg-rose-500/15 px-2 py-1 text-center text-[10px] text-rose-200">
                {exportError}
              </div>
            )}
            {replayNotice && (
              <div className="text-center text-[10px] text-sky-300">{replayNotice}</div>
            )}
          </div>
        )}

        {/* Capture Controls: Pause / Crisp Recapture / Undo */}
        <div className="grid grid-cols-3 gap-1.5 text-[11px]">
          <button
            type="button"
            onClick={() => void invoke("toggle_stitch_pause")}
            className={`flex items-center justify-center gap-1 rounded-xl border py-1.5 transition ${
              status?.paused
                ? "border-amber-400/45 bg-amber-500/20 text-amber-200"
                : "border-white/10 bg-white/[0.05] text-slate-200 hover:bg-white/[0.1]"
            }`}
            title="暂停/继续实时拼接 (Space)"
          >
            {status?.paused ? <Play className="h-3.5 w-3.5" /> : <Pause className="h-3.5 w-3.5" />}
            <span>{status?.paused ? "继续" : "暂停"}</span>
          </button>

          <button
            type="button"
            onClick={() => void invoke("stitch_manual_capture")}
            className="flex items-center justify-center gap-1 rounded-xl border border-white/10 bg-white/[0.05] py-1.5 text-slate-200 transition hover:bg-white/[0.1]"
            title="画面清晰后重新拍摄当前区域"
          >
            <Camera className="h-3.5 w-3.5 text-emerald-300" />
            <span>补拍</span>
          </button>

          <button
            type="button"
            onClick={() => void invoke("stitch_undo")}
            disabled={!status || status.frameCount <= 1}
            className="flex items-center justify-center gap-1 rounded-xl border border-white/10 bg-white/[0.05] py-1.5 text-slate-200 transition hover:bg-white/[0.1] disabled:opacity-35"
            title="撤销上一帧拼接"
          >
            <Undo2 className="h-3.5 w-3.5" />
            <span>撤销</span>
          </button>
        </div>

        {/* Final Output Actions: Copy / Save / Save As / Pin */}
        <div className="grid grid-cols-4 gap-1.5 pt-0.5 text-xs">
          <button
            type="button"
            onClick={() => void handleFinish("copy")}
            disabled={busy}
            className="col-span-2 flex items-center justify-center gap-1.5 rounded-xl bg-sky-500 py-2 font-medium text-white shadow-md transition hover:bg-sky-400 disabled:opacity-50"
          >
            <Copy className="h-3.5 w-3.5" />
            <span>完成并复制</span>
          </button>

          <button
            type="button"
            onClick={() => void handleFinish("save")}
            disabled={busy}
            className="flex items-center justify-center gap-1 rounded-xl border border-white/15 bg-white/[0.08] py-2 text-slate-100 transition hover:bg-white/[0.15] disabled:opacity-50"
            title="保存到默认截图目录"
          >
            <Download className="h-3.5 w-3.5" />
            <span>保存</span>
          </button>

          <button
            type="button"
            onClick={() => void handleFinish("pin")}
            disabled={busy}
            className="flex items-center justify-center gap-1 rounded-xl border border-white/15 bg-white/[0.08] py-2 text-slate-100 transition hover:bg-white/[0.15] disabled:opacity-50"
            title="钉选全景图到桌面"
          >
            <Pin className="h-3.5 w-3.5" />
            <span>钉选</span>
          </button>
        </div>

        <button
          type="button"
          onClick={() => void handleFinish("saveAs")}
          disabled={busy}
          className="flex items-center justify-center gap-1.5 rounded-xl border border-white/[0.08] bg-white/[0.03] py-1.5 text-[11px] text-slate-300 transition hover:bg-white/[0.08] disabled:opacity-50"
        >
          <FolderDown className="h-3.5 w-3.5" />
          <span>{isPan && !autoCrop ? "另存为透明背景 PNG..." : "另存为 PNG…"}</span>
        </button>
      </div>
    </div>
  );
};
