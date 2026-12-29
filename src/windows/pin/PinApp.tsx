import React, { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { currentMonitor } from "@tauri-apps/api/window";
import { PhysicalSize, PhysicalPosition } from "@tauri-apps/api/dpi";
import {
  Check,
  Copy,
  Download,
  Eye,
  EyeOff,
  Ghost,
  Layers,
  RotateCcw,
  X,
} from "lucide-react";
import type { PinMetaDto } from "@/lib/types";
import { useCaptureHotkeys } from "@/lib/useCaptureHotkeys";

function margins(dpr:number) {
  const bar=Math.ceil(34*dpr)
  return {top:40+bar,bottom:12+bar}
}
const MIN_WIN_W_PX = 256;

function clamp(v: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, v));
}

function computePinFontSize(
  widthCss: number,
  heightCss: number,
  measuredFontCss: number,
  lineCount: number,
  text: string
): number {
  const len = Math.max(1, text.length);
  const cjkRatio = (text.match(/[\u4E00-\u9FFF\u3040-\u30FF]/g)?.length ?? 0) / len;
  const visualAdjust = cjkRatio > 0.35 ? 0.94 : 1.0;
  const originalSize = clamp(Math.round(measuredFontCss * visualAdjust * 10) / 10, 9, 48);
  const avgCharAspect = 0.56 + cjkRatio * 0.44;
  const effH =
    lineCount > 1
      ? Math.max(heightCss, originalSize * lineCount * 1.2)
      : Math.max(heightCss, originalSize * 1.35);
  const area = Math.max(80, (widthCss + 12) * effH);
  const fitSize = Math.sqrt(area / (len * avgCharAspect * 1.24));
  return clamp(Math.min(originalSize, Math.floor(fitSize + 1)), 9, originalSize);
}

