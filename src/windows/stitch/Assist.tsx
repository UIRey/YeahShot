import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { StitchStatusDto } from "@/lib/types";

export function Assist({status,busy}:{status:StitchStatusDto;busy:boolean}) {
  const current=useRef(status);
  current.current=status;
  const sequence=useRef(0);
  const [running,run]=useState(false);
  const [message,tell]=useState("");
  const [direction,point]=useState("");
  const [overlap,measure]=useState(101);
  const pan=status.mode==="pan2d";
  const stop=()=>{++sequence.current;run(false)};
  useEffect(()=>{
    const back=listen<[number,number]>("stitch-return",e=>{
      const [x,y]=e.payload;
      point(["→","↘","↓","↙","←","↖","↑","↗"][(8+Math.round(Math.atan2(y,x)*4/Math.PI))%8]);
    });
    const off=listen<number>("stitch-overlap",e=>measure(e.payload));
    const mask=listen<boolean>("stitch-masked",e=>tell(e.payload?"请移开预览窗":""));
    const key=(e:KeyboardEvent)=>{if(e.key==="Escape"&&running){e.preventDefault();e.stopImmediatePropagation();stop()}};
    window.addEventListener("keydown",key,true);
    return ()=>{window.removeEventListener("keydown",key,true);for(const p of [off,mask,back])void p.then(fn=>fn())};
  },[running]);
  useEffect(()=>{if(busy||status.paused)stop();return ()=>{++sequence.current}},[busy,status.paused,pan]);
  async function scroll(){
    const id=++sequence.current;
    let detents=1;
    run(true);tell("");
    try{
      for(let step=0;step<80&&id===sequence.current;step++){
        const before=current.current;
        const ver=await invoke<number>("stitch_step",{direction:"down",first:step===0,detents});
        let moved=false;
        for(let i=0;i<24;i++){
          await new Promise(r=>setTimeout(r,100));
          if(id!==sequence.current)return;
          const next=current.current;
          const dy=next.canvasHeight-before.canvasHeight;
          if(next.previewVersion>ver&&next.frameCount>before.frameCount&&dy>0){
            detents=Math.max(1,Math.min(4,Math.round(detents*next.canvasHeight*next.vpNormH*.54/dy)));
            moved=true;break;
          }
        }
        if(!moved){tell("已到底或无法继续滚动");break}
        await new Promise(r=>setTimeout(r,260));
      }
    }catch{if(id===sequence.current)tell("请手动滚动")}
    finally{if(id===sequence.current)run(false)}
  }
  const lost=pan&&/移回|拖回|重叠不足|丢失|定位失败|移到有文字/.test(status.hint);
  const text=message || (lost?direction+" 请返回上一位置":overlap<36?"慢一点":pan&&status.frameCount===1&&overlap===101?"拖动画面开始拼接":"");
  return <div className="pointer-events-none absolute inset-x-0 bottom-3 flex flex-col items-center gap-2">
    {text&&<span role="status" className="rounded-full bg-black/75 px-3 py-1.5 text-xs text-white">{text}</span>}
    {!pan&&<button className="pointer-events-auto rounded-full border border-white/20 bg-black/75 px-3 py-1.5 text-xs text-white" disabled={busy||status.paused} onClick={()=>running?stop():void scroll()}>{running?"停止滚动":"自动滚动"}</button>}
  </div>
}
