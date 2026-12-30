import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { MattingEditor } from "../matting/MattingEditor";
import { useBoardStore } from "./boardStore";

type Props = {
  ids: string[];
  boardId: string;
  privateMode: boolean;
  close: () => void;
  done: (id: string, replace: boolean, selection?: string[]) => Promise<void>;
};
export default function BoardCutout({ ids, boardId, privateMode, close, done }: Props) {
  const ref = useRef<HTMLDialogElement>(null);
  const [index, next] = useState(0);
  const [session, setSession] = useState("");
  const [error, setError] = useState("");
  const [mode, setMode] = useState<"choose" | "run" | "summary" | "edit">(ids.length > 1 ? "choose" : "edit");
  const [failures, setFailures] = useState<{id:string; message:string}[]>([]);
  const [completed, setCompleted] = useState(0);
  const [stopping, setStopping] = useState(false);
  const stopped = useRef(false);
  const [items, setItems] = useState(ids);
  const id = items[index];
  const activeSession = useRef("");
  const results = useRef<string[]>([]);
  const cursor = useRef(0);
  const running = useRef(false);
  const free = useBoardStore(s => Math.max(0, s.maxItems - s.items.length));
  const remaining = ids.length - cursor.current;
  const enough = free >= remaining;
  function cancel() {
    stopped.current = true;
    setStopping(true);
    if (activeSession.current) void invoke("matting_close", {session:activeSession.current}).catch(()=>{});
  }
  async function run() {
    if (running.current || !enough) return;
    running.current = true;
    stopped.current = false;
    setStopping(false);
    setError("");
    setMode("run");
    const saved = results.current;
    const failed = [...failures];
    for (let i=cursor.current; i<ids.length; i++) {
      const item=ids[i];
      if (stopped.current) break;
      next(i);
      try {
        const key = await invoke<string>("matting_board_item", {id:item, boardId});
        activeSession.current = key;
        if (stopped.current) break;
        saved.push(await invoke<string>("matting_batch_item", {session:key}));
        cursor.current = i + 1;
      } catch(e) {
        if (stopped.current) break;
        cursor.current = i + 1;
        failed.push({id:item, message: "第 "+(i+1)+" 张 · "+String(e)});
      } finally {
        const key = activeSession.current;
        activeSession.current = "";
        if (key) await invoke("matting_close",{session:key}).catch(()=>{});
      }
    }
    if (saved.length) {
      try { await done(saved[0], false, [...saved]); }
      catch(e) {setError("图片已保存，请重新打开画板刷新 · "+String(e));}
    }
    setFailures(failed);
    setCompleted(saved.length);
    running.current = false;
    setMode("summary");
  }
  const current = useBoardStore((s) => s.incognito === privateMode && s.boardId === boardId);
  useEffect(() => {
    const dialog = ref.current!;
    stopped.current = false;
    dialog.showModal();
    return () => { stopped.current = true; dialog.close(); if(activeSession.current) void invoke("matting_close",{session:activeSession.current}).catch(()=>{}); };
  }, []);
  useEffect(() => {
    if (!current) {
      close();
      return;
    }
    if (mode !== "edit") return;
    let alive = true,
      key = "";
    const release = () => void invoke("matting_close", { session: key }).catch(() => {});
    invoke<string>("matting_board_item", { id, boardId })
      .then((value) => {
        key = value;
        if (!alive) {
          release();
          return;
        }
        setSession(value);
      })
      .catch((e) => {
        if (alive) setError(String(e));
      });
    return () => {
      alive = false;
      if (key) release();
    };
  }, [id, current, boardId, close, mode]);
  function advance() {
    if (index + 1 === items.length) {
      close();
      return;
    }
    setSession("");
    setError("");
    next(index + 1);
  }
  return (
    <dialog
      className="boardCutout"
      aria-label="画板抠图"
      ref={ref}
      onCancel={(e) => {
        e.preventDefault();
        if (mode === "run") cancel();
        else if (!session) close();
      }}
      onDrop={(e) => {
        e.stopPropagation();
        e.preventDefault();
      }}
    >
      {mode !== "edit" ? (
        <div className="cut items-center justify-center gap-3">
          {mode === "choose" ? <>
            <strong>批量抠图 · {ids.length} 张</strong>
            <small>{enough ? "保留原图，结果添加到画板" : "画板还可添加 "+free+" 张，请减少选择或逐张编辑"}</small>
            <section>
              <button onClick={close}>取消</button>
              <button onClick={()=>setMode("edit")}>逐张编辑</button>
              <button className="primary" disabled={!enough} onClick={()=>void run()}>开始抠图</button>
            </section>
          </> : mode === "run" ? <>
            <strong>{stopping ? "正在停止…" : "正在抠图"} · {index+1} / {ids.length}</strong>
            <progress value={index} max={ids.length} style={{accentColor:"var(--accent)",width:"60%"}} />
            <button disabled={stopping} onClick={cancel}>停止</button>
          </> : <>
            <strong>{stopping ? "已停止" : "处理完成"} · 已添加 {completed} 张</strong>
            {error && <small>{error}</small>}
            {remaining>0 && <small>剩余 {remaining} 张{!enough && " · 画板空间不足"}</small>}
            <div style={{maxHeight:"40%",overflow:"auto"}}>
              {failures.map(f=><div key={f.id}>{f.message}</div>)}
            </div>
            <section>
              {remaining>0 && enough && <button onClick={()=>void run()}>继续处理</button>}
              {failures.length>0 && <button onClick={()=>{setItems(failures.map(f=>f.id));next(0);setError("");setMode("edit")}}>编辑失败项</button>}
              <button className="primary" onClick={close}>返回画板</button>
            </section>
          </>}
        </div>
      ) : session && current ? (
        <MattingEditor
          session={session}
          key={session}
          onClose={close}
          counter={items.length > 1 ? index + 1 + " / " + items.length : undefined}
          onDone={async (key, replace) => {
            await done(key, replace);
            advance();
          }}
        />
      ) : (
        <div className="cut items-center justify-center gap-3">
          {error || "正在读取原图…"}
          <button onClick={close}>返回画板</button>
          {error && index + 1 < items.length && <button onClick={advance}>跳过</button>}
        </div>
      )}
    </dialog>
  );
}
