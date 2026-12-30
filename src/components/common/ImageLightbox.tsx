import React, { useEffect, useRef, useState } from "react";
import {
  Check,
  Copy,
  Download,
  Maximize2,
  Minimize2,
  RotateCcw,
  X,
  ZoomIn,
  ZoomOut,
} from "lucide-react";

interface ImageLightboxProps {
  src: string;
  title?: string;
  subtitle?: string;
  /** True when mounted as the full content of a frameless rounded floating window */
  framelessWindow?: boolean;
  onClose: () => void;
  onCopy?: () => Promise<void> | void;
  onSave?: () => Promise<void | false> | void;
  fallbackSrc?: string;
}

function clamp(v: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, v));
}

export const ImageLightbox: React.FC<ImageLightboxProps> = ({
  src,
  title = "查看大图",
  subtitle,
  framelessWindow = false,
  onClose,
  onCopy,
  onSave,
  fallbackSrc,
}) => {
  const [naturalSize, setNaturalSize] = useState<{ w: number; h: number } | null>(null);
  const [scale, setScale] = useState<number>(1);
  const [fitMode, setFitMode] = useState<boolean>(true);
  const [offset, setOffset] = useState<{ x: number; y: number }>({ x: 0, y: 0 });
  const [copied, setCopied] = useState(false);
  const [source, setSource] = useState<"original" | "thumbnail" | "missing">("original");
  const [retry, setRetry] = useState(0);
  const [actionError, setActionError] = useState("");
  const [busy, setBusy] = useState(false);
  const [savedTip, setSavedTip] = useState(false);

  const stageRef = useRef<HTMLDivElement | null>(null);
  const dragRef = useRef<{ startX: number; startY: number; origX: number; origY: number } | null>(
    null
  );

  const computeFitScale = (nw: number, nh: number): number => {
    const el = stageRef.current;
    const availW = (el?.clientWidth ?? window.innerWidth) - 48;
    const availH = (el?.clientHeight ?? window.innerHeight - 72) - 48;
    if (nw <= 0 || nh <= 0) return 1;
    return clamp(Math.min(availW / nw, availH / nh, 1), 0.15, 1);
  };

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        onClose();
      } else if (e.key === "+" || e.key === "=") {
        setFitMode(false);
        setScale((s) => clamp(Number((s * 1.2).toFixed(2)), 0.15, 5));
      } else if (e.key === "-") {
        setFitMode(false);
        setScale((s) => clamp(Number((s / 1.2).toFixed(2)), 0.15, 5));
      } else if (e.key === "0") {
        if (naturalSize) {
          setFitMode(true);
          setScale(computeFitScale(naturalSize.w, naturalSize.h));
          setOffset({ x: 0, y: 0 });
        }
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [onClose, naturalSize]);

  const handleImgLoad = (e: React.SyntheticEvent<HTMLImageElement>) => {
    const nw = e.currentTarget.naturalWidth;
    const nh = e.currentTarget.naturalHeight;
    setNaturalSize({ w: nw, h: nh });
    setScale(computeFitScale(nw, nh));
    setFitMode(true);
    setOffset({ x: 0, y: 0 });
  };

  const handleWheel = (e: React.WheelEvent) => {
    e.preventDefault();
    e.stopPropagation();
    const factor = e.deltaY < 0 ? 1.15 : 1 / 1.15;
    setFitMode(false);
    setScale((prev) => clamp(Number((prev * factor).toFixed(3)), 0.15, 5));
  };

  const toggleFitOrActual = () => {
    if (!naturalSize) return;
    if (fitMode) {
      setFitMode(false);
      setScale(1);
      setOffset({ x: 0, y: 0 });
    } else {
      setFitMode(true);
      setScale(computeFitScale(naturalSize.w, naturalSize.h));
      setOffset({ x: 0, y: 0 });
    }
  };

  const onStageMouseDown = (e: React.MouseEvent) => {
    if (e.button !== 0) return;
    e.preventDefault();
    dragRef.current = {
      startX: e.clientX,
      startY: e.clientY,
      origX: offset.x,
      origY: offset.y,
    };
  };

  const pendingPan = useRef<{ x: number; y: number } | null>(null);
  const panFrame = useRef<number | null>(null);
  const flushPan = () => {
    if (panFrame.current !== null) cancelAnimationFrame(panFrame.current);
    panFrame.current = null;
    if (pendingPan.current) setOffset(pendingPan.current);
    pendingPan.current = null;
  };
  useEffect(() => () => {
    if (panFrame.current !== null) cancelAnimationFrame(panFrame.current);
  }, []);

  const onStageMouseMove = (e: React.MouseEvent) => {
    const d = dragRef.current;
    if (!d) return;
    pendingPan.current = {
      x: d.origX + (e.clientX - d.startX),
      y: d.origY + (e.clientY - d.startY),
    };
    if (panFrame.current === null) panFrame.current = requestAnimationFrame(flushPan);
  };

  const onStageMouseUp = () => {
    flushPan();
    dragRef.current = null;
  };

  const runAction = async (action: "copy" | "save") => {
    if (busy || source !== "original") return;
    setBusy(true);
    setActionError("");
    setCopied(false);
    setSavedTip(false);
    try {
      if (action === "copy" && onCopy) {
        await onCopy();
        setCopied(true);
        window.setTimeout(() => setCopied(false), 1200);
      } else if (action === "save" && onSave && (await onSave()) !== false) {
        setSavedTip(true);
        window.setTimeout(() => setSavedTip(false), 1400);
      }
    } catch (error) {
      setActionError(String(error));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div
      className={`fixed inset-0 z-50 flex flex-col overflow-hidden ys-image-preview bg-slate-950/95 backdrop-blur-xl select-none ${
        framelessWindow ? "rounded-2xl border border-white/15" : ""
      }`}
      onMouseDown={(e) => e.stopPropagation()}
    >
      {/* Top Floating Liquid Glass Toolbar (draggable when hosted in frameless window, responsive at any width) */}
      <div
        data-tauri-drag-region={framelessWindow ? true : undefined}
        className={`flex shrink-0 flex-wrap items-center justify-between gap-x-2 gap-y-1.5 border-b border-white/10 bg-slate-800/90 px-3 py-2 ${
          framelessWindow ? "cursor-move" : ""
        }`}
      >
        <div
          data-tauri-drag-region={framelessWindow ? true : undefined}
          className="flex min-w-0 flex-1 items-center gap-2 overflow-hidden"
        >
          <span
            data-tauri-drag-region={framelessWindow ? true : undefined}
            className="min-w-0 truncate text-xs font-semibold text-slate-100"
          >
            {title}
          </span>
          {naturalSize && (
            <span className="hidden shrink-0 rounded-md border border-white/12 bg-white/[0.06] px-1.5 py-0.5 font-mono text-[10px] text-sky-300 sm:inline-block">
              {naturalSize.w} × {naturalSize.h}
            </span>
          )}
          {subtitle && (
            <span className="hidden min-w-0 truncate text-[11px] text-slate-400 lg:inline">
              {subtitle}
            </span>
          )}
        </div>

        <div className="flex max-w-full shrink-0 flex-wrap items-center justify-end gap-1">
          <button
            type="button"
            onClick={() => {
              setFitMode(false);
              setScale((s) => clamp(Number((s / 1.2).toFixed(2)), 0.15, 5));
            }}
            className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg text-slate-200 transition hover:bg-white/12 hover:text-white"
            title="缩小 (-)"
          >
            <ZoomOut className="h-3.5 w-3.5" />
          </button>

          <span className="min-w-[42px] shrink-0 text-center font-mono text-[11px] text-slate-200">
            {Math.round(scale * 100)}%
          </span>

          <button
            type="button"
            onClick={() => {
              setFitMode(false);
              setScale((s) => clamp(Number((s * 1.2).toFixed(2)), 0.15, 5));
            }}
            className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg text-slate-200 transition hover:bg-white/12 hover:text-white"
            title="放大 (+)"
          >
            <ZoomIn className="h-3.5 w-3.5" />
          </button>

          <button
            type="button"
            onClick={toggleFitOrActual}
            className="flex h-7 shrink-0 items-center gap-1 rounded-lg border border-white/12 bg-white/[0.05] px-2 text-[11px] text-slate-200 transition hover:bg-white/12 hover:text-white"
            title="切换 1:1 原始像素 / 适应窗口（双击图片也可切换）"
          >
            {fitMode ? <Maximize2 className="h-3.5 w-3.5" /> : <Minimize2 className="h-3.5 w-3.5" />}
            <span className="hidden sm:inline">{fitMode ? "1:1" : "适应"}</span>
          </button>

          <button
            type="button"
            onClick={() => {
              if (naturalSize) {
                setFitMode(true);
                setScale(computeFitScale(naturalSize.w, naturalSize.h));
                setOffset({ x: 0, y: 0 });
              }
            }}
            className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg text-slate-300 transition hover:bg-white/12 hover:text-white"
            title="重置视图 (0)"
          >
            <RotateCcw className="h-3.5 w-3.5" />
          </button>

          {(onCopy || onSave) && <div className="mx-0.5 h-4 w-px shrink-0 bg-white/15" />}

          {onCopy && (
            <button
              type="button"
              disabled={busy || source !== "original"}
              onClick={() => void runAction("copy")}
              className="glass-btn-sky disabled:opacity-40 flex h-7 shrink-0 items-center gap-1 rounded-lg px-2.5 text-[11px] font-medium"
              title="复制原图到剪贴板"
            >
              {copied ? <Check className="h-3.5 w-3.5" /> : <Copy className="h-3.5 w-3.5" />}
              <span className="hidden sm:inline">{copied ? "已复制" : "复制原图"}</span>
            </button>
          )}

          {onSave && (
            <button
              type="button"
              disabled={busy || source !== "original"}
              onClick={() => void runAction("save")}
              className="glass-btn disabled:opacity-40 flex h-7 shrink-0 items-center gap-1 rounded-lg px-2.5 text-[11px]"
              title="另存为文件"
            >
              {savedTip ? (
                <Check className="h-3.5 w-3.5 text-emerald-400" />
              ) : (
                <Download className="h-3.5 w-3.5" />
              )}
              <span className="hidden sm:inline">{savedTip ? "已保存" : "另存为"}</span>
            </button>
          )}

          <button
            type="button"
            onClick={onClose}
            className="ml-0.5 flex h-7 w-7 shrink-0 items-center justify-center rounded-lg text-rose-400 transition hover:bg-rose-500/20 hover:text-rose-300"
            title="关闭 (Esc)"
          >
            <X className="h-4 w-4" />
          </button>
        </div>
      </div>

      {/* Interactive Zoom/Pan Stage */}
      <div
        ref={stageRef}
        className="relative flex flex-1 cursor-grab items-center justify-center overflow-hidden active:cursor-grabbing"
        onWheel={handleWheel}
        onMouseDown={onStageMouseDown}
        onMouseMove={onStageMouseMove}
        onMouseUp={onStageMouseUp}
        onMouseLeave={onStageMouseUp}
        onDoubleClick={toggleFitOrActual}
      >
        {(source !== "original" || actionError) && (
          <div role="alert" className="absolute inset-x-4 top-3 z-10 mx-auto w-fit rounded-lg bg-black/80 px-3 py-2 text-xs text-white">
            {source === "missing" ? "无法加载图片，请检查原文件" :
              source === "thumbnail" ? "原图不可用，当前仅显示缩略图" : actionError}
            {source !== "original" && (
              <button
                type="button"
                className="ml-3 underline"
                onClick={() => {
                  setNaturalSize(null);
                  setActionError("");
                  setRetry(n => n + 1);
                  setSource("original");
                }}
              >重试</button>
            )}
          </div>
        )}
        <img
          key={retry}
          hidden={source === "missing"}
          src={source === "original" ? src : fallbackSrc}
          onError={() => setSource(source === "original" && fallbackSrc ? "thumbnail" : "missing")}
          alt={title}
          onLoad={handleImgLoad}
          draggable={false}
          className="max-w-none rounded-lg border border-white/12 shadow-[0_24px_64px_rgba(0,0,0,0.65)] transition-transform duration-75"
          style={{
            transform: `translate(${offset.x}px, ${offset.y}px) scale(${scale})`,
            imageRendering: scale >= 1.5 ? "pixelated" : "auto",
          }}
        />
      </div>

      <div className="shrink-0 border-t border-white/[0.06] bg-slate-900/90 px-4 py-1.5 text-center text-[11px] text-slate-400">
        滚轮缩放 · 左键拖拽平移 · 双击切换 1:1 原寸 · Esc 关闭
      </div>
    </div>
  );
};
