import { useRef, useState, type PointerEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Crop, RotateCcw, Check } from "lucide-react";
import { getBoardMediaUrl } from "./BoardItemCard";

type Rect = { x: number; y: number; w: number; h: number };
const clamp = (v: number, max: number) => Math.min(max, Math.max(0, v));

export default function BoardCrop({id, session, close, done, full, saving, setSaving}: {
  id: string; session: string; close: () => void; full: boolean;
  done: (key: string, replace: boolean) => Promise<void>;
  saving: boolean; setSaving: (v:boolean) => void;
}) {
  const image = useRef<HTMLImageElement>(null);
  const drag = useRef<{edge:string; start:Rect; x:number; y:number; pointer:number} | undefined>(undefined);
  const [size, setSize] = useState({w:0,h:0});
  const original = {x:0,y:0,...size};
  const [box, setBox] = useState<Rect>(original);
  const [error, setError] = useState("");
  const changed = box.w !== size.w || box.h !== size.h;
  function point(e:PointerEvent) {
    const rect = image.current!.getBoundingClientRect();
    return {x: Math.round((e.clientX-rect.left)*size.w/rect.width),
      y: Math.round((e.clientY-rect.top)*size.h/rect.height)};
  }
  function move(e:PointerEvent) {
    const d = drag.current;
    if (!d || e.pointerId !== d.pointer) return;
    const {start:b,edge} = d;
    const pos = point(e), dx = pos.x-d.x, dy = pos.y-d.y;
    if (edge === "move") {
      setBox({...b,x:clamp(b.x+dx,size.w-b.w),y:clamp(b.y+dy,size.h-b.h)});
      return;
    }
    if (edge === "draw") {
      const x = clamp(pos.x,size.w), y = clamp(pos.y,size.h);
      if (x !== d.x && y !== d.y)
        setBox({x:Math.min(x,d.x), y:Math.min(y,d.y), w:Math.abs(x-d.x), h:Math.abs(y-d.y)});
      return;
    }
    const right = b.x+b.w, bottom = b.y+b.h;
    const x = edge.includes("w") ? clamp(b.x+dx,right-1) : b.x;
    const y = edge.includes("n") ? clamp(b.y+dy,bottom-1) : b.y;
    const w = edge.includes("e") ? Math.max(1,Math.min(size.w-x,b.w+dx)) : right-x;
    const h = edge.includes("s") ? Math.max(1,Math.min(size.h-y,b.h+dy)) : bottom-y;
    setBox({x,y,w,h});
  }
  async function save(replace:boolean) {
    if (!changed || saving) return;
    setSaving(true);
    try {
      const key = await invoke<string>("crop_board_image", {
        session, bounds:[box.x,box.y,box.w,box.h], replace,
      });
      await done(key,replace);
      close();
    } catch (e) { setError(String(e)); setSaving(false); }
  }
  return <div className="cut boardCrop">
    <div className="editTitle"><Crop size={17}/><strong>裁剪</strong>
      <span>{box.w ? box.w+" × "+box.h+" px" : ""}</span>
      <button disabled={!changed || saving} onClick={()=>setBox(original)}><RotateCcw size={14}/>重置</button>
    </div>
    <div className="cropStage">
      <div className="cropPhoto" onPointerDown={e=>{
        if (e.button || saving || !size.w || drag.current) return;
        const edge = (e.target as HTMLElement).dataset.edge || "draw";
        const pos = point(e);
        drag.current={edge:edge==="move" && !changed ? "draw" : edge,start:box,
          x:clamp(pos.x,size.w),y:clamp(pos.y,size.h),pointer:e.pointerId};
        e.currentTarget.setPointerCapture(e.pointerId);
      }} onPointerMove={move} onPointerUp={e=>{
        if(drag.current?.pointer===e.pointerId){move(e);drag.current=undefined;}
      }} onLostPointerCapture={e=>{
        if(drag.current?.pointer===e.pointerId){setBox(drag.current.start);drag.current=undefined;}
      }}>
        <img ref={image} draggable={false} alt="" src={getBoardMediaUrl(id,"full")}
          onError={()=>setError("无法读取原图")}
          onLoad={({currentTarget:img})=>{
            const dims={w:img.naturalWidth,h:img.naturalHeight};
            setSize(dims);setBox({x:0,y:0,...dims});
          }}/>
        {!!size.w && <div className="cropBounds" data-edge="move" style={{
          left:box.x/size.w*100+"%",top:box.y/size.h*100+"%",
          width:box.w/size.w*100+"%",height:box.h/size.h*100+"%",cursor:changed?"move":"crosshair"}}>
          {["nw","n","ne","w","e","sw","s","se"].map(edge=>
            <i key={edge} data-edge={edge} style={{cursor:edge+"-resize",
              top:edge.includes("n")?"0%":edge.includes("s")?"100%":"50%",
              left:edge.includes("w")?"0%":edge.includes("e")?"100%":"50%"}}/>)}
        </div>}
      </div>
    </div>
    <footer className="editActions">
      <small role="status">{error || (saving?"正在保存…":changed?"拖动选区可移动":"拖动框选裁剪范围")}</small>
      <button disabled={saving} onClick={close}>取消</button>
      <button disabled={!changed || saving || full} title={full?"画板已满":undefined} onClick={()=>void save(false)}>添加为新图</button>
      <button className="primary" disabled={!changed || saving} onClick={()=>void save(true)}><Check size={14}/>应用裁剪</button>
    </footer>
  </div>;
}
