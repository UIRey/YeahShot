import React, { memo, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Code2, ExternalLink, Film, Languages, Link2, Palette, StickyNote } from "lucide-react";
import type { BoardItem } from "@/lib/types";

export type BoardLodTier = "low" | "mid" | "full";
export type ResizeCorner = "nw" | "ne" | "sw" | "se";

export function getBoardMediaUrl(id: string, lod: BoardLodTier): string {
  const isWin =
    typeof navigator !== "undefined" && navigator.userAgent.includes("Windows");
  const host = isWin ? "http://capture.localhost" : "capture://localhost";
  return `${host}/staged/${id}/${lod}`;
}

/**
 * Deterministic 3-tier automatic LOD selector with hysteresis bands:
 * - Low  (480px): zoomed-out overview (rendered physical edge <= 360..460px)
 * - Mid (1440px): medium viewing (rendered physical edge 460..1320px, when source > 1440px)
 * - Full (orig) : zoomed-in / focused / animated GIF / small original (<= 520px)
 */
export function computeTargetLod(
  item: BoardItem,
  zoom: number,
  dpr: number,
  isFocused: boolean,
  currentTier: BoardLodTier | null,
): BoardLodTier {
  const kind = item.kind ?? "image";
  if (kind === "gif") return "full";
  const natEdge = Math.max(item.width || 0, item.height || 0);
  if (natEdge > 0 && natEdge <= 520) return "full";
  if (isFocused) return "full";

  const renderedEdge =
    Math.max(item.displayW, item.displayH) * Math.max(0.1, zoom) * Math.max(1, dpr);
  const canUseMid = natEdge === 0 || natEdge > 1440;

  if (currentTier === "low") {
    if (renderedEdge > 460) {
      return canUseMid && renderedEdge <= 1320 ? "mid" : "full";
    }
    return "low";
  }
  if (currentTier === "mid") {
    if (renderedEdge < 360) return "low";
    if (renderedEdge > 1320 || !canUseMid) return "full";
    return "mid";
  }
  if (currentTier === "full") {
    if (renderedEdge < 360) return "low";
    if (canUseMid && renderedEdge < 1050) return "mid";
    return "full";
  }

  if (renderedEdge <= 420) return "low";
  if (canUseMid && renderedEdge <= 1280) return "mid";
  return "full";
}

interface MediaViewProps {
  item: BoardItem;
  zoom: number;
  dpr: number;
  isFocused: boolean;
  isGif: boolean;
  isHovered: boolean;
  isSelected: boolean;
  resolveUrl: (id: string, lod: BoardLodTier) => string;
}

/**
 * Zero-flicker preloaded LOD image renderer:
 * keeps the currently decoded tier visible while decoding the target tier offscreen,
 * then swaps atomically once `img.decode()` finishes.
 */
const BoardMediaView: React.FC<MediaViewProps> = memo(
  ({ item, zoom, dpr, isFocused, isGif, isHovered, isSelected, resolveUrl }) => {
    const initialTier = computeTargetLod(item, zoom, dpr, isFocused, null);
    const [displayedTier, setDisplayedTier] = useState<BoardLodTier>(initialTier);
    const targetTier = computeTargetLod(item, zoom, dpr, isFocused, displayedTier);
    const reqGenRef = useRef(0);

    useEffect(() => {
      if (targetTier === displayedTier) return;
      const gen = ++reqGenRef.current;
      const nextUrl = resolveUrl(item.id, targetTier);

      const pre = new Image();
      pre.decoding = "async";
      let done = false;
      const commit = () => {
        if (done || reqGenRef.current !== gen) return;
        done = true;
        setDisplayedTier(targetTier);
      };
      pre.onload = () => {
        if (typeof pre.decode === "function") {
          pre.decode().then(commit, commit);
        } else {
          commit();
        }
      };
      pre.onerror = () => {
        // Fallback: if a specific LOD tier fails, still commit so browser retries natively
        commit();
      };
      pre.src = nextUrl;
      if (pre.complete && pre.naturalWidth > 0) {
        commit();
      }
      return () => {
        done = true;
      };
    }, [item.id, targetTier, displayedTier, resolveUrl]);

    const activeSrc = resolveUrl(item.id, displayedTier);

    return (
      <>
        <img
          src={activeSrc}
          data-lod={displayedTier}
          alt=""
          decoding="async"
          draggable={false}
          className="h-full w-full rounded-[4px] object-fill"
        />
        {isGif && (isHovered || isSelected) && (
          <span className="pointer-events-none absolute right-1.5 top-1.5 flex items-center gap-0.5 rounded-md bg-slate-950/75 px-1.5 py-0.5 font-mono text-[10px] font-bold text-rose-300 shadow backdrop-blur-sm">
            <Film size={10} />
            GIF
          </span>
        )}
      </>
    );
  },
);
BoardMediaView.displayName = "BoardMediaView";

