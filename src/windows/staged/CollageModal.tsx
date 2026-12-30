import React, { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { save as saveDialog } from "@tauri-apps/plugin-dialog";
import {
  Columns2,
  Copy,
  Download,
  FolderDown,
  LayoutGrid,
  Loader2,
  Rows2,
  Sparkles,
  X,
} from "lucide-react";
import { freeCollage, regularCollage } from "./freeCollage";
import type { BoardItem } from "@/lib/types";

export type CollageMode = "horizontal" | "vertical" | "grid" | "free";
type BgMode = "dark" | "light" | "transparent";

interface Props {
  origin: { boardId: string; incognito: boolean };
  exportLock: { current: boolean };
  items: BoardItem[];
  initialMode: CollageMode;
  getPreviewUrl: (id: string) => string;
  onClose: () => void;
  onDone: (message: string) => void;
}

const MODES: { id: CollageMode; label: string; Icon: React.FC<{ size?: number }> }[] = [
  { id: "horizontal", label: "横向", Icon: Columns2 },
  { id: "vertical", label: "纵向", Icon: Rows2 },
  { id: "grid", label: "网格", Icon: LayoutGrid },
  { id: "free", label: "自由", Icon: Sparkles },
];

// Render off-screen cards too, independently of viewport zoom and culling.
function renderTextCard(item: BoardItem) {
  const canvas = document.createElement("canvas");
  const ctx = canvas.getContext("2d")!;
  const light = document.documentElement.dataset.theme === "light";
  const width = Math.max(120, Math.min(1600, Math.round(item.width)));
  const text = item.textContent ?? "";
  const color = item.textStyle === "color";
  const code = item.textStyle === "code";
  const font = code ? "13px Consolas, monospace" : "13px 'Microsoft YaHei', sans-serif";
  ctx.font = font;
  const rows: { value: string; muted: boolean }[] = [];
  function wrap(value: string, muted: boolean) {
    for (const paragraph of value.replace(/\t/g, "    ").split(/\r?\n/)) {
      let line = "";
      for (const ch of paragraph) {
        if (line && ctx.measureText(line + ch).width > width - 24) {
          rows.push({value: line, muted});
          line = "";
        }
        line += ch;
      }
      rows.push({value: line, muted});
    }
  }
  if (item.textSecondary && !color) wrap(item.textSecondary, true);
  wrap(text, false);
  if (color && item.textSecondary) wrap(item.textSecondary, true);
  const bar = color ? Math.round(item.height * .42) : 0;
  const height = Math.max(Math.round(item.height), 24 + rows.length * 21 + bar);
  if (height > 16384) throw Error("文字卡过长，请分成几张后再拼图");
  canvas.width = width;
  canvas.height = height;
  ctx.fillStyle = light ? "#fafbfc" : "#202225";
  ctx.fillRect(0, 0, width, height);
  if (color) {
    ctx.fillStyle = text.trim();
    ctx.fillRect(0, 0, width, bar);
  }
  ctx.font = font;
  rows.forEach(({value, muted}, i) => {
    ctx.fillStyle = muted ? (light ? "#535e6a" : "#b6bec9") : (light ? "#191c1f" : "#f4f5f7");
    ctx.fillText(value, 12, bar + 27 + i * 21);
  });
  return canvas;
}

export const CollageModal: React.FC<Props> = ({
  items,
  initialMode,
  origin,
  exportLock,
  getPreviewUrl,
  onClose,
  onDone,
}) => {
  const [mode, setMode] = useState<CollageMode>(initialMode);
  const [alignMax, setAlignMax] = useState(true);
  const [gap, setGap] = useState(16);
  const [padding, setPadding] = useState(20);
  const [cornerRadius, setCornerRadius] = useState(12);
  const [background, setBackground] = useState<BgMode>("dark");
  const [addToBoard, setAddToBoard] = useState(true);
  const [busy, setBusy] = useState<string | null>(null);
  const [errMsg, setErrMsg] = useState<string | null>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const loadedImgsRef = useRef<Map<string, HTMLImageElement>>(new Map());
  const [loadedTick, setLoadedTick] = useState(0);

  const cards = useMemo(() => {
    const rendered = new Map<string, HTMLCanvasElement>();
    try {
      for (const it of items) if (it.kind === "text") rendered.set(it.id, renderTextCard(it));
      return {rendered, error: ""};
    } catch (err) {
      return {rendered, error: String(err)};
    }
  }, [items]);
  const orderedItems = useMemo(
    () => items.map(it => {
      const card = cards.rendered.get(it.id);
      return card ? {...it, width: card.width, height: card.height} : it;
    }).sort((a, b) => a.zIndex - b.zIndex),
    [items, cards],
  );

  const [missing, setMissing] = useState(0);
  const retryPreview = useRef<(() => void) | null>(null);
  const dialogRef = useRef<HTMLDialogElement>(null);
  React.useLayoutEffect(() => {
    const dialog = dialogRef.current!;
    dialog.showModal();
    dialog.querySelector<HTMLButtonElement>('button[aria-pressed="true"]')?.focus({ preventScroll: true });
    return () => dialog.close();
  }, []);
  useEffect(() => {
    const map = loadedImgsRef.current;
    const pending = new Set<HTMLImageElement>();
    let frame = 0;
    const failures: string[] = [];
    setMissing(0);
    const redraw = () => {
      if (frame) return;
      frame = requestAnimationFrame(() => {
        frame = 0;
        setLoadedTick(t => t + 1);
        setMissing(failures.length);
      });
    };
    const needed = new Set(orderedItems.filter(it => it.kind !== "text").map(it => it.id));
    for (const id of map.keys()) if (!needed.has(id)) map.delete(id);
    const queue = [...needed].filter(id => !map.has(id));
    let cursor = 0;
    let stopped = false;
    // Match the board's three decode lanes; never enqueue the whole board in
    // the WebView protocol. Both success and failure release their slot.
    function next() {
      if (stopped || cursor >= queue.length) return;
      const id = queue[cursor++];
      const img = new Image();
      pending.add(img);
      img.crossOrigin = "anonymous";
      const complete = (loaded: boolean) => {
        if (stopped || !pending.delete(img)) return;
        img.onload = img.onerror = null;
        if (loaded) map.set(id, img);
        else failures.push(id);
        redraw();
        next();
      };
      img.onload = () => complete(true);
      img.onerror = () => complete(false);
      img.src = getPreviewUrl(id);
    }
    const fillSlots = () => {
      while (!stopped && pending.size < 3 && cursor < queue.length) next();
    };
    retryPreview.current = () => {
      if (!failures.length) return;
      queue.splice(0, cursor, ...failures.splice(0));
      cursor = 0;
      setMissing(0);
      fillSlots();
    };
    fillSlots();
    return () => {
      stopped = true;
      retryPreview.current = null;
      cancelAnimationFrame(frame);
      pending.forEach(img => {
        img.onload = img.onerror = null;
        img.removeAttribute("src");
      });
    };
  }, [orderedItems, getPreviewUrl]);

  const layout = useMemo(
    () => mode === "free" ? freeCollage(orderedItems, padding)
      : regularCollage(orderedItems, mode, alignMax, gap, padding),
    [orderedItems, mode, alignMax, gap, padding],
  );
  const layoutError = cards.error || (!layout ? "素材比例差异过大，请关闭等比齐边" : "");

  useEffect(() => {
    const cv = canvasRef.current;
    if (!cv || !orderedItems.length) return;
    const ctx = cv.getContext("2d");
    if (!ctx) return;
    const W = cv.width;
    const H = cv.height;
    ctx.clearRect(0, 0, W, H);

    // Checkerboard backdrop so transparent background is visually unmistakable
    const sq = 12;
    for (let y = 0; y < H; y += sq) {
      for (let x = 0; x < W; x += sq) {
        ctx.fillStyle = ((x / sq + y / sq) & 1) === 0 ? "rgba(148,163,184,0.12)" : "rgba(15,23,42,0.18)";
        ctx.fillRect(x, y, sq, sq);
      }
    }

    if (!layout || layoutError) return;
    const {width: rawW, height: rawH, slots} = layout;
    const fit = Math.min((W - 28) / rawW, (H - 28) / rawH);
    const dw = rawW * fit;
    const dh = rawH * fit;
    const ox = (W - dw) / 2;
    const oy = (H - dh) / 2;

    if (background !== "transparent") {
      ctx.fillStyle = background === "light" ? "#f8fafc" : "#0b1220";
      ctx.fillRect(ox, oy, dw, dh);
    }
    ctx.strokeStyle = "rgba(125,211,252,0.35)";
    ctx.lineWidth = 1;
    ctx.strokeRect(ox + 0.5, oy + 0.5, dw - 1, dh - 1);

    const imgs = loadedImgsRef.current;
    for (const s of slots) {
      const rx = ox + s.x * fit;
      const ry = oy + s.y * fit;
      const rw = s.w * fit;
      const rh = s.h * fit;
      const rad = Math.min(cornerRadius * fit, rw / 2, rh / 2);

      ctx.save();
      ctx.beginPath();
      ctx.roundRect(rx, ry, rw, rh, rad);
      ctx.clip();
      const img = cards.rendered.get(s.item.id) ?? imgs.get(s.item.id);
      if (img) {
        ctx.drawImage(img, rx, ry, rw, rh);
      } else {
        ctx.fillStyle = "rgba(56,189,248,0.22)";
        ctx.fillRect(rx, ry, rw, rh);
      }
      ctx.restore();
    }
  }, [layout, layoutError, orderedItems, cornerRadius, background, loadedTick]);

  const execute = async (action: "copy" | "save" | "saveAs") => {
    if (busy || layoutError || exportLock.current) return;
    exportLock.current = true;
    setErrMsg(null);
    setBusy(action);
    try {
      let customPath: string | null = null;
      if (action === "saveAs") {
        const picked = await saveDialog({
          defaultPath: `YeahShot_Board_${mode}_${Date.now()}.png`,
          filters: [{ name: "PNG 图像", extensions: ["png"] }],
        });
        if (!picked) return;
        customPath = picked;
      }
      const textCards = Object.fromEntries(Array.from(cards.rendered, ([id, card]) =>
        [id, card.toDataURL("image/png").split(",")[1]]));
      const msg = await invoke<string>("compose_board_collage", {
        req: {
          origin,
          mode,
          textCards,
          itemIds: orderedItems.map((i) => i.id),
          freeItems: orderedItems.map((i) => ({
            id: i.id,
            x: i.x,
            y: i.y,
            width: i.displayW,
            height: i.displayH,
            zIndex: i.zIndex,
          })),
          alignMax,
          gap,
          padding,
          cornerRadius,
          background,
          action,
          customPath,
          addToBoard,
        },
      });
      onDone(msg);
      onClose();
    } catch (err) {
      setErrMsg(String(err));
    } finally {
      exportLock.current = false;
      setBusy(null);
    }
  };

  return (
    <dialog
      ref={dialogRef}
      aria-label="拼图与导出"
      className="fixed inset-0 m-0 flex h-full max-h-none w-full max-w-none items-center justify-center border-0 bg-transparent p-4 backdrop:bg-slate-950/65 backdrop:backdrop-blur-sm"
      onCancel={e => {
        e.preventDefault();
        if (!exportLock.current) onClose();
      }}
      onMouseDown={(e) => {
        if (e.target === e.currentTarget && !exportLock.current) onClose();
      }}
    >
      <div aria-busy={!!busy} className="ys-hud-shell flex max-h-full w-full max-w-[660px] flex-col overflow-hidden rounded-2xl border border-white/20 text-slate-100 shadow-2xl">
        <div className="ys-hud-bar flex items-center justify-between border-b px-4 py-3">
          <div className="flex items-center gap-2">
            <span className="text-sm font-semibold text-white">拼图与导出</span>
            <span className="rounded-md bg-sky-500/20 px-1.5 py-0.5 font-mono text-[11px] text-sky-200">
              {orderedItems.length} 项素材
            </span>
          </div>
          <button
            type="button"
            disabled={!!busy}
            title="关闭拼图" onClick={onClose}
            className="flex h-7 w-7 items-center justify-center rounded-lg text-slate-400 hover:bg-white/10 hover:text-white"
          >
            <X size={16} />
          </button>
        </div>

        <div className="grid min-h-0 grid-cols-1 gap-4 overflow-y-auto overscroll-contain p-4 sm:grid-cols-[1.25fr_1fr]">
          <div className="flex min-w-0 flex-col gap-2">
            <div className="overflow-hidden rounded-xl border border-white/12 bg-slate-950/70">
              <canvas ref={canvasRef} width={360} height={270} className="block h-[240px] w-full object-contain" />
            </div>
            <div className="text-center text-[11px] text-slate-400">
              {layout && !layoutError && (
                <span>{layout.width} × {layout.height} px{layout.reduced && " · 已等比缩小"}</span>
              )}
              {missing > 0 && (
                <div role="status">
                  {missing} 项预览加载失败
                  <button type="button" className="ml-2 underline" disabled={!!busy}
                    onClick={() => retryPreview.current?.()}>重试</button>
                </div>
              )}
            </div>
          </div>

          <fieldset disabled={!!busy} aria-label="拼图设置" className="flex min-w-0 flex-col gap-3 text-xs disabled:opacity-70">
            <div className="grid grid-cols-4 gap-1 rounded-xl border border-white/10 bg-white/[0.04] p-1">
              {MODES.map(({ id, label, Icon }) => {
                const disabled = id !== "free" && orderedItems.length < 2;
                return (
                  <button
                    key={id}
                    type="button"
                    aria-pressed={mode === id}
                    disabled={disabled}
                    onClick={() => setMode(id)}
                    className={`flex flex-col items-center gap-1 rounded-lg py-1.5 text-[11px] transition disabled:opacity-35 ${
                      mode === id
                        ? "bg-sky-500/30 text-sky-100 ring-1 ring-sky-400/50"
                        : "text-slate-300 hover:bg-white/10"
                    }`}
                  >
                    <Icon size={14} />
                    {label}
                  </button>
                );
              })}
            </div>

            {mode !== "free" && (
              <div className="flex items-center justify-between">
                <span className="text-slate-300">等比齐边</span>
                <button
                  type="button"
                  role="switch"
                  aria-checked={alignMax}
                  onClick={() => setAlignMax((v) => !v)}
                  className={`flex h-5 w-9 items-center rounded-full p-0.5 transition ${
                    alignMax ? "bg-sky-500" : "bg-white/20"
                  }`}
                >
                  <span
                    className={`h-4 w-4 rounded-full bg-white shadow transition-transform ${
                      alignMax ? "translate-x-4" : ""
                    }`}
                  />
                </button>
              </div>
            )}

            {mode !== "free" && (
              <label className="flex items-center justify-between gap-3">
                <span className="text-slate-300">间距</span>
                <div className="flex items-center gap-2">
                  <input
                    type="range"
                    min={0}
                    max={64}
                    step={2}
                    value={gap}
                    onChange={(e) => setGap(Number(e.target.value))}
                    className="w-24 accent-sky-400"
                  />
                  <span className="w-8 text-right font-mono text-[11px] text-slate-300">{gap}</span>
                </div>
              </label>
            )}

            <label className="flex items-center justify-between gap-3">
              <span className="text-slate-300">外边距</span>
              <div className="flex items-center gap-2">
                <input
                  type="range"
                  min={0}
                  max={64}
                  step={2}
                  value={padding}
                  onChange={(e) => setPadding(Number(e.target.value))}
                  className="w-24 accent-sky-400"
                />
                <span className="w-8 text-right font-mono text-[11px] text-slate-300">{padding}</span>
              </div>
            </label>

            <label className="flex items-center justify-between gap-3">
              <span className="text-slate-300">圆角</span>
              <div className="flex items-center gap-2">
                <input
                  type="range"
                  min={0}
                  max={36}
                  step={2}
                  value={cornerRadius}
                  onChange={(e) => setCornerRadius(Number(e.target.value))}
                  className="w-24 accent-sky-400"
                />
                <span className="w-8 text-right font-mono text-[11px] text-slate-300">{cornerRadius}</span>
              </div>
            </label>

            <div className="flex items-center justify-between">
              <span className="text-slate-300">背景</span>
              <div className="flex gap-1.5">
                {(
                  [
                    ["dark", "深色"],
                    ["light", "浅白"],
                    ["transparent", "透明"],
                  ] as const
                ).map(([bg, txt]) => (
                  <button
                    key={bg}
                    type="button"
                    onClick={() => setBackground(bg)}
                    className={`rounded-lg px-2.5 py-1 text-[11px] transition ${
                      background === bg
                        ? "bg-sky-500/30 text-sky-100 ring-1 ring-sky-400/50"
                        : "bg-white/[0.06] text-slate-300 hover:bg-white/12"
                    }`}
                  >
                    {txt}
                  </button>
                ))}
              </div>
            </div>

            <label className="flex cursor-pointer items-center justify-between pt-0.5">
              <span className="text-slate-300">成品自动加入画板</span>
              <input
                type="checkbox"
                checked={addToBoard}
                onChange={(e) => setAddToBoard(e.target.checked)}
                className="accent-sky-400"
              />
            </label>
          </fieldset>
        </div>

        {(layoutError || errMsg) && (
          <div role="alert" className="mx-4 mb-2 max-h-20 overflow-y-auto break-all rounded-lg border border-rose-400/30 bg-rose-500/15 px-3 py-1.5 text-xs text-rose-200">
            {layoutError || errMsg}
          </div>
        )}

        <div className="flex shrink-0 flex-wrap items-center justify-end gap-2 border-t border-white/10 bg-slate-950/30 px-4 py-3 text-xs">
          <button
            type="button"
            disabled={!!busy || !!layoutError}
            onClick={() => void execute("saveAs")}
            className="glass-btn flex h-9 items-center gap-1.5 rounded-xl px-3.5"
          >
            <FolderDown size={14} />
            另存为
          </button>
          <button
            type="button"
            disabled={!!busy || !!layoutError}
            onClick={() => void execute("save")}
            className="glass-btn flex h-9 items-center gap-1.5 rounded-xl px-3.5"
          >
            {busy === "save" ? <Loader2 size={14} className="animate-spin" /> : <Download size={14} />}
            保存
          </button>
          <button
            type="button"
            disabled={!!busy || !!layoutError}
            onClick={() => void execute("copy")}
            className="glass-btn-sky flex h-9 items-center gap-1.5 rounded-xl px-4 font-medium"
          >
            {busy === "copy" ? (
              <Loader2 size={14} className="animate-spin" />
            ) : (
              <Copy size={14} />
            )}
            拼图并复制
          </button>
        </div>
      </div>
    </dialog>
  );
};
