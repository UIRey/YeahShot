import {
  Copy,
  Pin,
  Save,
  Languages,
  ExternalLink,
  Star,
  Trash2,
  Image as Photo,
  FileText,
  Code2,
  Link2,
  Palette,
} from "lucide-react";
import { useEffect, useState, useRef, useLayoutEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { save } from "@tauri-apps/plugin-dialog";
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
  canRelease,
}: {
  savedFilters?: React.MutableRefObject<ClipboardFilters | null>;
  quick?: boolean;
  canRelease?: React.MutableRefObject<boolean>;
}) {
  const [entries, set] = useState<Entry[]>([]),
    [q, query] = useState(savedFilters?.current?.q ?? ""),
    [filter, choose] = useState(savedFilters?.current?.filter ?? "All"),
    [index, select] = useState(0);
  const [notice, notify] = useState(""),
    [status, show] = useState("");
  const grid = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLInputElement>(null);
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
        show(
          s.private
            ? "无痕模式 · 已暂停记录"
            : s.enabled
              ? ""
              : "历史已关闭 · 在通用设置中开启",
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
  const rows = entries.filter(
    (e) =>
      (filter === "All" ||
        (filter === "Star" ? e.pinned : e.kind === filter)) &&
      (!needle ||
        e.text.toLowerCase().includes(needle) ||
        (matches?.query === q && matches.ids.has(e.id))),
  );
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
    if (quick || !wall) return;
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
    return () => observer.disconnect();
  }, [quick, entries, q, filter, matches]);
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
        (quick ? "gap-2" : "mx-auto w-full max-w-3xl gap-4")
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
      <div className={quick ? "contents" : "prism-glass-card flex flex-col-reverse gap-3 rounded-2xl p-4"}>
      <div className="flex gap-2">
        <input
          ref={input}
          placeholder="搜索剪贴板"
          className="min-w-0 flex-1 bg-white/10 p-2 rounded-[10px] outline-sky-400"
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
            className="rounded-lg px-3 text-slate-400 hover:bg-rose-500/10 hover:text-rose-400"
            onClick={() => act("clear")}
          >
            清空非收藏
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
              className={quick ? "px-2 py-1 hover:bg-white/10 aria-pressed:bg-sky-500 rounded-lg" : "px-3 py-1.5 "+(k===filter?"ys-pill-btn-active":"ys-pill-btn text-slate-400")}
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
      <div
        key={filter}
        ref={grid}
        className={quick ? "overflow-auto flex-1 space-y-2" : "clip-grid"}
      >
        {!rows.length && (
          <p className="col-span-full text-center p-6 text-slate-400">
            {q ? "没有匹配的内容" : "暂无记录"}
          </p>
        )}
        {rows.map((e, i) =>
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
                        onClick={() => void act(action, e)}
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
      </div>
    </section>
  );
}
