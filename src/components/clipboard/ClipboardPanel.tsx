import { useEffect, useState, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { save } from "@tauri-apps/plugin-dialog";
type Entry = { id: string; text: string; kind: string; truncated?: boolean; pinned: boolean };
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
export function ClipboardPanel({ quick = false,canRelease }: { quick?: boolean;canRelease?:React.MutableRefObject<boolean> }) {
  const [entries, set] = useState<Entry[]>([]),
    [q, query] = useState(""),
    [filter, choose] = useState("All"),
    [index, select] = useState(0);
  const [notice, notify] = useState(""),
    [status, show] = useState("");
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => {
    let version = 0, hidden=false;
    const suspend=()=>{hidden=true;version++;set([])};
    const resume=()=>{if(hidden){hidden=false;void load()}};
    async function load() {
      if(hidden)return;
      const ticket = ++version;
      try {
        const s = (await panel("state")) as {
          private: boolean;
          enabled: boolean;
        };
        if(ticket!==version)return;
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
        if(ticket===version)notify(String(e));
      }
    }
    const reset = () => {
      hidden=false;
      query("");
      select(0);
      choose("All");
      notify("");
      input.current?.focus();
      void load();
    };
    reset();
    const events = [
      listen("clipboard-entry-updated", load),
      listen("settings-updated", load),
      ...(quick?[listen("tray-menu-state",reset),listen("glass-reset",suspend)]:
        [listen("settings-hidden",suspend),listen("settings-shown",resume)]),
    ];
    return () => {
      version++;
      events.forEach((p) => void p.then((f) => f()));
    };
  }, []);
  useEffect(()=>{
    if(!canRelease)return;
    canRelease.current=!q&&filter==="All";
    return ()=>{canRelease.current=false}
  },[canRelease,q,filter]);
  const [matches,found]=useState<{query:string;ids:Set<string>}>();
  useEffect(()=>{
    found(undefined);
    if(!q||!entries.some(e=>e.truncated))return;
    let live=true;
    const timer=setTimeout(()=>{
      void invoke<string[]>("search_clipboard_entries",{query:q}).then(ids=>{
        if(live)found({query:q,ids:new Set(ids)})
      }).catch(e=>{if(live)notify(String(e))})
    },140);
    return ()=>{live=false;clearTimeout(timer)}
  },[entries,q]);
  const needle=q.toLowerCase();
  const rows = entries.filter(
    (e) =>
      (filter === "All" ||
        (filter === "Star" ? e.pinned : e.kind === filter)) &&
      (!needle||e.text.toLowerCase().includes(needle)||(matches?.query===q&&matches.ids.has(e.id))),
  );
  const cursor = Math.min(index, rows.length - 1);
  useEffect(() => {
    if (quick)
      document
        .getElementById("clip-" + cursor)
        ?.scrollIntoView({ block: "nearest" });
  }, [cursor, quick]);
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
      className="flex h-full min-h-0 flex-col gap-2 text-xs text-slate-100"
      onKeyDown={(e) => {
        if (!quick || e.nativeEvent.isComposing || e.keyCode===229) return;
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
      <div className="flex gap-2">
        <input
          ref={input}
          placeholder="搜索剪贴板"
          className="flex-1 bg-white/10 p-2 rounded-[10px] outline-sky-400"
          value={q}
          onChange={(e) => {
            query(e.target.value);
            select(0);
          }}
        />
        {quick ? (
          <button onClick={() => panel("clipboard")}>管理</button>
        ) : (
          <button onClick={() => act("clear")}>清空非收藏</button>
        )}
      </div>
      <div className="flex flex-wrap gap-1">
        {Object.keys(filters)
          .slice(0, quick ? 3 : 7)
          .map((k) => (
            <button
              key={k}
              aria-pressed={k === filter}
              className="px-2 py-1 hover:bg-white/10 aria-pressed:bg-sky-500 rounded-lg"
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
      {(status || notice) && (
        <small className="text-sky-200">{notice || status}</small>
      )}
      <div className="overflow-auto flex-1 space-y-2">
        {!rows.length && (
          <p className="text-center p-6 text-slate-400">暂无记录</p>
        )}
        {rows.map((e, i) => (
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
                  {e.text}{e.truncated?"…":""}
                </span>
              )}
              {e.pinned && "★"}
            </button>
            {!quick && (
              <div className="flex gap-4 mt-2 text-sky-300">
                {Object.entries({
                  copy: "复制",
                  ...(e.kind === "Image"
                    ? { desktop: "贴到桌面", save: "另存为" }
                    : { translate: "送工作台翻译" }),
                  ...(e.kind === "Link" ? { open: "打开" } : {}),
                  star: e.pinned ? "取消收藏" : "收藏",
                  delete: "删除",
                }).map(([k, label]) => (
                  <button key={k} onClick={() => act(k, e)}>
                    {label}
                  </button>
                ))}
              </div>
            )}
          </div>
        ))}
      </div>
    </section>
  );
}
