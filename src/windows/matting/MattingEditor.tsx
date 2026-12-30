import "./style.css";
import { useLayoutEffect, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
import {
  Brush,
  ChevronsLeftRight,
  Columns2,
  Copy,
  Download,
  Eraser,
  Eye,
  Frame,
  LayoutGrid,
  Pin,
  Pipette,
  Redo2,
  RotateCcw,
  Scissors,
  Undo2,
  X,
} from "lucide-react";
import { Pixels } from "./pixels";

type Point = [number, number];
type DownloadState = { percent: number; downloaded: number; total: number; verifying: boolean };
type Params = {
  smart?: boolean;
  retry?: boolean;
  border: boolean;
  points: Point[];
  starts?: number[];
  tolerance: number;
  connected: boolean;
};
const defaults: Params = { border: false, points: [], tolerance: 30, connected: true };
type EditorProps = {
  session?: string;
  onClose: () => void;
  onPin?: (value: boolean) => Promise<void>;
  onDone?: (id: string, replace: boolean) => Promise<void>;
  counter?: string;
};
export function MattingEditor({ session, onClose, onPin, onDone, counter }: EditorProps) {
  const [menu, setMenu] = useState(false);
  const [discard, confirmDiscard] = useState(false);
  const embedded = !!session;
  const requestClose = () => {
    if (!saving) {
      if (dl) void invoke("cancel_matting_install", { session }).catch(() => {});
      if (embedded && edited) confirmDiscard(true);
      else onClose();
    }
  };
  const [available, ready] = useState(0),
    [download, ask] = useState(false);
  const [dl, setDl] = useState<DownloadState>();
  const installed = !!(available & 2);
  const cached = useRef(new Map<boolean, Uint8ClampedArray>());
  const manualView = useRef(false);
  const ring = useRef<HTMLDivElement>(null);
  const canvas = useRef<HTMLCanvasElement>(null),
    origCanvas = useRef<HTMLCanvasElement>(null),
    canvasBox = useRef<HTMLDivElement>(null),
    dock = useRef<HTMLDivElement>(null),
    area = useRef<HTMLDivElement>(null);
  const pixels = useRef<Pixels | null>(null),
    automatic = useRef(false);
  const applied = useRef<Params | undefined>(undefined);
  const [params, setParams] = useState<Params>(),
    [busy, setBusy] = useState(true),
    [saving, setSaving] = useState(false);
  const [msg, say] = useState("正在读取截图…"),
    [repair, fix] = useState(false),
    [restore, brush] = useState(true);
  const [size, setSize] = useState(26),
    [crop, setCrop] = useState(true),
    [top, pin] = useState(false);
  const [bg, background] = useState(""),
    [zoom, scale] = useState(1),
    [pan, move] = useState<Point>([0, 0]);
  const [compare, view] = useState(false),
    [splitCompare, setSplitCompare] = useState(false),
    [splitPos, setSplitPos] = useState(0.5),
    space = useRef(false),
    slidingSplit = useRef(false),
    [dragging, setDragging] = useState(false);
  const [, refresh] = useState(0);
  const drag = useRef<{ point: Point; pan: boolean } | null>(null);
  const queue = useRef<Promise<void>>(Promise.resolve());
  const p = pixels.current;
  function paint(original = false, partial = false) {
    const img = pixels.current,
      c = canvas.current;
    if (!img || !c) return;
    const dirty = img.takeDirty();
    if (partial && !dirty) return;
    const frame = new ImageData((original ? img.original : img.output) as Uint8ClampedArray<ArrayBuffer>, img.w, img.h);
    const ctx = c.getContext("2d")!;
    if (partial && dirty) ctx.putImageData(frame, 0, 0, ...dirty);
    else ctx.putImageData(frame, 0, 0);
  }
  function fit() {
    manualView.current = false;
    const el = area.current,
      img = pixels.current;
    if (el && img) {
      const topPad = 18;
      const dockH = dock.current?.offsetHeight ?? (repair ? 56 : 104);
      const bottomPad = dockH + 26;
      const availW = Math.max(80, el.clientWidth - 36);
      const availH = Math.max(80, el.clientHeight - topPad - bottomPad);
      scale(Math.min(availW / img.w, availH / img.h, 3));
      move([0, Math.round((topPad - bottomPad) / 2)]);
    }
  }
  function updateSplitFromClientX(clientX: number) {
    const box = canvasBox.current;
    if (!box) return;
    const r = box.getBoundingClientRect();
    if (r.width <= 0) return;
    setSplitPos(Math.max(0, Math.min(1, (clientX - r.left) / r.width)));
  }
  useEffect(() => {
    const observer = new ResizeObserver(() => {
      if (!manualView.current) fit();
    });
    observer.observe(area.current!); if (dock.current) observer.observe(dock.current);
    let alive = true;
    invoke<ArrayBuffer>("matting_source", { session })
      .then((raw) => {
        if (!alive) return;
        const v = new DataView(raw);
        const img = (pixels.current = new Pixels(
          v.getUint32(0, true),
          v.getUint32(4, true),
          new Uint8ClampedArray(raw, 9),
        ));
        canvas.current!.width = img.w;
        canvas.current!.height = img.h;
        automatic.current = !!(v.getUint8(8) & 1);
        pin(Boolean(v.getUint8(8) & 8));
        ready(v.getUint8(8));
        fit();
        paint();
        if (automatic.current) setParams({ ...defaults, border: true });
        else if (v.getUint8(8) & 2) setParams({ ...defaults, smart: true });
        else {
          say("");
          ask(true);
          setBusy(false);
        }
      })
      .catch((e) => {
        if (alive) {
          say(String(e));
          setBusy(false);
        }
      });
    return () => {
      alive = false;
      observer.disconnect();
      cached.current.clear();
      pixels.current = null;
    };
  }, []);
  useEffect(() => {
    if (!params || !p) return;
    // Failed retries and cancelled strokes can reuse the last displayed pixels.
    if (applied.current === params) {
      setBusy(false);
      return;
    }
    if (!params.smart) say("");
    let cancelled = false;
    setBusy(true);
    if (params.smart) say("正在抠图…");
    const timer = setTimeout(
      () => {
        queue.current = queue.current.then(async () => {
          if (cancelled) return;
          try {
            const previous = cached.current.get(!!params.retry);
            const result =
              params.smart && previous
                ? previous
                : new Uint8ClampedArray(await invoke<ArrayBuffer>("matting_preview", { ...params, session }));
            if (cancelled) return;
            let kept = 0,
              solid = 0;
            for (let i = 3; i < result.length; i += 4) {
              if (result[i] * p.original[i] >= 638) kept++; // rounded output alpha > 2
              if (result[i] >= 128) solid++;
            }
            if (params.smart && (!kept || !solid || solid === p.mask.length)) throw Error("未找到主体，可试试取色");
            if (!kept) {
              if (params.border && !params.points.length) {
                automatic.current = false;
                setParams({ ...params, border: false });
                return;
              }
              say("已全部移除，请撤回取色或降低容差");
            } else say(params.smart ? "" : kept === p.mask.length ? "点击或拖动选取背景" : "");
            if (params.smart && !previous) {
              // Keep the other orientation for quick back-and-forth on small shots.
              if (result.byteLength <= 16777216) cached.current.set(!!params.retry, result);
            }
            p.reset(result);
            applied.current = params;
            paint();
          } catch (e) {
            if (!cancelled) {
              const needsModel = !!params.smart && String(e) === "MODEL_INVALID";
              if (needsModel) {
                ready(value => value & ~2);
                cached.current.clear();
              }
              say(needsModel ? "模型缺失或损坏，请重新下载或导入" : String(e));
              setParams(applied.current);
              ask(needsModel);
              paint(!applied.current);
            }
          } finally {
            if (!cancelled) setBusy(false);
          }
        });
      },
      params.smart ? 0 : 55,
    );
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [params, p]);
  useEffect(() => {
    paint(compare);
  }, [compare]);
  useEffect(() => {
    const img = pixels.current;
    if (!splitCompare || !img || !origCanvas.current) return;
    const c = origCanvas.current;
    c.width = img.w;
    c.height = img.h;
    c.getContext("2d")!.putImageData(
      new ImageData(img.original as Uint8ClampedArray<ArrayBuffer>, img.w, img.h),
      0,
      0,
    );
  }, [splitCompare, available]);
  useLayoutEffect(() => {
    if (!manualView.current && pixels.current) fit();
  }, [repair, download, msg, available, !!params?.smart]);
  function step(redo: boolean) {
    p?.step(redo);
    paint(false, true);
    refresh((x) => x + 1);
  }
  const sampling = useRef<{base:Params; samples:Point[]; preview:number} | null>(null);
  function undoColor() {
    if (!params || params.smart || edited || saving || download || (!params.points.length && !params.border)) return;
    const start = params.starts?.at(-1) ?? params.points.length - 1;
    setParams(params.points.length
      ? {...params, points: params.points.slice(0,start), starts: params.starts?.slice(0,-1)}
      : {...params, border:false});
  }
  function previewSamples() {
    const pen = sampling.current;
    if (!pen || !pen.samples.length) return;
    pen.preview = performance.now();
    setParams({...pen.base, points: [...pen.base.points,...pen.samples],
      starts: [...(pen.base.starts ?? []),pen.base.points.length]});
  }
  function sample(e:React.PointerEvent) {
    const pen = sampling.current;
    if (!pen || !p) return;
    const [x,y] = point(e).map(Math.floor);
    if (x<0 || y<0 || x>=p.w || y>=p.h || !p.original[(y*p.w+x)*4+3]) return;
    const prev = pen.samples.at(-1);
    if (prev && Math.hypot(x-prev[0],y-prev[1])*zoom < 7) return;
    if (pen.base.points.some(([a,b])=>a===x && b===y)) return;
    // Bound flood-fill work on long strokes without losing either endpoint.
    if (pen.samples.length >= 24) {
      let closest = Infinity, drop = 1;
      for (let i = 1; i < pen.samples.length; i++) {
        const a = pen.samples[i-1], b = pen.samples[i+1] ?? [x,y];
        const gap = Math.hypot(a[0]-b[0],a[1]-b[1]);
        if (gap < closest) { closest = gap; drop = i; }
      }
      pen.samples.splice(drop,1);
    }
    pen.samples.push([x,y]);
    if (performance.now()-pen.preview>180) previewSamples();
  }
  function cancelStroke() {
    if (!drag.current || drag.current.pan) return false;
    drag.current = null;
    p?.cancel();
    paint(false, true);
    return true;
  }
  function end() {
    if (slidingSplit.current) {
      slidingSplit.current = false;
      return;
    }
    if (sampling.current) {
      previewSamples();
      sampling.current = null;
      return;
    }
    drag.current = null;
    p?.commit();
    setDragging(false);
    refresh((x) => x + 1);
  }
  useEffect(() => {
    function key(e: KeyboardEvent) {
      if (e.key === "Escape") {
        e.preventDefault();
        if (e.repeat || cancelStroke()) return;
        if (sampling.current) {
          setParams(sampling.current.base);
          sampling.current=null;
          return;
        }
        if (discard) confirmDiscard(false);
        else if (menu) setMenu(false);
        else if (splitCompare) setSplitCompare(false);
        else if (repair) fix(false);
        else requestClose();
        return;
      }
      if (discard || e.isComposing || e.repeat) return;
      if (sampling.current) return;
      const key = e.key.toLowerCase();
      if (e.ctrlKey && (key === "z" || key === "y")) {
        e.preventDefault();
        if (drag.current || compare || saving || download) return;
        const redo = e.shiftKey || key === "y";
        if (!redo && !repair && !edited && !config.smart) undoColor();
        else if (!locked && params) step(redo);
        return;
      }
      if (embedded && !locked && params && !download && !drag.current) {
        if (e.ctrlKey && ["s", "c"].includes(e.key.toLowerCase())) {
          e.preventDefault();
          void output(e.key.toLowerCase() === "s" ? "save" : "copy");
          return;
        }
        if (e.key === "Enter" && !repair && !menu && !(e.target instanceof HTMLButtonElement)) {
          e.preventDefault();
          void output("insert");
          return;
        }
      }
      if (e.code === "Space") {
        space.current = true;
        e.preventDefault();
      }
      if (!repair || drag.current) return;
      if (e.key === "[" || e.key === "]") setSize((s) => Math.max(2, Math.min(120, s + (e.key === "]" ? 4 : -4))));
    }
    const up = (e: KeyboardEvent) => {
      if (e.code === "Space") space.current = false;
    };
    const blur = () => {
      space.current = false;
      view(false);
      end();
    };
    window.addEventListener("keydown", key);
    window.addEventListener("keyup", up);
    window.addEventListener("blur", blur);
    return () => {
      window.removeEventListener("keydown", key);
      window.removeEventListener("keyup", up);
      window.removeEventListener("blur", blur);
    };
  });
  function point(e: React.PointerEvent): Point {
    const r = canvas.current!.getBoundingClientRect();
    return [(e.clientX - r.left) / zoom, (e.clientY - r.top) / zoom];
  }
  function stroke(e: React.PointerEvent) {
    if (!p || !drag.current) return;
    const [x, y] = drag.current.point;
    if (drag.current.pan) {
      manualView.current = true;
      const dx = e.clientX - x,
        dy = e.clientY - y;
      move(([a, b]) => [a + dx, b + dy]);
      drag.current.point = [e.clientX, e.clientY];
      return;
    }
    const [a, b] = point(e),
      r = size / (2 * zoom);
    const count = Math.max(1, Math.ceil(Math.hypot(a - x, b - y) / Math.max(0.5, r * 0.45)));
    for (let i = 1; i <= count; i++)
      p.dab(x + ((a - x) * i) / count, y + ((b - y) * i) / count, r, restore !== e.altKey);
    drag.current.point = [a, b];
    paint(false, true);
  }
  async function output(action: string) {
    if (!p || saving || busy) return;
    setSaving(true);
    say("");
    try {
      let path = "";
      if (action === "save") {
        const selected = await save({ defaultPath: "抠图.png", filters: [{ name: "PNG", extensions: ["png"] }] });
        if (!selected) return;
        path = btoa(String.fromCharCode(...new TextEncoder().encode(selected)));
      }
      const result = await invoke<string | null>("matting_output", new Uint8Array(p.output.buffer), {
        headers: {
          "x-action": action,
          "x-crop": crop ? "1" : "0",
          "x-path": path,
          ...(session ? { "x-session": session } : {}),
        },
      });
      if (result && onDone) {
        await onDone(result, action === "replace");
        return;
      }
      say(
        action === "copy"
          ? "已复制"
          : action === "save"
            ? "已保存"
            : action === "pin"
              ? "已贴到桌面"
              : "已加入画板",
      );
    } catch (e) {
      say(String(e));
    } finally {
      setSaving(false);
    }
  }
  async function install(local = false) {
    say("");
    let stop: (() => void) | undefined;
    try {
      const path = local ? await open({ multiple: false, filters: [{ name: "InSPyReNet-768", extensions: ["onnx"] }] }) : null;
      if (local && !path) return;
      setDl({ percent: local ? 99 : 0, downloaded: 0, total: 0, verifying: local });
      stop = await listen<DownloadState | number>("matting-progress", (e) => {
        const v = e.payload;
        if (typeof v === "number") {
          setDl({ percent: v, downloaded: 0, total: 0, verifying: v >= 99 });
        } else if (v && typeof v === "object") {
          setDl(v);
        }
      });
      await invoke("install_matting", { session, path });
      ready(available | 2);
      ask(false);
      setParams({ ...defaults, smart: true });
    } catch (e) {
      say(String(e));
    } finally {
      stop?.();
      setDl(undefined);
    }
  }
  const locked = busy || saving || dl !== undefined;
  const edited = !!p?.undo.length;
  const config = params ?? defaults;
  function automaticCut() {
    say("");
    if (!installed) {
      ask(true);
      return;
    }
    ask(false);
    setParams({ ...defaults, smart: true, retry: config.smart && !config.retry });
  }
  const canvasW = (p?.w ?? 0) * zoom;
  const canvasH = (p?.h ?? 0) * zoom;
  const showSplit = splitCompare && !compare && !!p;
  return (
    <main
      className="cut"
      onPointerDown={(e) => {
        if (!(e.target as Element).closest(".cutFinish")) setMenu(false);
      }}
    >
      <header className="cutTop" data-tauri-drag-region={embedded ? undefined : ""}>
        <div className="cutTopLeft" data-tauri-drag-region={embedded ? undefined : ""}>
          {embedded && <button onClick={requestClose}>← 返回</button>}
          <Scissors />
          <strong data-tauri-drag-region={embedded ? undefined : ""}>抠图</strong>
          {counter && <small>{counter}</small>}
        </div>

        <div className="cutViewPill" title="预览底色不影响透明导出">
          <div className="cutSwatches">
            {["", "#ffffff", "#151515"].map((c, i) => (
              <button
                key={c}
                title={["透明", "浅色", "深色"][i]}
                className={c ? "" : "checks"}
                aria-pressed={bg === c}
                style={{ backgroundColor: c }}
                onClick={() => background(c)}
              />
            ))}
            <input
              type="color"
              title="自定义底色"
              value={bg || "#75b5f9"}
              onChange={(e) => background(e.target.value)}
            />
          </div>
          <i className="cutSep" aria-hidden="true" />
          {p && (
            <small className="cutDim">
              {p.w} × {p.h}
            </small>
          )}
          <button title="适应窗口" onClick={fit}>
            <Frame />
            {Math.round(zoom * 100)}%
          </button>
          <i className="cutSep" aria-hidden="true" />
          <button
            title="滑动对比原图与抠图"
            aria-pressed={splitCompare}
            disabled={locked || download || !params}
            onClick={() => setSplitCompare((v) => !v)}
          >
            <Columns2 />
            <span className="cutBtnText">滑动对比</span>
          </button>
          <button
            title="按住查看原图"
            aria-pressed={compare}
            disabled={locked}
            onPointerDown={(e) => {
              e.currentTarget.setPointerCapture(e.pointerId);
              view(true);
            }}
            onLostPointerCapture={() => view(false)}
          >
            <Eye />
            <span className="cutBtnText">按住对比</span>
          </button>
        </div>

        <div className="cutTopRight" data-tauri-drag-region={embedded ? undefined : ""}>
          {onPin && (
            <button title="置顶" aria-pressed={top} onClick={() => void onPin(!top).then(() => pin(!top))}>
              <Pin />
            </button>
          )}
          {!embedded && (
            <button title="关闭" onClick={requestClose}>
              <X />
            </button>
          )}
        </div>
      </header>
      <div
        className="stage"
        ref={area}
        onWheel={(e) => {
          if ((e.target as Element).closest(".cutDock")) return;
          if (!p || drag.current || sampling.current || slidingSplit.current) return;
          manualView.current = true;
          const r = e.currentTarget.getBoundingClientRect(),
            k = Math.max(0.01, Math.min(16, zoom * Math.exp(-e.deltaY * 0.0015))) / zoom;
          move([
            pan[0] * k + (1 - k) * (e.clientX - r.left - r.width / 2),
            pan[1] * k + (1 - k) * (e.clientY - r.top - r.height / 2),
          ]);
          scale(zoom * k);
        }}
        onPointerDown={(e) => {
          if ((e.target as Element).closest(".cutDock")) return;
          // Debounced colour previews can be superseded by the next stroke.
          const canSample = params && !params.smart && !saving && !download && !repair && !edited;
          if (sampling.current || slidingSplit.current || !p || (locked && !canSample) || compare || e.button === 2 || drag.current) return;
          const isPan = space.current || e.button === 1;
          if (!isPan && splitCompare) {
            if (!(e.target as Element).closest(".stageCanvas")) return;
            e.currentTarget.setPointerCapture(e.pointerId);
            slidingSplit.current = true;
            updateSplitFromClientX(e.clientX);
            return;
          }
          if (!isPan && e.target !== canvas.current) return;
          if (!isPan && !repair) {
            if (config.smart || download || !params) return;
            if (edited) {
              say("重置后可重新取色");
              return;
            }
            e.currentTarget.setPointerCapture(e.pointerId);
            sampling.current = { base: config, samples: [], preview: performance.now() };
            sample(e);
            return;
          }
          e.currentTarget.setPointerCapture(e.pointerId);
          drag.current = { point: isPan ? [e.clientX, e.clientY] : point(e), pan: isPan };
          setDragging(isPan);
          stroke(e);
        }}
        onPointerMove={(e) => {
          if (slidingSplit.current) {
            updateSplitFromClientX(e.clientX);
            return;
          }
          if (sampling.current) {
            sample(e);
            return;
          }
          if (ring.current) {
            const r = e.currentTarget.getBoundingClientRect();
            Object.assign(ring.current.style, {
              left: e.clientX - r.left + "px",
              top: e.clientY - r.top + "px",
              visibility: "visible",
            });
          }
          stroke(e);
        }}
        onPointerLeave={() => {
          if (ring.current) ring.current.style.visibility = "hidden";
        }}
        onPointerUp={(e) => {
          if (drag.current) {
            const [x,y] = drag.current.point;
            const [a,b] = drag.current.pan ? [e.clientX,e.clientY] : point(e);
            if (x !== a || y !== b) stroke(e);
            end();
            return;
          }
          if (slidingSplit.current) {
            updateSplitFromClientX(e.clientX);
            end();
            return;
          }
          if (sampling.current) {
            sample(e);
            end();
          }
        }}
        onPointerCancel={() => {
          if (cancelStroke()) return;
          if (slidingSplit.current) {
            slidingSplit.current = false;
            return;
          }
          if (sampling.current) {
            setParams(sampling.current.base);
            sampling.current = null;
          }
        }}
        onLostPointerCapture={end}
      >
        <div
          ref={canvasBox}
          className="stageCanvas"
          style={{
            width: canvasW,
            height: canvasH,
            transform: "translate(" + pan[0] + "px," + pan[1] + "px)",
            cursor: dragging ? "grabbing" : showSplit ? "ew-resize" : "crosshair",
          }}
        >
          <canvas
            ref={canvas}
            className={bg ? "" : "checks"}
            style={{ backgroundColor: bg }}
          />
          {busy && params?.smart && <div aria-hidden className="cutSweep"/>}
          {splitCompare && (
            <canvas
              ref={origCanvas}
              className={"origCanvas " + (bg ? "" : "checks")}
              style={{
                backgroundColor: bg,
                visibility: showSplit ? "visible" : "hidden",
                clipPath: `inset(0 ${((1 - splitPos) * 100).toFixed(3)}% 0 0)`,
              }}
            />
          )}
          {showSplit && (
            <>
              {canvasW > 140 && splitPos > 0.14 && <b className="splitTag left">原图</b>}
              {canvasW > 140 && splitPos < 0.86 && <b className="splitTag right">抠图</b>}
              <div
                className="splitHandle"
                role="slider"
                tabIndex={0}
                aria-label="滑动对比位置"
                aria-valuemin={0}
                aria-valuemax={100}
                aria-valuenow={Math.round(splitPos * 100)}
                style={{ left: `${(splitPos * 100).toFixed(3)}%` }}
                onDoubleClick={() => setSplitPos(0.5)}
                onKeyDown={(e) => {
                  if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
                    e.preventDefault();
                    const delta = (e.shiftKey ? 0.1 : 0.02) * (e.key === "ArrowRight" ? 1 : -1);
                    setSplitPos((v) => Math.max(0, Math.min(1, v + delta)));
                  }
                }}
              >
                <span className="splitKnob">
                  <ChevronsLeftRight />
                </span>
              </div>
            </>
          )}
        </div>
        {repair && !dragging && !showSplit && (
          <div ref={ring} className="brush-ring" style={{ width: size, height: size }} />
        )}
        <div ref={dock} className="cutDock">
          {msg && <output role="status">{msg}</output>}
          {repair ? (
            <footer className="cutBar cutMain">
              <button aria-pressed={restore} onClick={() => brush(true)}>
                <Brush />
                恢复
              </button>
              <button aria-pressed={!restore} onClick={() => brush(false)}>
                <Eraser />
                擦除
              </button>
              <i className="cutSep" aria-hidden="true" />
              <small>笔刷</small>
              <input
                type="range"
                min="2"
                max="120"
                aria-label="笔刷大小"
                value={size}
                onChange={(e) => setSize(+e.target.value)}
              />
              <small className="cutNum">{size}</small>
              <i className="cutSep" aria-hidden="true" />
              <button title="撤销" disabled={!edited} onClick={() => step(false)}>
                <Undo2 />
              </button>
              <button title="重做" disabled={!p?.redo.length} onClick={() => step(true)}>
                <Redo2 />
              </button>
              <button className="primary" onClick={() => fix(false)}>
                完成
              </button>
            </footer>
          ) : (
            <>
              <section className="cutBar cutSub">
                {download ? (
                  <>
                    {dl !== undefined ? (
                      <>
                        <progress value={dl.percent} max={100} />
                        <small className="cutNum">
                          {dl.verifying
                            ? "校验中…"
                            : dl.downloaded > 0 && dl.total > 0
                              ? `${dl.percent}% · ${Math.round(dl.downloaded / 1048576)}/${Math.round(dl.total / 1048576)} MiB`
                              : "连接中…"}
                        </small>
                        {!dl.verifying && (
                          <button
                            onClick={() => void invoke("cancel_matting_install", { session }).catch(() => {})}
                          >
                            取消
                          </button>
                        )}
                      </>
                    ) : (
                      <>
                        <small>InSPyReNet-768</small>
                        <button onClick={() => void install(true)}>导入模型</button>
                        <button className="primary" onClick={() => void install()}>
                          下载 · 377 MiB
                        </button>
                      </>
                    )}
                  </>
                ) : config.smart || !params ? (
                  <button disabled={locked || edited} onClick={automaticCut}>
                    <RotateCcw />
                    {config.smart ? (config.retry ? "上次结果" : "重新抠图") : "重试"}
                  </button>
                ) : (
                  <>
                    <Pipette />
                    <small title="点击或拖动选取背景，Ctrl+Z 撤回整笔">容差</small>
                    <input
                      type="range"
                      min="0"
                      max="100"
                      disabled={edited || saving}
                      value={config.tolerance}
                      aria-label="容差"
                      onChange={(e) => setParams({ ...config, tolerance: +e.target.value })}
                    />
                    <small className="cutNum">{config.tolerance}</small>
                    <label>
                      <input
                        type="checkbox"
                        checked={config.connected}
                        disabled={edited || saving}
                        onChange={(e) => setParams({ ...config, connected: e.target.checked })}
                      />
                      仅连通区域
                    </label>
                    <button
                      title="撤回取色"
                      disabled={(!config.points.length && !config.border) || edited || saving}
                      onClick={undoColor}
                    >
                      <Undo2 />
                    </button>
                  </>
                )}

                {!download && !config.smart && params && (
                  <>
                    <i className="cutSep" aria-hidden="true" />
                    <button disabled={locked || edited} onClick={automaticCut}>
                      自动抠图
                    </button>
                  </>
                )}
                {edited && (
                  <>
                    <i className="cutSep" aria-hidden="true" />
                    <button disabled={locked} onClick={() => setParams({ ...config })}>
                      重置修补
                    </button>
                  </>
                )}
                {(config.smart || download || !params) && (
                  <>
                    <i className="cutSep" aria-hidden="true" />
                    <button
                      disabled={locked || edited}
                      onClick={() => {
                        ask(false);
                        setParams({ ...defaults, border: automatic.current });
                      }}
                    >
                      <Pipette />
                      取色
                    </button>
                  </>
                )}
              </section>
              <footer className="cutBar cutMain">
                <button
                  disabled={locked || download || !params}
                  onClick={() => {
                    say("");
                    setSplitCompare(false);
                    fix(true);
                  }}
                >
                  <Brush />
                  修补
                </button>
                <label>
                  <input type="checkbox" checked={crop} onChange={(e) => setCrop(e.target.checked)} />
                  裁边
                </label>
                <i className="cutSep" aria-hidden="true" />
                {!embedded && (
                  <button disabled={locked || download || !params} onClick={() => void output("board")}>
                    <LayoutGrid />
                    画板
                  </button>
                )}
                <button disabled={locked || download || !params} onClick={() => void output("pin")}>
                  <Pin />
                  贴图
                </button>
                <button disabled={locked || download || !params} onClick={() => void output("save")}>
                  <Download />
                  保存
                </button>
                <button
                  className={embedded ? "" : "primary"}
                  disabled={locked || download || !params}
                  onClick={() => void output("copy")}
                >
                  <Copy />
                  复制
                </button>
                {embedded && (
                  <div className="cutFinish">
                    <button
                      className="primary"
                      title="添加为新图"
                      disabled={locked || download || !params}
                      onClick={() => void output("insert")}
                    >
                      完成
                    </button>
                    <button
                      className="primary"
                      aria-label="完成方式"
                      aria-expanded={menu}
                      disabled={locked || download || !params}
                      onClick={() => setMenu(!menu)}
                    >
                      ▾
                    </button>
                    {menu && (
                      <div>
                        <button
                          disabled={locked}
                          onClick={() => {
                            setMenu(false);
                            void output("insert");
                          }}
                        >
                          添加为新图
                        </button>
                        <button
                          disabled={locked}
                          onClick={() => {
                            setMenu(false);
                            void output("replace");
                          }}
                        >
                          替换原图
                        </button>
                      </div>
                    )}
                  </div>
                )}
              </footer>
            </>
          )}
        </div>
      </div>
      {discard && (
        <div className="cutDiscard">
          <section>
            放弃修补？<button onClick={() => confirmDiscard(false)}>继续编辑</button>
            <button className="primary" onClick={onClose}>
              放弃
            </button>
          </section>
        </div>
      )}
    </main>
  );
}
