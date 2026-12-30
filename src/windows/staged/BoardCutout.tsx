import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { MattingEditor } from "../matting/MattingEditor";
import { Check, CircleAlert, Loader2, Scissors, X, Pencil, ArrowRight } from "lucide-react";
import BoardCrop from "./BoardCrop";
import { getBoardMediaUrl } from "./BoardItemCard";
import { useBoardStore } from "./boardStore";

type Props = {
  ids: string[];
  crop: boolean;
  boardId: string;
  privateMode: boolean;
  close: () => void;
  done: (id: string, replace: boolean, selection?: string[]) => Promise<void>;
};
export default function BoardCutout({ ids, crop, boardId, privateMode, close, done }: Props) {
  const ref = useRef<HTMLDialogElement>(null);
  const [index, next] = useState(0);
  const [session, setSession] = useState("");
  const [error, setError] = useState("");
  const [mode, setMode] = useState<"choose" | "run" | "summary" | "edit">(ids.length > 1 ? "choose" : "edit");
  const [failures, setFailures] = useState<{id:string; message:string}[]>([]);
  const [saving,setSaving] = useState(false);
  const [outputs,setOutputs] = useState<Record<string,string>>({});
  const activeTile = useRef<HTMLDivElement>(null);
  useEffect(()=>{
    if (mode === "run") activeTile.current?.scrollIntoView({block:"nearest"});
  },[mode,index]);
  const completed = Object.keys(outputs).length;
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
        const output = await invoke<string>("matting_batch_item", {session:key});
        saved.push(output);
        setOutputs(prev=>({...prev,[item]:output}));
        cursor.current = i + 1;
      } catch(e) {
        if (stopped.current) break;
        cursor.current = i + 1;
        failed.push({id:item, message: String(e)});
        setFailures([...failed]);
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
        if (alive) setError(crop && String(e).includes("图片过大") ? "裁剪支持 3200 万像素以内的图片" : String(e));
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
      className={"boardCutout "+(mode !== "edit" ? "batchDialog" : !session ? "loadingDialog" : crop ? "cropDialog" : "")}
      aria-label={crop?"裁剪图片":"画板抠图"}
      ref={ref}
      onCancel={(e) => {
        e.preventDefault();
        if (mode === "run") cancel();
        else if (!saving && (crop || !session)) close();
      }}
      onDrop={(e) => {
        e.stopPropagation();
        e.preventDefault();
      }}
    >
      {mode !== "edit" ? (
        <div className="cut batchPanel">
          <div className="editTitle">
            <Scissors size={17}/>
            <strong>{mode==="choose"?"批量抠图":mode==="run"?(stopping?"正在停止…":"正在抠图"):remaining?"已停止":"处理完成"}</strong>
            <span>{mode==="choose"?ids.length+" 张":mode==="run"?(index+1)+" / "+ids.length:"已添加 "+completed+" 张"}</span>
            {mode!=="run" && <button aria-label="关闭" onClick={close}><X size={16}/></button>}
          </div>
          {mode==="run" && <progress className="batchProgress" value={completed+failures.length} max={ids.length}/>}
          <div className="batchGrid">
            {ids.map((key,i)=>{
              const output = outputs[key];
              const failure = failures.find(f=>f.id===key);
              const active = mode==="run" && i===index && !failure && !output;
              return <div key={key} ref={active?activeTile:null}
                className={"batchTile "+(active?"working":failure?"failed":output?"finished":"")}>
                <img loading="lazy" alt={"第 "+(i+1)+" 张"} src={getBoardMediaUrl(output||key,"low")}/>
                {active && <div className="cutSweep"/>}
                <span>{i+1}</span>
                {active?<b><Loader2 className="animate-spin" size={15}/></b>:
                  output?<b aria-label="已完成"><Check size={14}/></b>:
                  failure?<b title={failure.message}><CircleAlert size={15}/></b>:null}
              </div>
            })}
          </div>
          <div className="batchInfo" role="status">
            {error || (mode==="choose"?(enough?"保留原图，结果添加到画板":"画板还可添加 "+free+" 张，请减少选择或逐张编辑"):
              mode==="run"?"已完成 "+completed+" 张"+(failures.length?" · 失败 "+failures.length+" 张":""):
              [remaining?"剩余 "+remaining+" 张":"",failures.length?failures.length+" 张未完成":"",!enough?"画板空间不足":""].filter(Boolean).join(" · "))}
          </div>
          {mode==="summary" && failures.length>0 && <div className="batchErrors">
            {failures.map(f=><div key={f.id}>第 {ids.indexOf(f.id)+1} 张 · {f.message}</div>)}
          </div>}
          <footer className="editActions">
            {mode==="choose"?<>
              <button onClick={close}>取消</button>
              <button onClick={()=>setMode("edit")}><Pencil size={14}/>逐张编辑</button>
              <button className="primary" disabled={!enough} onClick={()=>void run()}>开始抠图<ArrowRight size={14}/></button>
            </>:mode==="run"?<button disabled={stopping} onClick={cancel}>停止</button>:<>
              {remaining>0 && enough && <button onClick={()=>void run()}>继续处理</button>}
              {failures.length>0 && <button onClick={()=>{setItems(failures.map(f=>f.id));next(0);setError("");setMode("edit")}}>编辑失败项</button>}
              <button className="primary" onClick={close}>返回画板</button>
            </>}
          </footer>
        </div>
      ) : session && current && crop ? (
        <BoardCrop id={id} session={session} done={done} close={close} saving={saving} setSaving={setSaving} full={!free}/>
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
        <div className="cut items-center justify-center gap-3 p-5">
          {error ? <CircleAlert size={20}/> : <Loader2 className="animate-spin" size={20}/>}
          <span role="status">{error || "正在读取原图…"}</span>
          <section>
            <button onClick={close}>{error ? "返回画板" : "取消"}</button>
            {error && index + 1 < items.length && <button onClick={advance}>跳过</button>}
          </section>
        </div>
      )}
    </dialog>
  );
}
