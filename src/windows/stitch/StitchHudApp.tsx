import React,{useEffect,useState} from "react";
import {invoke} from "@tauri-apps/api/core";
import {listen} from "@tauri-apps/api/event";
import {save as saveDialog} from "@tauri-apps/plugin-dialog";
import {Copy,FolderDown,Pause,Pin,Play,Undo2,X,Layers,Map,ScrollText} from "lucide-react";
import type {StitchStatusDto} from "@/lib/types";
import {Assist} from "./Assist";
import {useCaptureHotkeys} from "@/lib/useCaptureHotkeys";

function getPreviewUrl(ver: number): string {
  const isWin = navigator.userAgent.includes("Windows");
  return isWin
    ? `http://capture.localhost/stitch-preview/${ver}`
    : `capture://localhost/stitch-preview/${ver}`;
}


export const StitchHudApp:React.FC=()=>{
  useCaptureHotkeys();
  const [status,setStatus]=useState<StitchStatusDto|null>(null);
  const [motion,setMotion]=useState<[number,number,number]>([0,0,0]);
  const [busy,setBusy]=useState(false);
  const [hd,setHd]=useState(()=>localStorage.getItem("ys.pan.hd")!=="0");
  const [autoCrop,setAutoCrop]=useState(true);
  const [more,setMore]=useState(false);
  const [slow,setSlow]=useState(false);
  useEffect(()=>{if(!busy){setSlow(false);return}const timer=setTimeout(()=>setSlow(true),300);return ()=>clearTimeout(timer)},[busy]);
  const [notice,setNotice]=useState("");
  const [error,setError]=useState("");
  const pan=status?.mode==="pan2d";
  const lock=React.useRef(false);
  useEffect(()=>{
    let active=true;
    let seq=0, polling=false;
    const apply=(s:StitchStatusDto)=>setStatus(prev=>prev && s.previewVersion<prev.previewVersion?prev:s);
    const refresh=async()=>{
      if(polling)return;
      polling=true;
      const token=seq;
      try{
        const s=await invoke<StitchStatusDto|null>("get_stitch_status");
        if(active&&s&&seq===token)apply(s);
      }catch{}finally{polling=false;}
    };
    const update=listen<StitchStatusDto>("stitch-update",e=>{
      if(!active)return;
      seq++;
      apply(e.payload);
      if(e.payload.paused)setMotion([0,0,0]);
    });
    const tracking=listen<[number,number,number]>("stitch-motion",e=>{
      if(active)setMotion(old=>old[0]>e.payload[0]?old:e.payload);
    });
    const exporting=listen("stitch-exporting",()=>setNotice("正在输出…"));
    refresh();
    const timer=setInterval(refresh,600);
    return ()=>{active=false;clearInterval(timer);for(const p of [update,exporting,tracking])void p.then(f=>f())}
  },[]);
  useEffect(()=>{
    if(!pan)return;
    localStorage.setItem("ys.pan.hd",hd?"1":"0");
    void invoke("stitch_quality",{hd}).catch(()=>setError("画质切换失败"));
  },[pan,hd]);
  useEffect(()=>{
    const key=(e:KeyboardEvent)=>{
      if(lock.current||e.repeat)return;
      if(e.key==="Escape"){if(more)setMore(false);else void invoke("cancel_stitch")}
      if(e.code==="Space"&&!(e.target instanceof HTMLButtonElement)){e.preventDefault();void invoke("toggle_stitch_pause")}
      if(e.ctrlKey&&e.code==="KeyZ"){e.preventDefault();void invoke("stitch_undo")}
    };
    window.addEventListener("keydown",key);
    return ()=>window.removeEventListener("keydown",key);
  },[more]);
  async function finish(action:"copy"|"pin"|"board"|"save"|"saveAs"){
    if(lock.current)return;
    lock.current=true;setBusy(true);setError("");setMore(false);
    try{
      const customPath=action==="saveAs"?await saveDialog({defaultPath:"YeahShot_"+Date.now()+".png",filters:[{name:"PNG",extensions:["png"]}]}):null;
      if(action==="saveAs"&&!customPath){lock.current=false;setBusy(false);return}
      setNotice("正在合成…");
      await invoke("finish_stitch",{action:action==="saveAs"?"save":action,customPath,autoCrop:pan&&autoCrop,hd:pan&&hd});
      setNotice(action==="copy"?"已复制":action==="board"?"已加入画板":action==="pin"?"已贴图":"已保存");
    }catch(e){setNotice("");setError(String(e));setBusy(false);lock.current=false}
  }
  const lost=/移回|拖回|重叠不足|丢失|定位失败|移到有文字/.test(status?.hint??"");
  const crop=pan&&autoCrop&&status.frameCount>1&&status.cropNormW>0&&status.cropNormH>0;
  const moving=pan&&!lost&&!status.paused&&motion[0]===status.previewVersion&&(motion[1]!==0||motion[2]!==0);
  const size=crop?[status.cropWidth,status.cropHeight]:[status?.canvasWidth,status?.canvasHeight];
  const btn="flex h-8 min-w-8 items-center justify-center gap-1 rounded-lg px-2 hover:bg-black/10 dark:hover:bg-white/10 disabled:opacity-40";
  return <div className="ys-hud-shell ys-stitch flex h-screen flex-col text-xs">
    <header data-tauri-drag-region className="ys-hud-bar flex h-12 shrink-0 items-center gap-1 border-b px-3">
      <span className="pointer-events-none flex flex-1 items-center gap-2 font-semibold">{pan?<Map size={16}/>:<ScrollText size={16}/>}{pan?"全景截图":"滚动截图"}</span>
      <button className={btn} title={status?.paused?"继续":"暂停"} disabled={busy} onClick={()=>void invoke("toggle_stitch_pause")}>{status?.paused?<Play size={15}/>:<Pause size={15}/>}</button>
      <button className={btn} title="撤销 (Ctrl+Z)" disabled={busy||!status||status.frameCount<2} onClick={()=>void invoke("stitch_undo")}><Undo2 size={15}/></button>
      <button className={btn} title="关闭" disabled={busy} onClick={()=>void invoke("cancel_stitch")}><X size={16}/></button>
    </header>
    <div className="relative mx-3 mt-3 flex min-h-0 flex-1 items-center justify-center overflow-hidden rounded-xl bg-black/20 [container-type:size]" onClick={()=>setMore(false)}>
      {status&&<><div className="relative" style={{width:"min(100cqw, "+(100*status.canvasWidth/status.canvasHeight)+"cqh)",aspectRatio:status.canvasWidth/status.canvasHeight}}>
        <img alt="拼接预览" draggable={false} src={getPreviewUrl(status.previewVersion)} className="absolute inset-0 h-full w-full"/>
        {pan&&<div className="pointer-events-none absolute inset-0 overflow-hidden">
          <div data-output-bounds="" className="absolute border border-white/95" style={{
            left:crop?status.cropNormX*100+"%":0,top:crop?status.cropNormY*100+"%":0,
            width:crop?status.cropNormW*100+"%":"100%",height:crop?status.cropNormH*100+"%":"100%",
            boxShadow:"0 0 0 100vmax rgb(0 0 0 / 52%),inset 0 0 0 1px rgb(0 0 0 / 30%)"
          }}/>
          {status.holeMarkers?.filter(h=>!h.repairable).map((h,i)=><div key={i} className="absolute" style={{
            left:h.normX*100+"%",top:h.normY*100+"%",width:h.normW*100+"%",height:h.normH*100+"%",
            background:"repeating-linear-gradient(135deg,transparent 0 4px,#ffffff40 4px 5px)"}}/>)}
        </div>}
        <div data-viewfinder="" className="pointer-events-none absolute" style={{
          outline:"2px "+(moving?"dashed ":"solid ")+(lost?"#fbbf24":"#22d3ee"),outlineOffset:-3,
          background:lost?"#fbbf2418":"#22d3ee12",
          left:status.vpNormX*100+"%",top:status.vpNormY*100+"%",width:status.vpNormW*100+"%",height:status.vpNormH*100+"%",
          transform:moving?"translate("+Math.max(-95,Math.min(95,motion[1]*100/(status.canvasWidth*status.vpNormW)))+"%,"+Math.max(-95,Math.min(95,motion[2]*100/(status.canvasHeight*status.vpNormH)))+"%)":undefined
        }}/>
      </div><Assist status={status} busy={busy}/></>}
      {((notice&&(slow||!notice.startsWith("正在")))||error||(!busy&&status?.paused))&&<div role="status" className="absolute inset-x-3 top-3 rounded-lg bg-black/80 p-2 text-center text-white">{notice||error||"已暂停"}</div>}
    </div>
    <div className="flex h-12 shrink-0 items-center justify-between px-3">
      <span className="tabular-nums opacity-75">{status&&size.join(" × ")}</span>
      {pan&&status?.holeMarkers?.some(h=>!h.repairable)&&<span title="移回空白处稍停" className="text-amber-500">有缺口</span>}
      {pan&&<div className="flex gap-1 rounded-lg bg-black/15 p-0.5">{[false,true].map(v=><button key={String(v)} disabled={busy} aria-pressed={v===hd} className="rounded-md px-3 py-1 aria-pressed:bg-sky-500/25" onClick={()=>setHd(v)}>{v?"高清":"快速"}</button>)}</div>}
    </div>
    <fieldset disabled={busy||!status} className="relative flex shrink-0 items-center justify-between gap-1 border-t border-white/10 p-3">
      <button title="贴图" className={btn} onClick={()=>finish("pin")}><Pin size={15}/></button>
      <button title="在画板查看" className={btn} onClick={()=>finish("board")}><Layers size={14}/>在画板查看</button>
      <div className="flex rounded-lg bg-black/10"><button className={btn} onClick={()=>finish("save")}>保存</button>
        <button className={btn} title="另存为" onClick={()=>pan?setMore(!more):finish("saveAs")}><FolderDown size={14}/></button></div>
      <button className={btn+" glass-btn-sky"} onClick={()=>finish("copy")}><Copy size={14}/>复制</button>
      {more&&<div className="absolute bottom-full right-3 rounded-xl border border-white/15 bg-slate-800 p-2 text-slate-100 shadow-xl">
        <label className="flex gap-2 p-2"><input type="checkbox" checked={!autoCrop} onChange={()=>setAutoCrop(!autoCrop)}/>保留完整轮廓</label>
        <button className={btn+" w-full"} onClick={()=>finish("saveAs")}>另存为 PNG…</button>
      </div>}
    </fieldset>
  </div>
}
