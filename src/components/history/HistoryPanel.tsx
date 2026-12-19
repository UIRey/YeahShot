import React, { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { save as saveDialog } from "@tauri-apps/plugin-dialog";
import {
  Camera,
  Check,
  Copy,
  EyeOff,
  Film,
  Languages,
  Maximize2,
  Pipette,
  RefreshCw,
  Search,
  Star,
  Trash2,
} from "lucide-react";
import type { HistoryItem, HistoryKind, HistoryQueryResult, HistoryStats } from "@/lib/types";
import { ImageLightbox } from "@/components/common/ImageLightbox";

export type HistoryFilters = { kindFilter: HistoryKind | "all"; favoritesOnly: boolean; search: string };

interface HistoryPanelProps {
  filters?: React.MutableRefObject<HistoryFilters | null>;
  canRelease: React.MutableRefObject<boolean>;
  incognitoMode: boolean;
}

function getThumbUrl(id: string): string {
  const isWin = navigator.userAgent.includes("Windows");
  return isWin ? `http://capture.localhost/history/${id}` : `capture://localhost/history/${id}`;
}

function getOriginalUrl(id: string): string {
  const isWin = navigator.userAgent.includes("Windows");
  return isWin
    ? `http://capture.localhost/history-original/${id}`
    : `capture://localhost/history-original/${id}`;
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

export const HistoryPanel: React.FC<HistoryPanelProps> = ({ incognitoMode, canRelease, filters }) => {
  const [kindFilter, setKindFilter] = useState<HistoryKind | "all">(filters?.current?.kindFilter ?? "all");
  const [favoritesOnly, setFavoritesOnly] = useState(filters?.current?.favoritesOnly ?? false);
  const [search, setSearch] = useState(filters?.current?.search ?? "");
  const [items, setItems] = useState<HistoryItem[]>([]);
  const [stats, setStats] = useState<HistoryStats | null>(null);
  const [writeFailed, setWriteFailed] = useState(false);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [savingOriginal, setSavingOriginal] = useState(false);
  const [previewItem, setPreviewItem] = useState<HistoryItem | null>(null);

  React.useLayoutEffect(()=>{
    if (filters) filters.current = { kindFilter, favoritesOnly, search };
    canRelease.current = !previewItem && !savingOriginal;
    return ()=>{canRelease.current=false};
  });
  const loadHistory = useCallback(async () => {
    const res = await invoke<HistoryQueryResult>("query_history", {
      kind: kindFilter === "all" ? null : kindFilter,
      search,
      favoritesOnly,
      limit: 200,
    });
    setItems(res.items);
    setStats(res.stats);
  }, [kindFilter, search, favoritesOnly]);

  useEffect(() => {
    void loadHistory();
  }, [loadHistory]);

  const markCopied = (key: string) => {
    setCopiedId(key);
    window.setTimeout(() => setCopiedId((prev) => (prev === key ? null : prev)), 1100);
  };

  const handleCopyText = async (key: string, text: string) => {
    await invoke("copy_text", { text });
    markCopied(key);
  };

  const handleCopyImage = async (id: string) => {
    await invoke("copy_history_thumbnail", { id });
    markCopied(`img-${id}`);
  };

  const handleSaveOriginal = async (item: HistoryItem) => {
    setSavingOriginal(true);
    try {
    const isGif = item.kind === "gif";
    const picked = await saveDialog({
      defaultPath: isGif ? `YeahShot_GIF_${item.id}.gif` : `YeahShot_${item.id}.png`,
      filters: isGif
        ? [{ name: "GIF 动图", extensions: ["gif"] }]
        : [{ name: "图片文件", extensions: ["png", "jpg", "jpeg", "webp"] }],
    });
    if (!picked) return;
    await invoke("save_history_original", { id: item.id, customPath: picked });
    } finally { setSavingOriginal(false); }
  };

  const handleToggleFav = async (id: string) => {
    setWriteFailed((await invoke<boolean | null>("toggle_history_favorite", { id })) === null);
    await loadHistory();
  };

  const handleDelete = async (id: string) => {
    setWriteFailed(!(await invoke<boolean>("delete_history_item", { id })));
    await loadHistory();
  };

  const handleClear = async (keepFavorites: boolean) => {
    setWriteFailed(!(await invoke<boolean>("clear_history", { keepFavorites })));
    await loadHistory();
  };

  return (
    <div className="mx-auto max-w-3xl space-y-4">
      {writeFailed && <p role="alert" className="text-sm text-rose-300">历史记录未能更新，请检查存储目录和可用空间后重试。</p>}
      {incognitoMode && (
        <div className="flex items-center gap-2.5 rounded-2xl border border-amber-400/30 bg-amber-500/10 px-4 py-2.5 text-xs text-amber-200">
          <EyeOff className="h-4 w-4 shrink-0" />
          <span>无痕模式已开启：新的翻译、截图与取色记录不会被写入本地历史库。</span>
        </div>
      )}

      {/* Filter + Search Bar */}
      <section className="prism-glass-card space-y-3 rounded-2xl p-4">
      <div className="flex flex-wrap items-center justify-between gap-2.5">
        <div className="flex flex-wrap items-center gap-1.5">
          {(
            [
              ["all", "全部", stats?.totalCount ?? 0],
              ["translate", "翻译", stats?.translateCount ?? 0],
              ["screenshot", "截图", stats?.screenshotCount ?? 0],
              ["gif", "动图", stats?.gifCount ?? 0],
              ["color", "色板", stats?.colorCount ?? 0],
            ] as const
          ).map(([k, label, count]) => (
            <button
              key={k}
              type="button"
              onClick={() => setKindFilter(k)}
              className={`px-3 py-1.5 text-xs font-medium ${
                kindFilter === k ? "ys-pill-btn-active" : "ys-pill-btn text-slate-400"
              }`}
            >
              {label}
              <span className="ml-1.5 font-mono text-[10px] opacity-75">{count}</span>
            </button>
          ))}

          <button
            type="button"
            onClick={() => setFavoritesOnly((p) => !p)}
            className={`flex items-center gap-1 px-3 py-1.5 text-xs font-medium ${
              favoritesOnly ? "ys-pill-btn-active" : "ys-pill-btn text-slate-400"
            }`}
          >
            <Star className={`h-3.5 w-3.5 ${favoritesOnly ? "fill-sky-300 text-sky-300" : ""}`} />
            <span>收藏</span>
          </button>
        </div>

        <div className="flex items-center gap-2">
          <div className="relative">
            <Search className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-slate-500" />
            <input
              type="text"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder="搜索原文、译文或色值..."
              className="ys-glass-input w-52 py-1.5 pl-8 pr-3 text-xs"
            />
          </div>

          <button
            type="button"
            onClick={() => void loadHistory()}
            className="ys-pill-btn p-1.5 text-slate-300"
            title="刷新"
          >
            <RefreshCw className="h-3.5 w-3.5" />
          </button>
        </div>
      </div>

      {/* Stats + Cleanup Bar */}
      <div className="flex flex-wrap items-center justify-between gap-2 border-t border-white/10 pt-3 text-[11px] text-slate-400">
        <span>
          {stats?.totalCount ?? 0} 条 · {formatBytes(stats?.storageBytes ?? 0)} · 已收藏 {stats?.favoriteCount ?? 0} 条
        </span>
        <div className="flex items-center gap-2">
          <button
            type="button"
            onClick={() => void handleClear(true)}
            className="rounded-lg px-2 py-0.5 text-slate-300 hover:bg-white/[0.08]"
          >
            清空非收藏
          </button>
          <button
            type="button"
            onClick={() => void handleClear(false)}
            className="rounded-lg px-2 py-0.5 text-rose-300 hover:bg-rose-500/15"
          >
            全部清空
          </button>
        </div>
      </div>

      {/* History Items List */}
      </section>
      {items.length === 0 ? (
        <div className="flex flex-col items-center justify-center prism-glass-card rounded-2xl py-14 text-center text-xs text-slate-500">
          <p className="font-medium text-slate-400">暂无匹配的历史记录</p>
          <p className="mt-1 text-[11px] text-slate-600">
            截图、翻译和取色后可在这里查看
          </p>
        </div>
      ) : (
        <div className="space-y-2.5">
          {items.map((item) => (
            <div
              key={item.id}
              className="history-item prism-glass-card rounded-2xl p-3.5 transition hover:border-white/15"
            >
              {/* Item Header */}
              <div className="mb-2 flex items-center justify-between gap-2">
                <div className="flex items-center gap-2 text-[11px]">
                  {item.kind === "translate" && (
                    <span className="flex items-center gap-1 rounded-full bg-sky-500/15 px-2 py-0.5 text-sky-300">
                      <Languages className="h-3 w-3" />
                      翻译 · {item.targetLang || "双语"}
                    </span>
                  )}
                  {item.kind === "screenshot" && (
                    <span className="flex items-center gap-1 rounded-full bg-indigo-500/15 px-2 py-0.5 text-indigo-300">
                      <Camera className="h-3 w-3" />
                      截图 · {item.width}×{item.height}
                    </span>
                  )}
                  {item.kind === "gif" && (
                    <span className="flex items-center gap-1 rounded-full bg-rose-500/15 px-2 py-0.5 text-rose-300">
                      <Film className="h-3 w-3" />
                      GIF · {item.width}×{item.height}
                    </span>
                  )}
                  {item.kind === "color" && (
                    <span className="flex items-center gap-1 rounded-full bg-emerald-500/15 px-2 py-0.5 text-emerald-300">
                      <Pipette className="h-3 w-3" />
                      色板
                    </span>
                  )}

                  <span className="font-mono text-slate-500">{item.createdLabel}</span>
                </div>

                <div className={"flex items-center gap-1 "+(item.favorite?"":"record-actions")}>
                  <button
                    type="button"
                    onClick={() => void handleToggleFav(item.id)}
                    className="rounded-lg p-1 text-slate-400 hover:bg-white/[0.08]"
                    title={item.favorite ? "取消收藏" : "收藏"}
                  >
                    <Star
                      className={`h-3.5 w-3.5 ${
                        item.favorite ? "fill-amber-400 text-amber-400" : "hover:text-amber-300"
                      }`}
                    />
                  </button>
                  <button
                    type="button"
                    onClick={() => void handleDelete(item.id)}
                    className="rounded-lg p-1 text-slate-500 hover:bg-rose-500/15 hover:text-rose-300"
                    title="删除"
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                  </button>
                </div>
              </div>

              {/* Translate Body */}
              {item.kind === "translate" && (
                <div className="flex gap-3">
                  {item.thumbFile && (
                    <button
                      type="button"
                      onClick={() => setPreviewItem(item)}
                      className="group relative h-20 w-28 shrink-0 overflow-hidden rounded-lg border border-white/10 bg-black/40 transition hover:border-sky-400/60"
                      title="查看原图"
                    >
                      <img
                        src={getThumbUrl(item.id)}
                        alt=""
                        className="h-full w-full object-cover transition group-hover:scale-105"
                      />
                      <span className="absolute inset-0 flex items-center justify-center bg-slate-950/50 opacity-0 transition group-hover:opacity-100">
                        <Maximize2 className="h-4 w-4 text-white" />
                      </span>
                    </button>
                  )}
                  <div className="min-w-0 flex-1 space-y-1.5">
                    <div className="line-clamp-2 text-xs text-slate-400">{item.sourceText}</div>
                    <div className="line-clamp-3 text-[13px] leading-relaxed text-slate-100">
                      {item.translatedText}
                    </div>
                    <div className="flex flex-wrap gap-1.5 pt-1">
                      <button
                        type="button"
                        onClick={() => void handleCopyText(`tr-${item.id}`, item.translatedText)}
                        className="flex items-center gap-1 rounded-lg bg-sky-500/20 px-2 py-0.5 text-[11px] text-sky-200 hover:bg-sky-500/35"
                      >
                        {copiedId === `tr-${item.id}` ? (
                          <Check className="h-3 w-3" />
                        ) : (
                          <Copy className="h-3 w-3" />
                        )}
                        <span>{copiedId === `tr-${item.id}` ? "已复制" : "复制译文"}</span>
                      </button>
                      <button
                        type="button"
                        onClick={() => void handleCopyText(`src-${item.id}`, item.sourceText)}
                        className="rounded-lg bg-white/[0.06] px-2 py-0.5 text-[11px] text-slate-300 hover:bg-white/[0.12]"
                      >
                        {copiedId === `src-${item.id}` ? "已复制" : "复制原文"}
                      </button>
                    </div>
                  </div>
                </div>
              )}

              {/* Screenshot Body */}
              {item.kind === "screenshot" && (
                <div className="flex items-center gap-3.5">
                  {item.thumbFile && (
                    <button
                      type="button"
                      onClick={() => setPreviewItem(item)}
                      className="group relative h-20 w-32 shrink-0 overflow-hidden rounded-lg border border-white/10 bg-black/40 transition hover:border-sky-400/60"
                      title="查看原图"
                    >
                      <img
                        src={getThumbUrl(item.id)}
                        alt=""
                        className="h-full w-full object-cover transition group-hover:scale-105"
                      />
                      <span className="absolute inset-0 flex items-center justify-center bg-slate-950/50 opacity-0 transition group-hover:opacity-100">
                        <Maximize2 className="h-4 w-4 text-white" />
                      </span>
                    </button>
                  )}
                  <div className="min-w-0 flex-1 space-y-1.5">
                    {item.savedPath ? (
                      <div className="truncate font-mono text-[11px] text-slate-400">
                        {item.savedPath}
                      </div>
                    ) : (
                      <div className="text-xs text-slate-400">已复制</div>
                    )}
                    <div className="flex flex-wrap items-center gap-1.5">
                      <button
                        type="button"
                        onClick={() => setPreviewItem(item)}
                        className="flex items-center gap-1 rounded-lg bg-sky-500/20 px-2.5 py-1 text-[11px] text-sky-200 hover:bg-sky-500/35"
                      >
                        <Maximize2 className="h-3 w-3" />
                        <span>查看大图</span>
                      </button>
                      <button
                        type="button"
                        onClick={() => void handleCopyImage(item.id)}
                        className="flex items-center gap-1 rounded-lg bg-indigo-500/20 px-2.5 py-1 text-[11px] text-indigo-200 hover:bg-indigo-500/35"
                      >
                        {copiedId === `img-${item.id}` ? (
                          <Check className="h-3 w-3" />
                        ) : (
                          <Copy className="h-3 w-3" />
                        )}
                        <span>{copiedId === `img-${item.id}` ? "已复制原图" : "复制原图"}</span>
                      </button>
                    </div>
                  </div>
                </div>
              )}

              {/* GIF Animation Body */}
              {item.kind === "gif" && (
                <div className="flex items-center gap-3.5">
                  {item.thumbFile && (
                    <button
                      type="button"
                      onClick={() => setPreviewItem(item)}
                      className="group relative h-20 w-32 shrink-0 overflow-hidden rounded-lg border border-white/10 bg-black/40 transition hover:border-rose-400/60"
                      title="点击全屏播放动态 GIF"
                    >
                      <img
                        src={getThumbUrl(item.id)}
                        alt=""
                        className="h-full w-full object-cover transition group-hover:scale-105"
                      />
                      <span className="absolute right-1.5 top-1.5 rounded bg-rose-500/85 px-1 py-0.5 font-mono text-[9px] font-bold text-white shadow">
                        GIF
                      </span>
                      <span className="absolute inset-0 flex items-center justify-center bg-slate-950/50 opacity-0 transition group-hover:opacity-100">
                        <Maximize2 className="h-4 w-4 text-white" />
                      </span>
                    </button>
                  )}
                  <div className="min-w-0 flex-1 space-y-1.5">
                    {item.savedPath ? (
                      <div className="truncate font-mono text-[11px] text-slate-400">
                        {item.savedPath}
                      </div>
                    ) : (
                      <div className="text-xs text-slate-400">已缓存为本地动图文件（支持微信/飞书直接粘贴）</div>
                    )}
                    <div className="flex flex-wrap items-center gap-1.5">
                      <button
                        type="button"
                        onClick={() => setPreviewItem(item)}
                        className="flex items-center gap-1 rounded-lg bg-rose-500/20 px-2.5 py-1 text-[11px] text-rose-200 hover:bg-rose-500/35"
                      >
                        <Film className="h-3 w-3" />
                        <span>播放动图</span>
                      </button>
                      <button
                        type="button"
                        onClick={() => void handleCopyImage(item.id)}
                        className="flex items-center gap-1 rounded-lg bg-sky-500/20 px-2.5 py-1 text-[11px] text-sky-200 hover:bg-sky-500/35"
                        title="通过 Windows 文件剪贴板复制，微信 / 飞书 / QQ 可直接 Ctrl+V 发送动图"
                      >
                        {copiedId === `img-${item.id}` ? (
                          <Check className="h-3 w-3" />
                        ) : (
                          <Copy className="h-3 w-3" />
                        )}
                        <span>{copiedId === `img-${item.id}` ? "已复制动图" : "复制动图"}</span>
                      </button>
                    </div>
                  </div>
                </div>
              )}

              {/* Color Swatch Body with WCAG White/Black Contrast */}
              {item.kind === "color" && (
                <div className="flex flex-wrap items-center gap-3.5">
                  <div
                    className="h-14 w-20 shrink-0 rounded-xl border border-white/20 shadow-inner"
                    style={{ backgroundColor: item.colorHex }}
                  />
                  <div className="min-w-0 flex-1 space-y-1.5">
                    <div className="flex flex-wrap gap-1.5">
                      {(
                        [
                          ["HEX", item.colorHex],
                          ["RGB", item.colorRgb],
                          ["HSL", item.colorHsl],
                          ["OKLCH", item.colorOklch],
                        ] as const
                      ).map(([fmt, val]) => (
                        <button
                          key={fmt}
                          type="button"
                          onClick={() => void handleCopyText(`${item.id}-${fmt}`, val)}
                          className="rounded-lg border border-white/10 bg-[#161719] px-2 py-0.5 font-mono text-[11px] text-slate-200 hover:border-sky-400/50 hover:text-sky-200"
                          title={`点击复制 ${fmt}`}
                        >
                          {copiedId === `${item.id}-${fmt}` ? "✓ 已复制" : val}
                        </button>
                      ))}
                    </div>
                    <div className="flex items-center gap-2 text-[11px] text-slate-400">
                      <span className="rounded bg-white/90 px-1.5 py-0.5 font-mono text-[10px] font-medium text-slate-900">
                        白底对比度 {item.contrastWhite || "--"}
                      </span>
                      <span className="rounded bg-slate-950 px-1.5 py-0.5 font-mono text-[10px] font-medium text-white ring-1 ring-white/15">
                        黑底对比度 {item.contrastBlack || "--"}
                      </span>
                    </div>
                  </div>
                </div>
              )}
            </div>
          ))}
        </div>
      )}

      {/* Full-Resolution Lossless Lightbox Preview */}
      {previewItem && (
        <ImageLightbox
          src={getOriginalUrl(previewItem.id)}
          title={
            previewItem.kind === "translate"
              ? `翻译原图 · ${previewItem.createdLabel}`
              : previewItem.kind === "gif"
                ? `GIF 动图播放 · ${previewItem.createdLabel}`
                : `历史截图 · ${previewItem.createdLabel}`
          }
          subtitle={previewItem.savedPath || undefined}
          onClose={() => setPreviewItem(null)}
          onCopy={() => handleCopyImage(previewItem.id)}
          onSave={() => handleSaveOriginal(previewItem)}
        />
      )}
    </div>
  );
};
