import { captureTiming } from "@/lib/captureTiming";
import {ColorPickerPopover,MosaicIcon,TaperedArrowIcon,LoupeCalloutIcon} from "@/components/capture/ColorPickerPopover";
import { localCard } from "./localCard";
import { fetchFrame } from "./fetchFrame";

import { formatKeyEventToShortcut } from "@/lib/shortcut";
import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Channel, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { save as saveDialog } from "@tauri-apps/plugin-dialog";
import {

  Check,
  Circle,
  Copy,
  CornerUpLeft,
  Download,
  Eraser,
  Eye,
  EyeOff,
  Film,
  Image as ImageIcon,

  Languages,
  Layers,
  Loader2,
  Map as MapIcon,
  Move,
  PackagePlus,
  Pencil,
  Pin,
  Redo2,
  ScanText,
  Scissors as CutoutIcon,
  Scissors,
  ScrollText,
  ShieldCheck,
  Smile,
  Sparkles,
  Square,
  Stamp,
  PaintBucket,
  Type,
  Undo2,
  X,
  ChevronDown,
} from "lucide-react";
import { translatedImage } from "@/lib/translatedImage";
import {
  buildColorPinInfo,
  formatColor,
  nextColorFormat,
  nextSampleSize,
  readSampledRgb,
  readableTextColor,
  rgbToHex,
} from "@/lib/color";
import type {
  CaptureMode,
  CaptureReadyPayload,
  CaptureRegionsUpdatedPayload,
  ColorFormat,
  ColorSampleSize,
  DetectedWindow,
  GlassTier,
  LogicalRect,
  MonitorRegion,
  ParagraphBlock,
  TranslateEvent,

} from "@/lib/types";
import { LiquidGlassSurface } from "@/components/glass/LiquidGlassSurface";
import { useAdaptiveGlassTier } from "@/lib/fpsMonitor";
import { PixelMagnifier, type PixelMagnifierHandle } from "@/components/capture/PixelMagnifier";
import {
  AnnotationLayer,
  clearInpaintPatchCache,
  compositeExportBinaryAsync,
  compositeExportWithBackdrop,
  compositeExportWithBackdropAsync,
  computeExportLogicalRect,
  detectOutsideLuminance,
  hasOutsideAnnotations,
  preloadInpaintPatch,
  type AnnotationShape,
  type AnnotationTool,
  type BackdropMode,
  type BinaryCompositeExport,
  type LoupeShapeKind,
} from "@/components/capture/AnnotationLayer";
import {
  loadWatermarkConfig,
  saveWatermarkConfig,

  type WatermarkConfig,
  type WatermarkMode,
} from "@/lib/watermark";

type HandleDir = "n" | "s" | "e" | "w" | "nw" | "ne" | "sw" | "se" | "move";

interface DragState {
  kind: "create" | HandleDir;
  startX: number;
  startY: number;
  origRect: LogicalRect;
  snapCandidate: DetectedWindow | null;
  movedEnough: boolean;
}

interface FloatingToast {
  text: string;
  hex: string;
  textColor: string;
}

const MIN_SELECTION_PX = 4;
const ANNOTATION_COLORS = [
  "#EF4444",
  "#F59E0B",
  "#22C55E",
  "#38BDF8",
  "#A855F7",
  "#0F172A",
  "#FFFFFF",
];

const EMOJI_STICKERS = [
  "✅",
  "❌",
  "⚠️",
  "💡",
  "🔥",
  "👀",
  "👍",
  "👇",
  "👉",
  "🎯",
  "📌",
  "😂",
  "🤔",
  "⭐",
];

const StepBadgeIcon: React.FC<{ className?: string; strokeWidth?: number }> = ({
  className = "h-[19px] w-[19px]",
  strokeWidth = 1.9,
}) => (
  <svg
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    strokeWidth={strokeWidth}
    strokeLinecap="round"
    strokeLinejoin="round"
    className={className}
  >
    <circle cx="12" cy="12" r="10" />
    <path d="M9.5 9.5 12.1 7v10" />
    <path d="M9.5 17h5" />
  </svg>
);

function clamp(v: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, v));
}

function encodeUtf8Base64(text: string): string {
  const bytes = new TextEncoder().encode(text);
  let bin = "";
  for (let i = 0; i < bytes.length; i++) {
    bin += String.fromCharCode(bytes[i]);
  }
  return btoa(bin);
}

function snapRegionSig(list: DetectedWindow[]): string {
  if (list.length === 0) return "";
  let out = "";
  for (let i = 0; i < list.length; i++) {
    const w = list[i];
    if (i > 0) out += "|";
    out += `${w.x},${w.y},${w.width},${w.height},${w.kind ?? ""},${w.source ?? ""}`;
  }
  return out;
}

interface SmartSnapHighlightLayerProps {
  hoveredWindow: DetectedWindow;
  snappedLogical: LogicalRect;
  stackDepth: number;
  activeSnapIdx: number;
  isFullMonitorLike: boolean;
}

const SmartSnapHighlightLayer = React.memo<SmartSnapHighlightLayerProps>(
  function SmartSnapHighlightLayer({
    hoveredWindow,
    snappedLogical,
    stackDepth,
    activeSnapIdx,
    isFullMonitorLike,
  }) {
    const kindMeta =
      hoveredWindow.kind === "viewport"
        ? {
            border: "border-emerald-400 shadow-[0_0_26px_rgba(52,211,153,0.48)]",
            tagBg: "bg-emerald-500/88 text-slate-950",
            tagLabel: "网页内容区",
            dimText: "text-emerald-300",
          }
        : hoveredWindow.kind === "card"
          ? {
              border: "border-cyan-400 shadow-[0_0_24px_rgba(34,211,238,0.45)]",
              tagBg: "bg-cyan-400/90 text-slate-950",
              tagLabel: "视觉卡片",
              dimText: "text-cyan-300",
            }
          : hoveredWindow.kind === "panel"
            ? {
                border: "border-sky-400 shadow-[0_0_24px_rgba(56,189,248,0.45)]",
                tagBg: "bg-sky-400/90 text-slate-950",
                tagLabel: "界面分栏",
                dimText: "text-sky-300",
              }
            : hoveredWindow.kind === "monitor"
              ? {
                  border: "border-indigo-400 shadow-[0_0_24px_rgba(129,140,248,0.42)]",
                  tagBg: "bg-indigo-400/90 text-slate-950",
                  tagLabel: "全屏区域",
                  dimText: "text-indigo-300",
                }
              : {
                  border: "border-sky-400 shadow-[0_0_24px_rgba(56,189,248,0.45)]",
                  tagBg: "bg-sky-500/85 text-white",
                  tagLabel: hoveredWindow.kind === "taskbar" ? "任务栏" : "应用窗口",
                  dimText: "text-sky-300",
                };
    const showTitle =
      hoveredWindow.title &&
      hoveredWindow.title !== kindMeta.tagLabel &&
      hoveredWindow.title !== "视觉卡片";

    return (
      <>
        <div
          className="pointer-events-none fixed inset-x-0 top-0 bg-slate-950/40"
          style={{ height: snappedLogical.y }}
        />
        <div
          className="pointer-events-none fixed inset-x-0 bottom-0 bg-slate-950/40"
          style={{ top: snappedLogical.y + snappedLogical.height }}
        />
        <div
          className="pointer-events-none fixed left-0 bg-slate-950/40"
          style={{
            top: snappedLogical.y,
            height: snappedLogical.height,
            width: snappedLogical.x,
          }}
        />
        <div
          className="pointer-events-none fixed right-0 bg-slate-950/40"
          style={{
            top: snappedLogical.y,
            height: snappedLogical.height,
            left: snappedLogical.x + snappedLogical.width,
          }}
        />
        <div
          className={`pointer-events-none fixed z-20 border-2 transition-all duration-75 ${kindMeta.border}`}
          style={{
            backgroundColor: isFullMonitorLike ? "rgba(2,6,23,.22)" : undefined,
            left: snappedLogical.x,
            top: snappedLogical.y,
            width: snappedLogical.width,
            height: snappedLogical.height,
          }}
        >
          <div className="ys-capture-badge absolute left-2 top-2 flex max-w-[92%] items-center gap-2 whitespace-nowrap rounded-lg border border-white/25 bg-slate-950/86 px-2.5 py-1 text-[11px] text-slate-100 shadow-lg backdrop-blur-md">
            <span
              className={`shrink-0 rounded px-1.5 py-0.5 text-[10px] font-bold ${kindMeta.tagBg}`}
            >
              {kindMeta.tagLabel}
            </span>
            {showTitle && <span className="truncate font-medium">{hoveredWindow.title}</span>}
            <span className={`shrink-0 font-mono ${kindMeta.dimText}`}>
              {hoveredWindow.width}×{hoveredWindow.height}
            </span>
            {stackDepth > 1 && (
              <span className="shrink-0 rounded bg-white/10 px-1.5 py-0.5 font-mono text-[10px] text-amber-200">
                层级 {activeSnapIdx + 1}/{stackDepth} · 滚轮/Tab 切换
              </span>
            )}
            <span className="shrink-0 text-slate-400">单击锁定 · 拖拽框选</span>
          </div>
        </div>
      </>
    );
  }
);

/**
 * Matches the screenshot's ORIGINAL font size directly from pixel-measured glyph ink metrics (`fontSizePx`).
 * Preserves authentic hierarchy (small grey timestamps vs regular body vs bold headings) and only
 * shrinks gently if translated text would overflow its paragraph slot.
 */
function findMonitorRectForPoint(
  monitors: MonitorRegion[],
  frameW: number,
  frameH: number,
  viewportW: number,
  viewportH: number,
  cssX: number,
  cssY: number
): LogicalRect {
  if (!monitors.length || frameW <= 0 || frameH <= 0) {
    return { x: 0, y: 0, width: viewportW, height: viewportH };
  }
  const sx = viewportW / frameW;
  const sy = viewportH / frameH;
  for (const m of monitors) {
    const lx = m.x * sx;
    const ly = m.y * sy;
    const lw = m.width * sx;
    const lh = m.height * sy;
    if (cssX >= lx && cssX <= lx + lw && cssY >= ly && cssY <= ly + lh) {
      return { x: lx, y: ly, width: lw, height: lh };
    }
  }
  const primary = monitors.find((m) => m.isPrimary) ?? monitors[0];
  return {
    x: primary.x * sx,
    y: primary.y * sy,
    width: primary.width * sx,
    height: primary.height * sy,
  };
}

interface LayerSnapshot {
  cornerPx: number;
  session: CaptureReadyPayload;
  rgba: Uint8ClampedArray<ArrayBuffer>;
  mode: CaptureMode;
  selection: LogicalRect | null;
  shapes: AnnotationShape[];
  redoStack: AnnotationShape[];
  backdropMode: BackdropMode;
  backdropOpacity: number;

}

interface StagedClipItem {
  id: string;
  depth: number;
  dataUrl: string;
  sizeText: string;
}

