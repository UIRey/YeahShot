import React, { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { PhysicalSize } from "@tauri-apps/api/dpi";
import {
  Check,
  Copy,
  Eye,
  EyeOff,
  Ghost,
  RotateCcw,
  X,
} from "lucide-react";
import type { PinMetaDto } from "@/lib/types";
import { useCaptureHotkeys } from "@/lib/useCaptureHotkeys";

const TOP_DOCK_PX = 42;
const MIN_WIN_W_PX = 256;

function clamp(v: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, v));
}

function computePinFontSize(
  widthCss: number,
  heightCss: number,
  measuredFontCss: number,
  lineCount: number,
  text: string
): number {
  const len = Math.max(1, text.length);
  const cjkRatio = (text.match(/[\u4E00-\u9FFF\u3040-\u30FF]/g)?.length ?? 0) / len;
  const visualAdjust = cjkRatio > 0.35 ? 0.94 : 1.0;
  const originalSize = clamp(Math.round(measuredFontCss * visualAdjust * 10) / 10, 9, 48);
  const avgCharAspect = 0.56 + cjkRatio * 0.44;
  const effH =
    lineCount > 1
      ? Math.max(heightCss, originalSize * lineCount * 1.2)
      : Math.max(heightCss, originalSize * 1.35);
  const area = Math.max(80, (widthCss + 12) * effH);
  const fitSize = Math.sqrt(area / (len * avgCharAspect * 1.24));
  return clamp(Math.min(originalSize, Math.floor(fitSize + 1)), 9, originalSize);
}

