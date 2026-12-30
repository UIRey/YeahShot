import type { BoardItem } from "@/lib/types";

// Mirror compose_board_collage_rgba: spacing and corner radius are output pixels.
export function freeCollage(items: BoardItem[], padding: number) {
  const minX = Math.min(...items.map(i => i.x));
  const minY = Math.min(...items.map(i => i.y));
  const spanW = Math.max(1, ...items.map(i => i.x + Math.max(1, i.displayW) - minX));
  const spanH = Math.max(1, ...items.map(i => i.y + Math.max(1, i.displayH) - minY));
  const density = Math.max(1, ...items.map(i =>
    Math.max(i.width / Math.max(1, i.displayW), i.height / Math.max(1, i.displayH))));
  const pad = padding * 2;
  const side = (span: number, s: number) => Math.max(1, Math.round(span * s)) + pad;
  const fits = (s: number) => side(spanW, s) * side(spanH, s) <= 48_000_000;
  let scale = Math.min(density, (8192 - pad) / Math.max(spanW, spanH));
  if (!fits(scale)) {
    let lo = 0, hi = scale;
    for (let n = 0; n < 32; n++) {
      const mid = (lo + hi) / 2;
      if (fits(mid)) lo = mid;
      else hi = mid;
    }
    scale = lo;
  }
  const width = side(spanW, scale);
  const height = side(spanH, scale);
  function axis(start: number, length: number, limit: number) {
    const left = Math.min(Math.round(start * scale), limit - 1);
    const right = Math.min(limit, Math.max(left + 1, Math.round((start + length) * scale)));
    return [left + padding, right - left];
  }
  const slots = items.map(item => {
    const [x, w] = axis(item.x - minX, item.displayW, width - pad);
    const [y, h] = axis(item.y - minY, item.displayH, height - pad);
    return { item, x, y, w, h };
  });
  return { width, height, slots, reduced: scale < density };
}

// Keep integer geometry in sync with plan_regular_collage in board.rs.
export function regularCollage(
  items: BoardItem[], mode: "horizontal" | "vertical" | "grid",
  align: boolean, gap: number, padding: number,
) {
  if (!items.length || items.some(i => !(i.width > 0 && i.height > 0))) return null;
  const cols = mode === "grid" ? Math.ceil(Math.sqrt(items.length)) :
    mode === "horizontal" ? items.length : 1;
  const rows = Math.ceil(items.length / cols);
  const maxW = Math.max(...items.map(i => i.width));
  const maxH = Math.max(...items.map(i => i.height));
  const widths: number[] = Array(cols).fill(maxW);
  const heights: number[] = Array(rows).fill(maxH);
  items.forEach(({width, height}, i) => {
    if (mode === "horizontal") widths[i] = align ? Math.round(width * maxH / height) : width;
    if (mode === "vertical") heights[i] = align ? Math.round(height * maxW / width) : height;
  });
  if (Math.max(...widths, ...heights) > 0xffffffff) return null;
  const px = (v: number, s: number) => v ? Math.max(1, Math.round(v * s)) : 0;
  const extent = (sizes: number[], s: number) =>
    sizes.reduce((sum, size) => sum + px(size, s), 0) +
    2 * px(padding, s) + (sizes.length - 1) * px(gap, s);
  function fits(s: number) {
    const w = extent(widths, s), h = extent(heights, s);
    return w <= 8192 && h <= 8192 && w * h <= 48_000_000;
  }
  let scale = 1;
  if (!fits(1)) {
    if (!fits(0)) return null;
    let lo = 0, hi = 1;
    for (let n = 0; n < 48; n++) {
      const mid = (lo + hi) / 2;
      if (fits(mid)) lo = mid;
      else hi = mid;
    }
    scale = lo;
  }
  function tracks(sizes: number[]) {
    let pos = px(padding, scale);
    return sizes.map(size => {
      const start = pos, length = px(size, scale);
      pos += length + px(gap, scale);
      return {start, length};
    });
  }
  const xs = tracks(widths), ys = tracks(heights);
  const slots = items.map((item, i) => {
    const col = xs[i % cols], row = ys[Math.floor(i / cols)];
    const factor = align ? Math.min(col.length / item.width, row.length / item.height) : scale;
    const w = align && mode !== "grid" ? col.length : Math.min(col.length, px(item.width, factor));
    const h = align && mode !== "grid" ? row.length : Math.min(row.length, px(item.height, factor));
    return {item, w, h, x: col.start + Math.floor((col.length - w) / 2),
      y: row.start + Math.floor((row.length - h) / 2)};
  });
  return {slots, width: extent(widths, scale), height: extent(heights, scale), reduced: scale < 1};
}