export const OverlayApp: React.FC = () => {
  const bgCanvasRef = useRef<HTMLCanvasElement | null>(null);
  const rgbaRef = useRef<Uint8ClampedArray<ArrayBuffer> | null>(null);
  const layerStackRef = useRef<LayerSnapshot[]>([]);
  const dragRef = useRef<DragState | null>(null);
  const rafMoveRef = useRef<number | null>(null);
  const pendingPointerRef = useRef<{
    x: number;
    y: number;
    buttons: number;
    altKey: boolean;
  } | null>(null);
  const toastTimerRef = useRef<number | null>(null);
  // A frame id can return after a nested capture. Work started on an
  // earlier visit (or before a retry) must still be ignored.

  const lastSessionIdRef = useRef<number>(0);
  // The active id can move backwards on nested restore. The highest id
  // cannot: it also rejects a stale response to get_pending_capture.
  const newestIdRef = useRef(0);
  const frameLoad = useRef<AbortController | null>(null);
  const leases = useRef(new Map<Uint8ClampedArray<ArrayBuffer>, AbortController>());
  // Retire only after React committed the new pixels. Parent layers still need
  // their mapping for restore, loupe, color sampling and annotation export.
  useEffect(() => {
    for (const [pixels, controller] of leases.current) {
      if (pixels === rgbaRef.current || layerStackRef.current.some(layer => layer.rgba === pixels)) continue;
      leases.current.delete(pixels);
      controller.abort();
    }
  });
  useEffect(() => () => {
    frameLoad.current?.abort();
    for (const controller of leases.current.values()) controller.abort();
    leases.current.clear();
  }, []);
  const pendingReveal = useRef(0);

  const [session, setSession] = useState<CaptureReadyPayload | null>(null);
  const [frameReadyId, setFrameReadyId] = useState<number>(0);
  const [mode, setMode] = useState<CaptureMode>("screenshot");
  const [glassTier, setGlassTier] = useState<GlassTier>("L2");
  const [adaptiveGlass, setAdaptiveGlass] = useState<boolean>(true);
  const [nestDepth, setNestDepth] = useState<number>(1);
  const [preparingNested, setPreparingNested] = useState<boolean>(false);
  const [stagedClips, setStagedClips] = useState<StagedClipItem[]>([]);
  const [colorFormat, setColorFormat] = useState<ColorFormat>("HEX");
  const [sampleSize, setSampleSize] = useState<ColorSampleSize>(1);

  const [viewport, setViewport] = useState<{ w: number; h: number }>({
    w: window.innerWidth || 1,
    h: window.innerHeight || 1,
  });

  const liveCursor = useRef({ x: 0, y: 0 });
  const liveCursorPxRef = useRef({ x: 0, y: 0 });
  const magnifierRef = useRef<PixelMagnifierHandle | null>(null);
  const deferredRegionsRef = useRef<{ sessionId: number; regions: DetectedWindow[] } | null>(null);
  const hoveredSigRef = useRef<string>("");
  const cursorCss = useMemo(
    () => ({
      get x() {
        return liveCursor.current.x;
      },
      get y() {
        return liveCursor.current.y;
      },
    }),
    []
  );
  const [aimCursorPx, setAimCursorPx] = useState<{ x: number; y: number }>({ x: 0, y: 0 });
  const [monitorAnchorCss, setMonitorAnchorCss] = useState<{ x: number; y: number }>({ x: 0, y: 0 });
  const [cornerPx,setCornerPx]=useState(0)
  const [selection, setSelection] = useState<LogicalRect | null>(null);
  const [isDragging, setIsDragging] = useState(false);
  const [snapChoice, setSnapChoice] = useState<DetectedWindow | null>(null);
  const [activeSnapGuides, setActiveSnapGuides] = useState<{
    x: number | null;
    y: number | null;
  }>({ x: null, y: null });
  const [toast, setToast] = useState<FloatingToast | null>(null);

  // In-place overlay translation state (Alt+Q or F1 -> Translate on L1)
  const [inPlaceActive, setInPlaceActive] = useState(false);
  const [inPlacePhase, setInPlacePhase] = useState<"idle" | "ocr" | "translating" | "done" | "error">("idle");
  const [inPlaceBlocks, setInPlaceBlocks] = useState<ParagraphBlock[]>([]);
  const [inPlaceTr, setInPlaceTr] = useState<Record<number, string>>({});
  const [inPlaceDoneIds, setInPlaceDoneIds] = useState<number[]>([]);
  const [inPlaceError, setInPlaceError] = useState<string | null>(null);
  const [inPlaceMeta, setInPlaceMeta] = useState<{
    engine: string;
    provider: string;
    lang: string;
    ms: number;
    visual: boolean;
  } | null>(null);
  const [inPlaceShowOriginal, setInPlaceShowOriginal] = useState(false);
  const [spacePeeking, setSpacePeeking] = useState(false);
  const inPlaceRunRef = useRef(0);

  // V1.5+ Annotation + Loupe PiP + Step Numbering + Emoji Stickers + Out-of-Selection Smart Frosted Backdrop state
  const [annotationTool, setAnnotationTool] = useState<AnnotationTool>("none");
  const pauseScan = !!selection && annotationTool !== "loupe";
  useEffect(() => {
    if (!session || session.mode === "color_picker") return;
    void invoke("set_region_scan_paused", {sessionId: session.id, paused: pauseScan}).catch(() => {});
  }, [session?.id, pauseScan]);
  const [annotationColor, setAnnotationColor] = useState<string>("#EF4444");
  const [annotationStroke, setAnnotationStroke] = useState<number>(4);
  const [textSize,setTextSize]=useState(4)
  const [activeEmoji, setActiveEmoji] = useState<string>("✅");
  const [loupeZoom, setLoupeZoom] = useState<number>(3);
  const [loupeShape, setLoupeShape] = useState<LoupeShapeKind>("rect");
  const [eraserRadius, setEraserRadius] = useState<number>(16);
  const [redacted,setRedacted]=useState(false);
  useEffect(()=>{if(redacted){const timer=setTimeout(()=>setRedacted(false),1400);return ()=>clearTimeout(timer)}},[redacted]);
  const [redacting, setRedacting] = useState<boolean>(false);
  const [redactCats, setRedactCats] = useState<string[]>([
    "phone",
    "email",
    "idcard",
    "ip",
    "secret",
  ]);
  const [watermarkConfig, setWatermarkConfig] = useState<WatermarkConfig>(() =>
    loadWatermarkConfig()
  );
  const [recording,setRecording]=useState(false)
  const [menu,setMenu]=useState<"long"|"categories"|"color"|null>(null)
  const [textBg,setTextBg]=useState(false),[radius,setRadius]=useState(.35),[spot,setSpot]=useState(false)
  const [sampling,sample]=useState(false),[propWidth,setPropWidth]=useState(320)
  const propRef=useRef<HTMLDivElement>(null)
  const canSpot=annotationTool==="rect"||annotationTool==="ellipse";
  const spotlight=canSpot&&spot;
  function chooseColor(c:string){setAnnotationColor(c);if(canSpot)setSpot(false)}
  const toolDefs={rect:[Square,"矩形"],ellipse:[Circle,"椭圆"],loupe:[LoupeCalloutIcon,"放大镜"],arrow:[TaperedArrowIcon,"箭头"],pen:[Pencil,"画笔"],text:[Type,"文字"],step:[StepBadgeIcon,"序号"],emoji:[Smile,"贴纸"],mosaic:[MosaicIcon,"马赛克"],eraser:[Eraser,"消除笔"],watermark:[Stamp,"水印"]} as const
  type Drawing=keyof typeof toolDefs
  const slots:Drawing[][]=[["rect","ellipse","loupe"],["arrow"],["pen"],["text","step","emoji"],["mosaic","eraser","watermark"]]
  const [peek,setPeek]=useState<number|null>(null)
  const [lockedGroup,lockGroup]=useState<number|null>(null)
  const hoverTimer=useRef<number|undefined>(undefined)
  const longDismiss=useRef<number|undefined>(undefined)
  function keepLong(){window.clearTimeout(longDismiss.current)}
  function leaveLong(){
    keepLong()
    longDismiss.current=window.setTimeout(()=>{
      setMenu(current=>current==="long"?null:current)
      setPeek(current=>current===-1?null:current)
    },300)
  }
  useEffect(()=>()=>keepLong(),[session?.id])
  function cancelHover(){window.clearTimeout(hoverTimer.current)}
  function resetPeek(){cancelHover();setPeek(null);lockGroup(null)}
  function previewGroup(group:number){
    cancelHover()
    if(menu||lockedGroup!==null||sampling||isDragging||(group>=0&&group===chosenGroup))return
    hoverTimer.current=window.setTimeout(()=>{hideBtnTip();setPeek(group)},180)
  }
  function leaveTools(){
    hideBtnTip();cancelHover()
    if(menu==="long"||peek===-1) leaveLong()
    hoverTimer.current=window.setTimeout(()=>setPeek(null),300)
  }
  useEffect(()=>{
    resetPeek()
    const dismiss=(e:MouseEvent)=>{if(!(e.target as Element).closest?.("[data-ys-tools]"))resetPeek()}
    window.addEventListener("mousedown",dismiss,true)
    return ()=>{cancelHover();window.removeEventListener("mousedown",dismiss,true)}
  },[session?.id,selection,isDragging])
  const [remembered,remember]=useState<Drawing[]>(()=>slots.map((group,i)=>{
    const saved=localStorage.getItem("tool."+i);
    return group.find(k=>k!=="watermark"&&k===saved)??group[0];
  }))
  const lastTool=useRef<Exclude<Drawing,"watermark">>("rect")
  const [draftOutside,setDraftOutside]=useState(false)
  const barRoot=useRef<HTMLDivElement>(null),mainRef=useRef<HTMLDivElement>(null),subRef=useRef<HTMLDivElement>(null)
  const [mainWidth,setMainWidth]=useState(664),[subWidth,setSubWidth]=useState(280),[buttonX,setButtonX]=useState(0)
  const measureBars=useCallback(()=>{
   const m=mainRef.current,b=subRef.current,btn=m?.querySelector('[data-anchor="true"]')?.getBoundingClientRect()
   if(btn)setButtonX(btn.left+btn.width/2)
   if(propRef.current)setPropWidth(propRef.current.offsetWidth);if(m)setMainWidth(m.offsetWidth)
   if(b)setSubWidth(b.offsetWidth)
  },[])
  React.useLayoutEffect(()=>{measureBars();const ro=new ResizeObserver(measureBars);if(propRef.current)ro.observe(propRef.current);if(mainRef.current)ro.observe(mainRef.current);if(subRef.current)ro.observe(subRef.current);return()=>ro.disconnect()})
  useEffect(()=>{
    setMenu(null);setDraftOutside(false);setRecording(!!session?.gifRecording)
    const listener=listen<{phase:string}>("gif-update",e=>setRecording(["recording","paused"].includes(e.payload.phase)))
    const inactive=listen("gif-inactive",()=>setRecording(false))
    return()=>{void listener.then(f=>f());void inactive.then(f=>f())}
  },[session?.id])
  useEffect(()=>{if(!menu)return;const dismiss=(e:MouseEvent)=>{if(!(e.target as Element).closest("[data-ys-tools]")){setMenu(null);e.stopPropagation()}}
   window.addEventListener("mousedown",dismiss,true);return()=>window.removeEventListener("mousedown",dismiss,true)},[menu])
  function toggleMark(e:React.MouseEvent){resetPeek();e.preventDefault();e.stopPropagation();if(watermarkConfig.enabled){setMenu(null);setWatermarkOpen(true)}}
  function pickTool(i:number,k:Drawing,toggle:boolean){
    resetPeek();
    const off=toggle&&!watermarkOpen&&annotationTool===k
    setMenu(null);setDraftOutside(false);hideBtnTip()
    if(k==="watermark"){
      const enabled=!watermarkConfig.enabled;
      updateWatermark({enabled});setWatermarkOpen(enabled);return
    }
    remember(prev=>prev.map((key,n)=>i===n?k:key));localStorage.setItem("tool."+i,k)
    lastTool.current=k;
    setAnnotationTool(off?"none":k);setWatermarkOpen(false)
  }
  const [watermarkOpen, setWatermarkOpen] = useState<boolean>(false);
  const [stepBaseOffset, setStepBaseOffset] = useState<number>(0);
  const [collectedCount, setCollectedCount] = useState<number>(0);
  const [shapes, setShapes] = useState<AnnotationShape[]>([]);
  const [redoStack, setRedoStack] = useState<AnnotationShape[]>([]);
  const [backdropMode, setBackdropMode] = useState<BackdropMode>("auto");
  const [backdropOpacity, setBackdropOpacity] = useState<number>(0.68);

  // Instant floating toolbar tooltip (rendered outside overflow-hidden LiquidGlassSurface)
  const [toolbarTip, setToolbarTip] = useState<{
    text: string;
    x: number;
    y: number;
    above: boolean;
  } | null>(null);

  const viewportW = viewport.w;
  const viewportH = viewport.h;
  const { effectiveTier: effectiveGlassTier } = useAdaptiveGlassTier(
    glassTier,
    adaptiveGlass,
    Boolean(session && selection && !isDragging)
  );

  useEffect(() => {
    const onResize = () => {
      setViewport({ w: window.innerWidth || 1, h: window.innerHeight || 1 });
    };
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);

  const toPhysX = useCallback(
    (cssX: number) => {
      if (!session) return 0;
      return clamp(
        Math.round((cssX / Math.max(1, viewportW)) * session.width),
        0,
        session.width - 1
      );
    },
    [session, viewportW]
  );

  const toPhysY = useCallback(
    (cssY: number) => {
      if (!session) return 0;
      return clamp(
        Math.round((cssY / Math.max(1, viewportH)) * session.height),
        0,
        session.height - 1
      );
    },
    [session, viewportH]
  );

  const physRectToLogical = useCallback(
    (r: { x: number; y: number; width: number; height: number }, s?: CaptureReadyPayload): LogicalRect => {
      const target = s ?? session;
      if (!target) return { x: 0, y: 0, width: 0, height: 0 };
      const curW = window.innerWidth || viewportW || 1;
      const curH = window.innerHeight || viewportH || 1;
      const sx = curW / Math.max(1, target.width);
      const sy = curH / Math.max(1, target.height);
      return {
        x: r.x * sx,
        y: r.y * sy,
        width: r.width * sx,
        height: r.height * sy,
      };
    },
    [session, viewportW, viewportH]
  );

  const selectionToPhysical = useCallback(
    (rect: LogicalRect, s?: CaptureReadyPayload) => {
      const target = s ?? session;
      if (!target) return { x: 0, y: 0, width: 0, height: 0 };
      const curW = window.innerWidth || viewportW || 1;
      const curH = window.innerHeight || viewportH || 1;
      const sx = target.width / Math.max(1, curW);
      const sy = target.height / Math.max(1, curH);
      const px = clamp(Math.round(rect.x * sx), 0, target.width - 1);
      const py = clamp(Math.round(rect.y * sy), 0, target.height - 1);
      const pw = clamp(Math.round(rect.width * sx), 1, target.width - px);
      const ph = clamp(Math.round(rect.height * sy), 1, target.height - py);
      return { x: px, y: py, width: pw, height: ph };
    },
    [session, viewportW, viewportH]
  );

  const updateWatermark = useCallback((patch: Partial<WatermarkConfig>) => {
    setWatermarkConfig((prev) => {
      const next = { ...prev, ...patch };
      saveWatermarkConfig(next);
      return next;
    });
  }, []);

  const resetAnnotationState = useCallback(() => {
    setCornerPx(0)
    sample(false);setMenu(null);
    setAnnotationTool("none");
    setShapes([]);
    setRedoStack([]);
    setStepBaseOffset(0);
    setBackdropMode("auto");
    setBackdropOpacity(0.68);
    setWatermarkOpen(false);
    setRedacted(false);setRedacting(false);
    clearInpaintPatchCache();
  }, []);

  const clearInPlaceTranslation = useCallback(() => {
    inPlaceRunRef.current += 1;
    setInPlaceActive(false);
    setInPlacePhase("idle");
    setInPlaceBlocks([]);
    setInPlaceTr({});
    setInPlaceDoneIds([]);
    setInPlaceError(null);
    setInPlaceMeta(null);
    setInPlaceShowOriginal(false);
    setSpacePeeking(false);
  }, []);

  const clearTransientWork = useCallback(() => {
    if (toastTimerRef.current !== null) window.clearTimeout(toastTimerRef.current);
    toastTimerRef.current = null;
    if (rafMoveRef.current !== null) window.cancelAnimationFrame(rafMoveRef.current);
    rafMoveRef.current = null;
    pendingPointerRef.current = null;
    deferredRegionsRef.current = null;
    dragRef.current = null;
    setIsDragging(false);
    setPreparingNested(false);
    setToast(null);
    setToolbarTip(null);
    setActiveSnapGuides({ x: null, y: null });
    clearInPlaceTranslation();
  }, [clearInPlaceTranslation]);

  const restorePreviousLayer = useCallback(
    (toastAfter?: FloatingToast, newStaged?: StagedClipItem) => {
      const prev = layerStackRef.current.pop();
      if (!prev) return false;

      clearTransientWork();

      frameLoad.current?.abort();
      frameLoad.current = null;
      rgbaRef.current = prev.rgba;

      const canvas = bgCanvasRef.current;
      if (canvas) {
        if (canvas.width !== prev.session.width) canvas.width = prev.session.width;
        if (canvas.height !== prev.session.height) canvas.height = prev.session.height;
        const ctx = canvas.getContext("2d");
        if (ctx) {
          ctx.putImageData(
            new ImageData(prev.rgba, prev.session.width, prev.session.height),
            0,
            0
          );
        }
      }

      lastSessionIdRef.current = prev.session.id;
      setSession(prev.session);
      setNestDepth(prev.session.nestDepth || layerStackRef.current.length + 1);
      setFrameReadyId(prev.session.id);
      setMode(prev.mode);
      setCornerPx(prev.cornerPx);
      setSelection(prev.selection);
      setAnnotationTool("none");
      setShapes(prev.shapes);
      setRedoStack(prev.redoStack);
      setBackdropMode(prev.backdropMode);
      setBackdropOpacity(prev.backdropOpacity);

      setToolbarTip(null);

      if (newStaged) {
        setStagedClips((list) => [newStaged, ...list].slice(0, 3));
      }
      if (toastAfter) {
        if (toastTimerRef.current) window.clearTimeout(toastTimerRef.current);
        setToast(toastAfter);
        toastTimerRef.current = window.setTimeout(() => setToast(null), 1300);
      }
      return true;
    },
    [clearTransientWork]
  );

  const clearOverlayCanvas = useCallback(() => {
    clearTransientWork();

    resetAnnotationState();
    setNestDepth(1);
    setStagedClips([]);
    setCollectedCount(0);
    frameLoad.current?.abort();
    frameLoad.current = null;
    lastSessionIdRef.current = 0;
    pendingReveal.current = 0;
    layerStackRef.current = [];
    const canvas = bgCanvasRef.current;
    if (canvas) {
      // Assigning width resets the entire bitmap, even for a 1px capture.
      canvas.width = 1;
      if (canvas.height !== 1) canvas.height = 1;
    }
    rgbaRef.current = null;
    setSession(null);
    setSelection(null);
  }, [clearTransientWork, resetAnnotationState]);

  // Commit the empty session first. The second, hidden commit also retires
  // React's previous hook snapshot (large pen paths and staged PNGs).
  React.useLayoutEffect(() => {
    if (!session && frameReadyId) setFrameReadyId(0);
  }, [session, frameReadyId]);

  const closingId = useRef(0);
  const closeOverlay = useCallback(async (failedFrame = false) => {
    const sessionId = lastSessionIdRef.current;
    if (!sessionId || closingId.current === sessionId) return;
    closingId.current = sessionId;
    const stack = layerStackRef.current;
    const parent = stack[stack.length - 1];
    try {
      if (parent) {
        const popped = await invoke<boolean>("pop_nested_capture", {
          sessionId, parentId: parent.session.id,
        });
        if (!popped || sessionId !== lastSessionIdRef.current) return;
        restorePreviousLayer({
          text: failedFrame
            ? "截图加载失败，已返回上一层"
            : `已返回上层`,
          hex: failedFrame ? "#EF4444" : "#6366F1",
          textColor: "#F8FAFC",
        });
      } else {
        const closed = await invoke<boolean>("cancel_capture", { sessionId });
        if (closed && sessionId === lastSessionIdRef.current) clearOverlayCanvas();
      }
    } catch (err) {
      console.error("Failed to close capture layer:", err);
      if (sessionId === lastSessionIdRef.current) {
        setToast({ text: "关闭截图失败，请按 Esc 重试", hex: "#EF4444", textColor: "#fff" });
      }
    } finally {
      if (closingId.current === sessionId) closingId.current = 0;
    }
  }, [restorePreviousLayer, clearOverlayCanvas]);

  const showToast = useCallback(
    (nextToast: FloatingToast, closeAfterMs?: number) => {
      if (!session || session.id !== lastSessionIdRef.current) return;
      if (toastTimerRef.current) window.clearTimeout(toastTimerRef.current);
      setToast(nextToast);
      toastTimerRef.current = window.setTimeout(() => {
        if (lastSessionIdRef.current !== session.id) return;
        toastTimerRef.current = null;
        setToast(null);
        if (closeAfterMs !== undefined) {
          void closeOverlay();
        }
      }, closeAfterMs ?? 1100);
    },
    [closeOverlay, session]
  );

  const handoffId = useRef(0);
  const handoff = useCallback(async (
    rect: LogicalRect,
    translate: boolean,
    source = session,
    preloaded?: { blocks: ParagraphBlock[]; translations: Record<number, string>; visual?: boolean }
  ) => {
    if(!source || source.id!==lastSessionIdRef.current || handoffId.current===source.id)return;
    handoffId.current=source.id;
    const parent=layerStackRef.current.at(-1)?.session.id ?? null;
    const parentHasWork = parent !== null && (
      stagedClips.length > 0 ||
      layerStackRef.current.some(
        (layer) => layer.shapes.length > 0 || layer.redoStack.length > 0 || layer.selection !== null
      )
    );
    setToolbarTip(null);
    try{
      await invoke("start_text_task",{
        sessionId:source.id,
        parent,
        parentHasWork,
        rect:selectionToPhysical(rect,source),
        translate,
        initialBlocks: preloaded?.blocks,
        initialTranslations: preloaded?.translations,
        initialVisual: preloaded?.visual,
      });
      if(source.id!==lastSessionIdRef.current)return;
      clearInPlaceTranslation();
      if(parent)restorePreviousLayer();
      else clearOverlayCanvas();
    } catch(error){
      if(source.id===lastSessionIdRef.current)showToast({text:String(error),hex:"#dc2626",textColor:"#fff"});
    } finally {if(handoffId.current===source.id)handoffId.current=0;}
  },[session,selectionToPhysical,restorePreviousLayer,clearOverlayCanvas,clearInPlaceTranslation,showToast,stagedClips.length]);
  const runOcrOnly=(rect:LogicalRect)=>handoff(rect,false);

  const runTranslation = useCallback(
    async (
      rect: LogicalRect,
      langOverride?: string,
      source = session,
      opts?: { useLlm?: boolean; useVlm?: boolean }
    ) => {
      if (!source || source.id !== lastSessionIdRef.current) return;
      // Nested child layers hand off cleanly to detached window so parent L1 resumes immediately.
      if (layerStackRef.current.length > 0) {
        return handoff(rect, true, source);
      }

      const phys = selectionToPhysical(rect, source);
      if (phys.width < 4 || phys.height < 4) return;

      const runId = ++inPlaceRunRef.current;
      setMenu(null);
      setToolbarTip(null);
      setAnnotationTool("none");
      setInPlaceActive(true);
      setInPlacePhase("ocr");
      setInPlaceBlocks([]);
      setInPlaceTr({});
      setInPlaceDoneIds([]);
      setInPlaceError(null);
      setInPlaceMeta(null);
      setInPlaceShowOriginal(false);
      setSpacePeeking(false);

      const channel = new Channel<TranslateEvent>();
      channel.onmessage = (ev) => {
        if (inPlaceRunRef.current !== runId || lastSessionIdRef.current !== source.id) return;
        switch (ev.type) {
          case "ocrStarted":
            setInPlacePhase("ocr");
            break;
          case "ocrCompleted":
            setInPlaceBlocks(ev.blocks);
            setInPlaceTr({});
            setInPlaceDoneIds([]);
            setInPlacePhase("translating");
            setInPlaceMeta({
              engine: ev.engineName,
              provider: ev.providerLabel,
              lang: ev.detectedTargetLang,
              ms: ev.elapsedMs,
              visual: ev.engineName === "VLM-Vision",
            });
            break;
          case "blockDelta":
            setInPlaceTr((prev) => ({
              ...prev,
              [ev.blockId]: (prev[ev.blockId] ?? "") + ev.delta,
            }));
            break;
          case "blockDone":
            setInPlaceDoneIds((prev) =>
              prev.includes(ev.blockId) ? prev : [...prev, ev.blockId]
            );
            break;
          case "finished":
            setInPlacePhase("done");
            setInPlaceMeta((prev) =>
              prev
                ? { ...prev, provider: ev.providerLabel, ms: ev.totalMs }
                : {
                    engine: "PP-OCR",
                    provider: ev.providerLabel,
                    lang: "",
                    ms: ev.totalMs,
                    visual: false,
                  }
            );
            break;
          case "error":
            setInPlacePhase("error");
            setInPlaceError(ev.message);
            break;
        }
      };

      try {
        await invoke("translate_selection", {
          sessionId: source.id,
          revision: runId,
          rect: phys,
          targetLang: langOverride ?? source.targetLang ?? "auto",
          useLlm: opts?.useLlm ?? false,
          useVlm: opts?.useVlm ?? false,
          promptTemplateId: source.promptTemplateId,
          onEvent: channel,
        });
      } catch (err) {
        if (inPlaceRunRef.current === runId && lastSessionIdRef.current === source.id) {
          setInPlacePhase("error");
          setInPlaceError(String(err));
        }
      }
    },
    [session, selectionToPhysical, handoff]
  );

  const buildInPlaceTranslatedPng = useCallback((): string | null => {
    if (!selection || !session || !bgCanvasRef.current || inPlaceBlocks.length === 0) return null;
    const phys = selectionToPhysical(selection, session);
    const crop = document.createElement("canvas");
    crop.width = phys.width;
    crop.height = phys.height;
    const ctx = crop.getContext("2d");
    if (!ctx) return null;
    ctx.drawImage(
      bgCanvasRef.current,
      phys.x,
      phys.y,
      phys.width,
      phys.height,
      0,
      0,
      phys.width,
      phys.height
    );
    const dataUrl = translatedImage(crop, inPlaceBlocks, inPlaceTr);
    const comma = dataUrl.indexOf(",");
    return comma >= 0 ? dataUrl.slice(comma + 1) : dataUrl || null;
  }, [selection, session, inPlaceBlocks, inPlaceTr, selectionToPhysical]);

  const handleCopyInPlaceText = useCallback(async () => {
    const showingOrig = inPlaceShowOriginal || spacePeeking;
    const text = inPlaceBlocks
      .map((b) => (showingOrig ? b.rawText : (inPlaceTr[b.id] ?? "").trim() || b.rawText))
      .filter(Boolean)
      .join("\n");
    if (!text) return;
    await invoke("copy_text", { text });
    showToast(
      {
        text: showingOrig ? "原文已复制到剪贴板" : "译文已复制到剪贴板",
        hex: "#0EA5E9",
        textColor: "#FFFFFF",
      },
      750
    );
  }, [inPlaceBlocks, inPlaceTr, inPlaceShowOriginal, spacePeeking, showToast]);

  const handleCopyInPlaceImage = useCallback(async () => {
    if (!selection || !session) return;
    const pngBase64 = buildInPlaceTranslatedPng();
    if (!pngBase64) return;
    try {
      await invoke("copy_annotated_png", { pngBase64, sessionId: session.id });
      showToast({ text: "译图已复制到剪贴板", hex: "#10B981", textColor: "#FFFFFF" }, 750);
    } catch (err) {
      showToast({ text: `复制译图失败：${String(err)}`, hex: "#EF4444", textColor: "#FFFFFF" });
    }
  }, [selection, session, buildInPlaceTranslatedPng, showToast]);

  const handleSaveInPlaceImage = useCallback(async () => {
    if (!selection || !session) return;
    const pngBase64 = buildInPlaceTranslatedPng();
    if (!pngBase64) return;
    const path = await saveDialog({
      defaultPath: `YeahShot_Translated_${Date.now()}.png`,
      filters: [{ name: "PNG Image", extensions: ["png"] }],
    });
    if (!path) return;
    try {
      await invoke("save_annotated_png", { pngBase64, customPath: path, sessionId: session.id });
      showToast({ text: "译图已保存", hex: "#10B981", textColor: "#FFFFFF" }, 850);
    } catch (err) {
      showToast({ text: `保存失败：${String(err)}`, hex: "#EF4444", textColor: "#FFFFFF" });
    }
  }, [selection, session, buildInPlaceTranslatedPng, showToast]);

  const handlePinInPlace = useCallback(async () => {
    if (!selection || !session || inPlaceBlocks.length === 0) return;
    const phys = selectionToPhysical(selection, session);
    try {
      await invoke("create_pin_window", {
        kind: "translate",
        x: phys.x,
        y: phys.y,
        width: phys.width,
        height: phys.height,
        blocks: inPlaceBlocks,
        translations: inPlaceTr,
        sessionId: session.id,
      });
      await closeOverlay();
    } catch (err) {
      showToast({ text: `钉选失败：${String(err)}`, hex: "#EF4444", textColor: "#FFFFFF" });
    }
  }, [selection, session, inPlaceBlocks, inPlaceTr, selectionToPhysical, closeOverlay, showToast]);

  const handleDetachInPlace = useCallback(() => {
    if (!selection || !session) return;
    void handoff(
      selection,
      true,
      session,
      inPlaceBlocks.length > 0
        ? {
            blocks: inPlaceBlocks,
            translations: inPlaceTr,
            visual: inPlaceMeta?.visual ?? false,
          }
        : undefined
    );
  }, [selection, session, handoff, inPlaceBlocks, inPlaceTr, inPlaceMeta]);

  const applySessionPayload = useCallback(
    async (payload: CaptureReadyPayload, opts?: { isNested?: boolean }) => {
      if (payload.id <= newestIdRef.current) return;
      clearTransientWork();
      newestIdRef.current = payload.id;
      pendingReveal.current = 0;
      lastSessionIdRef.current = payload.id;
      frameLoad.current?.abort();
      const load = new AbortController();
      frameLoad.current = load;

      const curW = window.innerWidth || 1;
      const curH = window.innerHeight || 1;
      setViewport({ w: curW, h: curH });

      if (!opts?.isNested) {
        layerStackRef.current = [];
        setStagedClips([]);
        setCollectedCount(0);
        // Wipe any stale pixels from the previous screenshot immediately before fetching the new frame
        const oldCanvas = bgCanvasRef.current;
        if (oldCanvas) {
          const octx = oldCanvas.getContext("2d");
          if (octx) octx.clearRect(0, 0, oldCanvas.width, oldCanvas.height);
        }
        setFrameReadyId(0);
      }
      // The parent pixels live in the snapshot. Do not sample them as
      // child pixels while the new mapping is in flight.
      rgbaRef.current = null;
      setSession(payload);
      setNestDepth(payload.nestDepth || 1);
      setMode(payload.mode);
      setGlassTier(payload.glassTier);
      setAdaptiveGlass(payload.adaptiveGlass ?? true);
      setColorFormat(payload.colorFormat);
      setSelection(null);
      resetAnnotationState();

      const cssX = (payload.cursorX / Math.max(1, payload.width)) * curW;
      const cssY = (payload.cursorY / Math.max(1, payload.height)) * curH;
      liveCursor.current = { x: cssX, y: cssY };
      liveCursorPxRef.current = { x: payload.cursorX, y: payload.cursorY };
      setAimCursorPx({ x: payload.cursorX, y: payload.cursorY });
      setMonitorAnchorCss({ x: cssX, y: cssY });

      try {
        const length = payload.width * payload.height * 4;
        const borrow = length >= 4 * 1024 * 1024;
        const buf = await fetchFrame(payload.id, length, load.signal, borrow);
        // Guard against superseded capture session
        if (load.signal.aborted || lastSessionIdRef.current !== payload.id) { load.abort(); return; }
        let rgba = new Uint8ClampedArray(buf);
        if (rgba.length !== payload.width * payload.height * 4) {
          throw new Error("Unexpected RGBA frame byte length");
        }
        const canvas = bgCanvasRef.current;
        if (!canvas) throw new Error("Capture canvas unavailable");
        if (canvas.width !== payload.width) canvas.width = payload.width;
        if (canvas.height !== payload.height) canvas.height = payload.height;
        const ctx = canvas.getContext("2d");
        if (!ctx) throw new Error("Capture context unavailable");
        ctx.imageSmoothingEnabled = false;
        try {
          ctx.putImageData(new ImageData(rgba, payload.width, payload.height), 0, 0);
          if (borrow) leases.current.set(rgba, load);
        } catch (error) {
          if (!borrow) throw error;
          // Some hosts only accept a JS-owned buffer as ImageData input.
          rgba = rgba.slice();
          ctx.putImageData(new ImageData(rgba, payload.width, payload.height), 0, 0);
          load.abort();
        }
        rgbaRef.current = rgba;
        // L2 also acknowledges its commit so a new capture cannot replace
        // the parent during its fetch. L3 cannot have children.
        if (!opts?.isNested || payload.nestDepth === 2) pendingReveal.current = payload.id;
        setFrameReadyId(payload.id);
        frameLoad.current = null;

        // V1.5 Fixed-Region Quick Repeat Translate (`Alt+R`)
        if (payload.autoSelectRect && payload.mode === "translate") {
          const autoLogical = physRectToLogical(payload.autoSelectRect, payload);
          setSelection(autoLogical);
          void runTranslation(autoLogical, payload.targetLang || "auto", payload);
        }
      } catch (err) {
        if (load.signal.aborted || lastSessionIdRef.current !== payload.id) return;
        load.abort();
        console.error("Failed to fetch capture frame:", err);
        frameLoad.current = null;
        await closeOverlay(true);
      }
    },
    [clearTransientWork, resetAnnotationState, physRectToLogical, runTranslation, closeOverlay]
  );

  // Hidden WebViews may throttle animation frames. Notify the host after
  // React has committed the canvas and opacity for this specific capture.
  React.useLayoutEffect(() => {
    if (!frameReadyId || pendingReveal.current !== frameReadyId ||
        lastSessionIdRef.current !== frameReadyId || session?.id !== frameReadyId) return;
    pendingReveal.current = 0;
    // DOM commit can precede the compositor. Keep one tick for the latter.
    const timer = window.setTimeout(() => {
      if (lastSessionIdRef.current === frameReadyId) {
        void invoke("reveal_overlay", { sessionId: frameReadyId });
      }
    }, 16);
    return () => window.clearTimeout(timer);
  }, [frameReadyId, session?.id]);

  // Snapshot ref so nested-capture-ready listener always reads fresh current layer state
  const currentSnapshotRef = useRef<Omit<LayerSnapshot, "session" | "rgba"> | null>(null);
  currentSnapshotRef.current = {
    cornerPx,
    mode,
    selection,
    shapes,
    redoStack,
    backdropMode,
    backdropOpacity,

  };
  const sessionRef = useRef<CaptureReadyPayload | null>(null);
  sessionRef.current = session;

  const applySessionPayloadRef = useRef(applySessionPayload);
  applySessionPayloadRef.current = applySessionPayload;
  const clearOverlayCanvasRef = useRef(clearOverlayCanvas);
  clearOverlayCanvasRef.current = clearOverlayCanvas;
  const showToastRef = useRef(showToast);
  showToastRef.current = showToast;

  const earlySelection = useRef<(data:number[])=>void>(()=>{});
  // Register Tauri listeners ONCE on mount (never re-runs `get_pending_capture` when returning from L2 -> L1!)
  useEffect(() => {
    let active = true;
    const unlistenReady = listen<CaptureReadyPayload>("capture-ready", (event) => {
      if (active) {
        void applySessionPayloadRef.current(event.payload);
      }
    });

    const unlistenEarly=listen<number[]>("early-selection",({payload})=>{
      if(active)earlySelection.current(payload);
    });
    const unlistenRegions = listen<CaptureRegionsUpdatedPayload>(
      "capture-regions-updated",
      (event) => {
        if (!active) return;
        const { sessionId, regions } = event.payload;
        // Stage 5 Selection Lock: never mutate active region list or snap choice while mousedown drag is in progress!
        if (dragRef.current) {
          deferredRegionsRef.current = { sessionId, regions };
          return;
        }
        setSession((prev) => {
          if (!prev || prev.id !== sessionId) return prev;
          return { ...prev, detectedWindows: regions };
        });
        setAimCursorPx({ ...liveCursorPxRef.current });
      }
    );

    const unlistenHidden = listen<number | null>("overlay-hidden", ({ payload: id }) => {
      if (!active) return;
      if (id != null) {
        newestIdRef.current = Math.max(newestIdRef.current, id);
        if (id !== lastSessionIdRef.current) return;
      } else if (frameLoad.current) {
        return;
      }
      clearOverlayCanvasRef.current();
    });

    const unlistenPrep = listen("nested-capture-prepare", () => {
      if (active) setPreparingNested(true);
    });

    const unlistenAbort = listen("nested-capture-aborted", () => {
      if (active) setPreparingNested(false);
    });

    const unlistenLimit = listen<number>("nested-limit-reached", () => {
      if (active) {
        showToastRef.current({
          text: "已达三层上限",
          hex: "#F59E0B",
          textColor: "#0F172A",
        });
      }
    });

    const unlistenNested = listen<CaptureReadyPayload>("nested-capture-ready", (event) => {
      if (!active || event.payload.id <= newestIdRef.current) return;
      const curSession = sessionRef.current;
      const curRgba = rgbaRef.current;
      const snap = currentSnapshotRef.current;
      if (curSession && curRgba && snap) {
        layerStackRef.current.push({
          session: curSession,
          rgba: curRgba,
          ...snap,
        });
      }
      void applySessionPayloadRef.current(event.payload, { isNested: true });
    });

    // Subscribe before querying the snapshot so there is no blind interval.
    // The monotonic id guard deduplicates a concurrent event and snapshot.
    void Promise.all([unlistenReady, unlistenHidden,unlistenEarly]).then(async () => {
      if (!active) return;
      const pending = await invoke<CaptureReadyPayload | null>("get_pending_capture");
      if (active && pending) void applySessionPayloadRef.current(pending);
    });

    return () => {
      active = false;
      void unlistenReady.then((fn) => fn());
      void unlistenEarly.then(fn=>fn());
      void unlistenRegions.then((fn) => fn());
      void unlistenHidden.then((fn) => fn());
      void unlistenPrep.then((fn) => fn());
      void unlistenAbort.then((fn) => fn());
      void unlistenLimit.then((fn) => fn());
      void unlistenNested.then((fn) => fn());
    };
  }, []);

  const handlePickColor = useCallback(async () => {
    if (!session || !rgbaRef.current) return;
    const px = toPhysX(liveCursor.current.x);
    const py = toPhysY(liveCursor.current.y);
    const [r, g, b] = readSampledRgb(
      rgbaRef.current,
      session.width,
      session.height,
      px,
      py,
      sampleSize
    );
    const formatted = formatColor(r, g, b, colorFormat);
    const hex = rgbToHex(r, g, b);
    const colorInfo = buildColorPinInfo(r, g, b);
    await invoke("copy_text", { text: formatted });
    void invoke("record_color_history", {
      hex: colorInfo.hex,
      rgb: colorInfo.rgb,
      hsl: colorInfo.hsl,
      oklch: colorInfo.oklch,
      contrastWhite: colorInfo.contrastWhite,
      contrastBlack: colorInfo.contrastBlack,
    }).catch(() => {});
    showToast(
      {
        text: `${formatted} (${sampleSize}×${sampleSize}) 已复制`,
        hex,
        textColor: readableTextColor(r, g, b),
      },
      680
    );
  }, [session, toPhysX, toPhysY, sampleSize, colorFormat, showToast]);

  const handlePinColorSwatch = useCallback(async () => {
    if (!session || !rgbaRef.current) return;
    const px = toPhysX(liveCursor.current.x);
    const py = toPhysY(liveCursor.current.y);
    const [r, g, b] = readSampledRgb(
      rgbaRef.current,
      session.width,
      session.height,
      px,
      py,
      sampleSize
    );
    const colorInfo = buildColorPinInfo(r, g, b);
    await invoke("create_pin_window", {
      sessionId: session?.id,
      kind: "color",
      x: 0,
      y: 0,
      width: 248,
      height: 156,
      annotatedPngBase64: null,
      blocks: null,
      translations: null,
      colorInfo,
    });
    if (session.id === lastSessionIdRef.current) restorePreviousLayer();
  }, [session, toPhysX, toPhysY, sampleSize, restorePreviousLayer]);

  // Compute outside-annotation smart backdrop & union export bounds (WYSIWYG)
  const physSel =
    selection && selection.width >= MIN_SELECTION_PX ? selectionToPhysical(selection) : null;

  const maxCorner=physSel?Math.floor(Math.min(physSel.width,physSel.height)/2):0
  const radiusPx=Math.min(maxCorner,cornerPx)
  const cornerScale=session?session.width/Math.max(1,viewportW):1
  const cornerCss=radiusPx/cornerScale
  const hasOutsideAnn = useMemo(
    () => (selection ? hasOutsideAnnotations(shapes, selection) : false),
    [selection, shapes]
  );

  useEffect(()=>{if(!hasOutsideAnn&&!draftOutside)setBackdropMode("auto")},[hasOutsideAnn,draftOutside])
  const outsideMaskActive = Boolean(selection) && !isDragging && (hasOutsideAnn ||draftOutside|| backdropMode !== "auto");

  const outsideLuminance = useMemo(() => {
    if (!outsideMaskActive || !physSel || !session) return 0.2;
    return detectOutsideLuminance(rgbaRef.current, session.width, session.height, physSel);
  }, [outsideMaskActive, physSel?.x, physSel?.y, physSel?.width, physSel?.height, session?.id, frameReadyId]);

  const backdropIsLight =
    backdropMode === "light" || (backdropMode === "auto" && outsideLuminance > 0.48);

  const exportInfo = useMemo(() => {
    if (!selection) return null;
    return computeExportLogicalRect(selection, shapes, backdropMode, viewportW, viewportH);
  }, [selection, shapes, backdropMode, viewportW, viewportH]);

  const buildCompositeExportIfNeeded = useCallback(async (
    preferPng: boolean
  ): Promise<{
    binary: BinaryCompositeExport | null;
    pngBase64: string | null;
    exportPhys: { x: number; y: number; width: number; height: number };
  } | null> => {
    if (!selection || !session) return null;
    const exportRect = exportInfo?.rect ?? selection;
    const exportPhys = selectionToPhysical(exportRect);
    if(shapes.some(s=>s.tool==="eraser"&&!s.inpaintPatch)){
      showToast({text:"正在消除，请稍后再试",hex:"#0369a1",textColor:"#fff"})
      return null
    }
    const needsComposite = radiusPx>0 || shapes.length > 0 || outsideMaskActive || watermarkConfig.enabled;
    if (!needsComposite || !rgbaRef.current) {
      return { binary: null, pngBase64: null, exportPhys };
    }
    const useNativeBinary =
      typeof window !== "undefined" &&
      "__TAURI_INTERNALS__" in window &&
      typeof HTMLCanvasElement !== "undefined";
    if (useNativeBinary) {
      const binary = await compositeExportBinaryAsync(
        rgbaRef.current,
        session.width,
        session.height,
        viewportW,
        viewportH,
        selection,
        exportRect,
        outsideMaskActive,
        backdropIsLight,
        backdropOpacity,
        shapes,
        watermarkConfig,
        radiusPx,
        preferPng
      );
      if (binary) {
        return { binary, pngBase64: null, exportPhys };
      }
    }
    const pngBase64 =
      typeof HTMLCanvasElement !== "undefined" &&
      typeof HTMLCanvasElement.prototype.toBlob === "function"
        ? await compositeExportWithBackdropAsync(
            rgbaRef.current,
            session.width,
            session.height,
            viewportW,
            viewportH,
            selection,
            exportRect,
            outsideMaskActive,
            backdropIsLight,
            backdropOpacity,
            shapes,
            watermarkConfig,
            radiusPx
          )
        : compositeExportWithBackdrop(
            rgbaRef.current,
            session.width,
            session.height,
            viewportW,
            viewportH,
            selection,
            exportRect,
            outsideMaskActive,
            backdropIsLight,
            backdropOpacity,
            shapes,
            watermarkConfig,
            radiusPx
          );
    return { binary: null, pngBase64, exportPhys };
  }, [
    selection,
    session,
    exportInfo,
    selectionToPhysical,
    shapes,
    outsideMaskActive,
    viewportW,
    viewportH,
    backdropIsLight,
    backdropOpacity,
    watermarkConfig,
    radiusPx,
  ]);

  const buildCompositePngIfNeeded = useCallback(async (): Promise<{
    pngBase64: string | null;
    exportPhys: { x: number; y: number; width: number; height: number };
  } | null> => {
    if (!selection || !session) return null;
    const exportRect = exportInfo?.rect ?? selection;
    const exportPhys = selectionToPhysical(exportRect);
    if(shapes.some(s=>s.tool==="eraser"&&!s.inpaintPatch)){
      showToast({text:"正在消除，请稍后再试",hex:"#0369a1",textColor:"#fff"})
      return null
    }
    const needsComposite = radiusPx>0 || shapes.length > 0 || outsideMaskActive || watermarkConfig.enabled;
    if (!needsComposite || !rgbaRef.current) {
      return { pngBase64: null, exportPhys };
    }
    const pngBase64 =
      typeof HTMLCanvasElement !== "undefined" &&
      typeof HTMLCanvasElement.prototype.toBlob === "function"
        ? await compositeExportWithBackdropAsync(
            rgbaRef.current,
            session.width,
            session.height,
            viewportW,
            viewportH,
            selection,
            exportRect,
            outsideMaskActive,
            backdropIsLight,
            backdropOpacity,
            shapes,
            watermarkConfig,
            radiusPx
          )
        : compositeExportWithBackdrop(
            rgbaRef.current,
            session.width,
            session.height,
            viewportW,
            viewportH,
            selection,
            exportRect,
            outsideMaskActive,
            backdropIsLight,
            backdropOpacity,
            shapes,
            watermarkConfig,
            radiusPx
          );
    return { pngBase64, exportPhys };
  }, [
    selection,
    session,
    exportInfo,
    selectionToPhysical,
    shapes,
    outsideMaskActive,
    viewportW,
    viewportH,
    backdropIsLight,
    backdropOpacity,
    watermarkConfig,
    radiusPx,
  ]);

  const handleCommitEraser = useCallback(
    async (shape: AnnotationShape) => {
      if (!session || !shape.points || shape.points.length === 0) return;
      const sid = session.id;
      const sx = session.width / Math.max(1, viewportW);
      const sy = session.height / Math.max(1, viewportH);
      const physPts: Array<[number, number]> = shape.points.map((p) => [p.x * sx, p.y * sy]);
      const physRadius = Math.max(3, (shape.size ?? eraserRadius) * ((sx + sy) * 0.5));
      try {
        const res = await invoke<{
          x: number;
          y: number;
          width: number;
          height: number;
          pngDataUrl: string;
        }>("inpaint_eraser_stroke", {
          points: physPts,
          radius: physRadius,
        });
        if (lastSessionIdRef.current !== sid) return;
        await preloadInpaintPatch(res.pngDataUrl).decode();
        if (lastSessionIdRef.current !== sid) return;
        const update = (prev:AnnotationShape[]) => prev.map(item =>
          item.id===shape.id ? {...item,inpaintPatch:{
            x:res.x,y:res.y,width:res.width,height:res.height,dataUrl:res.pngDataUrl
          }} : item)
        setShapes(update)
        setRedoStack(update)
      } catch (err) {
        if (lastSessionIdRef.current !== sid) return;
        setShapes((prev) => prev.filter((item) => item.id !== shape.id));
        setRedoStack(prev=>prev.filter(item=>item.id!==shape.id))
        showToast({ text: `消除失败：${String(err)}`, hex: "#EF4444", textColor: "#FFFFFF" });
      }
    },
    [session, viewportW, viewportH, eraserRadius, showToast]
  );

  const handleAutoRedact = useCallback(async () => {
    if (!selection || !session || redacting) return;
    if (redactCats.length === 0) {
      showToast({ text: "请先勾选至少一种需要脱敏的类型", hex: "#F59E0B", textColor: "#0F172A" });
      return;
    }
    const sid = session.id;
    const phys = selectionToPhysical(selection);
    setRedacting(true);
    try {
      const res = await invoke<{
        boxes: Array<{
          x: number;
          y: number;
          width: number;
          height: number;
          category: string;
          label: string;
          maskedText: string;
        }>;
        elapsedMs: number;
        engineName: string;
      }>("detect_sensitive_regions", {
        x: phys.x,
        y: phys.y,
        width: phys.width,
        height: phys.height,
        categories: redactCats,
      });
      if (lastSessionIdRef.current !== sid) return;
      if (res.boxes.length === 0) {
        showToast({
          text: `未发现所选类型的敏感信息`,
          hex: "#0EA5E9",
          textColor: "#F8FAFC",
        });
        return;
      }
      const cssPerPhysX = viewportW / Math.max(1, session.width);
      const cssPerPhysY = viewportH / Math.max(1, session.height);
      const baseId = Date.now();
      const newBoxes: AnnotationShape[] = res.boxes.map((b, idx) => {
        const lx1 = (phys.x + b.x) * cssPerPhysX;
        const ly1 = (phys.y + b.y) * cssPerPhysY;
        const lx2 = (phys.x + b.x + b.width) * cssPerPhysX;
        const ly2 = (phys.y + b.y + b.height) * cssPerPhysY;
        return {
          id: baseId + idx,
          tool: "mosaic",
          color: "#0F172A",
          strokeWidth: 4,
          x1: lx1,
          y1: ly1,
          x2: lx2,
          y2: ly2,
        };
      });
      setRedacted(true);setShapes((prev) => [...prev, ...newBoxes]);
      setRedoStack([]);
      showToast({
        text: `已打码 ${newBoxes.length} 处，右键可撤销`,
        hex: "#10B981",
        textColor: "#FFFFFF",
      });
    } catch (err) {
      if (lastSessionIdRef.current !== sid) return;
      showToast({ text: `打码失败：${String(err)}`, hex: "#EF4444", textColor: "#FFFFFF" });
    } finally {
      if (lastSessionIdRef.current === sid) setRedacting(false);
    }
  }, [selection, session, redacting, redactCats, selectionToPhysical, viewportW, viewportH, showToast]);

  const handleCopySelection = useCallback(async () => {
    const composeStart = performance.now();
    const built = await buildCompositeExportIfNeeded(false);
    const composeUs = Math.round((performance.now() - composeStart) * 1000);
    if (!built) return;
    const isNested = layerStackRef.current.length > 0;
    const curDepth = nestDepth;

    const dispatch = performance.now();
    let stagedDataUrl: string | null = null;
    if (built.binary && session) {
      stagedDataUrl = await invoke<string | null>("copy_annotated_bytes", built.binary.bytes, {
        headers: {
          "x-session-id": String(session.id),
          "x-compose-us": String(composeUs),
          "x-format": built.binary.format,
          "x-width": String(built.binary.width),
          "x-height": String(built.binary.height),
          "x-keep-nested": isNested ? "1" : "0",
        },
      });
    } else if (built.pngBase64) {
      stagedDataUrl = await invoke<string | null>("copy_annotated_png", {
        sessionId: session?.id,
        pngBase64: built.pngBase64,
        keepOverlayForNest: isNested,
      });
    } else {
      stagedDataUrl = await invoke<string | null>("copy_selection_image", {
        sessionId: session?.id,
        ...built.exportPhys,
        keepOverlayForNest: isNested,
      });
    }

    captureTiming("copy-roundtrip", dispatch);
    if (session?.id !== lastSessionIdRef.current) return;
    if (isNested) {
      const stagedItem: StagedClipItem | undefined = stagedDataUrl
        ? {
            id: `stage-${Date.now()}`,
            depth: curDepth,
            dataUrl: stagedDataUrl,
            sizeText: `${built.exportPhys.width}×${built.exportPhys.height}`,
          }
        : undefined;
      restorePreviousLayer(
        {
          text: `第 ${curDepth} 层 已复制并收入待选框（退出后自动显示）· 返回上层`,
          hex: "#8B5CF6",
          textColor: "#F8FAFC",
        },
        stagedItem
      );
      return;
    }

    setSelection(null);
    setStagedClips([]);
    rgbaRef.current = null;
  }, [buildCompositeExportIfNeeded, nestDepth, restorePreviousLayer, session]);

  const savingSession = useRef(0);
  const saveSelection = useCallback(async (choosePath: boolean) => {
    if (!session || session.id !== lastSessionIdRef.current || savingSession.current === session.id) return;
    const sessionId = session.id;
    savingSession.current = sessionId;
    try {
      const composeStart = performance.now();
      const built = await buildCompositeExportIfNeeded(true);
      const composeUs = Math.round((performance.now() - composeStart) * 1000);
      if (!built) return;
      let customPath: string | null = null;
      if (choosePath) {
        customPath = await saveDialog({
          defaultPath: `YeahShot_${Date.now()}.png`,
          filters: [{ name: "PNG 图像", extensions: ["png"] }],
        });
        if (!customPath || sessionId !== lastSessionIdRef.current) return;
      }
      const isNested = layerStackRef.current.length > 0;
      const dispatch = performance.now();
      if (built.binary) {
        const headers: Record<string, string> = {
          "x-session-id": String(sessionId),
          "x-compose-us": String(composeUs),
          "x-format": built.binary.format,
          "x-width": String(built.binary.width),
          "x-height": String(built.binary.height),
        };
        if (customPath) {
          headers["x-custom-path-b64"] = encodeUtf8Base64(customPath);
        }
        await invoke("save_annotated_bytes", built.binary.bytes, { headers });
      } else if (built.pngBase64) {
        await invoke("save_annotated_png", { sessionId, customPath, pngBase64: built.pngBase64 });
      } else {
        await invoke("save_selection_image", { sessionId, customPath, ...built.exportPhys });
      }
      captureTiming("save-roundtrip", dispatch);
      if (sessionId !== lastSessionIdRef.current) return;
      if (isNested) {
        restorePreviousLayer({
          text: `第 ${nestDepth} 层 ${choosePath ? "已另存" : "截图已保存"} · 已返回上层`,
          hex: "#10B981",
          textColor: "#F8FAFC",
        });
        return;
      }
      setSelection(null);
      setStagedClips([]);
      rgbaRef.current = null;
    } catch (error) {
      if (sessionId === lastSessionIdRef.current) {
        showToast({ text: `保存失败，请重试：${String(error)}`, hex: "#EF4444", textColor: "#FFFFFF" });
      }
    } finally {
      if (savingSession.current === sessionId) savingSession.current = 0;
    }
  }, [session, buildCompositeExportIfNeeded, nestDepth, restorePreviousLayer, showToast]);

  const handleQuickSave = useCallback(() => saveSelection(false), [saveSelection]);
  const handleSaveAs = useCallback(() => saveSelection(true), [saveSelection]);

  const handlePinSelection = useCallback(async () => {
    if (!selection || !session) return;

    const built = await buildCompositePngIfNeeded(); if(!built)return;
    const targetPhys = built.exportPhys;
    const isNested = layerStackRef.current.length > 0;
    const curDepth = nestDepth;

    await invoke("create_pin_window", {
      sessionId: session?.id,
      kind: "image",
      x: targetPhys.x,
      y: targetPhys.y,
      width: targetPhys.width,
      height: targetPhys.height,
      cornerRadius: radiusPx,
      annotatedPngBase64: built?.pngBase64 ?? null,
      blocks: null,
      translations: null,
      colorInfo: null,
    });

    if (session?.id !== lastSessionIdRef.current) return;
    if (isNested) {
      restorePreviousLayer({
        text: `第 ${curDepth} 层 已钉选至桌面（不占剪贴板）· 返回上层`,
        hex: "#8B5CF6",
        textColor: "#F8FAFC",
      });
      return;
    }

    setSelection(null);
    setStagedClips([]);
    rgbaRef.current = null;
  }, [
    selection,
    session,
    mode,

    nestDepth,
    restorePreviousLayer,
    radiusPx,
    buildCompositePngIfNeeded,
    selectionToPhysical,
  ]);

  // Direction C: 1-click export of the live in-place translated image (1:1 physical pixels!)

  // Direction A: 0ms Multi-Region Collect (adds current selection to Staged Tray & lets you drag next region!)
  const handleCollectClip = useCallback(async () => {
    const built = await buildCompositePngIfNeeded();
    if (!built) return;
    try {
      const dto = await invoke<{ id: string; width: number; height: number }>(
        "stage_selection_clip",
        {
          sessionId: session?.id,
          ...built.exportPhys,
          annotatedPngBase64: built.pngBase64,
        }
      );
      if (session?.id !== lastSessionIdRef.current) return;
      setCollectedCount((n) => n + 1);
      setSelection(null);
      resetAnnotationState();
      setToolbarTip(null);
      showToast({
        text: `已收入收集箱 (${dto.width}×${dto.height}) · 继续框选或 Esc 拼图`,
        hex: "#8B5CF6",
        textColor: "#F8FAFC",
      });
    } catch (err) {
      showToast({ text: `收集失败：${String(err)}`, hex: "#EF4444", textColor: "#FFFFFF" });
    }
  }, [buildCompositePngIfNeeded, resetAnnotationState, showToast, session]);

  // Precomputed sorted logical magnetic guide edges (windows, viewports, panels, visual cards, monitors)
  const magneticGuides = useMemo(() => {
    if (!session || session.width <= 0 || session.height <= 0) {
      return { xs: [] as number[], ys: [] as number[] };
    }
    const sx = viewportW / session.width;
    const sy = viewportH / session.height;
    const xSet = new Set<number>();
    const ySet = new Set<number>();
    for (const w of session.detectedWindows) {
      xSet.add(Math.round(w.x * sx));
      xSet.add(Math.round((w.x + w.width) * sx));
      ySet.add(Math.round(w.y * sy));
      ySet.add(Math.round((w.y + w.height) * sy));
    }
    for (const m of session.monitors) {
      xSet.add(Math.round(m.x * sx));
      xSet.add(Math.round((m.x + m.width) * sx));
      ySet.add(Math.round(m.y * sy));
      ySet.add(Math.round((m.y + m.height) * sy));
    }
    return {
      xs: Array.from(xSet).sort((a, b) => a - b),
      ys: Array.from(ySet).sort((a, b) => a - b),
    };
  }, [session, viewportW, viewportH]);

  const snapEdgeToGuides = useCallback((val: number, guides: number[], threshold = 7): {
    snapped: number;
    guide: number | null;
  } => {
    let best = val;
    let bestDist = threshold + 1;
    let bestGuide: number | null = null;
    for (let i = 0; i < guides.length; i++) {
      const g = guides[i];
      const d = Math.abs(g - val);
      if (d < bestDist) {
        bestDist = d;
        best = g;
        bestGuide = g;
      }
      if (g > val + threshold) break;
    }
    return { snapped: best, guide: bestGuide };
  }, []);

  // Global window mouse listeners for cross-monitor drag with zero sticky cursor + 7px magnetic edge snapping
  const finalizeDrag = useCallback(() => {
    const drag = dragRef.current;
    if (!drag) return;
    dragRef.current = null;
    setIsDragging(false);
    setActiveSnapGuides({ x: null, y: null });

    // Apply any background region updates that were deferred while selection lock was active
    const deferred = deferredRegionsRef.current;
    if (deferred) {
      deferredRegionsRef.current = null;
      if (deferred.sessionId === lastSessionIdRef.current) {
        setSession((prev) =>
          prev && prev.id === deferred.sessionId
            ? { ...prev, detectedWindows: deferred.regions }
            : prev
        );
      }
    }

    if (drag.kind === "create" && !drag.movedEnough) {
      if (drag.snapCandidate) {
        const snappedRect = physRectToLogical(drag.snapCandidate);
        setSelection(snappedRect);
        if(mode==="ocr")void runOcrOnly(snappedRect);else if (mode === "translate") {
          void runTranslation(snappedRect);
        }
      } else {
        setSelection(null);
      }
      return;
    }

    setSelection((prev) => {
      if (!prev || prev.width < MIN_SELECTION_PX || prev.height < MIN_SELECTION_PX) {
        return null;
      }
      if(mode==="ocr"&&drag.kind==="create")void runOcrOnly(prev);else if (mode === "translate" && drag.kind === "create") {
        void runTranslation(prev);
      }
      return prev;
    });
  }, [mode, physRectToLogical, runTranslation]);

  const physSelRef = useRef<{ x: number; y: number; width: number; height: number } | null>(null);
  physSelRef.current = physSel;
  const selectionStateRef = useRef<LogicalRect | null>(null);
  selectionStateRef.current = selection;
  const modeStateRef = useRef<CaptureMode>(mode);
  modeStateRef.current = mode;
  const samplingStateRef = useRef<boolean>(sampling);
  samplingStateRef.current = sampling;
  const evaluateAimStackRef = useRef<(pxX: number, pxY: number) => DetectedWindow[]>(() => []);

  const cursorMonitorRect = useMemo(
    () =>
      findMonitorRectForPoint(
        session?.monitors ?? [],
        session?.width ?? 1,
        session?.height ?? 1,
        viewportW,
        viewportH,
        monitorAnchorCss.x,
        monitorAnchorCss.y
      ),
    [session, viewportW, viewportH, monitorAnchorCss.x, monitorAnchorCss.y]
  );
  const cursorMonitorRectRef = useRef<LogicalRect>(cursorMonitorRect);
  cursorMonitorRectRef.current = cursorMonitorRect;

  useEffect(() => {
    const syncMonitorAnchorIfChanged = (cssX: number, cssY: number) => {
      const s = sessionRef.current;
      if (!s || s.monitors.length <= 1) return;
      const nextMon = findMonitorRectForPoint(
        s.monitors,
        s.width || 1,
        s.height || 1,
        viewportW,
        viewportH,
        cssX,
        cssY
      );
      const curMon = cursorMonitorRectRef.current;
      if (
        nextMon.x !== curMon.x ||
        nextMon.y !== curMon.y ||
        nextMon.width !== curMon.width ||
        nextMon.height !== curMon.height
      ) {
        setMonitorAnchorCss({ x: cssX, y: cssY });
      }
    };

    const flushPointerFrame = () => {
      rafMoveRef.current = null;
      const pt = pendingPointerRef.current;
      if (!pt) return;
      pendingPointerRef.current = null;

      const pxX = toPhysX(pt.x);
      const pxY = toPhysY(pt.y);
      liveCursorPxRef.current = { x: pxX, y: pxY };
      syncMonitorAnchorIfChanged(pt.x, pt.y);

      const drag = dragRef.current;
      if (!drag) {
        // Imperatively update isolated Magnifier / Crosshair / Coordinates layer (0 root React renders!)
        const curSelPhys = physSelRef.current;
        magnifierRef.current?.updatePointer(
          pt.x,
          pt.y,
          pxX,
          pxY,
          curSelPhys ? { width: curSelPhys.width, height: curSelPhys.height } : null
        );

        // Only wake React root when aiming AND the snapped region stack actually changed!
        if (
          !selectionStateRef.current &&
          modeStateRef.current !== "color_picker" &&
          !samplingStateRef.current
        ) {
          const nextStack = evaluateAimStackRef.current(pxX, pxY);
          const nextSig = snapRegionSig(nextStack);
          if (nextSig !== hoveredSigRef.current) {
            setAimCursorPx({ x: pxX, y: pxY });
          }
        }
        return;
      }

      if ((pt.buttons & 1) === 0) {
        finalizeDrag();
        return;
      }

      const dx = pt.x - drag.startX;
      const dy = pt.y - drag.startY;
      const o = drag.origRect;

      if (drag.kind === "create") {
        if (!drag.movedEnough && Math.hypot(dx, dy) >= 5) {
          drag.movedEnough = true;
        }
        if (!drag.movedEnough) {
          magnifierRef.current?.updatePointer(pt.x, pt.y, pxX, pxY, null);
          return;
        }

        const x = Math.min(drag.startX, pt.x);
        const y = Math.min(drag.startY, pt.y);
        const width = Math.abs(pt.x - drag.startX);
        const height = Math.abs(pt.y - drag.startY);
        const nextRect = { x, y, width, height };
        const nextPhys = width >= MIN_SELECTION_PX && height >= MIN_SELECTION_PX
          ? selectionToPhysical(nextRect)
          : null;
        magnifierRef.current?.updatePointer(
          pt.x,
          pt.y,
          pxX,
          pxY,
          nextPhys ? { width: nextPhys.width, height: nextPhys.height } : null
        );
        setSelection(nextRect);
        return;
      }

      if (drag.kind === "move") {
        let nx = clamp(o.x + dx, 0, Math.max(0, viewportW - o.width));
        let ny = clamp(o.y + dy, 0, Math.max(0, viewportH - o.height));
        let gx: number | null = null;
        let gy: number | null = null;
        if (!pt.altKey && magneticGuides.xs.length > 0) {
          const sl = snapEdgeToGuides(nx, magneticGuides.xs, 7);
          const sr = snapEdgeToGuides(nx + o.width, magneticGuides.xs, 7);
          if (
            sl.guide !== null &&
            (sr.guide === null || Math.abs(sl.guide - nx) <= Math.abs(sr.guide - (nx + o.width)))
          ) {
            nx = clamp(sl.snapped, 0, Math.max(0, viewportW - o.width));
            gx = sl.guide;
          } else if (sr.guide !== null) {
            nx = clamp(sr.snapped - o.width, 0, Math.max(0, viewportW - o.width));
            gx = sr.guide;
          }

          const st = snapEdgeToGuides(ny, magneticGuides.ys, 7);
          const sb = snapEdgeToGuides(ny + o.height, magneticGuides.ys, 7);
          if (
            st.guide !== null &&
            (sb.guide === null || Math.abs(st.guide - ny) <= Math.abs(sb.guide - (ny + o.height)))
          ) {
            ny = clamp(st.snapped, 0, Math.max(0, viewportH - o.height));
            gy = st.guide;
          } else if (sb.guide !== null) {
            ny = clamp(sb.snapped - o.height, 0, Math.max(0, viewportH - o.height));
            gy = sb.guide;
          }
        }
        const nextRect = { x: nx, y: ny, width: o.width, height: o.height };
        const nextPhys = selectionToPhysical(nextRect);
        magnifierRef.current?.updatePointer(
          pt.x,
          pt.y,
          pxX,
          pxY,
          { width: nextPhys.width, height: nextPhys.height }
        );
        setActiveSnapGuides((prev) => (prev.x === gx && prev.y === gy ? prev : { x: gx, y: gy }));
        setSelection(nextRect);
        return;
      }

      let left = o.x;
      let top = o.y;
      let right = o.x + o.width;
      let bottom = o.y + o.height;
      let gx: number | null = null;
      let gy: number | null = null;

      if (drag.kind.includes("w")) {
        left = clamp(o.x + dx, 0, right - MIN_SELECTION_PX);
        if (!pt.altKey) {
          const s = snapEdgeToGuides(left, magneticGuides.xs, 7);
          if (s.guide !== null && s.snapped <= right - MIN_SELECTION_PX) {
            left = s.snapped;
            gx = s.guide;
          }
        }
      }
      if (drag.kind.includes("e")) {
        right = clamp(o.x + o.width + dx, left + MIN_SELECTION_PX, viewportW);
        if (!pt.altKey) {
          const s = snapEdgeToGuides(right, magneticGuides.xs, 7);
          if (s.guide !== null && s.snapped >= left + MIN_SELECTION_PX) {
            right = s.snapped;
            gx = s.guide;
          }
        }
      }
      if (drag.kind.includes("n")) {
        top = clamp(o.y + dy, 0, bottom - MIN_SELECTION_PX);
        if (!pt.altKey) {
          const s = snapEdgeToGuides(top, magneticGuides.ys, 7);
          if (s.guide !== null && s.snapped <= bottom - MIN_SELECTION_PX) {
            top = s.snapped;
            gy = s.guide;
          }
        }
      }
      if (drag.kind.includes("s")) {
        bottom = clamp(o.y + o.height + dy, top + MIN_SELECTION_PX, viewportH);
        if (!pt.altKey) {
          const s = snapEdgeToGuides(bottom, magneticGuides.ys, 7);
          if (s.guide !== null && s.snapped >= top + MIN_SELECTION_PX) {
            bottom = s.snapped;
            gy = s.guide;
          }
        }
      }

      const nextRect = { x: left, y: top, width: right - left, height: bottom - top };
      const nextPhys = selectionToPhysical(nextRect);
      magnifierRef.current?.updatePointer(
        pt.x,
        pt.y,
        pxX,
        pxY,
        { width: nextPhys.width, height: nextPhys.height }
      );
      setActiveSnapGuides((prev) => (prev.x === gx && prev.y === gy ? prev : { x: gx, y: gy }));
      setSelection(nextRect);
    };

    const onWinMouseMove = (e: MouseEvent) => {
      // C/T can run before the next animation frame. Keep sampling current
      // even when a completed selection has no pointer-following UI.
      const point = {
        x: e.clientX,
        y: e.clientY,
        buttons: e.buttons,
        altKey: e.altKey,
      };
      liveCursor.current = point;
      if (staticSelection.current && !dragRef.current) return;
      pendingPointerRef.current = point;
      if (rafMoveRef.current === null) {
        rafMoveRef.current = window.requestAnimationFrame(flushPointerFrame);
      }
    };

    const onWinMouseUp = () => {
      if (rafMoveRef.current !== null) {
        window.cancelAnimationFrame(rafMoveRef.current);
        flushPointerFrame();
      }
      finalizeDrag();
    };
    const onWinBlur = () => {
      if (dragRef.current) finalizeDrag();
    };

    window.addEventListener("mousemove", onWinMouseMove);
    window.addEventListener("mouseup", onWinMouseUp);
    window.addEventListener("blur", onWinBlur);
    return () => {
      if (rafMoveRef.current !== null) {
        window.cancelAnimationFrame(rafMoveRef.current);
        rafMoveRef.current = null;
      }
      window.removeEventListener("mousemove", onWinMouseMove);
      window.removeEventListener("mouseup", onWinMouseUp);
      window.removeEventListener("blur", onWinBlur);
    };
  }, [finalizeDrag, viewportW, viewportH, magneticGuides, snapEdgeToGuides, toPhysX, toPhysY, selectionToPhysical]);

  // Selection controls follow the selection, even across displays. Resume
  // cursor rendering before paint when monitor-relative UI becomes visible.
  const staticSelection = useRef(false);
  React.useLayoutEffect(() => {
    const freeze = !sampling&&!!selection && mode !== "color_picker" && !isDragging &&
      !toast && nestDepth === 1 && !stagedClips.length && !!session;
    if (staticSelection.current && !freeze) {
      const cx = liveCursor.current.x;
      const cy = liveCursor.current.y;
      const pxX = toPhysX(cx);
      const pxY = toPhysY(cy);
      liveCursorPxRef.current = { x: pxX, y: pxY };
      setMonitorAnchorCss({ x: cx, y: cy });
      setAimCursorPx({ x: pxX, y: pxY });
      const curSel = physSelRef.current;
      magnifierRef.current?.updatePointer(
        cx,
        cy,
        pxX,
        pxY,
        curSel ? { width: curSel.width, height: curSel.height } : null
      );
    }
    staticSelection.current = freeze;
  }, [sampling,selection, mode, isDragging, toast, nestDepth, stagedClips.length, session, toPhysX, toPhysY]);

  const cursorPxX = aimCursorPx.x;
  const cursorPxY = aimCursorPx.y;

  // Build Z-order-aware parent-child region stack at cursor (innermost card/viewport -> window -> monitor)
  const regionsAt = useCallback((cursorPxX:number, cursorPxY:number):DetectedWindow[] => {
    if (!session) return [];

    const covering = session.detectedWindows.filter(
      (w) =>
        cursorPxX >= w.x &&
        cursorPxX < w.x + w.width &&
        cursorPxY >= w.y &&
        cursorPxY < w.y + w.height
    );
    if (covering.length === 0) return [];

    // Restrict non-monitor candidates to the topmost foreground window Z-order so covered apps never bleed through
    let minZ = Infinity;
    for (const w of covering) {
      if (w.kind !== "monitor") {
        const z = w.zOrder ?? 0;
        if (z < minZ) minZ = z;
      }
    }

    const filtered = covering.filter(
      (w) => w.kind === "monitor" || (w.zOrder ?? 0) === minZ
    );

    const kindRank = (k?: string) => {
      switch (k) {
        case "viewport":
          return 60;
        case "panel":
          return 45;
        case "card":
          return 35;
        case "window":
          return 25;
        case "taskbar":
          return 20;
        case "monitor":
          return 10;
        default:
          return 5;
      }
    };

    const deduped: DetectedWindow[] = [];
    for (const cand of filtered) {
      const idx = deduped.findIndex(
        (ex) =>
          Math.abs(ex.x - cand.x) <= 6 &&
          Math.abs(ex.y - cand.y) <= 6 &&
          Math.abs(ex.x + ex.width - (cand.x + cand.width)) <= 6 &&
          Math.abs(ex.y + ex.height - (cand.y + cand.height)) <= 6
      );
      if (idx === -1) {
        deduped.push(cand);
      } else if (cand.source === "grid" || (deduped[idx].source !== "grid" &&
                 kindRank(cand.kind) > kindRank(deduped[idx].kind))) {
        deduped[idx] = cand;
      }
    }

    // Sort strictly from smallest (innermost card/viewport) to largest (enclosing window -> monitor)
    deduped.sort((a, b) => a.width * a.height - b.width * b.height);
    // Prefer a confirmed card over a smaller child control or single-line UIA text fragment.
    // Tab/wheel can still reach the child and all enclosing windows.
    const cardIndex = deduped.findIndex((c, idx) => {
      if (c.source !== "visual" || c.kind !== "card") return false;
      const hasAlignedPeer = session.detectedWindows.some(
        (peer) =>
          peer.kind === "card" &&
          peer.source === "visual" &&
          peer.zOrder === c.zOrder &&
          Math.abs(c.y - peer.y) <= 3 &&
          Math.abs(c.height - peer.height) <= 4 &&
          (peer.x + peer.width <= c.x || c.x + c.width <= peer.x)
      );
      if (hasAlignedPeer) return true;
      // Standalone visual card (e.g., chat bubble): prefer over thin/fragment UIA text lines inside it
      return (
        idx > 0 &&
        deduped.slice(0, idx).every(
          (inner) =>
            inner.source === "uia" &&
            (inner.kind !== "card" || inner.height < 28 || inner.width / Math.max(1, inner.height) > 9)
        )
      );
    });
    // An aligned dashboard column may itself contain a smaller chat card.
    if (cardIndex > 0 && !deduped.slice(0, cardIndex).some(c => c.source === "visual" && c.kind === "card"))
      deduped.unshift(...deduped.splice(cardIndex,1));
    const pixels=rgbaRef.current;
    if (pixels && frameReadyId===session.id) {
      const local=localCard(pixels,session.width,session.height,cursorPxX,cursorPxY,
        session.scaleFactor || 1, Number.isFinite(minZ) ? minZ : 0);
      if (local) {
        // Keep the larger UIA group containing the label available via Tab/wheel.
        const duplicate=deduped.findIndex(c=>Math.abs(c.x-local.x)<=3 && Math.abs(c.y-local.y)<=3 &&
          Math.abs(c.width-local.width)<=4 && Math.abs(c.height-local.height)<=4);
        if (duplicate < 0 || deduped[duplicate].source !== "grid") {
          if (duplicate >= 0) deduped.splice(duplicate, 1);
          deduped.unshift({...local, source:"local"});
        }
      }
    }
    // A tile in a repeated image grid is the default target, even over a
    // detailed thumbnail. Keep its inner controls available via Tab/wheel.
    const tile = deduped.findIndex(c => c.source === "grid");
    if (tile > 0) deduped.unshift(...deduped.splice(tile, 1));
    return deduped;
  }, [session,frameReadyId]);
  earlySelection.current=([id,x,y,width,height])=>{
    if(id!==session?.id||frameReadyId!==id||lastSessionIdRef.current!==id||selection||dragRef.current)return;
    const rect=width<4&&height<4?regionsAt(x,y)[0]:{x,y,width,height};
    if(!rect)return;
    const logical=physRectToLogical(rect,session);
    if(logical.width<MIN_SELECTION_PX||logical.height<MIN_SELECTION_PX)return;
    setSelection(logical);
    if(mode==="ocr")void runOcrOnly(logical);
    if(mode==="translate")void runTranslation(logical);
  };
  // Stage 5 Snap Hysteresis:
  // 1) A confirmed local/visual/grid card stays locked while inside or within a 6px border hysteresis margin
  //    (unless the cursor clearly entered a distinct sibling card/grid).
  // 2) While mousedown drag hasn't exceeded the 5px manual drag threshold, lock the mousedown snap candidate!
  const lastCard = useRef<{id:number;card:DetectedWindow}|null>(null);
  const computeAimStack = useCallback(
    (pxX: number, pxY: number): DetectedWindow[] => {
      if (!session || selection || mode === "color_picker") return [];
      if (isDragging && dragRef.current?.kind === "create" && !dragRef.current.movedEnough) {
        return dragRef.current.snapCandidate ? [dragRef.current.snapCandidate] : [];
      }
      const stack = regionsAt(pxX, pxY);
      const previous = lastCard.current;
      if (!previous || previous.id !== session.id) return stack;
      const c = previous.card;
      const insideStrict =
        pxX >= c.x && pxY >= c.y && pxX < c.x + c.width && pxY < c.y + c.height;
      const HYST = 6;
      const insideHysteresis =
        pxX >= c.x - HYST &&
        pxY >= c.y - HYST &&
        pxX < c.x + c.width + HYST &&
        pxY < c.y + c.height + HYST;
      if (
        !insideHysteresis ||
        stack.some((w) => w.kind !== "monitor" && (w.zOrder ?? 0) !== (c.zOrder ?? 0))
      ) {
        return stack;
      }
      // If a confirmed grid tile owns this pixel, grid wins when inside strict bounds
      if (stack[0]?.source === "grid") {
        return stack;
      }
      // Outside strict bounds (in 6px hysteresis band): yield immediately if cursor entered a sibling card
      if (
        !insideStrict &&
        stack[0] &&
        (stack[0].kind === "card" || stack[0].source === "local") &&
        (Math.abs(stack[0].x - c.x) > 4 || Math.abs(stack[0].y - c.y) > 4)
      ) {
        return stack;
      }
      if (c.source === "local" || !insideStrict) {
        const same = stack.findIndex(
          (w) =>
            Math.abs(w.x - c.x) <= 3 &&
            Math.abs(w.y - c.y) <= 3 &&
            Math.abs(w.width - c.width) <= 4 &&
            Math.abs(w.height - c.height) <= 4
        );
        if (same >= 0) stack.splice(same, 1);
        stack.unshift(c);
      }
      return stack;
    },
    [session, selection, mode, isDragging, regionsAt]
  );
  evaluateAimStackRef.current = computeAimStack;

  const hoveredStack = useMemo(
    () => computeAimStack(cursorPxX, cursorPxY),
    [computeAimStack, cursorPxX, cursorPxY]
  );
  React.useLayoutEffect(()=>{
    hoveredSigRef.current = snapRegionSig(hoveredStack);
    const card=hoveredStack[0];
    lastCard.current=session && card && (card.source==="local" || card.source==="visual" || card.source==="grid")
      ? {id:session.id,card} : null;
  },[session,hoveredStack]);

  // Keep the selected object, not its index: the list changes as pixels
  // and accessibility results arrive, even if the pointer hardly moves.
  const choiceIndex = snapChoice ? hoveredStack.findIndex(c =>
    c.zOrder === snapChoice.zOrder && Math.abs(c.x-snapChoice.x)<=3 &&
    Math.abs(c.y-snapChoice.y)<=3 && Math.abs(c.width-snapChoice.width)<=4 &&
    Math.abs(c.height-snapChoice.height)<=4) : -1;
  const activeSnapIdx = Math.max(0, choiceIndex);
  useEffect(() => { if (choiceIndex < 0) setSnapChoice(null); }, [choiceIndex]);
  useEffect(() => { setSnapChoice(null); }, [session?.id]);
  const cycleSnap = useCallback((direction: number, wrap: boolean) => {
    const n = hoveredStack.length;
    if (!n) return;
    const next = activeSnapIdx + direction;
    setSnapChoice(hoveredStack[wrap ? (next+n)%n : clamp(next,0,n-1)]);
  }, [hoveredStack, activeSnapIdx]);
  const hoveredWindow = hoveredStack[activeSnapIdx] ?? null;

  const handleUndo = useCallback(() => {
    setShapes((prev) => {
      if (prev.length === 0) return prev;
      const last = prev[prev.length - 1];
      setRedoStack((r) => [...r, last]);
      return prev.slice(0, -1);
    });
  }, []);

  const handleRedo = useCallback(() => {
    setRedoStack((prev) => {
      if (prev.length === 0) return prev;
      const last = prev[prev.length - 1];
      setShapes((s) => [...s, last]);
      return prev.slice(0, -1);
    });
  }, []);

  const handleTriggerNested = useCallback(() => {
    void invoke("trigger_nested_capture_cmd").catch((err) => {
      showToast({ text: `嵌套截屏失败：${String(err)}`, hex: "#EF4444", textColor: "#FFFFFF" });
    });
  }, [showToast]);

  const handleStartStitch = useCallback(
    async (stitchMode: "scroll1d" | "pan2d") => {
      if (!selection || !session) return;
      const phys = selectionToPhysical(selection);
      if (phys.width < 80 || phys.height < 80) {
        showToast({
          text: "选区过小，请框选至少 80×80 px 的滚动或地图区域",
          hex: "#F59E0B",
          textColor: "#0F172A",
        });
        return;
      }
      try {
        await invoke("start_stitch_session", {
          mode: stitchMode,
          x: phys.x,
          y: phys.y,
          width: phys.width,
          height: phys.height,
        });
        if (session.id !== lastSessionIdRef.current) return;
        setSelection(null);
        setStagedClips([]);
        layerStackRef.current = [];
        rgbaRef.current = null;
      } catch (err) {
        showToast({ text: `启动拼接失败：${String(err)}`, hex: "#EF4444", textColor: "#FFFFFF" });
      }
    },
    [selection, session, selectionToPhysical, showToast]
  );

  const handleStartGif = useCallback(async () => {
    if (!selection || !session) return;
    const phys = selectionToPhysical(selection);
    if (phys.width < 60 || phys.height < 60) {
      showToast({
        text: "选区过小，请框选至少 60×60 px 的 GIF 录屏区域",
        hex: "#F59E0B",
        textColor: "#0F172A",
      });
      return;
    }
    try {
      await invoke("start_gif_session", {
        x: phys.x,
        y: phys.y,
        width: phys.width,
        height: phys.height,
      });
      if (session.id !== lastSessionIdRef.current) return;
      setSelection(null);
      setStagedClips([]);
      layerStackRef.current = [];
      rgbaRef.current = null;
    } catch (err) {
      showToast({ text: `启动 GIF 录屏失败：${String(err)}`, hex: "#EF4444", textColor: "#FFFFFF" });
    }
  }, [selection, session, selectionToPhysical, showToast]);

  // Keyboard shortcuts
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (!session) return;
      if(e.key==="Escape"&&(peek!==null||lockedGroup!==null)){e.preventDefault();resetPeek();return}
      if(sampling){if(e.key==="Escape")sample(false);return}
      if(e.key==="Escape"&&(watermarkOpen||menu)){e.preventDefault();setWatermarkOpen(false);setMenu(null);return}
      if (frameLoad.current && e.key !== "Escape") return;
      // Do not hijack typing inside annotation text box
      if (
        document.activeElement instanceof HTMLSelectElement ||
        document.activeElement instanceof HTMLInputElement ||
        document.activeElement instanceof HTMLTextAreaElement
      ) {
        return;
      }

      if (session.nestedHotkey && formatKeyEventToShortcut(e)?.toLowerCase() === session.nestedHotkey.toLowerCase()) {
        e.preventDefault();
        e.stopPropagation();
        if (!e.repeat) handleTriggerNested();
        return;
      }

      if (e.code === "Space" && inPlaceActive) {
        e.preventDefault();
        if (!e.repeat) setSpacePeeking(true);
        return;
      }

      if (e.key === "Escape") {
        e.preventDefault();
        if (e.repeat) return;
        if(menu){setMenu(null);return}
        if (watermarkOpen) {
          setWatermarkOpen(false);
          return;
        }
        if (inPlaceActive && mode === "screenshot") {
          void invoke("cancel_translation").catch(() => {});
          clearInPlaceTranslation();
          return;
        }

        if (annotationTool !== "none") {
          setAnnotationTool("none");
          return;
        }
        void closeOverlay();
        return;
      }

      if (e.key === "Tab" && (!selection || mode === "color_picker")) {
        e.preventDefault();
        if (mode !== "color_picker" && !selection && hoveredStack.length > 1) {
          cycleSnap(e.shiftKey ? -1 : 1, true);
          return;
        }
        setSampleSize((prev) => nextSampleSize(prev));
        return;
      }

      if (e.key === "Shift" && !e.repeat && (!selection||mode==="color_picker")) {
        setColorFormat((prev) => {
          const next = nextColorFormat(prev);
          void invoke("update_color_format", { format: next });
          return next;
        });
        return;
      }

      if ((e.key === "b" || e.key === "B") && !e.ctrlKey && !e.metaKey && !e.altKey) {
        if (selection && mode !== "color_picker" && mode !== "translate") {
          e.preventDefault();
          void handleCollectClip();
        }
        return;
      }

      if ((e.key === "t" || e.key === "T") && !e.ctrlKey && !e.metaKey && !e.altKey) {
        if (mode === "color_picker") {
          e.preventDefault();
          void handlePinColorSwatch();
          return;
        }
        if (inPlaceActive && inPlaceBlocks.length > 0) {
          e.preventDefault();
          void handlePinInPlace();
          return;
        }
        if (selection) {
          e.preventDefault();
          void handlePinSelection();
          return;
        }
      }

      if ((e.key === "c" || e.key === "C") && !e.ctrlKey && !e.metaKey && !e.altKey) {
        e.preventDefault();
        void handlePickColor();
        return;
      }

      if ((e.ctrlKey || e.metaKey) && (e.key === "z" || e.key === "Z") && !e.shiftKey) {
        if (shapes.length > 0) {
          e.preventDefault();
          handleUndo();
        }
        return;
      }

      if (
        (e.ctrlKey || e.metaKey) &&
        (e.key === "y" || e.key === "Y" || (e.shiftKey && (e.key === "z" || e.key === "Z")))
      ) {
        if (redoStack.length > 0) {
          e.preventDefault();
          handleRedo();
        }
        return;
      }

      if ((e.ctrlKey || e.metaKey) && (e.key === "c" || e.key === "C")) {
        if (inPlaceActive && inPlaceBlocks.length > 0) {
          e.preventDefault();
          void handleCopyInPlaceText();
          return;
        }
        if (selection) {
          e.preventDefault();
          void handleCopySelection();
        }
        return;
      }

      if ((e.ctrlKey || e.metaKey) && (e.key === "s" || e.key === "S")) {
        if (selection) {
          e.preventDefault();
          if (e.shiftKey) {
            void handleSaveAs();
          } else {
            void handleQuickSave();
          }
        }
        return;
      }

      if (e.key === "Enter" && selection) {
        e.preventDefault();
        if (mode === "translate") {

            void runTranslation(selection);

        } else {
          void handleCopySelection();
        }
        return;
      }

      if (
        selection &&
        annotationTool === "none" &&
        ["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"].includes(e.key)
      ) {
        e.preventDefault();
        const step = e.shiftKey ? 10 : 1;
        const resizeEdge = e.ctrlKey || e.metaKey;
        setSelection((prev) => {
          if (!prev) return prev;
          let { x, y, width, height } = prev;
          if (resizeEdge) {
            if (e.key === "ArrowUp") height -= step;
            if (e.key === "ArrowDown") height += step;
            if (e.key === "ArrowLeft") width -= step;
            if (e.key === "ArrowRight") width += step;
            width = clamp(width, MIN_SELECTION_PX, Math.max(MIN_SELECTION_PX, viewportW - x));
            height = clamp(height, MIN_SELECTION_PX, Math.max(MIN_SELECTION_PX, viewportH - y));
            return { x, y, width, height };
          }
          if (e.key === "ArrowUp") y -= step;
          if (e.key === "ArrowDown") y += step;
          if (e.key === "ArrowLeft") x -= step;
          if (e.key === "ArrowRight") x += step;
          x = clamp(x, 0, Math.max(0, viewportW - width));
          y = clamp(y, 0, Math.max(0, viewportH - height));
          return { x, y, width, height };
        });
      }
    };

    const onKeyUp = (e: KeyboardEvent) => {
      if (e.code === "Space") setSpacePeeking(false);
    };
    const onBlur = () => setSpacePeeking(false);

    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("keyup", onKeyUp);
    window.addEventListener("blur", onBlur);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("keyup", onKeyUp);
      window.removeEventListener("blur", onBlur);
    };
  }, [
    session,
    selection,
    mode,
    inPlaceActive,
    inPlaceBlocks,
    clearInPlaceTranslation,
    handleCopyInPlaceText,
    handlePinInPlace,

    hoveredStack.length, cycleSnap,

    annotationTool,
    sampling,watermarkOpen,menu,peek,lockedGroup,
    shapes.length,
    redoStack.length,
    viewportW,
    viewportH,
    closeOverlay,

    showToast,
    handleCollectClip,
    handlePickColor,
    handlePinColorSwatch,
    handlePinSelection,
    handleCopySelection,

    handleQuickSave,
    handleSaveAs,
    handleUndo,
    handleRedo,
    handleTriggerNested,
    runTranslation,
  ]);

  const onBackdropMouseDown = (e: React.MouseEvent) => {
    // Right clicks are handled once by onContextMenu, after child controls.
    if (e.button !== 0 || toast || frameLoad.current) return;

    if (mode === "color_picker") {
      void handlePickColor();
      return;
    }

    resetAnnotationState();
    clearInPlaceTranslation();

    const rect: LogicalRect = { x: e.clientX, y: e.clientY, width: 0, height: 0 };
    dragRef.current = {
      kind: "create",
      startX: e.clientX,
      startY: e.clientY,
      origRect: rect,
      snapCandidate: hoveredWindow,
      movedEnough: false,
    };
    setIsDragging(true);
  };

  const startHandleDrag = (dir: HandleDir, e: React.MouseEvent) => {
    e.stopPropagation();
    if (e.button !== 0 || !selection || annotationTool !== "none") return;
    if (inPlaceActive) {
      void invoke("cancel_translation").catch(() => {});
      clearInPlaceTranslation();
    }

    dragRef.current = {
      kind: dir,
      startX: e.clientX,
      startY: e.clientY,
      origRect: { ...selection },
      snapCandidate: null,
      movedEnough: true,
    };
    setIsDragging(true);
  };

  const onOverlayWheel = (e: React.WheelEvent) => {
    if (mode === "color_picker") {
      setSampleSize((prev) => nextSampleSize(prev));
      e.stopPropagation();
      return;
    }
    if (!selection) {
      if (e.altKey) {
        setSampleSize((prev) => nextSampleSize(prev));
        e.stopPropagation();
        return;
      }
      if (hoveredStack.length > 1) {
        cycleSnap(e.deltaY < 0 ? 1 : -1, false);
        e.stopPropagation();
      }
    }
  };

  const selectionMonitorRect = useMemo(() => {
    if (!selection) return cursorMonitorRect;
    return findMonitorRectForPoint(
      session?.monitors ?? [],
      session?.width ?? 1,
      session?.height ?? 1,
      viewportW,
      viewportH,
      selection.x + selection.width * 0.5,
      selection.y + selection.height
    );
  }, [selection, session, viewportW, viewportH, cursorMonitorRect]);

  // True when selection's monitor is on the right side of a multi-monitor setup (so panel prefers Left > Right)

  const nextStepNumber = useMemo(() => {
    let maxStep = stepBaseOffset;
    for (const s of shapes) {
      if (s.tool === "step" && (s.stepNumber ?? 0) > maxStep) {
        maxStep = s.stepNumber ?? 0;
      }
    }
    return maxStep + 1;
  }, [shapes, stepBaseOffset]);

  const MAIN_BAR_H = 52;
  const SEC_BAR_H = 44;
  const BAR_GAP = 8;
  const hasSecondaryBar=annotationTool!=="none"||watermarkOpen||menu==="long"
  const maxBar=Math.max(240,selectionMonitorRect.width-24)
  const capsuleEstW=Math.min(mainWidth,maxBar)
  const currentTool=watermarkOpen?remembered[4]:annotationTool==="select"?lastTool.current:annotationTool==="none"||annotationTool==="spotlight"?"rect":annotationTool
  const chosenGroup=menu==="long"||!hasSecondaryBar?-1:slots.findIndex(group=>group.some(key=>key===currentTool))
  const preview=lockedGroup??peek
  const longOpen=menu==="long"||preview===-1
  const activeGroup=preview??chosenGroup
  const anchorX=buttonX
  let subLeft=clamp(anchorX-subWidth/2,selectionMonitorRect.x+12,Math.max(selectionMonitorRect.x+12,selectionMonitorRect.x+selectionMonitorRect.width-subWidth-12))
  const showSub=preview!==null||hasSecondaryBar&&(menu==="long"||slots[activeGroup]?.length>1||shapes.length>0||redoStack.length>0)
  const hasProperties=preview===null&&(watermarkOpen||(annotationTool!=="none"&&annotationTool!=="select"&&menu!=="long"))
  const totalBarH=MAIN_BAR_H+(Number(showSub)+Number(hasProperties))*(BAR_GAP+SEC_BAR_H)+(showSub?4:0)
  let propLeft=clamp(showSub?subLeft:anchorX-36,selectionMonitorRect.x+12,selectionMonitorRect.x+selectionMonitorRect.width-propWidth-12)

  const anchorRect = selection;
  let capsuleLeft = 0;
  let capsuleTop = 0;
  let capsuleBelow = true;
  if (anchorRect && physSel) {
    capsuleLeft = clamp(
      anchorRect.x + anchorRect.width - capsuleEstW,
      selectionMonitorRect.x + 12,
      Math.max(
        selectionMonitorRect.x + 12,
        selectionMonitorRect.x + selectionMonitorRect.width - capsuleEstW - 12
      )
    );
    const monTop = selectionMonitorRect.y + 12;
    const monBottom = selectionMonitorRect.y + selectionMonitorRect.height - 12;
    const belowAnchorY = anchorRect.y + anchorRect.height + 10;
    const spaceBelow = monBottom - belowAnchorY;
    const spaceAbove = anchorRect.y - 10 - monTop;

    // Anchor the main row independently of how many property rows are open.
    let mainY=spaceBelow>=MAIN_BAR_H ? belowAnchorY :
      spaceAbove>=MAIN_BAR_H ? anchorRect.y-10-MAIN_BAR_H :
      clamp(belowAnchorY,monTop,Math.max(monTop,monBottom-MAIN_BAR_H))
    const extra=2*(BAR_GAP+SEC_BAR_H)+4
    if(spaceBelow<MAIN_BAR_H && spaceAbove<MAIN_BAR_H){
      const rightEdge=selectionMonitorRect.x+selectionMonitorRect.width-12
      const side=anchorRect.x+anchorRect.width+10
      const before=anchorRect.x-10-capsuleEstW
      if(side+capsuleEstW<=rightEdge||before>=selectionMonitorRect.x+12){
        capsuleLeft=side+capsuleEstW<=rightEdge?side:before
        mainY=clamp(anchorRect.y,monTop,Math.max(monTop,monBottom-MAIN_BAR_H-extra))
        subLeft=clamp(subLeft,capsuleLeft,Math.max(capsuleLeft,rightEdge-subWidth))
        propLeft=clamp(propLeft,capsuleLeft,Math.max(capsuleLeft,rightEdge-propWidth))
      }
    }
    const below=monBottom-mainY-MAIN_BAR_H,above=mainY-monTop
    capsuleBelow=below>=extra && (spaceBelow>=MAIN_BAR_H||above<extra) || (above<extra&&below>above)
    capsuleTop=mainY-(capsuleBelow?0:totalBarH-MAIN_BAR_H)
  }

  const showBtnTip = (text: string, e: React.MouseEvent<HTMLElement>) => {
    const r = e.currentTarget.getBoundingClientRect();
    const above = !capsuleBelow || r.top > selectionMonitorRect.y + 48;
    setToolbarTip({
      text,
      x: clamp(r.left + r.width * 0.5, selectionMonitorRect.x + 84, selectionMonitorRect.x + selectionMonitorRect.width - 84),
      y: above ? r.top - 8 : r.bottom + 8,
      above,
    });
  };
  const hideBtnTip = () => setToolbarTip(null);

  const nestTheme={surfaceRing:"",tintBg:"",divider:"bg-white/18",activeBtn:"bg-sky-500 text-white",activePill:"bg-sky-500/85 text-white",swatchRing:"ring-sky-400",sliderAccent:"accent-sky-400",badgeBg:"bg-white/10 text-white border-white/20",badgeLabel:"第 "+nestDepth+" 层"};

  const badgeAbove = selection ? selection.y - selectionMonitorRect.y >= 34 : true;
  const showMagnifier =
    Boolean(session) &&
    !toast &&
    (sampling || mode === "color_picker" || !selection || isDragging);

  const snappedLogical = hoveredWindow ? physRectToLogical(hoveredWindow) : null;

  // Meet the 45-degree point of the arc. Keep the drag target above the mask.
  const arcOffset=(exportInfo?.expanded?0:cornerCss*(1-Math.SQRT1_2))-5
  const handles: { dir: HandleDir; style: React.CSSProperties; cursor: string }[] = [
    { dir: "nw", style: { left: arcOffset, top: arcOffset }, cursor: "nwse-resize" },
    { dir: "n", style: { left: "50%", top: -5, transform: "translateX(-50%)" }, cursor: "ns-resize" },
    { dir: "ne", style: { right: arcOffset, top: arcOffset }, cursor: "nesw-resize" },
    { dir: "e", style: { right: -5, top: "50%", transform: "translateY(-50%)" }, cursor: "ew-resize" },
    { dir: "se", style: { right: arcOffset, bottom: arcOffset }, cursor: "nwse-resize" },
    { dir: "s", style: { left: "50%", bottom: -5, transform: "translateX(-50%)" }, cursor: "ns-resize" },
    { dir: "sw", style: { left: arcOffset, bottom: arcOffset }, cursor: "nesw-resize" },
    { dir: "w", style: { left: -5, top: "50%", transform: "translateY(-50%)" }, cursor: "ew-resize" },
  ];

  const isFramePainted =
    nestDepth > 1 ? frameReadyId > 0 : Boolean(session) && frameReadyId === session?.id;

  return (
    <div
      className={`relative h-screen w-screen overflow-hidden select-none cursor-crosshair ${
        isFramePainted ? "opacity-100" : "opacity-0"
      }`}
      onMouseDownCapture={e=>{
        if(!sampling)return;
        e.preventDefault();e.stopPropagation()
        if(e.button===0&&session&&rgbaRef.current){
          const i=4*(toPhysY(e.clientY)*session.width+toPhysX(e.clientX))
          const hex="#"+Array.from(rgbaRef.current.slice(i,i+3),v=>v.toString(16).padStart(2,"0")).join("")
          chooseColor(hex)
          localStorage.setItem("ys.colors",[...new Set([hex,...(localStorage.getItem("ys.colors")?.split(",")??[])])].slice(0,5).join(","))
          sample(false)
        }
      }}
      onContextMenuCapture={e=>{if(sampling){e.preventDefault();e.stopPropagation();sample(false)}}}
      onMouseDown={onBackdropMouseDown}
      onWheel={onOverlayWheel}
      onContextMenu={(e) => {
        e.preventDefault();
        void closeOverlay();
      }}
    >
      {/* 1:1 physical-pixel unified virtual-desktop frozen backdrop */}
      <canvas
        ref={bgCanvasRef}
        className="pointer-events-none fixed inset-0 h-screen w-screen"
        style={{ imageRendering: "-webkit-optimize-contrast" }}
        data-frame-id={frameReadyId}
      />

      {mode !== "color_picker" && !selection && !snappedLogical && (
        <div className="pointer-events-none fixed inset-0 bg-slate-950/36" />
      )}

      {/* Tri-Engine Smart Region Snap Highlight (Isolated Memoized Layer) */}
      {mode !== "color_picker" && !selection && snappedLogical && hoveredWindow && (
        <SmartSnapHighlightLayer
          hoveredWindow={hoveredWindow}
          snappedLogical={snappedLogical}
          stackDepth={hoveredStack.length}
          activeSnapIdx={activeSnapIdx}
          isFullMonitorLike={
            hoveredWindow.kind === "monitor" ||
            Boolean(
              session?.monitors.some(
                (m) =>
                  hoveredWindow.width >= m.width * 0.96 &&
                  hoveredWindow.height >= m.height * 0.92 &&
                  Math.abs(hoveredWindow.x - m.x) < m.width * 0.05 &&
                  Math.abs(hoveredWindow.y - m.y) < m.height * 0.08
              )
            )
          }
        />
      )}

      {/* 7px Magnetic Edge Snap Alignment Guide Lines (active while moving/resizing selection) */}
      {isDragging && activeSnapGuides.x !== null && (
        <div
          className="pointer-events-none fixed inset-y-0 z-35 w-px border-l border-dashed border-cyan-300 shadow-[0_0_8px_rgba(34,211,238,0.8)]"
          style={{ left: activeSnapGuides.x }}
        />
      )}
      {isDragging && activeSnapGuides.y !== null && (
        <div
          className="pointer-events-none fixed inset-x-0 z-35 h-px border-t border-dashed border-cyan-300 shadow-[0_0_8px_rgba(34,211,238,0.8)]"
          style={{ top: activeSnapGuides.y }}
        />
      )}

      {/* Active Selection Frame + Smart Auto-Luminance Outside Frosted Mask */}
      {mode !== "color_picker" && selection && (
        <>
          {(() => {
            const maskStyle: React.CSSProperties =
              outsideMaskActive
                ? {
                    backgroundColor: backdropIsLight
                      ? `rgba(255, 255, 255, ${backdropOpacity})`
                      : `rgba(8, 12, 22, ${backdropOpacity})`,
                    backdropFilter: "blur(10px)",
                    WebkitBackdropFilter: "blur(10px)",
                  }
                : {
                    backgroundColor:

                        "rgba(2, 6, 23, 0.46)",
                  };
            return (
              <>
                <div
                  className="pointer-events-none fixed inset-x-0 top-0"
                  style={{ height: selection.y, ...maskStyle }}
                />
                <div
                  className="pointer-events-none fixed inset-x-0 bottom-0"
                  style={{ top: selection.y + selection.height, ...maskStyle }}
                />
                <div
                  className="pointer-events-none fixed left-0"
                  style={{
                    top: selection.y,
                    height: selection.height,
                    width: selection.x,
                    ...maskStyle,
                  }}
                />
                <div
                  className="pointer-events-none fixed right-0"
                  style={{
                    top: selection.y,
                    height: selection.height,
                    left: selection.x + selection.width,
                    ...maskStyle,
                  }}
                />
              </>
            );
          })()}

          {/* WYSIWYG Expanded Export Boundary Preview Frame when outside annotations/border active */}
          {exportInfo?.expanded && (
            <div
              className={`pointer-events-none fixed z-18 rounded-lg border border-dashed ${
                backdropIsLight ? "border-slate-900/45" : "border-sky-300/60"
              }`}
              style={{
                left: exportInfo.rect.x,
                top: exportInfo.rect.y,
                borderRadius:cornerCss,
                width: exportInfo.rect.width,
                height: exportInfo.rect.height,
              }}
            >
              <div className="ys-capture-badge absolute -top-6 left-0 whitespace-nowrap rounded-md bg-slate-950/85 px-2 py-0.5 font-mono text-[10px] text-sky-300 shadow backdrop-blur-md">
                扩展导出 {selectionToPhysical(exportInfo.rect).width} ×{" "}
                {selectionToPhysical(exportInfo.rect).height} px（
                {backdropMode === "auto"
                  ? backdropIsLight
                    ? "浅色"
                    : "深色"
                  : backdropMode === "light"
                    ? "纯白批注边"
                    : "纯黑批注边"}
                ）
              </div>
            </div>
          )}

          {/* ZERO geometry CSS transition so selection tracks mouse 1:1 with zero 200ms lag! */}
          <div
            className={`fixed z-20 ${

                outsideMaskActive
                  ? backdropIsLight
                    ? "border border-slate-900/20 shadow-[0_12px_36px_rgba(15,23,42,0.28)]"
                    : "border border-white/25 shadow-[0_12px_38px_rgba(0,0,0,0.62)]"
                  : nestDepth === 2
                    ? "border-2 border-violet-400 shadow-[0_0_0_1px_rgba(15,23,42,0.55),0_0_16px_rgba(167,139,250,0.45)]"
                    : nestDepth >= 3
                      ? "border-2 border-amber-400 shadow-[0_0_0_1px_rgba(15,23,42,0.55),0_0_16px_rgba(251,191,36,0.45)]"
                      : "border-[1.5px] border-sky-400 shadow-[0_0_0_1px_rgba(15,23,42,0.55)]"
            }`}
            style={{
              left: selection.x,
              top: selection.y,
              width: selection.width,
              height: selection.height,
              borderRadius:exportInfo?.expanded?0:cornerCss,
              cursor:
                annotationTool !== "none" ? "default" : "move",
            }}
            onMouseDown={(e) => {
              if (annotationTool === "none")
                startHandleDrag("move", e);
              else e.stopPropagation();
            }}
            onDoubleClick={(e) => {
              e.stopPropagation();
              if (annotationTool === "none")
                void handleCopySelection();
            }}
          >
            {physSel&&!isDragging&&!inPlaceActive&&annotationTool==="none"&&Math.min(selection.width,selection.height)>=44&&
              (["tl","tr","bl","br"] as const).map(corner=>
                <CornerGrip key={corner} corner={corner} value={radiusPx} max={maxCorner} scale={cornerScale} set={setCornerPx}/>)}
            {/* Single-line HUD badge */}
            {physSel && (
              <div
                className="ys-capture-badge pointer-events-none absolute left-0 z-30 flex w-max items-center gap-2 whitespace-nowrap rounded-lg border border-white/15 bg-slate-950/88 px-2.5 py-1 font-mono text-[11px] text-slate-100 shadow-lg backdrop-blur-md"
                style={{
                  left:clamp(badgeAbove?selection.x:selection.width>=250?selection.x+selection.width/2-85:
                    selection.x+selection.width+190<=selectionMonitorRect.x+selectionMonitorRect.width?selection.x+selection.width+10:selection.x-184,
                    selectionMonitorRect.x+4,selectionMonitorRect.x+selectionMonitorRect.width-184)-selection.x,
                  ...(badgeAbove?{bottom:"calc(100% + 6px)"}:{top:6})
                }}
              >
                <span>
                  {physSel.width} × {physSel.height}
                </span>
                {!isDragging&&!inPlaceActive&&<CornerInput value={radiusPx} max={maxCorner} set={setCornerPx}/>}
                {inPlaceActive && (
                  <>
                    <span className="text-slate-500">|</span>
                    {inPlacePhase === "ocr" ? (
                      <span className="flex items-center gap-1 font-sans text-sky-300">
                        <Loader2 className="h-3 w-3 animate-spin" />
                        识别中…
                      </span>
                    ) : inPlacePhase === "translating" ? (
                      <span className="flex items-center gap-1 font-sans text-sky-300">
                        <Loader2 className="h-3 w-3 animate-spin" />
                        译文中 {inPlaceDoneIds.length}/{inPlaceBlocks.length} 段 · {inPlaceMeta?.provider || "翻译中"}
                      </span>
                    ) : inPlacePhase === "error" ? (
                      <span className="font-sans text-rose-300">
                        翻译异常：{inPlaceError}
                      </span>
                    ) : (
                      <span className="font-sans text-emerald-300">
                        {spacePeeking || inPlaceShowOriginal
                          ? "透视原图（松开空格恢复译文）"
                          : `✓ ${inPlaceBlocks.length} 段${inPlaceMeta?.lang ? ` → ${inPlaceMeta.lang}` : ""} · ${inPlaceMeta?.provider || "已翻译"}${inPlaceMeta?.ms ? ` · ${(inPlaceMeta.ms / 1000).toFixed(1)}s` : ""}`}
                      </span>
                    )}
                  </>
                )}
              </div>
            )}

            {/* In-place overlay translated text blocks (1:1 aligned to original screenshot text; Space peeks original) */}
            {inPlaceActive && physSel && inPlaceBlocks.length > 0 && (
              <div
                className={`pointer-events-none absolute inset-0 z-10 overflow-hidden transition-opacity duration-100 ${
                  inPlaceShowOriginal || spacePeeking ? "opacity-0" : "opacity-100"
                }`}
              >
                {inPlaceBlocks.map((b) => {
                  const text = (inPlaceTr[b.id] ?? "").trim();
                  const isWaiting = !text && inPlacePhase === "translating";
                  const scaleY = selection.height / Math.max(1, physSel.height);
                  const scaleX = selection.width / Math.max(1, physSel.width);
                  const padCss = 2;
                  const leftCss = clamp(b.x * scaleX - padCss, 0, Math.max(0, selection.width - 8));
                  const topCss = clamp(b.y * scaleY - padCss, 0, Math.max(0, selection.height - 8));
                  const widthCss = clamp(
                    b.width * scaleX + padCss * 2 + 4,
                    16,
                    Math.max(16, selection.width - leftCss)
                  );
                  const heightCss = clamp(
                    b.height * scaleY + padCss * 2,
                    12,
                    Math.max(12, selection.height - topCss)
                  );
                  const complexDark =
                    b.bgColor.startsWith("#") && parseInt(b.bgColor.slice(1, 3), 16) < 128;
                  const bgStyle = b.isComplexBg
                    ? complexDark
                      ? "rgba(15, 23, 42, 0.92)"
                      : "rgba(248, 250, 252, 0.95)"
                    : b.bgColor;
                  const display = text || b.rawText;
                  const len = Math.max(1, display.length);
                  const cjkRatio =
                    (display.match(/[\u4E00-\u9FFF\u3040-\u30FF]/g)?.length ?? 0) / len;
                  const origPx = Math.max(
                    10,
                    (b.fontSizePx ?? b.avgLineHeightPx * 0.66) * scaleY
                  );
                  const estSize = Math.sqrt(
                    Math.max(64, widthCss * heightCss) / (len * (0.58 + cjkRatio * 0.42) * 1.32)
                  );
                  const fontCss = clamp(
                    Math.min(origPx * (cjkRatio > 0.35 ? 0.94 : 1.0), Math.floor(estSize + 1)),
                    9,
                    44
                  );
                  return (
                    <div
                      key={b.id}
                      className="absolute overflow-hidden rounded-[3px] px-[2px]"
                      style={{
                        left: leftCss,
                        top: topCss,
                        width: widthCss,
                        minHeight: heightCss,
                        maxHeight: Math.max(heightCss, selection.height - topCss),
                        backgroundColor: bgStyle,
                        backdropFilter: b.isComplexBg ? "blur(8px)" : undefined,
                        color: b.textColor,
                        fontSize: `${fontCss}px`,
                        fontWeight: b.fontWeight ?? 400,
                        lineHeight: b.lineCount > 1 ? 1.2 : 1.15,
                        fontFamily: '"Segoe UI", "Microsoft YaHei UI", sans-serif',
                        display: "flex",
                        alignItems: b.lineCount > 1 ? "flex-start" : "center",
                        wordBreak: "break-word",
                        whiteSpace: "pre-wrap",
                      }}
                    >
                      {isWaiting ? (
                        <span className="inline-block h-[0.85em] w-3/4 animate-pulse rounded bg-current opacity-25" />
                      ) : (
                        <span>{display}</span>
                      )}
                    </div>
                  );
                })}
              </div>
            )}

            {/* 8 Resize handles */}
            {annotationTool === "none" &&
              handles.map((h) => (
                <div
                  key={h.dir}
                  data-resize={h.dir}
                  className="absolute h-2.5 w-2.5 rounded-full border border-sky-300 bg-white shadow"
                  style={{ ...h.style, cursor: h.cursor }}
                  onMouseDown={(e) => startHandleDrag(h.dir, e)}
                />
              ))}
          </div>

          {cornerCss>0&&<svg className={"pointer-events-none fixed "+(annotationTool==="none"?"z-[19]":"z-[31]")} style={{
            left:exportInfo?.rect.x??selection.x, top:exportInfo?.rect.y??selection.y,
            width:exportInfo?.rect.width??selection.width,height:exportInfo?.rect.height??selection.height
          }}>
            <defs><mask id="ys-cut">
              <rect width="100%" height="100%" fill="white"/>
              <rect width="100%" height="100%" rx={cornerCss} fill="black"/>
            </mask></defs>
            <rect width="100%" height="100%" mask="url(#ys-cut)" fill="rgba(2,6,23,.46)"/>

          </svg>}
          {/* Mount Full-Viewport Annotation Layer when annotating, shapes exist, or watermark is enabled */}
          {(annotationTool !== "none" || shapes.length > 0 || watermarkConfig.enabled) && (
              <AnnotationLayer
                viewportWidth={viewportW}
                viewportHeight={viewportH}
                selection={selection}
                onOutsideChange={setDraftOutside} activeTool={annotationTool}
                color={annotationColor} textBgEnabled={textBg} textBgRadiusRatio={radius} spotlight={spotlight}
                strokeWidth={annotationTool==="text"?textSize:annotationStroke}
                nextStepNumber={nextStepNumber}
                activeEmoji={activeEmoji}
                cardAt={(x,y)=>{
                  if(!session) return null;
                  const card = regionsAt(x*session.width/viewportW,y*session.height/viewportH)
                    .find(w=>w.kind==="card");
                  return card ? physRectToLogical(card) : null;
                }}
                snapPoint={(x,y)=>({
                  x:snapEdgeToGuides(x,magneticGuides.xs).snapped,
                  y:snapEdgeToGuides(y,magneticGuides.ys).snapped
                })}
                loupeZoom={loupeZoom}
                loupeShape={loupeShape}
                eraserRadius={eraserRadius}
                watermark={watermarkConfig} watermarkRect={exportInfo?.rect}
                shapes={shapes}
                onAddShape={(s) => {
                  setShapes((prev) => [...prev, s]);
                  setRedoStack([]);
                }}
                onUpdateShape={(id, updater) => {
                  setShapes((prev) => prev.map((s) => (s.id === id ? updater(s) : s)));
                }}
                onDeleteShape={(id) => {
                  setShapes((prev) => {
                    const target = prev.find((s) => s.id === id);
                    if (target) setRedoStack((r) => [...r, target]);
                    return prev.filter((s) => s.id !== id);
                  });
                }}
                onCommitEraser={(s) => void handleCommitEraser(s)}
                rgba={rgbaRef.current}
                frameWidth={session?.width ?? 0}
                frameHeight={session?.height ?? 0}
              />
            )}
        </>
      )}

      {/* Nested Layer Visual Frame & Top Depth Indicator (L2 Violet / L3 Amber) */}
      {session && nestDepth > 1 && !preparingNested && (
        <>
          <div
            className={`pointer-events-none fixed inset-0 z-35 ${
              nestDepth === 2
                ? "ring-[3px] ring-inset ring-violet-400/80 shadow-[inset_0_0_28px_rgba(139,92,246,0.35)]"
                : "ring-[3px] ring-inset ring-amber-400/85 shadow-[inset_0_0_28px_rgba(245,158,11,0.35)]"
            }`}
          />
          <div
            className="fixed z-50 -translate-x-1/2"
            style={{
              left: cursorMonitorRect.x + cursorMonitorRect.width / 2,
              top: cursorMonitorRect.y + 14,
            }}
            onMouseDown={(e) => e.stopPropagation()}
          >
            <div
              className={`flex items-center gap-2.5 whitespace-nowrap rounded-full border px-3.5 py-1.5 text-xs font-medium shadow-2xl backdrop-blur-md ${
                nestDepth === 2
                  ? "border-violet-300/60 bg-violet-950/88 text-violet-100"
                  : "border-amber-300/65 bg-amber-950/90 text-amber-100"
              }`}
            >
              <Layers className="h-3.5 w-3.5" />
              <span>
                第 {nestDepth} 层{nestDepth >= 3 ? "（已达上限）" : ""}
              </span>
              <span className="opacity-50">|</span>
              <span className="text-[11px] opacity-85">复制/保存/钉选后自动返回上层</span>
              <button
                type="button"
                onClick={() => void closeOverlay()}
                className="ml-1 flex items-center gap-1 rounded-full bg-white/15 px-2 py-0.5 text-[11px] hover:bg-white/25"
              >
                <CornerUpLeft className="h-3 w-3" />
                <span>返回上层</span>
              </button>
            </div>
          </div>
        </>
      )}

      {/* Nested Clipboard Staging Strip (resolves clipboard conflict when returning from L2/L3 to L1) */}
      {session && stagedClips.length > 0 && !preparingNested && (
        <div
          className="ys-capture-badge fixed z-50 flex items-center gap-2 rounded-2xl border border-violet-300/35 bg-slate-950/85 p-2 text-xs text-slate-100 shadow-2xl backdrop-blur-md"
          style={{
            left: cursorMonitorRect.x + 16,
            top: cursorMonitorRect.y + 16,
          }}
          onMouseDown={(e) => e.stopPropagation()}
        >
          <div className="flex flex-col px-1">
            <span className="text-[10px] font-semibold text-violet-300">收集箱</span>
            <span className="text-[10px] text-slate-400">点缩略图随时重复制</span>
          </div>
          {stagedClips.map((clip) => (
            <button
              key={clip.id}
              type="button"
              onClick={async () => {
                await invoke("copy_staged_png", { pngBase64: clip.dataUrl });
                showToast({
                  text: `已重新复制 第 ${clip.depth} 层 暂存图 (${clip.sizeText})`,
                  hex: "#8B5CF6",
                  textColor: "#F8FAFC",
                });
              }}
              className="group relative overflow-hidden rounded-lg border border-white/20 bg-black/50 transition hover:border-violet-400"
              title={`点击重新复制 第 ${clip.depth} 层 截图 (${clip.sizeText}) 到剪贴板`}
            >
              <img src={clip.dataUrl} alt="" className="h-10 w-16 object-cover" />
              <span className="absolute bottom-0.5 left-0.5 rounded bg-violet-600/90 px-1 font-mono text-[9px] text-white">
                L{clip.depth}
              </span>
            </button>
          ))}
          <button
            type="button"
            onClick={() => setStagedClips([])}
            className="rounded-full p-1 text-slate-400 hover:bg-white/10 hover:text-white"
            title="清空收集箱"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      )}

      {/* Top mode hint pill */}
      {session && !selection && !toast && !preparingNested && nestDepth === 1 && (
        <div
          className="pointer-events-none fixed z-30 -translate-x-1/2"
          style={{
            left: cursorMonitorRect.x + cursorMonitorRect.width / 2,
            top: cursorMonitorRect.y + 20,
          }}
        >
          <div className="flex items-center gap-2.5 whitespace-nowrap rounded-full border border-white/25 bg-slate-950/76 px-4 py-1.5 text-xs text-slate-100 shadow-xl backdrop-blur-md">
            <span className="inline-block h-2 w-2 rounded-full bg-sky-400" />
            <span className="font-medium">
              {mode === "translate"
                ? "截图翻译：单击吸附窗口或拖拽框选（支持跨屏）"
                : mode === "color_picker"
                  ? "精准取色：单击/C 复制 · T 钉选色卡 · Tab/滚轮切 1×1/3×3/5×5"
                  : "普通截图：单击吸附窗口或拖拽框选（支持跨屏）"}
            </span>
            <span className="text-slate-500">|</span>
            <span className="text-slate-300">
              滚轮切换选区 · Alt 自由调整{session.nestedHotkey && ` · ${session.nestedHotkey} 嵌套`} · C 取色 · Esc 取消
            </span>
          </div>
        </div>
      )}

      {/* In-Place Overlay Translation Capsule Bar */}
      {selection &&
        physSel &&
        !isDragging &&
        !toast &&
        inPlaceActive && (() => {
          const barW = 580;
          const barH = 44;
          const monLeft = selectionMonitorRect.x;
          const monRight = selectionMonitorRect.x + selectionMonitorRect.width;
          const monTop = selectionMonitorRect.y;
          const monBottom = selectionMonitorRect.y + selectionMonitorRect.height;
          const left = clamp(
            selection.x + selection.width * 0.5 - barW * 0.5,
            monLeft + 10,
            Math.max(monLeft + 10, monRight - barW - 10)
          );
          const belowY = selection.y + selection.height + 10;
          const aboveY = selection.y - barH - 10;
          const top =
            belowY + barH <= monBottom - 8
              ? belowY
              : aboveY >= monTop + 8
                ? aboveY
                : Math.max(monTop + 8, monBottom - barH - 10);
          const showingOrig = inPlaceShowOriginal || spacePeeking;
          const ready = inPlaceBlocks.length > 0 && inPlacePhase === "done";
          return (
            <div
              data-ys-tools
              className="fixed z-40"
              style={{ left, top }}
              onMouseDown={(e) => e.stopPropagation()}
            >
              <LiquidGlassSurface
                tier={effectiveGlassTier}
                cropTexture
                bgRgba={rgbaRef.current}
                bgWidth={session?.width}
                bgHeight={session?.height}
                rect={{ x: left, y: top, width: barW, height: barH }}
                viewportWidth={viewportW}
                viewportHeight={viewportH}
                className="ys-inplace-tools rounded-2xl border border-white/20 shadow-2xl"
              >
                <div data-ys-actions className="flex h-[44px] items-center gap-1 whitespace-nowrap px-2.5 text-xs text-slate-100">
                  <button
                    type="button"
                    onClick={() => setInPlaceShowOriginal((v) => !v)}
                    disabled={inPlaceBlocks.length === 0}
                    title="切换原图/译文（按住空格可瞬时透视原图）"
                    aria-pressed={showingOrig}
                    className={`flex items-center gap-1.5 rounded-xl px-2.5 py-1.5 transition disabled:opacity-40 ${
                      showingOrig
                        ? "bg-amber-500/25 text-amber-100"
                        : "hover:bg-white/15 text-slate-100"
                    }`}
                  >
                    {showingOrig ? <EyeOff size={14} /> : <Eye size={14} />}
                    <span>{showingOrig ? "原图" : "译文"}</span>
                  </button>

                  <button
                    type="button"
                    onClick={handleDetachInPlace}
                    title="打开结果"
                    className="flex items-center gap-1.5 rounded-xl bg-sky-500/20 px-2.5 py-1.5 text-sky-100 transition hover:bg-sky-500/35"
                  >
                    <Scissors size={14} />
                    <span>分词</span>
                  </button>

                  <span className="mx-0.5 h-4 w-px bg-white/15" />

                  <button
                    type="button"
                    disabled={inPlaceBlocks.length === 0}
                    onClick={() => void handleCopyInPlaceText()}
                    title={showingOrig ? "复制原文 (Ctrl+C)" : "复制译文 (Ctrl+C)"}
                    className="flex items-center gap-1 rounded-xl px-2 py-1.5 transition hover:bg-white/15 disabled:opacity-40"
                  >
                    <Copy size={14} />
                    <span>{showingOrig ? "复制原文" : "复制译文"}</span>
                  </button>

                  <button
                    type="button"
                    disabled={!ready}
                    onClick={() => void handleCopyInPlaceImage()}
                    title="复制译图"
                    className="flex items-center gap-1 rounded-xl px-2 py-1.5 transition hover:bg-white/15 disabled:opacity-40"
                  >
                    <ImageIcon size={14} />
                    <span>复制译图</span>
                  </button>

                  <button
                    type="button"
                    disabled={inPlaceBlocks.length === 0}
                    onClick={() => void handlePinInPlace()}
                    title="钉图 (T)"
                    className="flex items-center gap-1 rounded-xl px-2 py-1.5 transition hover:bg-white/15 disabled:opacity-40"
                  >
                    <Pin size={14} />
                    <span>钉选</span>
                  </button>

                  <button
                    type="button"
                    disabled={inPlacePhase === "ocr" || inPlacePhase === "translating"}
                    onClick={() => void runTranslation(selection, undefined, session ?? undefined, { useLlm: true })}
                    title="使用已配置的大模型进行 AI 精翻"
                    className="flex items-center gap-1 rounded-xl px-2 py-1.5 text-violet-200 transition hover:bg-violet-500/25 disabled:opacity-40"
                  >
                    <Sparkles size={14} />
                    <span>AI 精翻</span>
                  </button>

                  <button
                    type="button"
                    disabled={!ready}
                    onClick={() => void handleSaveInPlaceImage()}
                    title="保存译图为 PNG"
                    className="flex h-7 w-7 items-center justify-center rounded-xl transition hover:bg-white/15 disabled:opacity-40"
                  >
                    <Download size={14} />
                  </button>

                  <button
                    type="button"
                    onClick={() => void closeOverlay()}
                    title="关闭 (Esc)"
                    data-ys-terminal
                    className="flex h-7 w-7 items-center justify-center rounded-xl text-rose-400 transition hover:bg-rose-500/20"
                  >
                    <X size={15} strokeWidth={2.6} />
                  </button>
                </div>
              </LiquidGlassSurface>
            </div>
          );
        })()}

      {/* Screenshot Capsule Toolbar (only shown in non-translate, non-OCR screenshot mode) */}
      {selection &&
        physSel &&
        !isDragging &&
        !toast &&
        !inPlaceActive &&
        !sampling&&mode !== "color_picker" && (() => {
          const barTop=capsuleBelow?capsuleTop:capsuleTop+totalBarH-MAIN_BAR_H
          const subTop=barTop+(capsuleBelow?60:-52)+(showSub?(capsuleBelow?4:-4):0),propTop=subTop+(showSub?(capsuleBelow?52:-52):0)
          const above=capsuleTop-selectionMonitorRect.y-16,below=selectionMonitorRect.y+selectionMonitorRect.height-capsuleTop-totalBarH-16
          const desired=menu==="color"?280:110
          const down=below>=desired&&(capsuleBelow||above<desired)||above<desired&&below>above
          const menuHeight=Math.max(0,Math.min(desired,down?below:above))
          const menuTop=down?capsuleTop+totalBarH+8:capsuleTop-menuHeight-8
          // The arrow and body share the same glass texture and outline.
          const tip=clamp(anchorX-subLeft,18,subWidth-18)
          const top=capsuleBelow?6:0, bottom=top+SEC_BAR_H+2
          const outline=`M16 ${top} ${capsuleBelow?`H${tip-6} l6 -6 6 6`:""} H${subWidth-16} q16 0 16 16 V${bottom-16} q0 16 -16 16 ${capsuleBelow?"":`H${tip+6} l-6 6 -6 -6`} H16 q-16 0 -16 -16 V${top+16} q0 -16 16 -16 Z`
          const secondaryBarEl = showSub ? (
            <LiquidGlassSurface
              tier={effectiveGlassTier}
              cropTexture bgRgba={rgbaRef.current}
              bgWidth={session?.width}
              bgHeight={session?.height}
              rect={{
                x: subLeft,
                y: subTop-top,
                width: subWidth,
                height: SEC_BAR_H+8,
              }}
              viewportWidth={viewportW}
              viewportHeight={viewportH}
              className="ys-sub-glass"
              style={{clipPath:"path('"+outline+"')",paddingTop:top+1,paddingBottom:7-top,paddingInline:1}}
            >
              <div data-ys-actions
                className={`flex h-[44px] max-w-full overflow-x-auto items-center gap-1.5 whitespace-nowrap px-3 text-xs text-slate-100 ${nestTheme.tintBg}`}
              >
{longOpen?<>
 <button className="flex items-center gap-2 rounded-xl px-3 py-1.5 hover:bg-white/15" onClick={()=>{resetPeek();setMenu(null);void handleStartStitch("scroll1d")}}><ScrollText size={16}/>滚动截图</button>
 <button className="flex items-center gap-2 rounded-xl px-3 py-1.5 hover:bg-white/15" onClick={()=>{resetPeek();setMenu(null);void handleStartStitch("pan2d")}}><MapIcon size={16}/>全景截图</button>
 </>:<>
 {activeGroup>=0&&slots[activeGroup].length>1&&slots[activeGroup].map(key=>{
   const [Icon,label]=toolDefs[key]
   return <button key={key} aria-label={label} aria-pressed={key==="watermark"?watermarkConfig.enabled:currentTool===key} title={label} className="relative flex shrink-0 items-center gap-2 rounded-xl px-3 py-1.5 hover:bg-white/15 aria-pressed:bg-sky-500"
   onClick={()=>pickTool(activeGroup,key,false)} onContextMenu={key==="watermark"?toggleMark:undefined}><Icon className="size-4"/>{label}{key==="watermark"&&watermarkConfig.enabled&&<i className="absolute right-0 top-0 h-2 w-2 animate-pulse rounded-full bg-emerald-400"/>}</button>
 })}
 {(shapes.length>0||redoStack.length>0)&&<>{activeGroup>=0&&slots[activeGroup].length>1&&<span className="h-4 w-px bg-white/20"/>}
                 {/* Move / Adjust existing annotations (moved from main bar into secondary bar) */}
                <button
                  type="button"
                  aria-label="拖移标注"
                  onClick={() =>
                    (setWatermarkOpen(false),setAnnotationTool((prev) => (prev === "select" ? lastTool.current : "select")))
                  }
                  onMouseEnter={(e) =>
                    showBtnTip("拖移微调已有标注（右键标注可单删）", e)
                  }
                  onMouseLeave={hideBtnTip}
                  className={`flex shrink-0 items-center gap-2 rounded-xl px-3 py-1.5 transition ${
                    annotationTool === "select"
                      ? nestTheme.activeBtn
                      : "text-slate-100 hover:bg-white/15"
                  }`}
                >
                  <Move className="h-4 w-4" strokeWidth={2} />移动
                </button>
                 <div className={`h-4 w-px ${nestTheme.divider}`} />

                {/* Undo / Redo (kept inside secondary bar as requested) */}
                <button
                  type="button"
                  aria-label="撤销标注"
                  onClick={handleUndo}
                  disabled={shapes.length === 0}
                  onMouseEnter={(e) => showBtnTip("撤销标注 (Ctrl+Z)", e)}
                  onMouseLeave={hideBtnTip}
                  className="flex shrink-0 items-center gap-2 rounded-xl px-3 py-1.5 text-slate-100 transition hover:bg-white/15 disabled:opacity-35"
                >
                  <Undo2 className="h-4 w-4" strokeWidth={2} />撤销
                </button>
                <button
                  type="button"
                  aria-label="重做标注"
                  onClick={handleRedo}
                  disabled={redoStack.length === 0}
                  onMouseEnter={(e) => showBtnTip("重做标注 (Ctrl+Y)", e)}
                  onMouseLeave={hideBtnTip}
                  className="flex shrink-0 items-center gap-2 rounded-xl px-3 py-1.5 text-slate-100 transition hover:bg-white/15 disabled:opacity-35"
                >
                  <Redo2 className="h-4 w-4" strokeWidth={2} />重做
                </button>
 </>}
 </>}
              </div>
            </LiquidGlassSurface>
          ) : null;
const propertyBar=hasProperties?(
            <LiquidGlassSurface
              tier={effectiveGlassTier}
              cropTexture bgRgba={rgbaRef.current}
              bgWidth={session?.width}
              bgHeight={session?.height}
              rect={{
                x: propLeft,
                y: propTop,
                width: propWidth,
                height: SEC_BAR_H,
              }}
              viewportWidth={viewportW}
              viewportHeight={viewportH}
              className={`rounded-2xl ${nestTheme.surfaceRing}`}
            >
              <div
                className={`flex h-[44px] max-w-full overflow-x-auto items-center gap-1.5 whitespace-nowrap px-3 text-xs text-slate-100 ${nestTheme.tintBg}`}
>
{watermarkOpen?<WatermarkStrip config={watermarkConfig} update={updateWatermark} close={()=>setWatermarkOpen(false)}/>:<>
                 {annotationTool === "emoji" ? (
                  <div className="flex items-center gap-0.5">
                    {EMOJI_STICKERS.map((em) => (
                      <button
                        key={em}
                        type="button"
                        aria-label={`贴纸 ${em}`}
                        onClick={() => setActiveEmoji(em)}
                        className={`flex h-7 w-7 items-center justify-center rounded-lg text-[15px] transition ${
                          activeEmoji === em
                            ? nestTheme.activeBtn
                            : "hover:scale-110 hover:bg-white/15"
                        }`}
                        title={`点击画布放置 ${em}（拖移模式下滚轮可缩放）`}
                      >
                        {em}
                      </button>
                    ))}
                  </div>
                ) : annotationTool==="mosaic"||annotationTool==="eraser"?null: (
                  <div className="flex items-center gap-1.5">
{canSpot&&<><button type="button" title="聚光" aria-label="聚光" aria-pressed={spotlight} onClick={()=>setSpot(v=>!v)}
 className={`relative grid h-4 w-4 shrink-0 place-items-center rounded-full border bg-slate-950 transition before:absolute before:-inset-1.5 before:rounded-full focus-visible:outline-sky-300 ${spotlight ? "scale-125 border-white ring-2 "+nestTheme.swatchRing : "border-white/40 hover:scale-110 hover:border-white/90"}`}>
 <span className="h-2 w-2 rounded-full bg-sky-50 shadow-[0_0_4px_#bae6fd]" />
</button><span className="h-4 w-px bg-white/20"/></>}
                    {ANNOTATION_COLORS.map((c) => (
                      <button
                        key={c}
                        type="button"
                        aria-label={`标注颜色 ${c}`}
                        onClick={() => chooseColor(c)}
                        className={`h-4 w-4 rounded-full border transition ${
                          annotationColor === c&&!spotlight
                            ? `scale-125 border-white ring-2 ${nestTheme.swatchRing}`
                            : "border-white/40 hover:scale-110"
                        }`}
                        style={{ backgroundColor: c }}
                      />
                    ))}
<button title="自定义颜色" style={{background:"conic-gradient(red,yellow,lime,cyan,blue,magenta,red)"}} className={"w-[18px] h-[18px] rounded-full p-[3px] "+(spotlight||ANNOTATION_COLORS.some(v=>v===annotationColor)?"":"ring-2 ring-sky-400")} onClick={()=>setMenu(menu==="color"?null:"color")}><i className="block rounded-full h-full" style={{background:annotationColor}}/></button>
                  </div>
                )}
                 {annotationTool === "loupe" && (
                  <>
                    <div className={`h-4 w-px ${nestTheme.divider}`} />
                    <div className="flex items-center gap-1 rounded-full bg-slate-950/55 p-0.5 text-[10px]">
                      {([2, 3, 4] as const).map((z) => (
                        <button
                          key={z}
                          type="button"
                          aria-label={`放大 ${z} 倍`}
                          onClick={() => setLoupeZoom(z)}
                          className={`rounded-full px-2 py-0.5 font-mono transition ${
                            Math.round(loupeZoom) === z
                              ? nestTheme.activePill
                              : "text-slate-300 hover:text-white"
                          }`}
                        >
                          {z}×
                        </button>
                      ))}
                    </div>
                    <div className="flex items-center gap-1 rounded-full bg-slate-950/55 p-0.5 text-[10px]">
                      {(
                        [
                          ["rect", "方框"],
                          ["circle", "圆形"],
                        ] as const
                      ).map(([sh, lbl]) => (
                        <button
                          key={sh}
                          type="button"
                          aria-label={lbl}
                          onClick={() => setLoupeShape(sh)}
                          className={`rounded-full px-2 py-0.5 transition ${
                            loupeShape === sh
                              ? nestTheme.activePill
                              : "text-slate-300 hover:text-white"
                          }`}
                        >
                          {lbl}
                        </button>
                      ))}
                    </div>
                  </>
                )}

                {annotationTool === "step" && (
                  <>
                    <div className={`h-4 w-px ${nestTheme.divider}`} />
                    <div className="flex items-center gap-1.5">
                      <span className="rounded-md bg-white/10 px-1.5 py-0.5 font-mono text-[11px] font-semibold text-sky-200">
                        #{nextStepNumber}
                      </span>
                      <button
                        type="button"
                        aria-label="重置标注序号"
                        onClick={() => {
                          setStepBaseOffset(0);
                          setShapes((prev) => prev.filter((s) => s.tool !== "step"));
                        }}
                        onMouseEnter={(e) => showBtnTip("重置序号", e)}
                        onMouseLeave={hideBtnTip}
                        className="rounded-md bg-white/8 px-1.5 py-0.5 text-[10px] text-slate-200 transition hover:bg-white/18"
                      >
                        重置1
                      </button>
                    </div>
                  </>
                )}

                {annotationTool === "eraser" && (
                  <>

                    <div className="flex items-center gap-1 rounded-full bg-slate-950/55 p-0.5 text-[10px]">
                      {(
                        [
                          [10, "细笔"],
                          [16, "中笔"],
                          [26, "粗笔"],
                        ] as const
                      ).map(([rad, lbl]) => (
                        <button
                          key={rad}
                          type="button"
                          onClick={() => setEraserRadius(rad)}
                          className={`rounded-full px-2 py-0.5 transition ${
                            eraserRadius === rad
                              ? nestTheme.activePill
                              : "text-slate-300 hover:text-white"
                          }`}
                        >
                          {lbl}
                        </button>
                      ))}
                    </div>
                  </>
                )}

                {annotationTool === "mosaic" && (
                  <>
<div className="flex h-7 items-center rounded-[10px] bg-white/10 ring-1 ring-inset ring-white/15">
                    <button
                      type="button"
                      disabled={redacting}
                      onClick={() => {setMenu(null);void handleAutoRedact()}}
                      onMouseEnter={(e) =>
                        showBtnTip("识别并遮盖敏感信息", e)
                      }
                      onMouseLeave={hideBtnTip}
                      className="flex h-full items-center gap-1.5 rounded-l-[10px] px-2.5 text-xs hover:bg-white/10 disabled:text-sky-300"
                    >
                      {redacting ? (
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                      ) : (
                        redacted?<Check className="size-[15px] text-sky-300"/>:<ShieldCheck className="size-[15px] text-slate-100" />
                      )}
                      <span>{redacting ? "脱敏中…" : "自动脱敏"}</span>
                    </button>
 <button aria-label="脱敏类别" aria-expanded={menu==="categories"} className="h-7 rounded-r-[10px] px-1.5 hover:bg-white/10" onClick={()=>setMenu(menu==="categories"?null:"categories")}><ChevronDown size={14}/></button></div>
                   </>
                )}
 {!spotlight&&["rect","ellipse","spotlight","arrow","pen","mosaic"].includes(annotationTool)&&<>                <div className={`h-4 w-px ${nestTheme.divider}`} />

                {/* Stroke Width */}
                <div className="flex items-center gap-1">
                  {[2, 4, 6].map((w) => (
                    <button
                      key={w}
                      type="button"
                      aria-label={`线宽 ${w} 像素`}
                      onClick={() => setAnnotationStroke(w)}
                      className={`flex h-6 w-6 items-center justify-center rounded-full transition ${
                        annotationStroke === w ? nestTheme.activePill : "hover:bg-white/15"
                      }`}
                    >
                      <span
                        className="rounded-full bg-current"
                        style={{ width: w + 2.5, height: w + 2.5 }}
                      />
                    </button>
                  ))}
                </div></>}
 {annotationTool==="text"&&<><span className="h-4 w-px bg-white/20"/>{[2,4,6].map((v,i)=><button key={v} aria-label={"字号"+v} className="rounded-lg px-2 py-1 hover:bg-white/15 aria-pressed:bg-sky-500" aria-pressed={textSize===v} onClick={()=>setTextSize(v)}>{["小","中","大"][i]}</button>)}</>}
{annotationTool==="text"&&<><span className="h-4 w-px bg-white/20"/><button type="button" title="文字背景" aria-label="文字背景" aria-pressed={textBg}
 className="inline-flex h-7 shrink-0 cursor-pointer items-center gap-1 rounded-lg border border-white/10 bg-white/5 px-2 transition hover:border-white/30 hover:bg-white/15 active:scale-95 aria-pressed:bg-sky-500 aria-pressed:hover:bg-sky-400 focus-visible:outline-sky-300"
 onClick={()=>setTextBg(v=>!v)}><PaintBucket size={14} aria-hidden/>背景</button>
{textBg&&<>{[0,1].map(v=><React.Fragment key={v}>
{v===1&&<input data-text-radius aria-label="圆角比例" className="w-[90px] cursor-pointer accent-sky-400" type="range" min="0" max="1" step=".05" value={radius} onChange={e=>setRadius(+e.target.value)} onPointerUp={()=>document.querySelector<HTMLInputElement>("[data-annotation-input]")?.focus()} />}
<button title={v?"胶囊":"直角"} className="p-1 rounded hover:bg-white/10" onClick={()=>setRadius(v)}>
<svg width="24" height="18" viewBox="0 0 24 18" stroke="currentColor" strokeWidth="1.5" fill="none"><rect x="1" y="1" width="22" height="16" rx={8*v}/><path d="M9 13l3-8 3 8m-5-2h4"/></svg>
</button></React.Fragment>)}<span className="w-8 tabular-nums">{Math.round(radius*100)}%</span></>}</>}
 {outsideMaskActive&&<>                <div className={`h-4 w-px ${nestTheme.divider}`} />

                {/* Outside-Selection Smart Frosted Backdrop Switcher + Opacity Slider */}
                <div className="flex items-center gap-1 rounded-full bg-slate-950/55 p-0.5 text-[10px]">
                  {(
                    [
                      ["auto", "柔焦"],
                      ["light", "白边"],
                      ["dark", "黑边"],
                    ] as const
                  ).map(([m, lbl]) => (
                    <button
                      key={m}
                      type="button"
                      aria-label={lbl}
                      onClick={() => setBackdropMode(m)}
                      onMouseEnter={(e) => showBtnTip("框外背景", e)}
                      onMouseLeave={hideBtnTip}
                      className={`rounded-full px-2 py-0.5 transition ${
                        backdropMode === m
                          ? nestTheme.activePill
                          : "text-slate-300 hover:text-white"
                      }`}
                    >
                      {lbl}
                    </button>
                  ))}
                </div>

                <input
                  type="range"
                  min={0.3}
                  max={0.96}
                  step={0.04}
                  aria-label="框外蒙版浓度"
                  value={backdropOpacity}
                  onChange={(e) => setBackdropOpacity(Number(e.target.value))}
                  onMouseEnter={(e) =>
                    showBtnTip(`框外蒙版浓度 ${Math.round(backdropOpacity * 100)}%`, e)
                  }
                  onMouseLeave={hideBtnTip}
                  className={`h-1 w-14 ${nestTheme.sliderAccent}`}
                /></>}
 </>}
              </div>
            </LiquidGlassSurface>
          ) : null;

          const mainBarEl = (
            <LiquidGlassSurface
              tier={effectiveGlassTier}
              cropTexture bgRgba={rgbaRef.current}
              bgWidth={session?.width}
              bgHeight={session?.height}
              rect={{
                x: capsuleLeft,
                y: barTop,
                width: capsuleEstW,
                height: MAIN_BAR_H,
              }}
              viewportWidth={viewportW}
              viewportHeight={viewportH}
              className={`rounded-2xl ${nestTheme.surfaceRing}`}
            >
              <div data-ys-actions
                className={`flex h-[52px] max-w-full overflow-x-auto items-center gap-1 whitespace-nowrap px-2.5 text-slate-100 ${nestTheme.tintBg}`}
              >
                {/* Compact L2 / L3 Nest Depth Indicator Badge */}
                {nestDepth > 1 && (
                  <>
                    <span
                      onMouseEnter={(e) =>
                        showBtnTip(`第 ${nestDepth} 层，最多三层`, e)
                      }
                      onMouseLeave={hideBtnTip}
                      className={`mr-0.5 inline-flex h-6 items-center rounded-lg border px-2 font-mono text-[11px] font-bold tracking-wide shadow-sm ${nestTheme.badgeBg}`}
                    >
                      {nestTheme.badgeLabel}
                    </span>
                    <div className={`mx-1 h-6 w-px ${nestTheme.divider}`} />
                  </>
                )}

{slots.map((group,index)=>{
 const item=chosenGroup===index?currentTool:remembered[index]
 const [Icon,label]=toolDefs[item]
 return <button type="button" key={index} data-anchor={activeGroup===index||undefined} aria-pressed={chosenGroup===index} aria-expanded={group.length>1?activeGroup===index:undefined} aria-label={label}
 className={`relative flex h-9 ${group.length>1?"w-11":"w-9"} shrink-0 items-center justify-center rounded-xl hover:bg-white/15 aria-pressed:bg-sky-500`}
 onClick={e=>{
   if(group.length>1&&(e.target as Element).closest("[data-dropdown]")){
     cancelHover();setPeek(null);setMenu(null);lockGroup(lockedGroup===index?null:index);hideBtnTip()
   }else pickTool(index,item,true)
 }} onContextMenu={index===4?toggleMark:undefined}
 onMouseEnter={e=>{showBtnTip(label,e);if(peek!==-1)setPeek(null);if(!e.buttons&&group.length>1)previewGroup(index)}} onMouseLeave={()=>{cancelHover();hideBtnTip()}}>
 <Icon className="h-[19px] w-[19px]"/>{group.length>1&&<span data-dropdown className="grid h-full w-4 place-items-center"><ChevronDown aria-hidden size={13} strokeWidth={2.4} style={{transform:capsuleBelow?"":"rotate(180deg)"}}/></span>}
 {index===4&&watermarkConfig.enabled&&<i className="absolute right-0.5 top-0.5 h-2 w-2 animate-pulse rounded-full bg-emerald-400"/>}</button>
})}

                <div className={`mx-1.5 h-6 w-px ${nestTheme.divider}`} />

                {/* Group 2: AI & Extended Capture — Exact Order: Translate, OCR, Scroll, Panorama */}
                <button
                  type="button"
                  aria-label="翻译选区"
                  onClick={() => void runTranslation(selection)}
                  onMouseEnter={(e) => showBtnTip("翻译", e)}
                  onMouseLeave={hideBtnTip}
                  className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl text-slate-100 transition hover:bg-sky-500/28 hover:text-sky-200"
                >
                  <Languages className="h-[19px] w-[19px]" strokeWidth={1.9} />
                </button>

                <button
                  type="button"
                  aria-label="识别文字"
                  onClick={() => void runOcrOnly(selection)}
                  onMouseEnter={(e) => showBtnTip("提取文字", e)}
                  onMouseLeave={hideBtnTip}
                  className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl text-slate-100 transition hover:bg-sky-500/28 hover:text-sky-200"
                >
                  <ScanText className="h-[19px] w-[19px]" strokeWidth={1.9} />
                </button>

<button type="button" aria-label="抠图" onMouseEnter={e=>{showBtnTip("抠图",e);void invoke("prepare_matting").catch(()=>{})}} onMouseLeave={hideBtnTip}
 className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl hover:bg-white/15"
 onClick={async()=>{
    if(!session||handoffId.current)return;
    const id=session.id;
    handoffId.current=id;
    hideBtnTip();
    try{
      await invoke("start_matting",{sessionId:id,rect:selectionToPhysical(selection,session)});
      if(lastSessionIdRef.current!==id)return;
      clearInPlaceTranslation();
      if(layerStackRef.current.length)restorePreviousLayer();else clearOverlayCanvas();
    }catch(e){showToast({text:String(e),hex:"#dc2626",textColor:"#fff"})}
    finally{if(handoffId.current===id)handoffId.current=0}
 }}><CutoutIcon size={19}/></button>

<button aria-label="长图" aria-expanded={longOpen} disabled={nestDepth>1} data-anchor={longOpen||undefined}
 className="relative flex h-9 w-11 shrink-0 items-center justify-center rounded-xl hover:bg-white/15 aria-expanded:bg-sky-500 disabled:opacity-35"
 onClick={()=>{keepLong();resetPeek();setWatermarkOpen(false);setAnnotationTool("none");setMenu(menu==="long"?null:"long")}} onMouseEnter={e=>{keepLong();cancelHover();if(longOpen)return;setPeek(null);showBtnTip(nestDepth>1?"请返回首层使用":"滚动 / 全景",e);if(!e.buttons&&nestDepth===1)previewGroup(-1)}} onMouseLeave={()=>{cancelHover();hideBtnTip();leaveLong()}}><ScrollText size={19}/><ChevronDown style={{transform:capsuleBelow?"":"rotate(180deg)"}} aria-hidden size={13} strokeWidth={2.4} className="ml-0.5"/></button>

<button type="button" aria-label={recording?"停止录制":"录制 GIF"} disabled={nestDepth>1&&!recording}
 onClick={()=>recording?void invoke("stop_gif_recording").then(()=>closeOverlay()).catch(e=>showToast({text:String(e),hex:"#ef4444",textColor:"#fff"})):void handleStartGif()}
 onMouseEnter={e=>showBtnTip(recording?"正在录制 GIF（点击停止）":nestDepth>1?"请返回首层录制":"录制 GIF",e)}
 onMouseLeave={hideBtnTip} className="relative flex h-9 w-9 shrink-0 items-center justify-center rounded-xl hover:bg-white/15 disabled:opacity-35">
 <Film size={19}/>{recording&&<i className="absolute right-0.5 top-0.5 h-2 w-2 animate-pulse rounded-full bg-rose-400"/>}</button>



                <div className={`mx-1.5 h-6 w-px ${nestTheme.divider}`} />

                {/* Group 3: Actions & Output — Collect to Tray, Save, Pin, Close (Red X), Copy/Done (Green Check) */}
                <button
                  type="button"
                  aria-label="连截收集入箱"
                  onClick={() => void handleCollectClip()}
                  onMouseEnter={(e) =>
                    showBtnTip(
                      collectedCount > 0
                        ? `连截收集入箱 (B · 已收 ${collectedCount} 张 · 完成后自动弹出拼图)`
                        : "连截收集 (B · 多区域拼图)",
                      e
                    )
                  }
                  onMouseLeave={hideBtnTip}
                  className="relative flex h-9 w-9 shrink-0 items-center justify-center rounded-xl text-slate-100 transition hover:bg-violet-500/28 hover:text-violet-200"
                >
                  <PackagePlus className="h-[19px] w-[19px]" strokeWidth={1.9} />
                  {collectedCount > 0 && (
                    <span className="absolute -right-0.5 -top-0.5 flex h-4 min-w-[16px] items-center justify-center rounded-full bg-violet-500 px-1 font-mono text-[9px] font-bold text-white shadow">
                      {collectedCount}
                    </span>
                  )}
                </button>

                <button
                  type="button"
                  aria-label="保存截图"
                  onClick={() => void handleQuickSave()}
                  onContextMenu={(e) => {
                    e.preventDefault();
                    e.stopPropagation();
                    void handleSaveAs();
                  }}
                  onMouseEnter={(e) =>
                    showBtnTip("保存截图 (Ctrl+S · 右键另存为)", e)
                  }
                  onMouseLeave={hideBtnTip}
                  className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl text-slate-100 transition hover:bg-white/15 hover:text-white"
                >
                  <Download className="h-[19px] w-[19px]" strokeWidth={1.9} />
                </button>

                <button
                  type="button"
                  aria-label="钉选贴图到桌面"
                  onClick={() => void handlePinSelection()}
                  onMouseEnter={(e) => showBtnTip("钉图 (T)", e)}
                  onMouseLeave={hideBtnTip}
                  className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl text-slate-100 transition hover:bg-white/15 hover:text-white"
                >
                  <Pin className="h-[19px] w-[19px]" strokeWidth={1.9} />
                </button>

                <button
                  type="button"
                  data-ys-terminal aria-label={nestDepth > 1 ? "取消并返回上层" : "取消截图"}
                  onClick={() => void closeOverlay()}
                  onMouseEnter={(e) =>
                    showBtnTip(
                      nestDepth > 1 ? `取消并返回上层 (Esc)` : "取消截图 (Esc)",
                      e
                    )
                  }
                  onMouseLeave={hideBtnTip}
                  className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl text-rose-400 transition hover:bg-rose-500/22 hover:text-rose-300"
                >
                  <X className="h-[21px] w-[21px]" strokeWidth={2.65} />
                </button>

                <button
                  type="button"
                  data-ys-terminal aria-label={nestDepth > 1 ? "复制并返回上层" : "复制截图到剪贴板"}
                  onClick={() => void handleCopySelection()}
                  onMouseEnter={(e) =>
                    showBtnTip(
                      nestDepth > 1
                        ? `复制并返回上层 (Ctrl+C)`
                        : "复制截图到剪贴板 (Ctrl+C / 双击选区)",
                      e
                    )
                  }
                  onMouseLeave={hideBtnTip}
                  className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl text-emerald-400 transition hover:bg-emerald-500/22 hover:text-emerald-300"
                >
                  <Check className="h-[22px] w-[22px]" strokeWidth={2.8} />
                </button>
              </div>
            </LiquidGlassSurface>
          );



          const dir=capsuleBelow?'top':'bottom'

          return <div ref={barRoot} data-ys-tools className="fixed z-40 cursor-default" style={{left:capsuleLeft,top:barTop}} onMouseDown={e=>{e.stopPropagation();cancelHover()}} onMouseEnter={cancelHover} onMouseLeave={leaveTools}>
             <div ref={mainRef} className="w-max" style={{maxWidth:maxBar}} onScrollCapture={()=>measureBars()}>{mainBarEl}</div>
             {hasProperties&&<div ref={propRef} onMouseDown={e=>{if(!(e.target as Element).closest("input,select"))e.preventDefault()}} className="fixed w-max ys-expand" style={{left:propLeft,top:propTop,maxWidth:maxBar}}>{propertyBar}</div>}
             {showSub&&<div ref={subRef} onMouseEnter={()=>{cancelHover();keepLong()}} onMouseLeave={longOpen?leaveLong:undefined}
               className="fixed w-max ys-expand ys-sub-popup" style={{left:subLeft,top:subTop-top,maxWidth:maxBar}}>
              <span aria-hidden className="absolute inset-x-0 h-2" style={{[dir]:-6}}/>
              {secondaryBarEl}
              <svg aria-hidden className="pointer-events-none absolute inset-0 h-full w-full overflow-visible"><path d={outline} fill="none" stroke="var(--ys-popup-edge)"/></svg>
             </div>}
             {(menu==="color"||menu==='categories')&&<div className="fixed z-20 overflow-auto rounded-2xl" style={{left:clamp(subLeft,selectionMonitorRect.x+10,selectionMonitorRect.x+selectionMonitorRect.width-390),top:menuTop,maxHeight:Math.min(menuHeight,selectionMonitorRect.height-16),maxWidth:maxBar}}>
              {menu==="color"&&<ColorPickerPopover color={annotationColor} choose={chooseColor} sample={()=>{setMenu(null);sample(true)}}/>}
              {menu==='categories'&&<div className="ys-hud-shell grid grid-cols-3 gap-2 p-3 text-xs text-white">
                                    {(
                        [
                          ["phone", "手机"],
                          ["email", "邮箱"],
                          ["idcard", "证件"],
                          ["ip", "IP"],
                          ["secret", "密钥"],
                          ["amount", "金额"],
                        ] as const
                      ).map(([cat, lbl]) => {
                        const on = redactCats.includes(cat);
                        return (
                          <button
                            key={cat}
                            type="button" aria-pressed={on}
                            onClick={() =>
                              setRedactCats((prev) =>
                                prev.includes(cat)
                                  ? prev.filter((c) => c !== cat)
                                  : [...prev, cat]
                              )
                            }
                            className={`rounded-md px-1.5 py-0.5 transition ${
                              on
                                ? "bg-sky-500/25 text-sky-200 ring-1 ring-sky-400/40"
                                : "bg-white/[0.04] text-slate-400 hover:bg-white/[0.1] hover:text-slate-200"
                            }`}
                          >
                            {on?"✓ ":""}{lbl}
                          </button>
                        );
                      })}
              </div>}
             </div>}
          </div>

        })()}

      {/* Instant Unclipped Floating Tooltip for Pure-Icon Toolbar */}
      {toolbarTip && !isDragging && !toast && (
        <div
          className="pointer-events-none fixed z-50 whitespace-nowrap rounded-lg border border-white/18 bg-slate-950/92 px-2.5 py-1 text-[11px] font-medium text-slate-100 shadow-xl backdrop-blur-md"
          style={{
            left: toolbarTip.x,
            top: toolbarTip.y,
            transform: toolbarTip.above ? "translate(-50%, -100%)" : "translate(-50%, 0)",
          }}
        >
          {toolbarTip.text}
        </div>
      )}

      {/* Pixel Magnifier with 1x1 / 3x3 / 5x5 average sampling & imperative 144Hz zero-VDOM updates */}
      {showMagnifier && session && (
        <PixelMagnifier
          ref={magnifierRef}
          bgCanvas={bgCanvasRef.current}
          rgba={rgbaRef.current}
          frameWidth={session.width}
          frameHeight={session.height}
          cursorCssX={cursorCss.x}
          cursorCssY={cursorCss.y}
          cursorPxX={liveCursorPxRef.current.x}
          cursorPxY={liveCursorPxRef.current.y}
          viewportWidth={viewportW}
          viewportHeight={viewportH}
          colorFormat={colorFormat}
          sampleSize={sampleSize}
          selectionPhysSize={
            physSel ? { width: physSel.width, height: physSel.height } : null
          }
          isColorPickerMode={sampling||mode === "color_picker"}
        />
      )}

      {/* Floating Liquid Glass Toast */}
      {toast && (
        <div
          className="pointer-events-none fixed z-60 -translate-x-1/2 -translate-y-1/2"
          style={{
            left: cursorMonitorRect.x + cursorMonitorRect.width / 2,
            top: cursorMonitorRect.y + cursorMonitorRect.height / 2,
          }}
        >
          <div
            className="flex items-center gap-2.5 rounded-full border border-white/40 px-5 py-2.5 font-mono text-sm font-semibold shadow-2xl"
            style={{
              backgroundColor: toast.hex,
              color: toast.textColor,
              boxShadow: `0 14px 40px -6px ${toast.hex}88`,
            }}
          >
            <Check className="h-4 w-4" />
            <span>{toast.text}</span>
          </div>
        </div>
      )}
    </div>
  );
};


