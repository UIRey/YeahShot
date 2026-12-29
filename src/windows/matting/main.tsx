import "@/lib/appearance"
import "@/styles/index.css"
import "./style.css"
import {useEffect,useRef,useState} from "react"
import {createRoot} from "react-dom/client"
import {listen} from "@tauri-apps/api/event"
import {invoke} from "@tauri-apps/api/core"
import {getCurrentWindow} from "@tauri-apps/api/window"
import {save} from "@tauri-apps/plugin-dialog"
import {Brush,Copy,Download,Eraser,Eye,Frame,LayoutGrid,Pin,Pipette,Redo2,RotateCcw,Scissors,Undo2,X} from "lucide-react"
import {Pixels} from "./pixels"

const win=getCurrentWindow()
type Point=[number,number]
type Params={smart?:boolean,retry?:boolean,border:boolean,points:Point[],tolerance:number,connected:boolean}
const defaults:Params={border:false,points:[],tolerance:30,connected:true}
function App(){
 const [available,ready]=useState(0),[download,ask]=useState(false)
 const [progress,percent]=useState<number>()
 const installed=!!(available&2)
 const cached=useRef(new Map<boolean,Uint8ClampedArray>())
 const manualView=useRef(false)
 const ring=useRef<HTMLDivElement>(null)
 const canvas=useRef<HTMLCanvasElement>(null), area=useRef<HTMLDivElement>(null)
 const pixels=useRef<Pixels|null>(null), automatic=useRef(false)
 const [params,setParams]=useState<Params>(), [busy,setBusy]=useState(true),[saving,setSaving]=useState(false)
 const [msg,say]=useState("正在读取截图…"),[repair,fix]=useState(false),[restore,brush]=useState(true)
 const [size,setSize]=useState(26),[crop,setCrop]=useState(true),[top,pin]=useState(false)
 const [bg,background]=useState(""),[zoom,scale]=useState(1),[pan,move]=useState<Point>([0,0])
 const [compare,view]=useState(false), space=useRef(false),[dragging,setDragging]=useState(false)
 const [,refresh]=useState(0)
 const drag=useRef<{point:Point,pan:boolean}|null>(null)
 const queue=useRef<Promise<void>>(Promise.resolve())
 const p=pixels.current
 function paint(original=false){
    const img=pixels.current,c=canvas.current
    if(!img||!c)return
    c.getContext("2d")!.putImageData(new ImageData((original?img.original:img.output) as Uint8ClampedArray<ArrayBuffer>,img.w,img.h),0,0)
 }
 function fit(){
    manualView.current=false
    const el=area.current,img=pixels.current
    if(el&&img){scale(Math.min((el.clientWidth-32)/img.w,(el.clientHeight-32)/img.h,3));move([0,0])}
 }
 useEffect(()=>{
   const observer=new ResizeObserver(()=>{if(!manualView.current)fit()})
   observer.observe(area.current!)
   invoke<ArrayBuffer>("matting_source").then(raw=>{
      const v=new DataView(raw)
      const img=pixels.current=new Pixels(v.getUint32(0,true),v.getUint32(4,true),new Uint8ClampedArray(raw,9))
      canvas.current!.width=img.w;canvas.current!.height=img.h
      automatic.current=!!(v.getUint8(8)&1)
      pin(Boolean(v.getUint8(8)&8))
      ready(v.getUint8(8))
      fit();paint()
      if(automatic.current)setParams({...defaults,border:true})
      else if(v.getUint8(8)&2)setParams({...defaults,smart:true})
      else if(v.getUint8(8)&4){say("缺少抠图文件，请重新安装或完整解压应用");setBusy(false)}
      else{say("");ask(true);setBusy(false)}
   }).catch(e=>say(String(e)))
   return ()=>observer.disconnect()
 },[])
 useEffect(()=>{
   if(!params||!p)return
   if(!params.smart)say("")
   let cancelled=false
   setBusy(true)
   if(params.smart)say("正在抠图…")
   const timer=setTimeout(()=>{
     queue.current=queue.current.then(async()=>{
       if(cancelled)return
       try{
         const previous=cached.current.get(!!params.retry)
         const result=params.smart&&previous
           ?previous:new Uint8ClampedArray(await invoke<ArrayBuffer>("matting_preview",params))
         if(cancelled)return
         let kept=0,solid=0
         for(let i=3;i<result.length;i+=4){if(result[i]>2)kept++;if(result[i]>=128)solid++}
         if(params.smart&&(!solid||solid===p.mask.length))throw Error("未找到主体，可试试取色")
         if(!kept){
            if(params.border&&!params.points.length){automatic.current=false;setParams({...params,border:false});return}
            say("已全部移除，请撤回取色或降低容差")
         }else say(params.smart?"":kept===p.mask.length?"点击图片中的背景取色":"")
         if(params.smart&&!previous){
           // Keep the other orientation for quick back-and-forth on small shots.
           if(result.byteLength<=16777216)cached.current.set(!!params.retry,result)
         }
         p.reset(result);paint()
       }catch(e){if(!cancelled){say(String(e));setParams(undefined);ask(false);paint(true)}}
       finally{if(!cancelled)setBusy(false)}
     })
   },params.smart?0:55)
   return ()=>{cancelled=true;clearTimeout(timer)}
 },[params,p])
 useEffect(()=>{paint(compare)},[compare])
 function step(redo:boolean){p?.step(redo);paint();refresh(x=>x+1)}
 function end(){drag.current=null;p?.commit();setDragging(false);refresh(x=>x+1)}
 useEffect(()=>{
    function key(e:KeyboardEvent){
      if(e.key==="Escape"){if(repair)fix(false);else void win.close()}
      if(e.code==="Space"){space.current=true;e.preventDefault()}
      if(!repair||drag.current)return
      if(e.ctrlKey&&e.key.toLowerCase()==="z"){e.preventDefault();step(e.shiftKey)}
      if(e.key==="["||e.key==="]")setSize(s=>Math.max(2,Math.min(120,s+(e.key==="]"?4:-4))))
    }
    const up=(e:KeyboardEvent)=>{if(e.code==="Space")space.current=false}
    const blur=()=>{space.current=false;view(false);end()}
    window.addEventListener("keydown",key);window.addEventListener("keyup",up);window.addEventListener("blur",blur)
    return ()=>{window.removeEventListener("keydown",key);window.removeEventListener("keyup",up);window.removeEventListener("blur",blur)}
 })
 function point(e:React.PointerEvent):Point{
    const r=canvas.current!.getBoundingClientRect()
    return [(e.clientX-r.left)/zoom,(e.clientY-r.top)/zoom]
 }
 function stroke(e:React.PointerEvent){
    if(!p||!drag.current)return
    const [x,y]=drag.current.point
    if(drag.current.pan){
       manualView.current=true
       const dx=e.clientX-x,dy=e.clientY-y
       move(([a,b])=>[a+dx,b+dy]);drag.current.point=[e.clientX,e.clientY];return
    }
    const [a,b]=point(e),r=size/(2*zoom)
    const count=Math.max(1,Math.ceil(Math.hypot(a-x,b-y)/Math.max(1,r*.45)))
    for(let i=1;i<=count;i++)p.dab(x+(a-x)*i/count,y+(b-y)*i/count,r,restore!==e.altKey)
    drag.current.point=[a,b];paint()
 }
 async function output(action:string){
    if(!p||saving||busy)return
    setSaving(true);say("")
    try{
       let path=""
       if(action==="save"){
         const selected=await save({defaultPath:"抠图.png",filters:[{name:"PNG",extensions:["png"]}]})
         if(!selected)return
         path=btoa(String.fromCharCode(...new TextEncoder().encode(selected)))
       }
       await invoke("matting_output",new Uint8Array(p.output.buffer),{headers:{"x-action":action,"x-crop":crop?"1":"0","x-path":path}})
       say(action==="copy"?"已复制":action==="save"?"已保存":action==="pin"?"已贴到桌面":"已加入画板")
    }catch(e){say(String(e))}finally{setSaving(false)}
 }
 async function install(){
    say("");percent(0)
    let stop:(()=>void)|undefined
    try{
       stop=await listen<number>("matting-progress",e=>percent(e.payload))
       await invoke("install_matting")
       ready(available|2);ask(false);setParams({...defaults,smart:true})
    }catch(e){say(String(e))}
    finally{stop?.();percent(undefined)}
 }
 const locked=busy||saving||progress!==undefined
 const edited=!!p?.undo.length
 const config=params??defaults
 function automaticCut(){
    say("")
    if(!installed){if(available&4)say("缺少抠图文件，请重新安装或完整解压应用");else ask(true);return}
    ask(false);setParams({...defaults,smart:true,retry:config.smart&&!config.retry})
 }
 return <main className="cut">
  <header data-tauri-drag-region><Scissors/><strong data-tauri-drag-region>抠图</strong>

   <span data-tauri-drag-region/>
   <button disabled={locked} onPointerDown={e=>{e.currentTarget.setPointerCapture(e.pointerId);view(true)}} onLostPointerCapture={()=>view(false)}><Eye/>按住对比</button>
   <button title="置顶" aria-pressed={top} onClick={()=>void win.setAlwaysOnTop(!top).then(()=>pin(!top))}><Pin/></button>
   <button title="关闭" onClick={()=>void win.close()}><X/></button>
  </header>
  <div className="stage" ref={area} onWheel={e=>{
    if(!p||drag.current)return
    manualView.current=true
    const r=e.currentTarget.getBoundingClientRect(),k=Math.max(.01,Math.min(16,zoom*Math.exp(-e.deltaY*.0015)))/zoom
    move([pan[0]*k+(1-k)*(e.clientX-r.left-r.width/2),pan[1]*k+(1-k)*(e.clientY-r.top-r.height/2)]);scale(zoom*k)
  }} onPointerDown={e=>{
    if(!p||locked||compare||e.button===2||drag.current)return
    const isPan=space.current||e.button===1
    if(!isPan&&e.target!==canvas.current)return
    if(!isPan&&!repair){
       if(config.smart||download||!params)return
       if(edited){say("重置后可重新取色");return}
       const [x,y]=point(e).map(Math.floor)
       if(x>=0&&y>=0&&x<p.w&&y<p.h&&!config.points.some(([a,b])=>a===x&&b===y))setParams({...config,points:[...config.points,[x,y]]})
       return
    }
    e.currentTarget.setPointerCapture(e.pointerId)
    drag.current={point:isPan?[e.clientX,e.clientY]:point(e),pan:isPan}
    setDragging(isPan);stroke(e)
  }} onPointerMove={e=>{
      if(ring.current){
        const r=e.currentTarget.getBoundingClientRect()
        Object.assign(ring.current.style,{left:(e.clientX-r.left)+"px",top:(e.clientY-r.top)+"px",visibility:"visible"})
      }
      stroke(e)
    }} onPointerLeave={()=>{if(ring.current)ring.current.style.visibility="hidden"}} onLostPointerCapture={end}>
    <canvas ref={canvas} className={bg?"":"checks"} style={{backgroundColor:bg,width:(p?.w??0)*zoom,height:(p?.h??0)*zoom,transform:"translate("+pan[0]+"px,"+pan[1]+"px)",cursor:dragging?"grabbing":"crosshair"}}/>
    {repair&&!dragging&&<div ref={ring} className="brush-ring" style={{width:size,height:size}}/>}
    {msg&&<output role="status">{msg}</output>}
  </div>
  <section className="colors" title="预览底色不影响透明导出">
    {["","#ffffff","#151515"].map((c,i)=><button key={c} title={["透明","浅色","深色"][i]} className={c?"":"checks"} aria-pressed={bg===c} style={{backgroundColor:c}} onClick={()=>background(c)}/>)}
    <input type="color" title="自定义底色" value={bg||"#75b5f9"} onChange={e=>background(e.target.value)}/>
    <span/>{p&&<small>{p.w} × {p.h}</small>}<button title="适应窗口" onClick={fit}><Frame/>{Math.round(zoom*100)}%</button>
  </section>
  {repair?<footer>
    <button aria-pressed={restore} onClick={()=>brush(true)}><Brush/>恢复</button>
    <button aria-pressed={!restore} onClick={()=>brush(false)}><Eraser/>擦除</button>
    <input type="range" min="2" max="120" aria-label="笔刷大小" value={size} onChange={e=>setSize(+e.target.value)}/>{size}
    <button title="撤销" disabled={!edited} onClick={()=>step(false)}><Undo2/></button>
    <button title="重做" disabled={!p?.redo.length} onClick={()=>step(true)}><Redo2/></button>
    <button className="primary" onClick={()=>fix(false)}>完成</button>
  </footer>:<>
   <section className="options">
    {download?<>{progress!==undefined?<><progress value={progress} max={100}/>{progress}%</>:<><small>首次使用需下载，图片在本机处理</small><span/><button className="primary" onClick={()=>void install()}>下载并使用 · 172 MiB</button></>}</>:config.smart||!params?<><button disabled={locked||edited} onClick={automaticCut}><RotateCcw/>{config.smart?(config.retry?"上次结果":"重新抠图"):"重试"}</button><span/></>:<>
    <Pipette/>容差<input type="range" min="0" max="100" disabled={edited||saving} value={config.tolerance} aria-label="容差" onChange={e=>setParams({...config,tolerance:+e.target.value})}/>{config.tolerance}
    <label><input type="checkbox" checked={config.connected} disabled={edited||saving} onChange={e=>setParams({...config,connected:e.target.checked})}/>仅连通区域</label>
    <button title="撤回取色" disabled={(!config.points.length&&!config.border)||edited||locked} onClick={()=>setParams(config.points.length?{...config,points:config.points.slice(0,-1)}:{...config,border:false})}><Undo2/></button>
    </>}

    {!download&&!config.smart&&params&&<button disabled={locked||edited} onClick={automaticCut}>自动抠图</button>}
    {edited&&<button disabled={locked} onClick={()=>setParams({...config})}>重置修补</button>}
    {(config.smart||download||!params)&&<button disabled={locked||edited} onClick={()=>{ask(false);setParams({...defaults,border:automatic.current})}}><Pipette/>取色</button>}
   </section>
   <footer>
    <button disabled={locked||download||!params} onClick={()=>{say("");fix(true)}}><Brush/>修补</button>
    <label><input type="checkbox" checked={crop} onChange={e=>setCrop(e.target.checked)}/>裁边</label>
    <span/>
    <button disabled={locked||download||!params} onClick={()=>void output("board")}><LayoutGrid/>画板</button>
    <button disabled={locked||download||!params} onClick={()=>void output("pin")}><Pin/>贴图</button>
    <button disabled={locked||download||!params} onClick={()=>void output("save")}><Download/>保存</button>
    <button className="primary" disabled={locked||download||!params} onClick={()=>void output("copy")}><Copy/>复制</button>
   </footer>
  </>}
 </main>
}
createRoot(document.getElementById("root")!).render(<App/>)