export const PinApp: React.FC = () => {
  useCaptureHotkeys();
  const pixels = useRef<ImageData | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const imgContainerRef = useRef<HTMLDivElement | null>(null);
  const [pin, setPin] = useState<PinMetaDto | null>(null);
  const [zoom, setZoom] = useState<number>(1);
  const [zoomY,setZoomY]=useState(1);
  const sizing=useRef<((event:React.PointerEvent)=>void)|null>(null);
  const [opacity, setOpacity] = useState<number>(1);
  const [showOriginal, setShowOriginal] = useState<boolean>(false);
  const [hovered, setHovered] = useState<boolean>(false);
  const [dock,setDock]=useState({x:24/(window.devicePixelRatio||1),y:2})
  const barRef=useRef<HTMLDivElement>(null)
  useEffect(()=>{
    if(!hovered || !barRef.current)return
    let live=true,seq=0
    const win=getCurrentWebviewWindow()
    const update=async()=>{
      const id=++seq
      const [pos,mon]=await Promise.all([win.outerPosition(),currentMonitor()])
      const el=barRef.current
      if(!live||id!==seq||!mon||!el)return
      const scale=window.devicePixelRatio||1
      const area=mon.workArea
      const visibleTop=Math.max(0,(area.position.y-pos.y)/scale)
      const visibleBottom=Math.min(innerHeight,(area.position.y+area.size.height-pos.y)/scale)
      const left=Math.max(0,(area.position.x-pos.x)/scale)
      const right=Math.min(innerWidth,(area.position.x+area.size.width-pos.x)/scale)
      const lower=innerHeight-margins(scale).bottom/scale+12/scale
      const y=visibleTop===0?2:lower+el.offsetHeight<=visibleBottom?lower:visibleTop
      setDock({x:Math.max(0,Math.min(Math.max(24/scale,left),right-el.offsetWidth)),y})
    }
    const refresh=()=>void update().catch(()=>{})
    refresh()
    const off=Promise.all([win.onMoved(refresh),win.onResized(refresh)])
    return ()=>{live=false;void off.then(fns=>fns.forEach(fn=>fn()))}
  },[hovered])
  const [copiedTip, setCopiedTip] = useState<string | null>(null);
  const [clickThrough, setClickThrough] = useState<boolean>(false);
  const [imgCssSize, setImgCssSize] = useState<{ w: number; h: number }>({ w: 1, h: 1 });

  useEffect(() => {
    const el = imgContainerRef.current;
    if (!el) return;
    const ro = new ResizeObserver((entries) => {
      for (const entry of entries) {
        setImgCssSize({
          w: Math.max(1, entry.contentRect.width),
          h: Math.max(1, entry.contentRect.height),
        });
      }
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, [pin?.id]);

  useEffect(() => {
    let active = true;
    void invoke<PinMetaDto | null>("get_pin_data").then(async (meta) => {
      if (!active || !meta) return;
      if (meta.kind === "color") setPin(meta);

      if (meta.kind !== "color" && meta.width > 0 && meta.height > 0) {
        try {
          const res = await fetch(`http://capture.localhost/pin/${meta.id}`, {
            cache: "no-store",
          });
          if (!res.ok) return;
          const buf = await res.arrayBuffer();
          const rgba = new Uint8ClampedArray(buf);
          if (active && rgba.length === meta.width * meta.height * 4) {
            pixels.current = new ImageData(rgba, meta.width, meta.height)
            setPin(meta)
          }
        } catch (err) {
          console.error("Failed to fetch pin RGBA:", err);
        }
      }
    });
    return () => {
      active = false;
    };
  }, []);

  React.useLayoutEffect(()=>{
    const canvas=canvasRef.current, data=pixels.current
    if(!canvas||!data)return
    canvas.width=data.width
    canvas.height=data.height
    canvas.getContext("2d")?.putImageData(data,0,0)
    pixels.current=null
  },[pin?.id])

  const tipTimerRef = useRef<number | null>(null);
  const flashTip = (msg: string, ms = 1100) => {
    setCopiedTip(msg);
    if (tipTimerRef.current !== null) window.clearTimeout(tipTimerRef.current);
    tipTimerRef.current = window.setTimeout(() => {
      tipTimerRef.current = null;
      setCopiedTip(null);
    }, ms);
  };

  const applyZoom = async (nextZoom: number) => {
    if (!pin || pin.kind === "color") return;
    const clamped = clamp(Number(nextZoom.toFixed(2)), 0.25, 4.0);
    setZoom(clamped);
    setZoomY(clamped);
    const scaledW = Math.round(pin.width * clamped);
    const scaledH = Math.round(pin.height * clamped);
    const scale = window.devicePixelRatio || 1;
    const winW = Math.max(Math.ceil(MIN_WIN_W_PX * scale), scaledW+48);
    const winH = Math.max(40, scaledH) + margins(scale).top + margins(scale).bottom;
    try {
      await getCurrentWebviewWindow().setSize(new PhysicalSize(winW, winH));
    } catch {
      // ignore
    }
  };

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        void invoke("close_pin_window");
      } else if (e.code === "Space" && pin?.kind === "translate") {
        e.preventDefault();
        setShowOriginal((prev) => !prev);
      } else if ((e.ctrlKey || e.metaKey) && (e.key === "c" || e.key === "C")) {
        e.preventDefault();
        if (pin?.kind === "translate" && !showOriginal) {
          const text = pin.blocks
            .map((b) => (pin.translations[b.id] ?? "").trim())
            .filter(Boolean)
            .join("\n\n");
          if (text) {
            void invoke("copy_text", { text });
            flashTip("译文已复制");
          }
        } else if (pin?.kind === "color" && pin.colorInfo) {
          void invoke("copy_text", { text: pin.colorInfo.hex });
          flashTip("HEX 已复制");
        } else {
          void invoke("copy_pin_image");
          flashTip("图片已复制");
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [pin, showOriginal]);

  const onWheel = (e: React.WheelEvent) => {
    e.preventDefault();
    if (e.ctrlKey) {
      const delta = e.deltaY < 0 ? 0.08 : -0.08;
      setOpacity((prev) => clamp(Number((prev + delta).toFixed(2)), 0.2, 1));
    } else if (pin && pin.kind !== "color") {
      const factor = e.deltaY < 0 ? 1.1 : 0.91;
      void applyZoom(zoom * factor);
    }
  };

  const onDragStart = (e: React.MouseEvent) => {
    if (e.button === 1) {
      e.preventDefault();
      void invoke("close_pin_window");
      return;
    }
    if (e.button !== 0) return;
    void getCurrentWebviewWindow().startDragging();
  };

  const toggleClickThrough = async () => {
    const next = !clickThrough;
    setClickThrough(next);
    if (next) {
      setHovered(false);
      flashTip("已开启穿透 · 右下角托盘菜单点「恢复交互」可关闭", 2600);
    }
    await invoke("set_pin_click_through", { ignore: next });
  };

  const handleSendToBoard = async () => {
    try {
      await invoke("send_pin_to_board");
      flashTip("已加入画板", 1400);
    } catch (err) {
      flashTip(String(err), 1800);
    }
  };

  const handleSavePin = async () => {
    try {
      await invoke("save_pin_image", { customPath: null });
      flashTip("已保存到默认目录", 1400);
    } catch (err) {
      flashTip(String(err), 1800);
    }
  };

  if (!pin) {
    return <div className="h-screen w-screen bg-transparent" />;
  }

  // Color Swatch Pin Card
  if (pin.kind === "color" && pin.colorInfo) {
    const info = pin.colorInfo;
    return (
      <div
        className="relative flex h-screen w-screen flex-col justify-between overflow-hidden rounded-2xl border border-white/30 p-3 shadow-2xl"
        style={{
          backgroundColor: info.hex,
          color: info.textColor,
          opacity,
        } as React.CSSProperties}
        onMouseDown={onDragStart}
        onWheel={onWheel}
        onMouseEnter={() => setHovered(true)}
        onMouseLeave={() => setHovered(false)}
      >
        <div className="flex items-center justify-between">
          <span className="font-mono text-base font-bold tracking-tight">{info.hex}</span>
          <div className="flex items-center gap-1">
            <button
              type="button"
              onMouseDown={(e) => e.stopPropagation()}
              onClick={() => void handleSendToBoard()}
              className="rounded-full bg-black/15 p-1 transition hover:bg-black/30"
              title="收进画板"
            >
              <Layers className="h-3.5 w-3.5" />
            </button>
            <button
              type="button"
              onMouseDown={(e) => e.stopPropagation()}
              onClick={() => void invoke("close_pin_window")}
              className="rounded-full bg-black/15 p-1 transition hover:bg-black/30"
              title="关闭色卡 (Esc / 中键)"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
        </div>

        <div className="space-y-1 font-mono text-[11px] opacity-90">
          {(
            [
              ["RGB", info.rgb],
              ["HSL", info.hsl],
              ["OKLCH", info.oklch],
            ] as const
          ).map(([label, val]) => (
            <button
              key={label}
              type="button"
              onMouseDown={(e) => e.stopPropagation()}
              onClick={() => {
                void invoke("copy_text", { text: val });
                flashTip(`${label} 已复制`);
              }}
              className="flex w-full items-center justify-between rounded bg-black/10 px-2 py-0.5 text-left transition hover:bg-black/20"
            >
              <span className="truncate">{val}</span>
              <Copy className="h-2.5 w-2.5 shrink-0 opacity-75" />
            </button>
          ))}
        </div>

        <div className="flex items-center justify-between text-[10px] font-medium opacity-85">
          <span>白底 {info.contrastWhite}</span>
          <span>黑底 {info.contrastBlack}</span>
          <span>{copiedTip ?? (hovered ? "Ctrl+滚轮调透明" : "点击值复制")}</span>
        </div>
      </div>
    );
  }

  // Image / Dual-layer Translation Pin with EXTERNAL transparent top toolbar dock (NEVER overlaps image!)
  const dpr = window.devicePixelRatio || 1;
  const dockCssH = margins(dpr).top / dpr;
  const naturalCssW = Math.round(pin.width * zoom) / dpr;
  const naturalCssH = Math.round(pin.height * zoomY) / dpr;
  const startResize=(e:React.PointerEvent<HTMLDivElement>,edge:string)=>{
    if(e.button!==0)return
    e.preventDefault()
    e.stopPropagation()
    e.currentTarget.setPointerCapture(e.pointerId)
    const win=getCurrentWebviewWindow()
    const origin=win.outerPosition()
    const startX=e.screenX,startY=e.screenY
    const w=Math.round(imgCssSize.w*dpr), h=Math.round(imgCssSize.h*dpr)
    let pending=false,targetW=w,targetH=h
    // Coalesce pointer updates while an earlier native resize is in flight.
    const flush=async()=>{
      if(pending)return
      pending=true
      try{
        const pos=await origin
        let nw,nh
        do {
          nw=targetW; nh=targetH
          const size=new PhysicalSize(Math.max(Math.ceil(MIN_WIN_W_PX*dpr),nw+48),
            Math.max(40,nh)+margins(dpr).top+margins(dpr).bottom)
          await win.setSize(size)
          if(edge.includes('w')||edge.includes('n')){
            await win.setPosition(new PhysicalPosition(pos.x+(edge.includes('w')?w-nw:0),
              pos.y+(edge.includes('n')?h-nh:0)))
          }
          setZoom(nw/pin.width)
          setZoomY(nh/pin.height)
        }while(nw!==targetW||nh!==targetH)
      }finally{pending=false}
    }
    sizing.current=ev=>{
      const dx=(ev.screenX-startX)*dpr*(edge.includes('w')?-1:edge.includes('e')?1:0)
      const dy=(ev.screenY-startY)*dpr*(edge.includes('n')?-1:edge.includes('s')?1:0)
      let sx=(w+dx)/pin.width,sy=(h+dy)/pin.height
      if(!ev.altKey){
        const useWidth=edge==='e'||edge==='w'||(edge.length===2&&Math.abs(dx/pin.width)>=Math.abs(dy/pin.height))
        sx=sy=clamp(useWidth?sx:sy,1/Math.max(pin.width,pin.height),32767/Math.max(pin.width,pin.height))
      }
      targetW=clamp(Math.round(sx*pin.width),1,32767)
      targetH=clamp(Math.round(sy*pin.height),1,32767)
      void flush().catch(()=>flashTip("调整大小失败"))
    }
  }
  const scaleX = imgCssSize.w / Math.max(1, pin.width);
  const scaleY = imgCssSize.h / Math.max(1, pin.height);

  return (
    <div
      className="flex h-screen w-screen flex-col items-start bg-transparent"
      onMouseEnter={() => setHovered(true)}
      onMouseLeave={() => setHovered(false)}
      onWheel={onWheel}
    >
      {/* External Transparent Top Dock: floating toolbar lives OUTSIDE above the image! */}
      <div
        className="relative z-10 w-full shrink-0 bg-transparent pointer-events-none"
        style={{ height: dockCssH }}
        onMouseDown={onDragStart}
      >
        <div
          ref={barRef} style={{left:dock.x,top:dock.y}}
          className={`ys-pin-dock absolute flex items-center gap-1 whitespace-nowrap rounded-full border border-white/25 bg-neutral-900/90 px-2.5 py-1 text-[11px] text-slate-100 shadow-lg backdrop-blur-md transition-opacity duration-150 ${
            hovered ? "pointer-events-auto opacity-100" : "pointer-events-none opacity-0"
          }`}
          onMouseDown={(e) => e.stopPropagation()}
        >
          <span className="px-1 font-mono text-[10px] text-sky-300">
            {Math.round(zoom * 100)}%
          </span>

          {pin.kind === "translate" && (
            <button
              type="button"
              onClick={() => setShowOriginal((p) => !p)}
              className="flex shrink-0 items-center gap-1 rounded-full px-2 py-0.5 text-slate-100 hover:bg-white/15"
              title="切换原图 / 译文 (双击图片或空格)"
            >
              {showOriginal ? <Eye className="h-3 w-3" /> : <EyeOff className="h-3 w-3" />}
              <span>{showOriginal ? "译文" : "原图"}</span>
            </button>
          )}

          <button
            type="button"
            onClick={() => {
              if (pin.kind === "translate" && !showOriginal) {
                const full = pin.blocks
                  .map((b) => (pin.translations[b.id] ?? "").trim())
                  .filter(Boolean)
                  .join("\n\n");
                void invoke("copy_text", { text: full });
                flashTip("译文已复制");
              } else {
                void invoke("copy_pin_image");
                flashTip("图片已复制");
              }
            }}
            className="shrink-0 rounded-full p-1 hover:bg-white/15"
            title="复制内容 (Ctrl+C)"
          >
            <Copy className="h-3 w-3" />
          </button>

          <button
            type="button"
            onClick={() => void handleSendToBoard()}
            className="shrink-0 rounded-full p-1 text-sky-300 hover:bg-white/15"
            title="收进画板"
          >
            <Layers className="h-3 w-3" />
          </button>

          <button
            type="button"
            onClick={() => void handleSavePin()}
            className="shrink-0 rounded-full p-1 hover:bg-white/15"
            title="保存到默认目录"
          >
            <Download className="h-3 w-3" />
          </button>

          <button
            type="button"
            onClick={() => {
              setOpacity(1);
              void applyZoom(1);
            }}
            className="shrink-0 rounded-full p-1 hover:bg-white/15"
            title="重置 100% 大小与透明度"
          >
            <RotateCcw className="h-3 w-3" />
          </button>

          <button
            type="button"
            onClick={() => void toggleClickThrough()}
            className="shrink-0 rounded-full p-1 text-amber-300 hover:bg-white/15"
            title="开启鼠标穿透（可从托盘菜单恢复）"
          >
            <Ghost className="h-3 w-3" />
          </button>

          <button
            type="button"
            onClick={() => void invoke("close_pin_window")}
            className="shrink-0 rounded-full p-1 text-rose-300 hover:bg-rose-500/20"
            title="关闭贴图 (Esc / 中键)"
          >
            <X className="h-3 w-3" />
          </button>
        </div>
      </div>

      {/* Pinned Image Surface — 100% unobstructed! */}
      <div
        ref={imgContainerRef}
        className={"relative shrink-0 ys-pin-image"+(pin.tack||pin.id.startsWith("pin-sticker-")?" ys-framed":"")+(pin.quickPin?" ys-pin-quick":"")}
        style={{
          marginLeft:24/dpr,
          borderRadius:(pin.cornerRadius??0)*Math.min(zoom,zoomY)/dpr,
          "--paper-scale":1/dpr,
          width: Math.min(window.innerWidth-48/dpr, Math.max(1, naturalCssW)),
          height: Math.min(window.innerHeight - dockCssH-margins(dpr).bottom/dpr, Math.max(1, naturalCssH)),
          opacity,
        } as React.CSSProperties}
        onMouseDown={onDragStart}
        onDoubleClick={() => {
          if (pin.kind === "translate") setShowOriginal((p) => !p);
        }}
      >
        {pin.tack && <GlassFrame frost={pin.frost} color={pin.tack} width={imgCssSize.w*dpr} height={imgCssSize.h*dpr} radius={(pin.cornerRadius??0)*Math.min(zoom,zoomY)} />}
        <div className="ys-pin-rim" style={{top:pin.tack?"calc(-24 * var(--u))":"-4px"}}>
          {["n","s","e","w","ne","nw","se","sw"].map(edge=>
            <div key={edge} data-edge={edge} style={{cursor:edge+"-resize"}}
              onPointerDown={ev=>startResize(ev,edge)}
              onPointerMove={ev=>{if(ev.currentTarget.hasPointerCapture(ev.pointerId))sizing.current?.(ev)}}
              onLostPointerCapture={()=>{sizing.current=null}}
              onMouseDown={ev=>ev.stopPropagation()}/>)}
        </div>
        <canvas ref={canvasRef} className="block h-full w-full" />

        {pin.kind === "translate" && pin.blocks.length > 0 && (
          <div
            className={`pointer-events-none absolute inset-0 transition-opacity duration-150 ${
              showOriginal ? "opacity-0" : "opacity-100"
            }`}
          >
            {pin.blocks.map((block) => {
              const bx = block.x * scaleX;
              const by = block.y * scaleY;
              const bw = Math.max(16, block.width * scaleX);
              const bh = Math.max(12, block.height * scaleY);
              const measuredFontCss = Math.max(
                9,
                (block.fontSizePx ?? block.avgLineHeightPx * 0.66) * scaleY
              );
              const text = (pin.translations[block.id] ?? "").trim() || block.rawText;
              const fontSize = computePinFontSize(bw, bh, measuredFontCss, block.lineCount, text);
              const lineH =
                block.lineCount > 1
                  ? clamp(
                      (bh - fontSize) / Math.max(1, block.lineCount - 1),
                      fontSize * 1.18,
                      fontSize * 1.72
                    )
                  : fontSize * 1.18;

              const padX = 2;
              const padY = 2;
              const complexDark =
                block.bgColor.startsWith("#") &&
                parseInt(block.bgColor.slice(1, 3), 16) < 128;
              return (
                <div
                  key={block.id}
                  className={`absolute flex overflow-hidden rounded-[3px] ${
                    block.lineCount > 1 ? "items-start" : "items-center"
                  }`}
                  style={{
                    left: bx - padX,
                    top: by - padY,
                    width: bw + padX * 2 + 4,
                    minHeight: bh + padY * 2,
                    paddingLeft: padX,
                    paddingRight: padX,
                    paddingTop: padY - 1,
                    paddingBottom: padY - 1,
                    backgroundColor: block.isComplexBg
                      ? complexDark
                        ? "rgba(15, 23, 42, 0.94)"
                        : "rgba(248, 250, 252, 0.96)"
                      : block.bgColor,
                    backdropFilter: block.isComplexBg ? "blur(10px)" : undefined,
                    boxShadow: block.isComplexBg ? undefined : `0 0 2px 1px ${block.bgColor}`,
                    color: block.textColor,
                    fontSize,
                    fontWeight: block.fontWeight ?? 400,
                    lineHeight: `${lineH}px`,
                  }}
                >
                  <span className="w-full break-words">{text}</span>
                </div>
              );
            })}
          </div>
        )}

        {copiedTip && (
          <div className="pointer-events-none absolute bottom-1.5 left-1/2 -translate-x-1/2 whitespace-nowrap rounded-full bg-sky-500/95 px-2.5 py-0.5 text-[11px] font-medium text-white shadow">
            <span className="inline-flex items-center gap-1">
              <Check className="h-3 w-3" />
              {copiedTip}
            </span>
          </div>
        )}
      </div>
    </div>
  );
};

// Mask the view through the frame, including the transparent corners.
function glassTexture(field?:number[]){
  if(field?.length!==48*32*4)return
  const c=document.createElement("canvas")
  c.width=144;c.height=96
  const ctx=c.getContext("2d")
  if(!ctx)return
  const image=ctx.createImageData(c.width,c.height)
  for(let y=0;y<c.height;y++)for(let x=0;x<c.width;x++){
    const u=x/(c.width-1),v=y/(c.height-1)
    // At the bevel the reflected colour folds back toward the image centre.
    const bend=(t:number)=>t+.16*((1-t)**12-t**12)
    const sx=bend(u)*47,sy=bend(v)*31
    const i=Math.floor(sx),j=Math.floor(sy),dx=sx-i,dy=sy-j
    for(let k=0;k<3;k++){
      const row=(n:number)=>field[4*(n*48+i)+k]*(1-dx)+field[4*(n*48+i+1)+k]*dx
      image.data[4*(y*c.width+x)+k]=row(j)*(1-dy)+row(j+1)*dy
    }
    image.data[4*(y*c.width+x)+3]=255
  }
  ctx.putImageData(image,0,0)
  return c.toDataURL()
}
function GlassFrame({width:w,height:h,radius,color,frost}:{width:number;height:number;radius:number;color:string;frost?:number[]}){
  const texture=React.useMemo(()=>glassTexture(frost),[frost])
  const r=Math.min(w/2,h/2,radius)
  const outer=r+5.5
  return <>
    <svg className="ys-mat" aria-hidden viewBox={[-6,-24,w+12,h+30].join(' ')} preserveAspectRatio="none">
      <defs>
        <linearGradient id="glass-tint" x2="0" y2="1">
          <stop stopColor="var(--mat-top)" />
          <stop offset={24/(h+30)} stopColor="var(--mat-base)" />
          <stop offset="1" stopColor="var(--mat-base)" />
        </linearGradient>
        <clipPath id="outer-frame"><rect x="-5.5" y="-23.5" width={w+11} height={h+29} rx={outer}/></clipPath>
        <mask id="glass-outside" maskUnits="userSpaceOnUse" x="-6" y="-24" width={w+12} height={h+30}>
          <rect x="-6" y="-24" width={w+12} height={h+30} fill="white"/>
          <rect width={w} height={h} rx={r} fill="black"/>
        </mask>
      </defs>
      <g mask="url(#glass-outside)" clipPath="url(#outer-frame)" opacity=".985">
        <rect x="-5.5" y="-23.5" width={w+11} height={h+29} rx={outer} fill="url(#glass-tint)" stroke="white" strokeOpacity=".54"/>
        {texture&&<image href={texture} x="-6" y="-24" width={w+12} height={h+30} preserveAspectRatio="none" opacity=".29"/>}
        <rect x="-5" y="-23" width={w+10} height={h+28} rx={outer-.5} fill="none" stroke="white" strokeOpacity=".54"/>
        <rect x="-.5" y="-.5" width={w+1} height={h+1} rx={r+.5} fill="none" stroke="white" strokeOpacity=".23"/>
      </g>
    </svg>
    <svg aria-hidden className="ys-tack" viewBox="-26 -56 52 56" style={{color}}>
      <defs>
        <linearGradient id="pin-shape">
          <stop stopColor="#fff" stopOpacity=".32"/>
          <stop offset=".24" stopColor="#fff" stopOpacity=".58"/>
          <stop offset=".45" stopColor="#fff" stopOpacity="0"/>
          <stop offset="1" stopColor="#000" stopOpacity=".38"/>
        </linearGradient>
        <radialGradient id="pin-cap" cx=".30" cy=".22" r=".82">
          <stop stopColor="white" stopOpacity=".85"/>
          <stop offset=".48" stopColor="white" stopOpacity=".1"/>
          <stop offset="1" stopOpacity=".2"/>
        </radialGradient>
      </defs>
      <ellipse cx="-7" cy="-9" rx="9" ry="2.8" fill="#0005" style={{filter:'blur(2px)'}}/>
      <g transform="translate(-4 -5) rotate(25)" fill="currentColor">
        <path d="M0 0 L-1.5 -11 H1.5Z" fill="#646669"/>
        <ellipse cy="-9" rx="10" ry="5"/>
        <ellipse cy="-9" rx="10" ry="5" fill="#0006"/>
        <ellipse cy="-10.6" rx="10" ry="5"/>
        <ellipse cy="-10.6" rx="10" ry="5" fill="url(#pin-cap)"/>
        <path id="pin-neck" d="M-7 -10 Q-3 -17 -5 -23 H5 Q3 -17 7 -10 Q0 -5 -7 -10"/>
        <use href="#pin-neck" fill="url(#pin-shape)"/>
        <ellipse cy="-22" rx="8" ry="5.6"/>
        <ellipse cy="-22" rx="8" ry="5.6" fill="#0006"/>
        <ellipse cy="-24" rx="8" ry="5.6"/>
        <ellipse cy="-24" rx="8" ry="5.6" fill="url(#pin-cap)"/>
      </g>
    </svg>
  </>
}