type CornerProps={value:number;max:number;set:(n:number)=>void}
function CornerGrip({value,max,scale,set,corner}:CornerProps&{scale:number;corner:"tl"|"tr"|"bl"|"br"}){
  const start=useRef<{x:number;y:number;r:number}|null>(null)
  const inset=Math.min(max/scale-11,14+value/scale*(1-Math.SQRT1_2))
  const right=corner.endsWith("r"),bottom=corner.startsWith("b")
  return <button aria-label="拖动调整圆角" data-corner={corner} title="拖动调整圆角，双击恢复直角"
    className="absolute z-40 grid h-5 w-5 touch-none place-items-center rounded-full group"
    style={{[right?"right":"left"]:inset - 10,[bottom?"bottom":"top"]:inset-10,cursor:right===bottom?"nwse-resize":"nesw-resize"}}
    onMouseDown={e=>e.stopPropagation()} onDoubleClick={e=>{e.stopPropagation();set(0)}}
    onPointerDown={e=>{if(e.button!==0)return;e.stopPropagation();e.currentTarget.setPointerCapture(e.pointerId);start.current={x:e.clientX,y:e.clientY,r:value}}}
    onPointerMove={e=>{const s=start.current;if(s&&e.currentTarget.hasPointerCapture(e.pointerId))set(Math.round(clamp(s.r+((e.clientX-s.x)*(right?-1:1)+(e.clientY-s.y)*(bottom?-1:1))*scale/(2*(1-Math.SQRT1_2)),0,max)))}}
    onLostPointerCapture={()=>{start.current=null}}>
    <i className="h-2.5 w-2.5 rounded-full border-2 border-sky-500 bg-white shadow-[0_0_0_1px_#ffffff,0_1px_4px_#0008] transition-transform group-hover:scale-125"/>
  </button>
}
function CornerInput({value,max,set}:CornerProps){
  const original=useRef(value)
  const [empty,clear]=useState(false)
  return <label className="pointer-events-auto flex items-center gap-1 border-l border-white/25 pl-2 text-white/85 hover:text-sky-300" title="圆角半径（像素）"
    onMouseDown={e=>e.stopPropagation()} onDoubleClick={e=>e.stopPropagation()}>
    <svg width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.6"><path d="M1 11V7Q1 1 7 1H11"/></svg>
    <input type="number" aria-label="截图圆角" min={0} max={max} value={empty?"":value} className="w-[5.5ch] bg-transparent outline-none focus:text-sky-300"
      onFocus={e=>{original.current=value;e.currentTarget.select()}}
      onBlur={()=>clear(false)}
      onChange={e=>{clear(e.target.value==="");set(clamp(Math.round(Number(e.target.value)||0),0,max))}}
      onKeyDown={e=>{e.stopPropagation();if(e.key==="Escape")set(original.current);if(e.key==="Escape"||e.key==="Enter"){e.preventDefault();e.currentTarget.blur()}}}/>
  </label>
}

