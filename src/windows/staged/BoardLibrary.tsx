import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Check, Copy, LayoutGrid, Pencil, Plus, Search, Trash2, X } from "lucide-react";
import type { BoardStateDto } from "@/lib/types";
import { getBoardMediaUrl } from "./BoardItemCard";
import { useBoardStore } from "./boardStore";
import type { BoardHandle } from "./StagedTrayApp";
import "./library.css";

type Card = { id: string; name: string; covers: string[]; note?: string; count: number; time: number };
type Reply = { cards: Card[]; state: BoardStateDto };
type Form = { action: "create" | "rename" | "duplicate" | "delete"; target: string; name: string };
type Props = { side: boolean; close: () => void; board: React.RefObject<BoardHandle | null> };
export function BoardLibrary({ side, close, board }: Props) {
  const active = useBoardStore((s) => s.boardId);
  const liveName = useBoardStore((s) => s.boardName);
  const items = useBoardStore((s) => s.items);
  const selected = useBoardStore((s) => s.selectedIds);
  const [cards, setCards] = useState<Card[]>([]);
  const [filter, search] = useState("");
  const [sort, order] = useState("recent");
  const [form, edit] = useState<Form | null>(null);
  const [error, report] = useState("");
  const [busy, wait] = useState(false);
  const [missing, markMissing] = useState(new Set<string>());
  const saving = useRef(false);
  const panel = useRef<HTMLElement>(null);
  const change = async (action: string, target = "", name = "", ids: string[] = []) => {
    if (saving.current) return;
    if (board.current?.isBusy()) {
      report("请先完成当前操作");
      return;
    }
    saving.current = true;
    wait(true);
    report("");
    try {
      await board.current?.persistNow();
      const reply = await invoke<Reply>("board_library", { boardId: active, action, target, name, ids });
      const store = useBoardStore.getState();
      if (store.incognito || (store.boardId !== active && store.boardId !== reply.state.boardId)) return;
      if (action === "move") store.restoreUndoState([], []);
      store.hydrate(reply.state, false);
      setCards(reply.cards);
      edit(null);
      if (["create", "duplicate", "switch"].includes(action)) {
        search("");
        if (!side) close();
      }
      if (action === "copy" || action === "move")
        board.current?.flashMessage(action === "copy" ? "已复制到画板" : "已移到画板");
    } catch (e) {
      report(String(e));
    } finally {
      saving.current = false;
      wait(false);
    }
  };
  useEffect(() => {
    let alive = true;
    invoke<Pick<Reply, "cards">>("board_library", { boardId: active, action: "list" })
      .then((r) => {
        if (alive) setCards(r.cards);
      })
      .catch((e) => {
        if (alive) report(String(e));
      });
    return () => {
      alive = false;
    };
  }, [active]);
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !document.querySelector(".boardCutout")) {
        if (side && !form && !panel.current?.contains(document.activeElement)) return;
        e.preventDefault();
        e.stopImmediatePropagation();
        if (!busy) {
          if (form) edit(null);
          else close();
        }
      }
    };
    const drop = (e: Event) => {
      const { target, ids, copy } = (e as CustomEvent).detail;
      if (side) void change(copy ? "copy" : "move", target, "", ids);
    };
    window.addEventListener("keydown", key, true);
    window.addEventListener("board-transfer", drop);
    return () => {
      window.removeEventListener("keydown", key, true);
      window.removeEventListener("board-transfer", drop);
    };
  });
  const shown = cards.filter((c) => c.name.toLowerCase().includes(filter.trim().toLowerCase()));
  if (sort === "name") shown.sort((a, b) => a.name.localeCompare(b.name, "zh-CN"));
  const labels = { create: "创建", rename: "保存", duplicate: "复制", delete: "确认删除" };
  const content = (
    <section
      ref={panel}
      aria-label="画板列表"
      className={"boardLibrary " + (side ? "side" : "")}
      aria-busy={busy}
      onPointerDown={(e) => {
        if (
          form &&
          form.action !== "create" &&
          !(e.target as Element).closest(".shelfCardConfirm, .shelfActions")
        ) {
          edit(null);
        }
      }}
    >
      <header>
        <label>
          <Search size={15} />
          <input
            placeholder="搜索画板"
            aria-label="搜索画板"
            autoFocus={!side}
            value={filter}
            onChange={(e) => search(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && shown.length && !e.nativeEvent.isComposing) {
                e.preventDefault();
                if (shown[0].id === active) close();
                else void change("switch", shown[0].id);
              }
            }}
          />
        </label>
        <select aria-label="排序" value={sort} onChange={(e) => order(e.target.value)}>
          <option value="recent">最近使用</option>
          <option value="name">名称</option>
        </select>
        <button title="新建画板" onClick={() => edit({ action: "create", target: "", name: "" })}>
          <Plus size={16} />
          {!side && "新建"}
        </button>
        <button title="关闭画板列表" disabled={busy} onClick={close}>
          <X size={15} />
        </button>
      </header>
      {form?.action === "create" && (
        <form
          className="shelfCreateForm"
          onSubmit={(e) => {
            e.preventDefault();
            void change("create", "", form.name);
          }}
        >
          <input
            autoFocus
            placeholder="输入新画板名称"
            maxLength={32}
            value={form.name}
            onChange={(e) => edit({ ...form, name: e.target.value })}
          />
          <button disabled={busy || !form.name.trim()} className="glass-btn-sky">
            {labels.create}
          </button>
          <button type="button" onClick={() => edit(null)}>
            取消
          </button>
        </form>
      )}
      {error && <p role="alert">{error}</p>}
      <div className="shelfGrid">
        {shown.map((c) => {
          const current = c.id === active;
          const cardForm = form && form.action !== "create" && form.target === c.id ? form : null;
          const covers = (
            current
              ? items
                  .filter((i) => i.kind !== "text")
                  .slice(-4)
                  .reverse()
                  .map((i) => i.id)
              : c.covers
          ).filter((id) => !missing.has(id));
          return (
            <article
              key={c.id}
              data-board-target={current ? undefined : c.id}
              data-editing={cardForm?.action}
              aria-current={current}
            >
              <button
                className="shelfOpen"
                disabled={busy}
                onClick={() => (current ? close() : void change("switch", c.id))}
              >
                <div className="shelfCover" data-count={covers.length}>
                  {covers.length ? (
                    covers.map((id) => (
                      <img
                        loading="lazy"
                        decoding="async"
                        alt=""
                        key={id}
                        onError={() => markMissing((prev) => new Set(prev).add(id))}
                        src={getBoardMediaUrl(id, "low")}
                      />
                    ))
                  ) : c.note ? (
                    <span>{c.note}</span>
                  ) : (
                    <LayoutGrid size={24} />
                  )}
                </div>
                <strong>
                  {current && <Check size={14} />}
                  {current ? liveName : c.name}
                </strong>
                <small>
                  {current ? items.length : c.count} 项 ·{" "}
                  {current ? "当前画板" : c.time ? new Date(c.time).toLocaleDateString() : "最近使用"}
                </small>
              </button>
              {!cardForm && (
                <div className="shelfActions">
                  <button title="重命名" onClick={() => edit({ action: "rename", target: c.id, name: c.name })}>
                    <Pencil size={14} />
                  </button>
                  <button
                    title="复制画板"
                    onClick={() => edit({ action: "duplicate", target: c.id, name: c.name.slice(0, 28) + " 副本" })}
                  >
                    <Copy size={14} />
                  </button>
                  {!current && (
                    <button
                      title="删除画板"
                      className="danger"
                      onClick={() => edit({ action: "delete", target: c.id, name: c.name })}
                    >
                      <Trash2 size={14} />
                    </button>
                  )}
                </div>
              )}
              {!current && !cardForm && !!selected.length && (
                <div className="shelfTransfer">
                  <button onClick={() => void change("move", c.id, "", selected)}>移入</button>
                  <button onClick={() => void change("copy", c.id, "", selected)}>复制到此</button>
                </div>
              )}
              {cardForm && (
                <form
                  className="shelfCardConfirm"
                  onPointerDown={(e) => e.stopPropagation()}
                  onSubmit={(e) => {
                    e.preventDefault();
                    void change(cardForm.action, cardForm.target, cardForm.name);
                  }}
                >
                  {cardForm.action === "delete" ? (
                    <>
                      <strong className="shelfConfirmTitle">删除「{cardForm.name}」？</strong>
                      <small>仅本画板独有的素材会一并清理</small>
                    </>
                  ) : (
                    <>
                      <strong className="shelfConfirmTitle">
                        {cardForm.action === "rename" ? "重命名画板" : "复制画板"}
                      </strong>
                      <input
                        autoFocus
                        key={cardForm.action + cardForm.target}
                        placeholder="画板名称"
                        maxLength={32}
                        value={cardForm.name}
                        onChange={(e) => edit({ ...cardForm, name: e.target.value })}
                      />
                    </>
                  )}
                  <div className="shelfConfirmBtns">
                    <button
                      type="button"
                      autoFocus={cardForm.action === "delete"}
                      className="shelfCancelBtn"
                      disabled={busy}
                      onClick={() => edit(null)}
                    >
                      取消
                    </button>
                    <button
                      disabled={busy || !cardForm.name.trim()}
                      className={cardForm.action === "delete" ? "dangerSolid" : "glass-btn-sky"}
                    >
                      {labels[cardForm.action]}
                    </button>
                  </div>
                </form>
              )}
            </article>
          );
        })}
        {!shown.length && filter && <p>没有匹配的画板</p>}
      </div>
      {side && <small>拖到画板可移动，按住 Ctrl 复制</small>}
    </section>
  );
  return side ? (
    content
  ) : (
    <div
      className="shelfBackdrop"
      onPointerDown={(e) => {
        if (e.target === e.currentTarget && !busy) close();
      }}
    >
      {content}
    </div>
  );
}
