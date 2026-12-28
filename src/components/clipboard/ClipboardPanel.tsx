import { useVirtualRows } from "@/lib/useVirtualRows";
import {
  Copy,
  Pin,
  Save,
  Languages,
  ExternalLink,
  Layers,
  Star,
  Trash2,
  Image as Photo,
  FileText,
  Code2,
  Link2,
  Palette,
} from "lucide-react";
import { useMemo, useEffect, useState, useRef, useLayoutEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { save } from "@tauri-apps/plugin-dialog";
import { useAssetDrag } from "@/components/workspace/AssetDragContext";
type Entry = {
  id: string;
  text: string;
  kind: string;
  truncated?: boolean;
  pinned: boolean;
};
const kindIcons: Record<string, typeof Photo> = {
  Image: Photo,
  Text: FileText,
  Code: Code2,
  Link: Link2,
  Color: Palette,
};
const filters: Record<string, string> = {
  All: "全部",
  Star: "收藏",
  Image: "图片",
  Text: "文本",
  Code: "代码",
  Link: "链接",
  Color: "色值",
};
const panel = (action: string) => invoke("panel_action", { action });
export type ClipboardFilters = { q: string; filter: string };
export function ClipboardPanel({
  savedFilters,
  quick = false,
  sidebar = false,
  autoFocusSearch = false,
  onAddImageToBoard,
  canRelease,
}: {
  savedFilters?: React.MutableRefObject<ClipboardFilters | null>;
  quick?: boolean;
  sidebar?: boolean;
  autoFocusSearch?: boolean;
  onAddImageToBoard?: (id: string) => void;
  canRelease?: React.MutableRefObject<boolean>;
}) {
  const { beginAssetPointerDown, consumeDragClickSuppression } = useAssetDrag();
  const [entries, set] = useState<Entry[]>([]),
    [q, query] = useState(savedFilters?.current?.q ?? ""),
    [filter, choose] = useState(savedFilters?.current?.filter ?? "All"),
    [index, select] = useState(0);
  const [notice, notify] = useState(""),
    [status, show] = useState(""),
    [clipFlags, setClipFlags] = useState<{ enabled: boolean; private: boolean }>({
      enabled: true,
      private: false,
    }),
    [enablingClip, setEnablingClip] = useState(false);
  const grid = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (autoFocusSearch) {
      requestAnimationFrame(() => input.current?.focus());
    }
  }, [autoFocusSearch]);
  useEffect(() => {
    let version = 0,
      hidden = false;
    const suspend = () => {
      hidden = true;
      version++;
      set([]);
    };
    const resume = () => {
      if (hidden) {
        hidden = false;
        void load();
      }
    };
    async function load() {
      if (hidden) return;
      const ticket = ++version;
      try {
        const s = (await panel("state")) as {
          private: boolean;
          enabled: boolean;
        };
        if (ticket !== version) return;
        const list = await invoke<Entry[]>("list_clipboard_entries");
        if (ticket !== version) return;
        setClipFlags({ enabled: Boolean(s.enabled), private: Boolean(s.private) });
        show(
          s.private
            ? "无痕模式 · 已暂停记录"
            : s.enabled
              ? ""
              : "历史已关闭 · 可点击下方按钮立即开启",
        );
        set(list);
      } catch (e) {
        if (ticket === version) notify(String(e));
      }
    }
    const reset = () => {
      hidden = false;
      query("");
      select(0);
      choose("All");
      notify("");
      input.current?.focus();
      void load();
    };
    if (quick) reset();
    else void load();
    const events = [
      listen("clipboard-entry-updated", load),
      listen("settings-updated", load),
      ...(quick
        ? [listen("tray-menu-state", reset), listen("glass-reset", suspend)]
        : [
            listen("settings-hidden", suspend),
            listen("settings-shown", resume),
          ]),
    ];
    return () => {
      version++;
      events.forEach((p) => void p.then((f) => f()));
    };
  }, []);
  useEffect(() => {
    if (!canRelease) return;
    if (savedFilters) savedFilters.current = { q, filter };
    canRelease.current = true;
    return () => {
      canRelease.current = false;
    };
  }, [canRelease, q, filter, savedFilters]);
  const [matches, found] = useState<{ query: string; ids: Set<string> }>();
  useEffect(() => {
    found(undefined);
    if (!q || !entries.some((e) => e.truncated)) return;
    let live = true;
    const timer = setTimeout(() => {
      void invoke<string[]>("search_clipboard_entries", { query: q })
        .then((ids) => {
          if (live) found({ query: q, ids: new Set(ids) });
        })
        .catch((e) => {
          if (live) notify(String(e));
        });
    }, 140);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [entries, q]);
  const needle = q.toLowerCase();
  const rows = useMemo(() => entries.filter(
    (e) =>
      (filter === "All" ||
        (filter === "Star" ? e.pinned : e.kind === filter)) &&
      (!needle ||
        e.text.toLowerCase().includes(needle) ||
        (matches?.query === q && matches.ids.has(e.id))),
  ), [entries, filter, matches, q, needle]);
  const list = useVirtualRows(grid, rows, sidebar, e => e.kind === "Image" ? 172 : 91, filter + ":" + q);
  useLayoutEffect(() => {
    if (!quick && grid.current) grid.current.scrollTop = 0;
  }, [q, filter]);
  const cursor = Math.min(index, rows.length - 1);
  useEffect(() => {
    if (quick)
      document
        .getElementById("clip-" + cursor)
        ?.scrollIntoView({ block: "nearest" });
  }, [cursor, quick]);
  useLayoutEffect(() => {
    const wall = grid.current;
    if (quick || sidebar || !wall) return;
    const cards = Array.from(wall.querySelectorAll<HTMLElement>(".clip-slot"));
    const layout = () => {
      const gap = 12;
      const count = Math.max(
        1,
        Math.floor((wall.clientWidth + gap) / (270 + gap)),
      );
      const width = (wall.clientWidth - gap * (count - 1)) / count;
      for (const card of cards) card.style.width = width + "px";
      const sizes = cards.map((card) => card.offsetHeight);
      const heights = Array<number>(count).fill(0);
      cards.forEach((card, index) => {
        const col = heights.indexOf(Math.min(...heights));
        card.style.left = col * (width + gap) + "px";
        card.style.top = heights[col] + "px";
        heights[col] += sizes[index] + gap;
      });
    };
    layout();
    const observer = new ResizeObserver(layout);
    observer.observe(wall);
    cards.forEach((card) => observer.observe(card));
    wall.addEventListener("load", layout, true);
    return () => {
      wall.removeEventListener("load", layout, true);
      observer.disconnect();
    };
  }, [quick, sidebar, entries, q, filter, matches]);
  useEffect(() => {
    if (!notice) return;
    const timer = setTimeout(() => notify(""), 2300);
    return () => clearTimeout(timer);
  }, [notice]);
  async function act(action: string, e?: Entry) {
    try {
      const path =
        action === "save"
          ? await save({
              defaultPath: "剪贴板.png",
              filters: [{ name: "PNG", extensions: ["png"] }],
            })
          : null;
      if (action === "save" && !path) return;
      await invoke("clipboard_action", { action, id: e?.id ?? "", path });
      notify(action === "copy" ? "已复制" : "");
    } catch (err) {
      notify(String(err));
    }
  }
  return (
    <section
      className={
        "relative flex h-full min-h-0 flex-col text-xs text-slate-100 " +
        (quick ? "gap-2" : sidebar ? "w-full gap-2.5" : "mx-auto w-full max-w-3xl gap-4")
      }
      onKeyDown={(e) => {
        if (!quick || e.nativeEvent.isComposing || e.keyCode === 229) return;
        if (e.key === "Escape") void panel("close");
        else if (e.key === "ArrowDown" || e.key === "ArrowUp")
          select(
            Math.max(
              0,
              Math.min(
                rows.length - 1,
                cursor + (e.key === "ArrowDown" ? 1 : -1),
              ),
            ),
          );
        else if (e.key === "Enter" && rows[cursor])
          void act(e.shiftKey ? "quickcopy" : "paste", rows[cursor]);
        else if ((!q || e.altKey) && /^[1-9]$/.test(e.key) && rows[+e.key - 1])
          void act("paste", rows[+e.key - 1]);
        else return;
        e.preventDefault();
      }}
    >
      <div
        className={
          quick
            ? "contents"
            : sidebar
              ? "flex flex-col gap-2"
              : "prism-glass-card flex flex-col-reverse gap-3 rounded-2xl p-4"
        }
      >
      <div className="flex gap-1.5">
        <input
          ref={input}
          placeholder="搜索剪贴板"
          className="min-w-0 flex-1 rounded-[10px] border border-white/10 bg-white/[0.07] px-2.5 py-1.5 text-xs outline-sky-400"
          value={q}
          onChange={(e) => {
            query(e.target.value);
            select(0);
          }}
        />
        {quick ? (
          <button onClick={() => panel("clipboard")}>管理</button>
        ) : (
          <button
            className="shrink-0 rounded-lg px-2 text-[11px] text-slate-400 hover:bg-rose-500/10 hover:text-rose-400"
            onClick={() => act("clear")}
            title="清空非收藏记录"
          >
            {sidebar ? "清空" : "清空非收藏"}
          </button>
        )}
      </div>
      <div className="flex flex-wrap gap-1">
        {Object.keys(filters)
          .slice(0, quick ? 3 : 7)
          .map((k) => (
            <button
              key={k}
              aria-pressed={k === filter}
              className={
                quick
                  ? "px-2 py-1 hover:bg-white/10 aria-pressed:bg-sky-500 rounded-lg"
                  : sidebar
                    ? "rounded-lg px-2 py-1 text-[11px] " +
                      (k === filter
                        ? "bg-sky-500/22 text-sky-200 ring-1 ring-sky-400/40"
                        : "bg-white/[0.04] text-slate-400 hover:bg-white/[0.08] hover:text-slate-200")
                    : "px-3 py-1.5 " + (k === filter ? "ys-pill-btn-active" : "ys-pill-btn text-slate-400")
              }
              onClick={() => {
                choose(k);
                select(0);
                input.current?.focus();
              }}
            >
              {filters[k]}
            </button>
          ))}
      </div>
      </div>
      {(status || notice) && (
        <small
          role="status"
          className={
            notice && !quick
              ? "absolute bottom-3 left-1/2 z-10 -translate-x-1/2 rounded-full bg-neutral-800 px-4 py-2 text-white shadow-lg"
              : "text-sky-200"
          }
        >
          {notice || status}
        </small>
      )}
      {!clipFlags.private && !clipFlags.enabled && (
        <div className="flex flex-col items-center gap-2 rounded-xl border border-sky-400/25 bg-sky-500/10 p-3 text-center">
          <p className="text-[11px] leading-relaxed text-slate-300">
            开启后将自动在本机记录最近复制的文本、代码、链接、色值与图片，随时拖入画板。
          </p>
          <button
            type="button"
            disabled={enablingClip}
            onClick={async () => {
              setEnablingClip(true);
              try {
                await panel("enable_clipboard");
                setClipFlags((prev) => ({ ...prev, enabled: true }));
                show("");
                notify("已开启剪贴板历史记录");
              } catch (err) {
                notify(String(err));
              } finally {
                setEnablingClip(false);
              }
            }}
            className="rounded-lg bg-sky-500/25 px-3 py-1.5 text-[11px] font-medium text-sky-100 ring-1 ring-sky-400/40 transition hover:bg-sky-500/40 disabled:opacity-50"
          >
            {enablingClip ? "正在开启…" : "立即开启剪贴板记录"}
          </button>
        </div>
      )}
      <div
        key={filter}
        ref={grid}
        className={
          quick
            ? "overflow-auto flex-1 space-y-2"
            : sidebar
              ? "min-h-0 flex-1 space-y-2 overflow-y-auto pr-0.5"
              : "clip-grid"
        }
      >
        {list.padding && <div aria-hidden style={{height:list.padding.paddingTop}} />}
        {!rows.length && (
          <p className="col-span-full text-center p-6 text-slate-400">
            {q ? "没有匹配的内容" : "暂无记录"}
          </p>
        )}
        {list.visible.map((e, i) =>
          quick ? (
            <div
              key={e.id}
              id={"clip-" + i}
              className={
                "rounded-xl p-2 " +
                (quick && cursor === i
                  ? "bg-sky-500/35"
                  : "bg-white/5 hover:bg-white/10")
              }
            >
              <button
                className="flex items-center w-full gap-2 text-left"
                onClick={() => act(quick ? "paste" : "copy", e)}
              >
                <span className="text-sky-300">
                  {quick && i < 9 ? i + 1 : filters[e.kind]}
                </span>
                {e.kind === "Color" && (
                  <span
                    className="w-5 h-5 rounded"
                    style={{ background: e.text.trim() }}
                  />
                )}
                {e.kind === "Image" ? (
                  <img
                    loading="lazy"
                    className="max-h-16 max-w-full"
                    src={"http://capture.localhost/clipboard-thumb/" + e.id}
                  />
                ) : (
                  <span className="break-all line-clamp-2">
                    {e.text}
                    {e.truncated ? "…" : ""}
                  </span>
                )}
                {e.pinned && "★"}
              </button>
            </div>
          ) : sidebar ? (
            <article
              data-asset-row={e.id}
              key={e.id}
              onPointerDown={(ev) =>
                beginAssetPointerDown(
                  e.kind === "Image"
                    ? {
                        source: "clipboard",
                        id: e.id,
                        thumbUrl: "http://capture.localhost/clipboard-thumb/" + e.id,
                        label: "剪贴板图片",
                      }
                    : e.kind === "Color"
                      ? {
                          source: "clipboard",
                          id: e.id,
                          colorHex: e.text.trim(),
                          label: "剪贴板色值",
                        }
                      : {
                          source: "clipboard",
                          id: e.id,
                          previewText: e.text,
                          label: `剪贴板${filters[e.kind] ?? "文本"}`,
                        },
                  ev,
                )
              }
              className="ys-asset-card group cursor-grab rounded-xl border border-white/10 bg-white/[0.04] p-2.5 transition hover:border-sky-400/40 hover:bg-white/[0.07] active:cursor-grabbing"
            >
              <div className="mb-1.5 flex items-center justify-between gap-1 text-[11px] text-slate-400">
                <span className="flex items-center gap-1">
                  {(() => {
                    const Icon = kindIcons[e.kind] ?? FileText;
                    return <Icon size={12.5} className="text-sky-300" />;
                  })()}
                  <span>{filters[e.kind] ?? "文本"}</span>
                  {e.pinned && (
                    <Star size={11} className="fill-amber-400 text-amber-400" />
                  )}
                </span>
                <div
                  data-no-drag="true"
                  className="flex items-center gap-0.5 opacity-0 transition group-hover:opacity-100 group-focus-within:opacity-100"
                >
                  {onAddImageToBoard && (
                    <button
                      type="button"
                      title="加入画板"
                      aria-label="加入画板"
                      onClick={() => onAddImageToBoard(e.id)}
                      className="rounded-md bg-sky-500/20 px-1.5 py-0.5 text-[10px] font-medium text-sky-200 hover:bg-sky-500/35"
                    >
                      加入画板
                    </button>
                  )}
                  <button
                    type="button"
                    title="复制"
                    aria-label="复制"
                    onClick={() => void act("copy", e)}
                    className="rounded-md p-1 text-slate-300 hover:bg-white/10"
                  >
                    <Copy size={12} />
                  </button>
                  {e.kind !== "Image" && (
                    <button
                      type="button"
                      title="翻译"
                      aria-label="翻译"
                      onClick={() => void act("translate", e)}
                      className="rounded-md p-1 text-slate-300 hover:bg-white/10"
                    >
                      <Languages size={12} />
                    </button>
                  )}
                  <button
                    type="button"
                    title={e.pinned ? "取消收藏" : "收藏"}
                    aria-label={e.pinned ? "取消收藏" : "收藏"}
                    onClick={() => void act("star", e)}
                    className="rounded-md p-1 text-slate-300 hover:bg-white/10"
                  >
                    <Star
                      size={12}
                      className={e.pinned ? "fill-amber-400 text-amber-400" : ""}
                    />
                  </button>
                  <button
                    type="button"
                    title="删除"
                    aria-label="删除"
                    onClick={() => void act("delete", e)}
                    className="rounded-md p-1 text-slate-400 hover:bg-rose-500/20 hover:text-rose-300"
                  >
                    <Trash2 size={12} />
                  </button>
                </div>
              </div>
              <button
                type="button"
                title={e.kind === "Image" ? "拖入画板，或点击复制" : "点击复制"}
                className="block w-full text-left"
                onClick={() => {
                  if (consumeDragClickSuppression()) return;
                  void act("copy", e);
                }}
              >
                {e.kind === "Image" ? (
                  <img
                    alt="剪贴板图片"
                    loading="lazy"
                    draggable={false}
                    className="max-h-32 w-full rounded-lg bg-slate-800/30 object-contain"
                    src={"http://capture.localhost/clipboard-thumb/" + e.id}
                  />
                ) : (
                  <div className="space-y-1">
                    {e.kind === "Color" && (
                      <span
                        className="block h-6 rounded-md border border-white/15"
                        style={{ backgroundColor: e.text.trim() }}
                      />
                    )}
                    <span
                      className={`line-clamp-3 break-all text-[11.5px] leading-relaxed text-slate-200 ${
                        e.kind === "Code" ? "font-mono text-[11px]" : ""
                      }`}
                    >
                      {e.text}
                      {e.truncated ? "…" : ""}
                    </span>
                  </div>
                )}
              </button>
            </article>
          ) : (
            <div key={e.id} className="clip-slot">
              <article className="clip-card">
                <header>
                  {(() => {
                    const Icon = kindIcons[e.kind] ?? FileText;
                    return <Icon size={14} />;
                  })()}
                  <span>{filters[e.kind] ?? "文本"}</span>
                  {e.pinned && (
                    <Star
                      size={12}
                      className="clip-star fill-amber-400 text-amber-400"
                    />
                  )}
                  <div className="clip-actions">
                    {(
                      [
                        ["copy", "复制", Copy],
                        ...(e.kind === "Image"
                          ? ([
                              ...(onAddImageToBoard
                                ? ([["board", "加入画板", Layers]] as const)
                                : []),
                              ["desktop", "钉图", Pin],
                              ["save", "另存为", Save],
                            ] as const)
                          : ([["translate", "翻译", Languages]] as const)),
                        ...(e.kind === "Link"
                          ? ([["open", "打开", ExternalLink]] as const)
                          : []),
                        ["star", e.pinned ? "取消收藏" : "收藏", Star],
                        ["delete", "删除", Trash2],
                      ] as const
                    ).map(([action, label, Icon]) => (
                      <button
                        type="button"
                        key={action}
                        title={label}
                        aria-label={label}
                        data-action={action}
                        onClick={() => {
                          if (action === "board" && onAddImageToBoard) {
                            onAddImageToBoard(e.id);
                          } else {
                            void act(action, e);
                          }
                        }}
                      >
                        <Icon
                          size={14}
                          className={
                            action === "star" && e.pinned
                              ? "fill-amber-400 text-amber-400"
                              : ""
                          }
                        />
                      </button>
                    ))}
                  </div>
                </header>
                <button
                  type="button"
                  title="复制"
                  aria-label={"复制" + (filters[e.kind] ?? "文本")}
                  className="clip-body"
                  onClick={() => void act("copy", e)}
                >
                  {e.kind === "Image" ? (
                    <img
                      alt="剪贴板图片"
                      loading="lazy"
                      src={"http://capture.localhost/clipboard-thumb/" + e.id}
                    />
                  ) : (
                    <>
                      {e.kind === "Color" && (
                        <span
                          className="mb-2 block h-12 rounded-lg"
                          style={{ backgroundColor: e.text.trim() }}
                        />
                      )}
                      <span className={e.kind === "Code" ? "font-mono" : ""}>
                        {e.text}
                        {e.truncated ? "…" : ""}
                      </span>
                    </>
                  )}
                </button>
              </article>
            </div>
          ),
        )}
        {list.padding && <div aria-hidden style={{height:list.padding.paddingBottom}} />}
      </div>
    </section>
  );
}