function WatermarkStrip({config,update,close}:{config:WatermarkConfig;update:(patch:Partial<WatermarkConfig>)=>void;close:()=>void}){
  const sizes=Array.from(new Set([12,14,16,18,22,26,32,config.fontSize])).sort((a,b)=>a-b)
  return <div data-watermark-strip className="flex h-11 items-center gap-2">
    <Stamp size={16}/>
    <input aria-label="水印文案" className="h-7 w-44 rounded-lg bg-black/30 px-2 outline-sky-400" value={config.text} placeholder="水印文案" onChange={e=>update({text:e.target.value})}/>
    <select aria-label="水印位置" className="h-7 rounded-lg bg-white/10 px-1" value={config.mode} onChange={e=>update({mode:e.target.value as WatermarkMode})}>
      {Object.entries({tile:"平铺","corner-br":"右下","corner-bl":"左下","corner-tr":"右上","corner-tl":"左上"}).map(([key,name])=><option key={key} value={key}>{name}</option>)}
    </select>
    <span className="h-4 w-px bg-white/20"/>
    <label className="flex items-center gap-1.5">透明度<input className="w-[74px] accent-sky-400" type="range" min=".06" max=".70" step=".01" value={config.opacity} onChange={e=>update({opacity:+e.target.value})}/><span className="w-7 tabular-nums">{Math.round(config.opacity*100)}%</span></label>
    <select aria-label="水印字号" className="h-7 rounded-lg bg-white/10 px-1" value={config.fontSize} onChange={e=>update({fontSize:+e.target.value})}>
      {sizes.map(size=><option key={size} value={size}>{size}px</option>)}
    </select>
    <button title="收起水印设置" onClick={close} className="p-1 rounded-lg hover:bg-white/10"><X size={15}/></button>
  </div>
}
