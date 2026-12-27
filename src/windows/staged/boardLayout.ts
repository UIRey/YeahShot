import type { BoardItem, BoardViewport } from "@/lib/types";

export interface Box {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface SnapGuide {
  axis: "x" | "y";
  pos: number;
  start: number;
  end: number;
}

export function getBoundingBox(items: BoardItem[]): Box | null {
  if (!items.length) return null;
  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;
  for (const it of items) {
    minX = Math.min(minX, it.x);
    minY = Math.min(minY, it.y);
    maxX = Math.max(maxX, it.x + it.displayW);
    maxY = Math.max(maxY, it.y + it.displayH);
  }
  return { x: minX, y: minY, w: Math.max(1, maxX - minX), h: Math.max(1, maxY - minY) };
}

export function computeFitViewport(
  items: BoardItem[],
  viewW: number,
  viewH: number,
  pad = 72,
  maxZoom = 1.5,
): BoardViewport {
  const box = getBoundingBox(items);
  if (!box || viewW <= 0 || viewH <= 0) {
    return { panX: viewW * 0.5, panY: viewH * 0.5, zoom: 1 };
  }
  const availW = Math.max(120, viewW - pad * 2);
  const availH = Math.max(120, viewH - pad * 2);
  const zoom = Math.max(0.1, Math.min(maxZoom, availW / box.w, availH / box.h));
  const panX = viewW * 0.5 - (box.x + box.w * 0.5) * zoom;
  const panY = viewH * 0.5 - (box.y + box.h * 0.5) * zoom;
  return { panX, panY, zoom };
}

/**
 * Compact shelf auto-layout. When `respectPinned` is true, manually moved items stay put
 * and unpinned items neatly fill space below them.
 */
export function autoPackItems(items: BoardItem[], respectPinned: boolean, gap = 24): BoardItem[] {
  const next = items.map((i) => ({ ...i }));
  const pinned = respectPinned ? next.filter((i) => i.pinnedPos) : [];
  const targets = respectPinned ? next.filter((i) => !i.pinnedPos) : next;
  if (!targets.length) return next;

  let startX = 0;
  let cursorY = 0;
  if (pinned.length > 0) {
    const pBox = getBoundingBox(pinned)!;
    startX = pBox.x;
    cursorY = pBox.y + pBox.h + gap * 1.5;
  }

  // Adaptive row width based on total area so layouts look balanced (approx 16:10)
  const totalArea = targets.reduce((sum, i) => sum + (i.displayW + gap) * (i.displayH + gap), 0);
  const maxRowW = Math.max(760, Math.min(1360, Math.sqrt(totalArea * 1.55)));

  let cursorX = startX;
  let rowH = 0;
  for (const item of targets) {
    if (!respectPinned) item.pinnedPos = false;
    if (cursorX > startX && cursorX - startX + item.displayW > maxRowW) {
      cursorX = startX;
      cursorY += rowH + gap;
      rowH = 0;
    }
    item.x = Math.round(cursorX);
    item.y = Math.round(cursorY);
    cursorX += item.displayW + gap;
    rowH = Math.max(rowH, item.displayH);
  }
  return next;
}

export type ArrangeKind = "compact" | "horizontal" | "vertical" | "grid";

export function arrangeTargetItems(
  allItems: BoardItem[],
  targetIds: Set<string>,
  kind: ArrangeKind,
  gap = 20,
): BoardItem[] {
  const targets = allItems.filter((i) => targetIds.has(i.id));
  if (targets.length < 2) return allItems;
  const originBox = getBoundingBox(targets)!;
  const map = new Map<string, { x: number; y: number; displayW: number; displayH: number }>();

  if (kind === "compact") {
    const packed = autoPackItems(
      targets.map((t) => ({ ...t, pinnedPos: false })),
      false,
      gap,
    );
    for (const p of packed) {
      map.set(p.id, {
        x: Math.round(originBox.x + p.x),
        y: Math.round(originBox.y + p.y),
        displayW: p.displayW,
        displayH: p.displayH,
      });
    }
  } else if (kind === "horizontal") {
    const avgH = targets.reduce((s, i) => s + i.displayH, 0) / targets.length;
    let cx = originBox.x;
    for (const it of targets) {
      const h = Math.round(avgH);
      const ratio = it.kind === "text"
        ? it.displayW / Math.max(1, it.displayH)
        : it.width / Math.max(1, it.height);
      const w = Math.max(40, Math.round(ratio * h));
      map.set(it.id, { x: Math.round(cx), y: Math.round(originBox.y), displayW: w, displayH: h });
      cx += w + gap;
    }
  } else if (kind === "vertical") {
    const avgW = targets.reduce((s, i) => s + i.displayW, 0) / targets.length;
    let cy = originBox.y;
    for (const it of targets) {
      const w = Math.round(avgW);
      const ratio = it.kind === "text"
        ? it.displayH / Math.max(1, it.displayW)
        : it.height / Math.max(1, it.width);
      const h = Math.max(40, Math.round(ratio * w));
      map.set(it.id, { x: Math.round(originBox.x), y: Math.round(cy), displayW: w, displayH: h });
      cy += h + gap;
    }
  } else {
    // Grid
    const cols = Math.ceil(Math.sqrt(targets.length));
    const cellW = Math.max(...targets.map((t) => t.displayW));
    const cellH = Math.max(...targets.map((t) => t.displayH));
    targets.forEach((it, idx) => {
      const c = idx % cols;
      const r = Math.floor(idx / cols);
      const cx = originBox.x + c * (cellW + gap) + (cellW - it.displayW) * 0.5;
      const cy = originBox.y + r * (cellH + gap) + (cellH - it.displayH) * 0.5;
      map.set(it.id, { x: Math.round(cx), y: Math.round(cy), displayW: it.displayW, displayH: it.displayH });
    });
  }

  return allItems.map((it) => {
    const upd = map.get(it.id);
    if (!upd) return it;
    return { ...it, ...upd, pinnedPos: true };
  });
}

export type AlignKind = "left" | "centerX" | "right" | "top" | "centerY" | "bottom";

export function alignTargetItems(
  allItems: BoardItem[],
  targetIds: Set<string>,
  kind: AlignKind,
): BoardItem[] {
  const targets = allItems.filter((i) => targetIds.has(i.id));
  if (targets.length < 2) return allItems;
  const box = getBoundingBox(targets)!;
  return allItems.map((it) => {
    if (!targetIds.has(it.id)) return it;
    let { x, y } = it;
    switch (kind) {
      case "left":
        x = box.x;
        break;
      case "centerX":
        x = box.x + (box.w - it.displayW) * 0.5;
        break;
      case "right":
        x = box.x + box.w - it.displayW;
        break;
      case "top":
        y = box.y;
        break;
      case "centerY":
        y = box.y + (box.h - it.displayH) * 0.5;
        break;
      case "bottom":
        y = box.y + box.h - it.displayH;
        break;
    }
    return { ...it, x: Math.round(x), y: Math.round(y), pinnedPos: true };
  });
}

/**
 * Magnetic alignment snapping for dragged bounding box against stationary board items.
 */
export function computeSnap(
  moving: Box,
  others: BoardItem[],
  thresholdWorld: number,
): { snapDx: number; snapDy: number; guides: SnapGuide[] } {
  let bestDx: number | null = null;
  let bestDy: number | null = null;
  let bestXGuide: SnapGuide | null = null;
  let bestYGuide: SnapGuide | null = null;

  const mXs = [moving.x, moving.x + moving.w * 0.5, moving.x + moving.w];
  const mYs = [moving.y, moving.y + moving.h * 0.5, moving.y + moving.h];

  for (const o of others) {
    const oXs = [o.x, o.x + o.displayW * 0.5, o.x + o.displayW];
    const oYs = [o.y, o.y + o.displayH * 0.5, o.y + o.displayH];

    for (const mx of mXs) {
      for (const ox of oXs) {
        const d = ox - mx;
        if (Math.abs(d) <= thresholdWorld && (bestDx === null || Math.abs(d) < Math.abs(bestDx))) {
          bestDx = d;
          bestXGuide = {
            axis: "x",
            pos: ox,
            start: Math.min(moving.y, o.y) - 24,
            end: Math.max(moving.y + moving.h, o.y + o.displayH) + 24,
          };
        }
      }
    }

    for (const my of mYs) {
      for (const oy of oYs) {
        const d = oy - my;
        if (Math.abs(d) <= thresholdWorld && (bestDy === null || Math.abs(d) < Math.abs(bestDy))) {
          bestDy = d;
          bestYGuide = {
            axis: "y",
            pos: oy,
            start: Math.min(moving.x, o.x) - 24,
            end: Math.max(moving.x + moving.w, o.x + o.displayW) + 24,
          };
        }
      }
    }
  }

  const guides: SnapGuide[] = [];
  if (bestXGuide) guides.push(bestXGuide);
  if (bestYGuide) guides.push(bestYGuide);
  return {
    snapDx: bestDx ?? 0,
    snapDy: bestDy ?? 0,
    guides,
  };
}