export const PinApp: React.FC = () => {
  useCaptureHotkeys();
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const imgContainerRef = useRef<HTMLDivElement | null>(null);
  const [pin, setPin] = useState<PinMetaDto | null>(null);
  const [zoom, setZoom] = useState<number>(1);
  const [opacity, setOpacity] = useState<number>(1);
  const [showOriginal, setShowOriginal] = useState<boolean>(false);
  const [hovered, setHovered] = useState<boolean>(false);
  const [copiedTip, setCopiedTip] = useState<string | null>(null);
  const [clickThrough, setClickThrough] = useState<boolean>(false);
  const [imgCssSize, setImgCssSize] = useState<{ w: number; h: number }>({ w: 1, h: 1 });

  useEffect(() => {
    const el = imgContainerRef.current;
    if (!el) return;
    const ro = new ResizeObserver((entries) => {
      for (const entry of entries) {
        setImgCssSize({
          w: Math.max(1, entry.contentRect.width),
          h: Math.max(1, entry.contentRect.height),
        });
      }
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, [pin?.id]);

  useEffect(() => {
    let active = true;
    void invoke<PinMetaDto | null>("get_pin_data").then(async (meta) => {
      if (!active || !meta) return;
      setPin(meta);

      if (meta.kind !== "color" && meta.width > 0 && meta.height > 0) {
        try {
          const res = await fetch(`http://capture.localhost/pin/${meta.id}`, {
            cache: "no-store",
          });
          if (!res.ok) return;
          const buf = await res.arrayBuffer();
          const rgba = new Uint8ClampedArray(buf);
          const canvas = canvasRef.current;
          if (canvas && rgba.length === meta.width * meta.height * 4) {
            canvas.width = meta.width;
            canvas.height = meta.height;
            const ctx = canvas.getContext("2d");
            if (ctx) {
              ctx.putImageData(new ImageData(rgba, meta.width, meta.height), 0, 0);
            }
          }
        } catch (err) {
          console.error("Failed to fetch pin RGBA:", err);
        }
      }
    });
    return () => {
      active = false;
    };
  }, []);

  const flashTip = (msg: string) => {
    setCopiedTip(msg);
    window.setTimeout(() => setCopiedTip(null), 900);
  };

  const applyZoom = async (nextZoom: number) => {
    if (!pin || pin.kind === "color") return;
    const clamped = clamp(Number(nextZoom.toFixed(2)), 0.25, 4.0);
    setZoom(clamped);
    const scaledW = Math.round(pin.width * clamped);
    const scaledH = Math.round(pin.height * clamped);
    const scale = window.devicePixelRatio || 1;
    const winW = Math.max(Math.ceil(MIN_WIN_W_PX * scale), scaledW);
    const winH = Math.max(40, scaledH) + Math.max(TOP_DOCK_PX, Math.ceil(32 * scale));
    try {
      await getCurrentWebviewWindow().setSize(new PhysicalSize(winW, winH));
    } catch {
      // ignore
    }
  };

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        void invoke("close_pin_window");
      } else if (e.code === "Space" && pin?.kind === "translate") {
        e.preventDefault();
        setShowOriginal((prev) => !prev);
      } else if ((e.ctrlKey || e.metaKey) && (e.key === "c" || e.key === "C")) {
        e.preventDefault();
        if (pin?.kind === "translate" && !showOriginal) {
          const text = pin.blocks
            .map((b) => (pin.translations[b.id] ?? "").trim())
            .filter(Boolean)
            .join("\n\n");
          if (text) {
            void invoke("copy_text", { text });
            flashTip("译文已复制");
          }
        } else if (pin?.kind === "color" && pin.colorInfo) {
          void invoke("copy_text", { text: pin.colorInfo.hex });
          flashTip("HEX 已复制");
        } else {
          void invoke("copy_pin_image");
          flashTip("图片已复制");
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [pin, showOriginal]);

  const onWheel = (e: React.WheelEvent) => {
    e.preventDefault();
    if (e.ctrlKey) {
      const delta = e.deltaY < 0 ? 0.08 : -0.08;
      setOpacity((prev) => clamp(Number((prev + delta).toFixed(2)), 0.2, 1));
    } else if (pin && pin.kind !== "color") {
      const factor = e.deltaY < 0 ? 1.1 : 0.91;
      void applyZoom(zoom * factor);
    }
  };

  const onDragStart = (e: React.MouseEvent) => {
    if (e.button === 1) {
      e.preventDefault();
      void invoke("close_pin_window");
      return;
    }
    if (e.button !== 0) return;
    void getCurrentWebviewWindow().startDragging();
  };

  const toggleClickThrough = async () => {
    const next = !clickThrough;
    setClickThrough(next);
    await invoke("set_pin_click_through", { ignore: next });
  };

  if (!pin) {
    return <div className="h-screen w-screen bg-transparent" />;
  }

  // Color Swatch Pin Card
  if (pin.kind === "color" && pin.colorInfo) {
    const info = pin.colorInfo;
    return (
      <div
        className="relative flex h-screen w-screen flex-col justify-between overflow-hidden rounded-2xl border border-white/30 p-3 shadow-2xl"
        style={{
          backgroundColor: info.hex,
          color: info.textColor,
          opacity,
        }}
        onMouseDown={onDragStart}
        onWheel={onWheel}
        onMouseEnter={() => setHovered(true)}
        onMouseLeave={() => setHovered(false)}
      >
        <div className="flex items-center justify-between">
          <span className="font-mono text-base font-bold tracking-tight">{info.hex}</span>
          <button
            type="button"
            onMouseDown={(e) => e.stopPropagation()}
            onClick={() => void invoke("close_pin_window")}
            className="rounded-full bg-black/15 p-1 transition hover:bg-black/30"
            title="关闭色卡 (Esc / 中键)"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>

        <div className="space-y-1 font-mono text-[11px] opacity-90">
          {(
            [
              ["RGB", info.rgb],
              ["HSL", info.hsl],
              ["OKLCH", info.oklch],
            ] as const
          ).map(([label, val]) => (
            <button
              key={label}
              type="button"
              onMouseDown={(e) => e.stopPropagation()}
              onClick={() => {
                void invoke("copy_text", { text: val });
                flashTip(`${label} 已复制`);
              }}
              className="flex w-full items-center justify-between rounded bg-black/10 px-2 py-0.5 text-left transition hover:bg-black/20"
            >
              <span className="truncate">{val}</span>
              <Copy className="h-2.5 w-2.5 shrink-0 opacity-75" />
            </button>
          ))}
        </div>

        <div className="flex items-center justify-between text-[10px] font-medium opacity-85">
          <span>白底 {info.contrastWhite}</span>
          <span>黑底 {info.contrastBlack}</span>
          <span>{copiedTip ?? (hovered ? "Ctrl+滚轮调透明" : "点击值复制")}</span>
        </div>
      </div>
    );
  }

  // Image / Dual-layer Translation Pin with EXTERNAL transparent top toolbar dock (NEVER overlaps image!)
  const dpr = window.devicePixelRatio || 1;
  const dockCssH = TOP_DOCK_PX / dpr;
  const naturalCssW = Math.round(pin.width * zoom) / dpr;
  const naturalCssH = Math.round(pin.height * zoom) / dpr;
  const scaleX = imgCssSize.w / Math.max(1, pin.width);
  const scaleY = imgCssSize.h / Math.max(1, pin.height);

  return (
    <div
      className="flex h-screen w-screen flex-col items-start bg-transparent"
      onMouseEnter={() => setHovered(true)}
      onMouseLeave={() => setHovered(false)}
      onWheel={onWheel}
    >
      {/* External Transparent Top Dock: floating toolbar lives OUTSIDE above the image! */}
      <div
        className="flex w-full shrink-0 items-center justify-start bg-transparent pb-1.5"
        style={{ height: Math.max(32, dockCssH) }}
        onMouseDown={onDragStart}
      >
        <div
          className={`flex items-center gap-1 whitespace-nowrap rounded-full border border-white/25 bg-slate-950/88 px-2.5 py-1 text-[11px] text-slate-100 shadow-lg backdrop-blur-md transition-opacity duration-150 ${
            hovered ? "opacity-100" : "pointer-events-none opacity-0"
          }`}
          onMouseDown={(e) => e.stopPropagation()}
        >
          <span className="px-1 font-mono text-[10px] text-sky-300">
            {Math.round(zoom * 100)}%
          </span>

          {pin.kind === "translate" && (
            <button
              type="button"
              onClick={() => setShowOriginal((p) => !p)}
              className="flex shrink-0 items-center gap-1 rounded-full px-2 py-0.5 text-slate-100 hover:bg-white/15"
              title="切换原图 / 译文 (双击图片或空格)"
            >
              {showOriginal ? <Eye className="h-3 w-3" /> : <EyeOff className="h-3 w-3" />}
              <span>{showOriginal ? "译文" : "原图"}</span>
            </button>
          )}

          <button
            type="button"
            onClick={() => {
              if (pin.kind === "translate" && !showOriginal) {
                const full = pin.blocks
                  .map((b) => (pin.translations[b.id] ?? "").trim())
                  .filter(Boolean)
                  .join("\n\n");
                void invoke("copy_text", { text: full });
                flashTip("译文已复制");
              } else {
                void invoke("copy_pin_image");
                flashTip("图片已复制");
              }
            }}
            className="shrink-0 rounded-full p-1 hover:bg-white/15"
            title="复制内容 (Ctrl+C)"
          >
            <Copy className="h-3 w-3" />
          </button>

          <button
            type="button"
            onClick={() => {
              setOpacity(1);
              void applyZoom(1);
            }}
            className="shrink-0 rounded-full p-1 hover:bg-white/15"
            title="重置 100% 大小与透明度"
          >
            <RotateCcw className="h-3 w-3" />
          </button>

          <button
            type="button"
            onClick={() => void toggleClickThrough()}
            className="shrink-0 rounded-full p-1 text-amber-300 hover:bg-white/15"
            title="开启鼠标穿透（可从托盘菜单恢复）"
          >
            <Ghost className="h-3 w-3" />
          </button>

          <button
            type="button"
            onClick={() => void invoke("close_pin_window")}
            className="shrink-0 rounded-full p-1 text-rose-300 hover:bg-rose-500/20"
            title="关闭贴图 (Esc / 中键)"
          >
            <X className="h-3 w-3" />
          </button>
        </div>
      </div>

      {/* Pinned Image Surface — 100% unobstructed! */}
      <div
        ref={imgContainerRef}
        className="relative overflow-hidden rounded-lg border border-sky-400/50 bg-slate-950 shadow-[0_10px_30px_rgba(2,6,23,0.45)]"
        style={{
          width: Math.min(window.innerWidth, Math.max(40, naturalCssW)),
          height: Math.min(window.innerHeight - Math.max(32, dockCssH), Math.max(24, naturalCssH)),
          opacity,
        }}
        onMouseDown={onDragStart}
        onDoubleClick={() => {
          if (pin.kind === "translate") setShowOriginal((p) => !p);
        }}
      >
        <canvas ref={canvasRef} className="block h-full w-full" />

        {pin.kind === "translate" && pin.blocks.length > 0 && (
          <div
            className={`pointer-events-none absolute inset-0 transition-opacity duration-150 ${
              showOriginal ? "opacity-0" : "opacity-100"
            }`}
          >
            {pin.blocks.map((block) => {
              const bx = block.x * scaleX;
              const by = block.y * scaleY;
              const bw = Math.max(16, block.width * scaleX);
              const bh = Math.max(12, block.height * scaleY);
              const measuredFontCss = Math.max(
                9,
                (block.fontSizePx ?? block.avgLineHeightPx * 0.66) * scaleY
              );
              const text = (pin.translations[block.id] ?? "").trim() || block.rawText;
              const fontSize = computePinFontSize(bw, bh, measuredFontCss, block.lineCount, text);
              const lineH =
                block.lineCount > 1
                  ? clamp(
                      (bh - fontSize) / Math.max(1, block.lineCount - 1),
                      fontSize * 1.18,
                      fontSize * 1.72
                    )
                  : fontSize * 1.18;

              const padX = 2;
              const padY = 2;
              const complexDark =
                block.bgColor.startsWith("#") &&
                parseInt(block.bgColor.slice(1, 3), 16) < 128;
              return (
                <div
                  key={block.id}
                  className={`absolute flex overflow-hidden rounded-[3px] ${
                    block.lineCount > 1 ? "items-start" : "items-center"
                  }`}
                  style={{
                    left: bx - padX,
                    top: by - padY,
                    width: bw + padX * 2 + 4,
                    minHeight: bh + padY * 2,
                    paddingLeft: padX,
                    paddingRight: padX,
                    paddingTop: padY - 1,
                    paddingBottom: padY - 1,
                    backgroundColor: block.isComplexBg
                      ? complexDark
                        ? "rgba(15, 23, 42, 0.94)"
                        : "rgba(248, 250, 252, 0.96)"
                      : block.bgColor,
                    backdropFilter: block.isComplexBg ? "blur(10px)" : undefined,
                    boxShadow: block.isComplexBg ? undefined : `0 0 2px 1px ${block.bgColor}`,
                    color: block.textColor,
                    fontSize,
                    fontWeight: block.fontWeight ?? 400,
                    lineHeight: `${lineH}px`,
                  }}
                >
                  <span className="w-full break-words">{text}</span>
                </div>
              );
            })}
          </div>
        )}

        {copiedTip && (
          <div className="pointer-events-none absolute bottom-1.5 left-1/2 -translate-x-1/2 whitespace-nowrap rounded-full bg-sky-500/95 px-2.5 py-0.5 text-[11px] font-medium text-white shadow">
            <span className="inline-flex items-center gap-1">
              <Check className="h-3 w-3" />
              {copiedTip}
            </span>
          </div>
        )}
      </div>
    </div>
  );
};
