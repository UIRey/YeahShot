import React, {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useRef,
  useState,
} from "react";

export interface DragAssetPayload {
  source: "history" | "clipboard";
  id: string;
  thumbUrl?: string;
  previewText?: string;
  colorHex?: string;
  isGif?: boolean;
  preferImage?: boolean;
  label: string;
}

interface ActiveDrag {
  asset: DragAssetPayload;
  x: number;
  y: number;
  overCanvas: boolean;
}

interface AssetDragContextValue {
  dragging: ActiveDrag | null;
  beginAssetPointerDown: (asset: DragAssetPayload, e: React.PointerEvent) => void;
  /** Returns true (once) if a pointer drag just finished, cancelling the originating click. */
  consumeDragClickSuppression: () => boolean;
}

const AssetDragContext = createContext<AssetDragContextValue>({
  dragging: null,
  beginAssetPointerDown: () => {},
  consumeDragClickSuppression: () => false,
});

export function useAssetDrag(): AssetDragContextValue {
  return useContext(AssetDragContext);
}

const DRAG_THRESHOLD_PX = 6;

export const AssetDragProvider: React.FC<{
  getDropRect: () => DOMRect | null;
  onDropOnCanvas: (asset: DragAssetPayload, clientX: number, clientY: number) => void;
  children: React.ReactNode;
}> = ({ getDropRect, onDropOnCanvas, children }) => {
  const [dragging, setDragging] = useState<ActiveDrag | null>(null);
  const suppressClickUntilRef = useRef<number>(0);

  const pendingRef = useRef<{
    asset: DragAssetPayload;
    startX: number;
    startY: number;
    active: boolean;
    pointerId: number;
  } | null>(null);

  const dropCbRef = useRef(onDropOnCanvas);
  dropCbRef.current = onDropOnCanvas;
  const rectCbRef = useRef(getDropRect);
  rectCbRef.current = getDropRect;

  const isInsideCanvas = useCallback((cx: number, cy: number) => {
    const r = rectCbRef.current();
    if (!r) return false;
    return cx >= r.left && cx <= r.right && cy >= r.top && cy <= r.bottom;
  }, []);

  const beginAssetPointerDown = useCallback(
    (asset: DragAssetPayload, e: React.PointerEvent) => {
      if (e.button !== 0) return;
      // Ignore clicks directly on action buttons inside a card
      if ((e.target as HTMLElement).closest("[data-no-drag='true']")) return;
      pendingRef.current = {
        asset,
        startX: e.clientX,
        startY: e.clientY,
        active: false,
        pointerId: e.pointerId,
      };
    },
    [],
  );

  const consumeDragClickSuppression = useCallback(() => {
    if (Date.now() < suppressClickUntilRef.current) {
      suppressClickUntilRef.current = 0;
      return true;
    }
    return false;
  }, []);

  useEffect(() => {
    const onMove = (e: PointerEvent) => {
      const p = pendingRef.current;
      if (!p) return;
      const dist = Math.hypot(e.clientX - p.startX, e.clientY - p.startY);
      if (!p.active && dist >= DRAG_THRESHOLD_PX) {
        p.active = true;
      }
      if (p.active) {
        setDragging({
          asset: p.asset,
          x: e.clientX,
          y: e.clientY,
          overCanvas: isInsideCanvas(e.clientX, e.clientY),
        });
      }
    };

    const onUp = (e: PointerEvent) => {
      const p = pendingRef.current;
      if (!p) return;
      pendingRef.current = null;
      if (p.active) {
        suppressClickUntilRef.current = Date.now() + 260;
        const hit = isInsideCanvas(e.clientX, e.clientY);
        setDragging(null);
        if (hit) {
          dropCbRef.current(p.asset, e.clientX, e.clientY);
        }
      }
    };

    const onCancel = () => {
      if (pendingRef.current?.active) {
        suppressClickUntilRef.current = Date.now() + 260;
      }
      pendingRef.current = null;
      setDragging(null);
    };

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape" && pendingRef.current) {
        e.stopPropagation();
        onCancel();
      }
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onCancel);
    window.addEventListener("keydown", onKeyDown, true);
    return () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onCancel);
      window.removeEventListener("keydown", onKeyDown, true);
    };
  }, [isInsideCanvas]);

  return (
    <AssetDragContext.Provider
      value={{ dragging, beginAssetPointerDown, consumeDragClickSuppression }}
    >
      {children}
      {dragging && (
        <div
          className="pointer-events-none fixed z-[100] -translate-x-1/2 -translate-y-1/2 select-none"
          style={{ left: dragging.x, top: dragging.y }}
        >
          <div
            className={`flex flex-col items-center gap-1 rounded-xl border p-1.5 shadow-2xl backdrop-blur-xl transition-transform ${
              dragging.overCanvas
                ? "scale-105 border-sky-400/75 bg-slate-950/90 ring-2 ring-sky-400/35"
                : "scale-95 border-white/25 bg-slate-950/80 opacity-85"
            }`}
          >
            {dragging.asset.thumbUrl ? (
              <div className="relative">
                <img
                  src={dragging.asset.thumbUrl}
                  alt=""
                  className="max-h-24 max-w-32 rounded-lg object-contain"
                />
                {dragging.asset.isGif && (
                  <span className="absolute right-1 top-1 rounded bg-rose-500/90 px-1 py-0.5 font-mono text-[9px] font-bold text-white">
                    GIF
                  </span>
                )}
              </div>
            ) : dragging.asset.colorHex ? (
              <div className="flex items-center gap-2 px-1.5 py-1">
                <span
                  className="h-7 w-7 shrink-0 rounded-lg border border-white/20 shadow"
                  style={{ backgroundColor: dragging.asset.colorHex }}
                />
                <span className="font-mono text-xs font-semibold text-slate-100">
                  {dragging.asset.colorHex}
                </span>
              </div>
            ) : (
              <div className="max-w-44 px-2 py-1 text-[11px] leading-snug text-slate-100 line-clamp-3">
                {dragging.asset.previewText || dragging.asset.label}
              </div>
            )}
            <span className="max-w-44 truncate px-1 text-[10px] font-medium text-sky-200">
              {dragging.overCanvas ? "松手加入画板" : dragging.asset.label}
            </span>
          </div>
        </div>
      )}
    </AssetDragContext.Provider>
  );
};
