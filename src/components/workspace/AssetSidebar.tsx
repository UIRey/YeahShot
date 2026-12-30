import React, { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { safeListen as listen } from "@/lib/safeListen";
import {
  Camera,
  Check,
  ClipboardList,
  Copy,
  History,
  PanelLeftClose,
  Search,
  Star,
} from "lucide-react";
import { ClipboardPanel, type ClipboardFilters } from "@/components/clipboard/ClipboardPanel";
import { HistoryPanel, type HistoryFilters } from "@/components/history/HistoryPanel";
import { useAssetDrag } from "@/components/workspace/AssetDragContext";
import type { HistoryItem, HistoryQueryResult } from "@/lib/types";

export type SidebarTab = "clipboard" | "history" | "favorites";

interface ClipboardFavEntry {
  id: string;
  text: string;
  kind: string;
  truncated?: boolean;
  pinned: boolean;
}

function getHistoryThumbUrl(id: string): string {
  const isWin = navigator.userAgent.includes("Windows");
  return isWin ? `http://capture.localhost/history/${id}` : `capture://localhost/history/${id}`;
}

function getClipboardThumbUrl(id: string): string {
  return `http://capture.localhost/clipboard-thumb/${id}`;
}

const FavoritesPanel: React.FC<{
  autoFocusSearch: boolean;
  onAddHistoryToBoard: (id: string) => void | Promise<boolean>;
  onAddClipboardToBoard: (id: string) => void;
  canRelease: React.MutableRefObject<boolean>;
}> = ({ autoFocusSearch, onAddHistoryToBoard, onAddClipboardToBoard, canRelease }) => {
  const { beginAssetPointerDown, consumeDragClickSuppression } = useAssetDrag();
  const inputRef = useRef<HTMLInputElement>(null);
  const [search, setSearch] = useState("");
  const [histFavs, setHistFavs] = useState<HistoryItem[]>([]);
  const [clipFavs, setClipFavs] = useState<ClipboardFavEntry[]>([]);
  const [copyError, setCopyError] = useState("");
  const [copiedKey, setCopiedKey] = useState<string | null>(null);

  useEffect(() => {
    if (autoFocusSearch) requestAnimationFrame(() => inputRef.current?.focus());
  }, [autoFocusSearch]);

  useEffect(() => {
    canRelease.current = true;
    return () => {
      canRelease.current = false;
    };
  }, [canRelease]);

  const load = useCallback(async () => {
    try {
      const [hRes, cList] = await Promise.all([
        invoke<HistoryQueryResult>("query_history", {
          kind: null,
          search,
          favoritesOnly: true,
          limit: 120,
        }).catch(() => ({ items: [] as HistoryItem[] })),
        invoke<ClipboardFavEntry[]>("list_clipboard_entries").catch(() => [] as ClipboardFavEntry[]),
      ]);
      setHistFavs(hRes.items ?? []);
      const needle = search.trim().toLowerCase();
      setClipFavs(
        (cList ?? []).filter(
          (e) => e.pinned && (!needle || e.text.toLowerCase().includes(needle)),
        ),
      );
    } catch {
      // ignore
    }
  }, [search]);

  useEffect(() => {
    void load();
    const u1 = listen("clipboard-entry-updated", () => void load());
    const u2 = listen("settings-shown", () => void load());
    return () => {
      void u1.then((f) => f());
      void u2.then((f) => f());
    };
  }, [load]);

  const mark = (k: string) => {
    setCopiedKey(k);
    window.setTimeout(() => setCopiedKey((cur) => (cur === k ? null : cur)), 1100);
  };

  return (
    <div className="flex h-full min-h-0 flex-col gap-2.5 text-xs text-slate-100">
      {copyError && <p role="alert" className="text-rose-500">{copyError}</p>}
      <div className="relative">
        <Search className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-slate-500" />
        <input
          ref={inputRef}
          type="text"
          value={search}
          onChange={(e) => setSearch(e.target.value)}
          placeholder="搜索全部收藏（历史与剪贴板）"
          className="w-full rounded-[10px] border border-white/10 bg-white/[0.07] py-1.5 pl-8 pr-2.5 text-xs text-slate-100 outline-sky-400"
        />
      </div>

      <div className="min-h-0 flex-1 space-y-2 overflow-y-auto pr-0.5">
        {histFavs.length === 0 && clipFavs.length === 0 ? (
          <p className="py-10 text-center text-slate-500">暂无收藏条目</p>
        ) : (
          <>
            {histFavs.map((item) => {
              const hasImg =
                (item.kind === "screenshot" || item.kind === "gif" || item.kind === "translate") &&
                Boolean(item.thumbFile);
              const dragPayload =
                item.kind === "color"
                  ? {
                      source: "history" as const,
                      id: item.id,
                      colorHex: item.colorHex,
                      label: `收藏 · 色值 ${item.colorHex}`,
                    }
                  : item.kind === "translate"
                    ? {
                        source: "history" as const,
                        id: item.id,
                        previewText: item.translatedText || item.sourceText,
                        label: "收藏 · 翻译文字块",
                      }
                    : {
                        source: "history" as const,
                        id: item.id,
                        thumbUrl: hasImg ? getHistoryThumbUrl(item.id) : undefined,
                        isGif: item.kind === "gif",
                        label: item.kind === "gif" ? "收藏 · GIF 动图" : "收藏 · 历史截图",
                      };
              return (
                <article
                  key={`h-${item.id}`}
                  onPointerDown={(ev) => beginAssetPointerDown(dragPayload, ev)}
                  className="ys-asset-card group cursor-grab rounded-xl border border-white/10 bg-white/[0.04] p-2.5 transition hover:border-sky-400/40 hover:bg-white/[0.07] active:cursor-grabbing"
                >
                  <div className="mb-1.5 flex items-center justify-between text-[10.5px] text-slate-400">
                    <span className="flex items-center gap-1.5">
                      <span className="rounded bg-indigo-500/20 px-1.5 py-0.5 text-[10px] text-indigo-200">
                        历史
                      </span>
                      <span className="font-mono">{item.createdLabel}</span>
                    </span>
                    <div
                      data-no-drag="true"
                      className="flex items-center gap-1 opacity-0 transition group-hover:opacity-100 group-focus-within:opacity-100"
                    >
                      <button
                        type="button"
                        onClick={() => onAddHistoryToBoard(item.id)}
                        className="rounded-md bg-sky-500/20 px-1.5 py-0.5 text-[10px] font-medium text-sky-200 hover:bg-sky-500/35"
                      >
                        加入画板
                      </button>
                      <button
                        type="button"
                        onClick={async () => {
                          await invoke("toggle_history_favorite", { id: item.id });
                          void load();
                        }}
                        className="rounded-md p-1 hover:bg-white/10"
                        title="取消收藏"
                      >
                        <Star className="h-3 w-3 fill-amber-400 text-amber-400" />
                      </button>
                    </div>
                  </div>
                  {hasImg ? (
                    <button
                      type="button"
                      className="block w-full"
                      onClick={async () => {
                        if (consumeDragClickSuppression()) return;
                        setCopyError("");
                        try {
                          await invoke("copy_history_thumbnail", { id: item.id });
                        } catch (error) {
                          setCopyError(String(error));
                          return;
                        }
                        mark(`h-${item.id}`);
                      }}
                    >
                      <img
                        src={getHistoryThumbUrl(item.id)}
                        alt=""
                        loading="lazy"
                        draggable={false}
                        className="max-h-28 w-full rounded-lg bg-slate-800/30 object-contain"
                      />
                    </button>
                  ) : (
                    <button
                      type="button"
                      className="block w-full text-left text-[11.5px] text-slate-200"
                      onClick={async () => {
                        if (consumeDragClickSuppression()) return;
                        const text = item.translatedText || item.sourceText || item.colorHex;
                        if (text) {
                          await invoke("copy_text", { text });
                          mark(`h-${item.id}`);
                        }
                      }}
                    >
                      <span className="line-clamp-3">
                        {copiedKey === `h-${item.id}`
                          ? "✓ 已复制"
                          : item.translatedText || item.sourceText || item.colorHex}
                      </span>
                    </button>
                  )}
                </article>
              );
            })}

            {clipFavs.map((entry) => {
              const isImg = entry.kind === "Image";
              const clipDragPayload = isImg
                ? {
                    source: "clipboard" as const,
                    id: entry.id,
                    thumbUrl: getClipboardThumbUrl(entry.id),
                    label: "收藏 · 剪贴板图片",
                  }
                : entry.kind === "Color"
                  ? {
                      source: "clipboard" as const,
                      id: entry.id,
                      colorHex: entry.text.trim(),
                      label: "收藏 · 色值",
                    }
                  : {
                      source: "clipboard" as const,
                      id: entry.id,
                      previewText: entry.text,
                      label: "收藏 · 剪贴板文字",
                    };
              return (
                <article
                  key={`c-${entry.id}`}
                  onPointerDown={(ev) => beginAssetPointerDown(clipDragPayload, ev)}
                  className="ys-asset-card group cursor-grab rounded-xl border border-white/10 bg-white/[0.04] p-2.5 transition hover:border-sky-400/40 hover:bg-white/[0.07] active:cursor-grabbing"
                >
                  <div className="mb-1.5 flex items-center justify-between text-[10.5px] text-slate-400">
                    <span className="rounded bg-sky-500/20 px-1.5 py-0.5 text-[10px] text-sky-200">
                      剪贴板
                    </span>
                    <div
                      data-no-drag="true"
                      className="flex items-center gap-1 opacity-0 transition group-hover:opacity-100 group-focus-within:opacity-100"
                    >
                      <button
                        type="button"
                        onClick={() => onAddClipboardToBoard(entry.id)}
                        className="rounded-md bg-sky-500/20 px-1.5 py-0.5 text-[10px] font-medium text-sky-200 hover:bg-sky-500/35"
                      >
                        加入画板
                      </button>
                      <button
                        type="button"
                        onClick={async () => {
                          await invoke("clipboard_action", { action: "copy", id: entry.id, path: null });
                          mark(`c-${entry.id}`);
                        }}
                        className="rounded-md p-1 text-slate-300 hover:bg-white/10"
                        title="复制"
                      >
                        {copiedKey === `c-${entry.id}` ? <Check size={12} /> : <Copy size={12} />}
                      </button>
                      <button
                        type="button"
                        onClick={async () => {
                          await invoke("clipboard_action", { action: "star", id: entry.id, path: null });
                          void load();
                        }}
                        className="rounded-md p-1 hover:bg-white/10"
                        title="取消收藏"
                      >
                        <Star className="h-3 w-3 fill-amber-400 text-amber-400" />
                      </button>
                    </div>
                  </div>
                  {isImg ? (
                    <button
                      type="button"
                      className="block w-full"
                      onClick={async () => {
                        if (consumeDragClickSuppression()) return;
                        await invoke("clipboard_action", { action: "copy", id: entry.id, path: null });
                        mark(`c-${entry.id}`);
                      }}
                    >
                      <img
                        src={getClipboardThumbUrl(entry.id)}
                        alt=""
                        loading="lazy"
                        draggable={false}
                        className="max-h-28 w-full rounded-lg bg-slate-800/30 object-contain"
                      />
                    </button>
                  ) : (
                    <button
                      type="button"
                      className="block w-full text-left text-[11.5px] text-slate-200"
                      onClick={async () => {
                        if (consumeDragClickSuppression()) return;
                        await invoke("clipboard_action", { action: "copy", id: entry.id, path: null });
                        mark(`c-${entry.id}`);
                      }}
                    >
                      <span className="line-clamp-3 break-all">
                        {copiedKey === `c-${entry.id}` ? "✓ 已复制" : entry.text}
                      </span>
                    </button>
                  )}
                </article>
              );
            })}
          </>
        )}
      </div>
    </div>
  );
};

export interface AssetSidebarProps {
  tab: SidebarTab;
  width: number;
  overlayMode: boolean;
  incognitoMode: boolean;
  historyVersion: number;
  autoFocusSearch: boolean;
  historyFilters: React.MutableRefObject<HistoryFilters | null>;
  clipboardFilters: React.MutableRefObject<ClipboardFilters | null>;
  panelIdle: React.MutableRefObject<boolean>;
  onChangeTab: (tab: SidebarTab) => void;
  onCollapse: () => void;
  onResizeWidth: (nextWidth: number) => void;
  onAddHistoryToBoard: (id: string) => void | Promise<boolean>;
  onAddClipboardToBoard: (id: string) => void;
}

export const AssetSidebar: React.FC<AssetSidebarProps> = ({
  tab,
  width,
  overlayMode,
  incognitoMode,
  historyVersion,
  autoFocusSearch,
  historyFilters,
  clipboardFilters,
  panelIdle,
  onChangeTab,
  onCollapse,
  onResizeWidth,
  onAddHistoryToBoard,
  onAddClipboardToBoard,
}) => {
  const onStartResize = (e: React.PointerEvent) => {
    e.preventDefault();
    const startX = e.clientX;
    const startW = width;
    const onMove = (ev: PointerEvent) => {
      const next = Math.max(256, Math.min(440, Math.round(startW + (ev.clientX - startX))));
      onResizeWidth(next);
    };
    const onUp = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  };

  return (
    <aside
      style={{ width }}
      className={`flex h-full shrink-0 flex-col border-r border-white/12 ys-assets bg-slate-900/92 backdrop-blur-xl ${
        overlayMode ? "absolute bottom-0 left-11 top-0 z-30 shadow-2xl" : "relative z-20"
      }`}
    >
      {/* Sidebar Header Tabs */}
      <div className="flex h-10 shrink-0 items-center justify-between border-b border-white/10 px-2.5">
        <div className="flex items-center gap-0.5">
          {(
            [
              ["clipboard", "剪贴板", ClipboardList],
              ["history", "历史", History],
              ["favorites", "收藏", Star],
            ] as const
          ).map(([id, label, Icon]) => {
            const active = tab === id;
            return (
              <button
                key={id}
                type="button"
                onClick={() => onChangeTab(id)}
                className={`flex items-center gap-1 rounded-lg px-2 py-1 text-[11.5px] font-medium transition ${
                  active
                    ? "bg-sky-500/20 text-sky-200 ring-1 ring-sky-400/35"
                    : "text-slate-400 hover:bg-white/[0.06] hover:text-slate-100"
                }`}
              >
                <Icon className="h-3.5 w-3.5" />
                <span>{label}</span>
              </button>
            );
          })}
        </div>
        <button
          type="button"
          onClick={onCollapse}
          className="rounded-lg p-1 text-slate-400 hover:bg-white/10 hover:text-slate-100"
          title="收起素材侧栏"
        >
          <PanelLeftClose className="h-3.5 w-3.5" />
        </button>
      </div>

      {/* Active Tab Body */}
      <div className="min-h-0 flex-1 overflow-hidden p-2.5">
        {tab === "clipboard" && (
          <ClipboardPanel
            sidebar
            autoFocusSearch={autoFocusSearch}
            savedFilters={clipboardFilters}
            canRelease={panelIdle}
            onAddImageToBoard={onAddClipboardToBoard}
          />
        )}
        {tab === "history" && (
          <HistoryPanel
            key={historyVersion}
            sidebar
            autoFocusSearch={autoFocusSearch}
            filters={historyFilters}
            canRelease={panelIdle}
            incognitoMode={incognitoMode}
            onAddImageToBoard={onAddHistoryToBoard}
          />
        )}
        {tab === "favorites" && (
          <FavoritesPanel
            autoFocusSearch={autoFocusSearch}
            canRelease={panelIdle}
            onAddHistoryToBoard={onAddHistoryToBoard}
            onAddClipboardToBoard={onAddClipboardToBoard}
          />
        )}
      </div>

      {/* Subtle hint footer */}
      <div className="flex shrink-0 items-center justify-between border-t border-white/[0.07] px-3 py-1.5 text-[10px] text-slate-500">
        <span className="flex items-center gap-1">
          <Camera className="h-3 w-3 text-slate-500" />
          拖动图片直接放入画板
        </span>
      </div>

      {/* Right-Edge Resize Handle */}
      {!overlayMode && (
        <div
          onPointerDown={onStartResize}
          className="absolute bottom-0 right-0 top-0 w-1.5 cursor-ew-resize hover:bg-sky-400/35"
          title="拖拽调整侧栏宽度"
        />
      )}
    </aside>
  );
};

export default AssetSidebar;