interface TextCardProps {
  item: BoardItem;
  zoom: number;
  editing: boolean;
  onCommitEdit: (nextText: string) => void;
  onCancelEdit: () => void;
}

const BoardTextCardView: React.FC<TextCardProps> = memo(
  ({ item, zoom, editing, onCommitEdit, onCancelEdit }) => {
    const style = item.textStyle ?? "note";
    const text = item.textContent ?? "";
    const secondary = item.textSecondary ?? "";
    const [draft, setDraft] = useState(text);
    const areaRef = useRef<HTMLTextAreaElement>(null);
    const skipBlurCommitRef = useRef(false);

    useEffect(() => {
      if (editing) {
        skipBlurCommitRef.current = false;
        setDraft(text);
        requestAnimationFrame(() => {
          areaRef.current?.focus();
          areaRef.current?.select();
        });
      }
    }, [editing, text]);

    // Scale font proportionally with canvas zoom while clamping extremes so typography stays crisp
    const fontScale = Math.max(0.65, Math.min(2.2, zoom));
    const bodySize = Math.round(12.5 * fontScale * 10) / 10;
    const metaSize = Math.round(10.5 * fontScale * 10) / 10;

    if (editing) {
      return (
        <div
          onPointerDown={(e) => e.stopPropagation()}
          onDoubleClick={(e) => e.stopPropagation()}
          className="flex h-full w-full flex-col overflow-hidden rounded-xl border border-sky-400/70 bg-slate-950/92 p-2.5 text-slate-100 shadow-2xl backdrop-blur-md"
        >
          <textarea
            ref={areaRef}
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            onBlur={() => {
              if (skipBlurCommitRef.current) {
                skipBlurCommitRef.current = false;
                return;
              }
              onCommitEdit(draft);
            }}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                e.preventDefault();
                e.stopPropagation();
                skipBlurCommitRef.current = true;
                onCancelEdit();
              } else if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
                e.preventDefault();
                e.stopPropagation();
                skipBlurCommitRef.current = true;
                onCommitEdit(draft);
              }
            }}
            style={{ fontSize: `${bodySize}px` }}
            className="h-full w-full flex-1 resize-none bg-transparent leading-relaxed text-slate-100 outline-none"
          />
          <div className="mt-1 flex items-center justify-between text-[10px] text-slate-400">
            <span>Ctrl+Enter 保存 · Esc 取消</span>
          </div>
        </div>
      );
    }

    if (style === "color") {
      const hex = text.trim() || "#38BDF8";
      return (
        <div className="flex h-full w-full flex-col overflow-hidden rounded-xl border border-white/15 bg-slate-950/88 shadow-xl backdrop-blur-md">
          <div className="min-h-[42%] w-full shrink-0" style={{ backgroundColor: hex }} />
          <div className="flex min-h-0 flex-1 flex-col justify-center gap-0.5 overflow-hidden px-3 py-2">
            <div className="flex items-center gap-1.5">
              <Palette size={Math.max(11, Math.round(12 * fontScale))} className="shrink-0 text-sky-300" />
              <span
                className="truncate font-mono font-semibold text-slate-100"
                style={{ fontSize: `${Math.round(13 * fontScale)}px` }}
              >
                {hex}
              </span>
            </div>
            {secondary && (
              <div
                className="whitespace-pre-line break-all font-mono leading-snug text-slate-400"
                style={{ fontSize: `${metaSize}px` }}
              >
                {secondary}
              </div>
            )}
          </div>
        </div>
      );
    }

    if (style === "link") {
      const url = text.trim();
      let host = item.sourceLabel || "";
      if (!host) {
        try {
          host = new URL(url).hostname;
        } catch {
          host = "网页链接";
        }
      }
      return (
        <div className="flex h-full w-full flex-col justify-between overflow-hidden rounded-xl border border-sky-400/25 bg-slate-950/88 px-3 py-2.5 backdrop-blur-md">
          <div className="flex items-center justify-between gap-1.5">
            <span
              className="flex min-w-0 items-center gap-1.5 font-medium text-sky-300"
              style={{ fontSize: `${metaSize}px` }}
            >
              <Link2 size={Math.max(11, Math.round(12 * fontScale))} className="shrink-0" />
              <span className="truncate">{host}</span>
            </span>
            <button
              type="button"
              onPointerDown={(e) => e.stopPropagation()}
              onClick={(e) => {
                e.stopPropagation();
                void invoke("open_external_url", { url }).catch(() => {});
              }}
              title="在浏览器中打开"
              className="flex h-6 w-6 shrink-0 items-center justify-center rounded-md text-slate-300 transition hover:bg-sky-500/20 hover:text-sky-200"
            >
              <ExternalLink size={12} />
            </button>
          </div>
          <div
            className="mt-1 line-clamp-3 break-all leading-snug text-slate-200"
            style={{ fontSize: `${bodySize}px` }}
          >
            {url}
          </div>
        </div>
      );
    }

    if (style === "translate") {
      return (
        <div className="flex h-full w-full flex-col overflow-hidden rounded-xl border border-indigo-400/25 bg-slate-950/88 px-3 py-2.5 backdrop-blur-md">
          <div
            className="mb-1.5 flex shrink-0 items-center gap-1.5 font-medium text-sky-300"
            style={{ fontSize: `${metaSize}px` }}
          >
            <Languages size={Math.max(11, Math.round(12 * fontScale))} className="shrink-0" />
            <span className="truncate">{item.sourceLabel || "翻译文字块"}</span>
          </div>
          <div className="min-h-0 flex-1 space-y-1.5 overflow-hidden">
            {secondary && (
              <div
                className="line-clamp-3 whitespace-pre-wrap break-words border-b border-white/10 pb-1.5 leading-snug text-slate-400"
                style={{ fontSize: `${Math.max(10, bodySize - 1)}px` }}
              >
                {secondary}
              </div>
            )}
            <div
              className="whitespace-pre-wrap break-words leading-relaxed text-slate-100"
              style={{ fontSize: `${bodySize}px` }}
            >
              {text}
            </div>
          </div>
        </div>
      );
    }

    const isCode = style === "code";
    return (
      <div className="flex h-full w-full flex-col overflow-hidden rounded-xl border border-white/15 bg-slate-950/88 px-3 py-2.5 backdrop-blur-md">
        <div
          className="mb-1 flex shrink-0 items-center gap-1.5 text-slate-400"
          style={{ fontSize: `${metaSize}px` }}
        >
          {isCode ? (
            <Code2 size={Math.max(11, Math.round(12 * fontScale))} className="shrink-0 text-emerald-300" />
          ) : (
            <StickyNote size={Math.max(11, Math.round(12 * fontScale))} className="shrink-0 text-sky-300" />
          )}
          <span className="truncate">{item.sourceLabel || (isCode ? "代码片段" : "文字块")}</span>
        </div>
        <div
          className={`min-h-0 flex-1 overflow-hidden whitespace-pre-wrap break-words leading-relaxed text-slate-100 ${
            isCode ? "font-mono text-emerald-100/95" : ""
          }`}
          style={{ fontSize: `${bodySize}px` }}
        >
          {text}
        </div>
      </div>
    );
  },
);
BoardTextCardView.displayName = "BoardTextCardView";

