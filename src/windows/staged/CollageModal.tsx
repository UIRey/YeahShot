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
import type { BoardItem } from "@/lib/types";

export type CollageMode = "horizontal" | "vertical" | "grid" | "free";
type BgMode = "dark" | "light" | "transparent";

interface Props {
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

  // Load lightweight preview HTMLImageElements once for 0ms real-time canvas preview
  useEffect(() => {
    let alive = true;
    const map = loadedImgsRef.current;
    for (const it of orderedItems) {
      if (it.kind === "text" || map.has(it.id)) continue;
      const img = new Image();
      img.crossOrigin = "anonymous";
      img.onload = () => {
        if (!alive) return;
        map.set(it.id, img);
        setLoadedTick((t) => t + 1);
      };
      img.src = getPreviewUrl(it.id);
    }
    return () => {
      alive = false;
    };
  }, [orderedItems, getPreviewUrl]);

  // 0ms real-time preview renderer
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

    type Slot = { item: BoardItem; x: number; y: number; w: number; h: number };
    const slots: Slot[] = [];
    let rawW = 1;
    let rawH = 1;

    if (mode === "free") {
      let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
      for (const it of orderedItems) {
        minX = Math.min(minX, it.x);
        minY = Math.min(minY, it.y);
        maxX = Math.max(maxX, it.x + it.displayW);
        maxY = Math.max(maxY, it.y + it.displayH);
      }
      rawW = Math.max(1, maxX - minX) + padding * 2;
      rawH = Math.max(1, maxY - minY) + padding * 2;
      for (const it of orderedItems) {
        slots.push({
          item: it,
          x: it.x - minX + padding,
          y: it.y - minY + padding,
          w: it.displayW,
          h: it.displayH,
        });
      }
    } else if (mode === "grid") {
      const cols = Math.ceil(Math.sqrt(orderedItems.length));
      const rows = Math.ceil(orderedItems.length / cols);
      const cellW = Math.max(...orderedItems.map((i) => i.width));
      const cellH = Math.max(...orderedItems.map((i) => i.height));
      rawW = padding * 2 + cellW * cols + gap * Math.max(0, cols - 1);
      rawH = padding * 2 + cellH * rows + gap * Math.max(0, rows - 1);
      orderedItems.forEach((it, idx) => {
        const c = idx % cols;
        const r = Math.floor(idx / cols);
        const cx = padding + c * (cellW + gap);
        const cy = padding + r * (cellH + gap);
        const s = alignMax ? Math.min(cellW / it.width, cellH / it.height) : 1;
        const dw = it.width * s;
        const dh = it.height * s;
        slots.push({ item: it, x: cx + (cellW - dw) / 2, y: cy + (cellH - dh) / 2, w: dw, h: dh });
      });
    } else if (mode === "horizontal") {
      const maxH = Math.max(...orderedItems.map((i) => i.height));
      let cx = padding;
      for (const it of orderedItems) {
        const dh = alignMax ? maxH : it.height;
        const dw = alignMax ? (it.width * maxH) / Math.max(1, it.height) : it.width;
        slots.push({ item: it, x: cx, y: padding + (maxH - dh) / 2, w: dw, h: dh });
        cx += dw + gap;
      }
      rawW = cx - gap + padding;
      rawH = maxH + padding * 2;
    } else {
      const maxW = Math.max(...orderedItems.map((i) => i.width));
      let cy = padding;
      for (const it of orderedItems) {
        const dw = alignMax ? maxW : it.width;
        const dh = alignMax ? (it.height * maxW) / Math.max(1, it.width) : it.height;
        slots.push({ item: it, x: padding + (maxW - dw) / 2, y: cy, w: dw, h: dh });
        cy += dh + gap;
      }
      rawW = maxW + padding * 2;
      rawH = cy - gap + padding;
    }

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
      const rw = Math.max(2, s.w * fit);
      const rh = Math.max(2, s.h * fit);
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
  }, [orderedItems, mode, alignMax, gap, padding, cornerRadius, background, loadedTick]);

  const execute = async (action: "copy" | "save" | "saveAs") => {
    if (busy) return;
    setErrMsg(null);
    let customPath: string | null = null;
    if (action === "saveAs") {
      const picked = await saveDialog({
        defaultPath: `YeahShot_Board_${mode}_${Date.now()}.png`,
        filters: [{ name: "PNG 图像", extensions: ["png"] }],
      });
      if (!picked) return;
      customPath = picked;
    }
    setBusy(action);
    try {
      if (cards.error) throw Error(cards.error);
      const textCards = Object.fromEntries(Array.from(cards.rendered, ([id, card]) =>
        [id, card.toDataURL("image/png").split(",")[1]]));
      const msg = await invoke<string>("compose_board_collage", {
        req: {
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
      setBusy(null);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/65 p-4 backdrop-blur-sm"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget && !busy) onClose();
      }}
    >
      <div className="ys-hud-shell flex w-full max-w-[660px] flex-col overflow-hidden rounded-2xl border border-white/20 text-slate-100 shadow-2xl">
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
            onClick={onClose}
            className="flex h-7 w-7 items-center justify-center rounded-lg text-slate-400 hover:bg-white/10 hover:text-white"
          >
            <X size={16} />
          </button>
        </div>

        <div className="grid grid-cols-1 gap-4 p-4 sm:grid-cols-[1.25fr_1fr]">
          {/* Left: 0ms Real-Time Preview Canvas */}
          <div className="flex flex-col gap-2">
            <div className="overflow-hidden rounded-xl border border-white/12 bg-slate-950/70">
              <canvas ref={canvasRef} width={360} height={270} className="block h-[240px] w-full object-contain" />
            </div>
            <div className="text-center text-[11px] text-slate-400">
              画布缩放仅影响预览，导出始终使用原始高清像素
            </div>
          </div>

          {/* Right: On-Demand Compact Parameters */}
          <div className="flex flex-col gap-3 text-xs">
            <div className="grid grid-cols-4 gap-1 rounded-xl border border-white/10 bg-white/[0.04] p-1">
              {MODES.map(({ id, label, Icon }) => {
                const disabled = id !== "free" && orderedItems.length < 2;
                return (
                  <button
                    key={id}
                    type="button"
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
          </div>
        </div>

        {errMsg && (
          <div className="mx-4 mb-2 rounded-lg border border-rose-400/30 bg-rose-500/15 px-3 py-1.5 text-xs text-rose-200">
            {errMsg}
          </div>
        )}

        <div className="flex items-center justify-end gap-2 border-t border-white/10 bg-slate-950/30 px-4 py-3 text-xs">
          <button
            type="button"
            disabled={!!busy}
            onClick={() => void execute("saveAs")}
            className="glass-btn flex h-9 items-center gap-1.5 rounded-xl px-3.5"
          >
            <FolderDown size={14} />
            另存为
          </button>
          <button
            type="button"
            disabled={!!busy}
            onClick={() => void execute("save")}
            className="glass-btn flex h-9 items-center gap-1.5 rounded-xl px-3.5"
          >
            {busy === "save" ? <Loader2 size={14} className="animate-spin" /> : <Download size={14} />}
            保存
          </button>
          <button
            type="button"
            disabled={!!busy}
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
    </div>
  );
};