export interface BoardItemCardProps {
  item: BoardItem;
  panX: number;
  panY: number;
  zoom: number;
  dpr: number;
  inViewport: boolean;
  isSelected: boolean;
  showHandles: boolean;
  isHovered: boolean;
  isRecent: boolean;
  isFocused: boolean;
  isEditing: boolean;
  docHidden: boolean;
  resolveUrl: (id: string, lod: BoardLodTier) => string;
  onPointerDown: (e: React.PointerEvent, item: BoardItem) => void;
  onPointerEnter: (id: string) => void;
  onPointerLeave: (id: string) => void;
  onDoubleClick: (e: React.MouseEvent, item: BoardItem) => void;
  onContextMenu?: (e: React.MouseEvent, item: BoardItem) => void;
  onResizePointerDown: (e: React.PointerEvent, item: BoardItem, corner: ResizeCorner) => void;
  onCommitTextEdit: (id: string, nextText: string) => void;
  onCancelTextEdit: () => void;
}

/**
 * Renders a single board item directly in crisp screen-space pixel coordinates (`world * zoom + pan`),
 * avoiding Chromium's blurry `will-change: transform` upscaling on zoom-in while staying 60fps
 * during active pan/zoom via parent gesture delta transforms.
 */
export const BoardItemCard: React.FC<BoardItemCardProps> = memo(
  ({
    item,
    panX,
    panY,
    zoom,
    dpr,
    inViewport,
    isSelected,
    showHandles,
    isHovered,
    isRecent,
    isFocused,
    isEditing,
    docHidden,
    resolveUrl,
    onPointerDown,
    onPointerEnter,
    onPointerLeave,
    onDoubleClick,
    onContextMenu,
    onResizePointerDown,
    onCommitTextEdit,
    onCancelTextEdit,
  }) => {
    const kind = item.kind ?? "image";
    const isText = kind === "text";
    const isGif = kind === "gif";

    const screenLeft = item.x * zoom + panX;
    const screenTop = item.y * zoom + panY;
    const screenW = Math.max(12, item.displayW * zoom);
    const screenH = Math.max(12, item.displayH * zoom);

    return (
      <div
        data-board-item={item.id}
        data-board-kind={kind}
        onPointerDown={(e) => onPointerDown(e, item)}
        onPointerEnter={() => onPointerEnter(item.id)}
        onPointerLeave={() => onPointerLeave(item.id)}
        onDoubleClick={(e) => onDoubleClick(e, item)}
        onContextMenu={(e) => onContextMenu?.(e, item)}
        className={`pointer-events-auto absolute transition-shadow duration-150 ${
          isRecent && !docHidden ? "droplet-merged" : ""
        }`}
        style={{
          left: screenLeft,
          top: screenTop,
          width: screenW,
          height: screenH,
          zIndex: item.zIndex,
          borderRadius: isText ? 12 : 4,
          boxShadow: isSelected
            ? "0 14px 36px rgba(2, 6, 23, 0.55)"
            : "0 8px 24px rgba(2, 6, 23, 0.38)",
        }}
      >
        {isText ? (
          inViewport ? (
            <BoardTextCardView
              item={item}
              zoom={zoom}
              editing={isEditing}
              onCommitEdit={(txt) => onCommitTextEdit(item.id, txt)}
              onCancelEdit={onCancelTextEdit}
            />
          ) : (
            <div className="h-full w-full rounded-xl border border-white/10 bg-white/[0.04]" />
          )
        ) : inViewport ? (
          <BoardMediaView
            item={item}
            zoom={zoom}
            dpr={dpr}
            isFocused={isFocused}
            isGif={isGif}
            isHovered={isHovered}
            isSelected={isSelected}
            resolveUrl={resolveUrl}
          />
        ) : (
          <div className="h-full w-full rounded-[4px] border border-white/5 bg-white/[0.04]" />
        )}

        {/* Crisp 1.5px Hover Outline (exact screen pixels, never blurred!) */}
        {!isSelected && isHovered && !isEditing && (
          <div
            className="pointer-events-none absolute inset-0"
            style={{
              borderRadius: isText ? 12 : 4,
              boxShadow: "inset 0 0 0 1.5px rgba(125, 211, 252, 0.75)",
            }}
          />
        )}

        {/* Crisp 2px Selection Ring + Constant 10px Screen-Space 4-Corner Resize Handles */}
        {isSelected && !isEditing && (
          <>
            <div
              className="pointer-events-none absolute inset-0"
              style={{
                borderRadius: isText ? 12 : 4,
                boxShadow: "0 0 0 2px #38bdf8",
              }}
            />
            {showHandles &&
              (["nw", "ne", "sw", "se"] as const).map((corner) => {
                const pos: React.CSSProperties = {
                  width: 10,
                  height: 10,
                  borderWidth: 1.5,
                  left: corner === "nw" || corner === "sw" ? -5 : undefined,
                  right: corner === "ne" || corner === "se" ? -5 : undefined,
                  top: corner === "nw" || corner === "ne" ? -5 : undefined,
                  bottom: corner === "sw" || corner === "se" ? -5 : undefined,
                  cursor:
                    corner === "nw" || corner === "se"
                      ? "nwse-resize"
                      : "nesw-resize",
                };
                return (
                  <div
                    key={corner}
                    onPointerDown={(e) => onResizePointerDown(e, item, corner)}
                    className="absolute rounded-[2px] border-sky-500 bg-white shadow"
                    style={pos}
                  />
                );
              })}
          </>
        )}
      </div>
    );
  },
);
BoardItemCard.displayName = "BoardItemCard";
