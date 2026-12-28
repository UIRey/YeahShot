import { captureTiming } from "@/lib/captureTiming";
import { putFrameRegion } from "./putFrameRegion";
import React, { useEffect, useRef, useState } from "react";
import type { LogicalRect } from "@/lib/types";
import { relativeLuminance } from "@/lib/color";
import {
  drawWatermarkOnCanvas,
  sampleRgbaLuminance,
  type WatermarkConfig,
} from "@/lib/watermark";

export type AnnotationTool =
  | "none"
  | "select"
  | "rect"
  | "ellipse"
  | "spotlight"
  | "loupe"
  | "step"
  | "emoji"
  | "arrow"
  | "pen"
  | "mosaic"
  | "eraser"
  | "text";
export type BackdropMode = "auto" | "light" | "dark";
export type LoupeShapeKind = "rect" | "circle";

export interface InpaintPatch {
  /** Physical coordinates in active_frame */
  x: number;
  y: number;
  width: number;
  height: number;
  dataUrl: string;
}

const inpaintImgCache = new Map<string, HTMLImageElement>();

export function preloadInpaintPatch(dataUrl: string, onLoaded?: () => void): HTMLImageElement {
  const existing = inpaintImgCache.get(dataUrl);
  if (existing) {
    if (existing.complete && onLoaded) onLoaded();
    return existing;
  }
  const img = new Image();
  img.onload = () => {
    if (onLoaded) onLoaded();
  };
  img.src = dataUrl;
  // Keep cache bounded so repeated captures never retain old patches
  if (inpaintImgCache.size > 64) {
    const firstKey = inpaintImgCache.keys().next().value;
    if (firstKey) inpaintImgCache.delete(firstKey);
  }
  inpaintImgCache.set(dataUrl, img);
  return img;
}

export function clearInpaintPatchCache(): void {
  inpaintImgCache.clear();
}

export interface AnnotationShape {
  id: number;
  tool: Exclude<AnnotationTool, "none" | "select">;
  color: string;
  strokeWidth: number;
  /** All coordinates are in overlay viewport CSS logical pixels — works seamlessly inside AND outside selection! */
  x1: number;
  y1: number;
  x2: number;
  y2: number;
  points?: Array<{ x: number; y: number }>;
  text?: string; fontSize?:number; spotlight?:boolean; textBgEnabled?:boolean; textBgRadiusRatio?:number; spotlightBorder?:boolean;
  /** Step number for `step` badges (1, 2, 3...) */
  stepNumber?: number;
  /** Emoji glyph for `emoji` stickers */
  emoji?: string;
  /** Logical diameter / font size for `step`, `emoji`, and `eraser` brush radius */
  size?: number;
  /** Loupe PiP callout center (logical CSS px), zoom factor (2..4), and shape */
  calloutX?: number;
  calloutY?: number;
  loupeZoom?: number;
  loupeShape?: LoupeShapeKind;
  /** Seamless Push-Pull healed RGBA patch for `eraser` strokes */
  inpaintPatch?: InpaintPatch;
}

interface AnnotationLayerProps {
  viewportWidth: number;
  viewportHeight: number;
  selection: LogicalRect;
  cardAt?: (x:number,y:number)=>LogicalRect|null;
  snapPoint?: (x:number,y:number)=>{x:number;y:number};
  activeTool: AnnotationTool; spotlight?:boolean; textBgEnabled?:boolean; textBgRadiusRatio?:number; spotlightBorder?:boolean;
  color: string;
  strokeWidth: number;
  nextStepNumber?: number;
  activeEmoji?: string;
  loupeZoom?: number;
  loupeShape?: LoupeShapeKind;
  eraserRadius?: number;
  watermark?: WatermarkConfig;
  watermarkRect?: LogicalRect;
  shapes: AnnotationShape[];
  onOutsideChange?:(outside:boolean)=>void;
  onAddShape: (shape: AnnotationShape) => void;
  onUpdateShape: (id: number, updater: (s: AnnotationShape) => AnnotationShape) => void;
  onDeleteShape: (id: number) => void;
  onCommitEraser?: (shape: AnnotationShape) => void;
  rgba: Uint8ClampedArray<ArrayBuffer> | null;
  frameWidth: number;
  frameHeight: number;
}

function parseHexRgb(hex: string): [number, number, number] {
  const clean = hex.replace("#", "");
  if (clean.length === 6) {
    return [
      parseInt(clean.slice(0, 2), 16) || 0,
      parseInt(clean.slice(2, 4), 16) || 0,
      parseInt(clean.slice(4, 6), 16) || 0,
    ];
  }
  return [239, 68, 68];
}

function haloColorForStroke(hex: string): string {
  const [r, g, b] = parseHexRgb(hex);
  return relativeLuminance(r, g, b) > 0.42
    ? "rgba(2, 6, 23, 0.72)"
    : "rgba(255, 255, 255, 0.72)";
}

function getLoupeGeometry(s: AnnotationShape): {
  srcX: number;
  srcY: number;
  srcW: number;
  srcH: number;
  outX: number;
  outY: number;
  outW: number;
  outH: number;
  zoom: number;
  shape: LoupeShapeKind;
} {
  const rawW = Math.abs(s.x2 - s.x1);
  const rawH = Math.abs(s.y2 - s.y1);
  const shape: LoupeShapeKind = s.loupeShape ?? "rect";
  const srcW = Math.max(24, shape === "circle" ? Math.max(rawW, rawH) : rawW);
  const srcH = Math.max(24, shape === "circle" ? srcW : rawH);
  const srcCx = (s.x1 + s.x2) * 0.5;
  const srcCy = (s.y1 + s.y2) * 0.5;
  const srcX = srcCx - srcW * 0.5;
  const srcY = srcCy - srcH * 0.5;

  const zoom = s.loupeZoom ?? 2.5;
  const maxDim = 420;
  const effZoom = Math.min(zoom, maxDim / Math.max(srcW, srcH, 1));
  const outW = Math.max(48, Math.round(srcW * effZoom));
  const outH = Math.max(48, Math.round(srcH * effZoom));
  const cx = s.calloutX ?? srcCx + srcW * 0.5 + outW * 0.5 + 28;
  const cy = s.calloutY ?? srcCy - 18;
  return {
    srcX,
    srcY,
    srcW,
    srcH,
    outX: cx - outW * 0.5,
    outY: cy - outH * 0.5,
    outW,
    outH,
    zoom: effZoom,
    shape,
  };
}

/** Computes the logical CSS bounding box of a single annotation shape */
let measureCtx:CanvasRenderingContext2D|null;
const textSizeOf=(s:AnnotationShape)=>s.fontSize??Math.round(13+s.strokeWidth*2.5);
const contrast=(color:string)=>relativeLuminance(...parseHexRgb(color))>.48?"#0f172a":"#fff";
export function getShapeBounds(s: AnnotationShape): LogicalRect {
  if (s.tool === "loupe") {
    const g = getLoupeGeometry(s);
    const pad = 10;
    const minX = Math.min(g.srcX, g.outX) - pad;
    const minY = Math.min(g.srcY, g.outY) - pad;
    const maxX = Math.max(g.srcX + g.srcW, g.outX + g.outW) + pad;
    const maxY = Math.max(g.srcY + g.srcH, g.outY + g.outH) + pad;
    return { x: minX, y: minY, width: Math.max(16, maxX - minX), height: Math.max(16, maxY - minY) };
  }
  if ((s.tool === "pen" || s.tool === "eraser") && s.points && s.points.length > 0) {
    let minX = Infinity;
    let minY = Infinity;
    let maxX = -Infinity;
    let maxY = -Infinity;
    for (const p of s.points) {
      if (p.x < minX) minX = p.x;
      if (p.y < minY) minY = p.y;
      if (p.x > maxX) maxX = p.x;
      if (p.y > maxY) maxY = p.y;
    }
    const pad = (s.tool === "eraser" ? (s.size ?? 14) : s.strokeWidth) + 4;
    return {
      x: minX - pad,
      y: minY - pad,
      width: Math.max(8, maxX - minX + pad * 2),
      height: Math.max(8, maxY - minY + pad * 2),
    };
  }
  if (s.tool === "step") {
    const d = s.size ?? 28;
    const r = d * 0.5 + 4;
    return { x: s.x1 - r, y: s.y1 - r, width: r * 2, height: r * 2 };
  }
  if (s.tool === "emoji") {
    const sz = s.size ?? 40;
    const half = sz * 0.58;
    return { x: s.x1 - half, y: s.y1 - half, width: half * 2, height: half * 2 };
  }
  if (s.tool === "text") {
    const f = textSizeOf(s), pad = s.textBgEnabled ? 0.48 * f : 4, py = s.textBgEnabled ? 0.24 * f : 4;
    const ctx = measureCtx ??= document.createElement("canvas").getContext("2d")!;
    ctx.font = '600 ' + f + 'px "Segoe UI", "Microsoft YaHei UI", sans-serif';
    const lines = (s.text ?? "").split(/\r?\n/);
    const maxW = Math.max(8, ...lines.map((l) => ctx.measureText(l).width));
    const totalH = lines.length > 1 ? (lines.length - 1) * f * 1.24 + f : f;
    return { x: s.x1 - pad, y: s.y1 - py, width: maxW + 2 * pad, height: totalH + 2 * py };
  }
  const pad = s.tool === "arrow" ? Math.max(10, s.strokeWidth * 3) : s.strokeWidth + 4;
  const minX = Math.min(s.x1, s.x2) - pad;
  const minY = Math.min(s.y1, s.y2) - pad;
  const maxX = Math.max(s.x1, s.x2) + pad;
  const maxY = Math.max(s.y1, s.y2) + pad;
  return { x: minX, y: minY, width: Math.max(8, maxX - minX), height: Math.max(8, maxY - minY) };
}

/** Checks whether any annotation extends outside the core selection rectangle */
export function hasOutsideAnnotations(shapes: AnnotationShape[], selection: LogicalRect): boolean {
  const sRight = selection.x + selection.width;
  const sBottom = selection.y + selection.height;
  for (const s of shapes) {
    const b = getShapeBounds(s);
    if (
      b.x < selection.x - 2 ||
      b.y < selection.y - 2 ||
      b.x + b.width > sRight + 2 ||
      b.y + b.height > sBottom + 2
    ) {
      return true;
    }
  }
  return false;
}

/** Computes the union export rectangle covering `selection` + all outside annotations + safe margin */
export function computeExportLogicalRect(
  selection: LogicalRect,
  shapes: AnnotationShape[],
  backdropMode: BackdropMode,
  viewportW: number,
  viewportH: number
): { rect: LogicalRect; expanded: boolean } {
  const outside = hasOutsideAnnotations(shapes, selection);
  const forceBorder = backdropMode !== "auto";
  if (!outside && !forceBorder) {
    return { rect: selection, expanded: false };
  }

  let left = selection.x;
  let top = selection.y;
  let right = selection.x + selection.width;
  let bottom = selection.y + selection.height;

  for (const s of shapes) {
    const b = getShapeBounds(s);
    left = Math.min(left, b.x);
    top = Math.min(top, b.y);
    right = Math.max(right, b.x + b.width);
    bottom = Math.max(bottom, b.y + b.height);
  }

  const margin = 20;
  left = Math.max(0, Math.floor(left - margin));
  top = Math.max(0, Math.floor(top - margin));
  right = Math.min(viewportW, Math.ceil(right + margin));
  bottom = Math.min(viewportH, Math.ceil(bottom + margin));

  return {
    rect: {
      x: left,
      y: top,
      width: Math.max(16, right - left),
      height: Math.max(16, bottom - top),
    },
    expanded: true,
  };
}

/** Samples median luminance of the outer ring (10px..60px outside `selection`) to choose light vs dark frosted mask */
export function detectOutsideLuminance(
  rgba: Uint8ClampedArray<ArrayBuffer> | null,
  frameW: number,
  frameH: number,
  physSel: { x: number; y: number; width: number; height: number }
): number {
  if (!rgba || frameW <= 0 || frameH <= 0) return 0.2;
  const lums: number[] = [];
  const band = 44;
  const x0 = Math.max(0, physSel.x - band);
  const y0 = Math.max(0, physSel.y - band);
  const x1 = Math.min(frameW - 1, physSel.x + physSel.width + band);
  const y1 = Math.min(frameH - 1, physSel.y + physSel.height + band);

  const stepX = Math.max(4, Math.floor((x1 - x0) / 36));
  const stepY = Math.max(4, Math.floor((y1 - y0) / 36));

  for (let py = y0; py <= y1; py += stepY) {
    for (let px = x0; px <= x1; px += stepX) {
      // Skip pixels inside the selection itself — we only measure the OUTSIDE background!
      if (
        px >= physSel.x &&
        px <= physSel.x + physSel.width &&
        py >= physSel.y &&
        py <= physSel.y + physSel.height
      ) {
        continue;
      }
      const idx = (py * frameW + px) * 4;
      if (idx + 2 < rgba.length) {
        lums.push(relativeLuminance(rgba[idx], rgba[idx + 1], rgba[idx + 2]));
      }
    }
  }
  if (lums.length === 0) return 0.2;
  lums.sort((a, b) => a - b);
  return lums[Math.floor(lums.length / 2)];
}

function distToSegment(px: number, py: number, x1: number, y1: number, x2: number, y2: number): number {
  const dx = x2 - x1;
  const dy = y2 - y1;
  const lenSq = dx * dx + dy * dy;
  if (lenSq < 1e-4) return Math.hypot(px - x1, py - y1);
  const t = Math.max(0, Math.min(1, ((px - x1) * dx + (py - y1) * dy) / lenSq));
  return Math.hypot(px - (x1 + t * dx), py - (y1 + t * dy));
}

function hitTestLoupePart(s: AnnotationShape, px: number, py: number): "callout" | "source" | null {
  const g = getLoupeGeometry(s);
  if (px >= g.outX - 4 && px <= g.outX + g.outW + 4 && py >= g.outY - 4 && py <= g.outY + g.outH + 4) {
    return "callout";
  }
  if (px >= g.srcX - 4 && px <= g.srcX + g.srcW + 4 && py >= g.srcY - 4 && py <= g.srcY + g.srcH + 4) {
    return "source";
  }
  return null;
}

function hitTestShape(s: AnnotationShape, px: number, py: number): boolean {
  const tol = Math.max(10, s.strokeWidth + 6);
  if (s.tool === "loupe") {
    return hitTestLoupePart(s, px, py) !== null;
  }
  if (s.tool === "step") {
    const r = (s.size ?? 28) * 0.5 + 4;
    return Math.hypot(px - s.x1, py - s.y1) <= r;
  }
  if (s.tool === "emoji") {
    const r = (s.size ?? 40) * 0.58;
    return Math.hypot(px - s.x1, py - s.y1) <= r;
  }
  if (s.tool === "arrow") {
    return distToSegment(px, py, s.x1, s.y1, s.x2, s.y2) <= tol;
  }
  if (s.tool === "pen" && s.points && s.points.length > 1) {
    for (let i = 1; i < s.points.length; i++) {
      if (distToSegment(px, py, s.points[i - 1].x, s.points[i - 1].y, s.points[i].x, s.points[i].y) <= tol) {
        return true;
      }
    }
    return false;
  }
  if (s.tool === "rect" || s.tool === "spotlight") {
    const l = Math.min(s.x1, s.x2);
    const r = Math.max(s.x1, s.x2);
    const t = Math.min(s.y1, s.y2);
    const b = Math.max(s.y1, s.y2);
    const nearEdge =
      distToSegment(px, py, l, t, r, t) <= tol ||
      distToSegment(px, py, r, t, r, b) <= tol ||
      distToSegment(px, py, r, b, l, b) <= tol ||
      distToSegment(px, py, l, b, l, t) <= tol;
    return nearEdge||!!((s.spotlight||s.tool==="spotlight")&&px>=l&&px<=r&&py>=t&&py<=b);
  }
  if (s.tool === "ellipse") {
    const cx = (s.x1 + s.x2) * 0.5;
    const cy = (s.y1 + s.y2) * 0.5;
    const rx = Math.abs(s.x2 - s.x1) * 0.5;
    const ry = Math.abs(s.y2 - s.y1) * 0.5;
    const dx = px - cx;
    const dy = py - cy;
    const outRx = rx + tol;
    const outRy = ry + tol;
    const insideOuter = (dx * dx) / (outRx * outRx) + (dy * dy) / (outRy * outRy) <= 1;
    if (!insideOuter) return false;
    if(s.spotlight)return true;
    const inRx = rx - tol;
    const inRy = ry - tol;
    if (inRx <= 2 || inRy <= 2) return true;
    return (dx * dx) / (inRx * inRx) + (dy * dy) / (inRy * inRy) >= 1;
  }
  const b = getShapeBounds(s);
  return px >= b.x && px <= b.x + b.width && py >= b.y && py <= b.y + b.height;
}

function drawTaperedArrow(
  ctx: CanvasRenderingContext2D,
  x1: number,
  y1: number,
  x2: number,
  y2: number,
  width: number,
  color: string,
  scale=1
) {
  const len=Math.hypot(x2-x1,y2-y1);
  const head=Math.min(len*.48,Math.max(14*scale,width*4.4)), wing=head*.42;
  const neck=Math.min(wing*.48,Math.max(2.2*scale,width*.92)),tail=Math.max(.6*scale,neck*.14);
  ctx.save();ctx.translate(x1,y1);ctx.rotate(Math.atan2(y2-y1,x2-x1));
  ctx.beginPath();ctx.moveTo(0,-tail);ctx.lineTo(len-head,-neck);ctx.lineTo(len-head,-wing);
  ctx.lineTo(len,0);ctx.lineTo(len-head,wing);ctx.lineTo(len-head,neck);ctx.lineTo(0,tail);
  ctx.closePath();ctx.fillStyle=color;ctx.fill();ctx.restore();
}

function drawMosaicRect(
  ctx: CanvasRenderingContext2D,
  rx: number,
  ry: number,
  rw: number,
  rh: number,
  offsetX: number,
  offsetY: number,
  scaleX: number,
  scaleY: number,
  rgba: Uint8ClampedArray<ArrayBuffer> | null,
  frameW: number,
  frameH: number,
  viewportW: number,
  viewportH: number
) {
  if (!rgba || rw <= 1 || rh <= 1 || !viewportW || !viewportH || scaleX <= 0 || scaleY <= 0) return;
  // Drawing coordinates are CSS pixels in preview and crop-relative physical
  // pixels in export. Sample the same desktop pixel in both cases.
  const sx = frameW / viewportW;
  const sy = frameH / viewportH;
  const block = Math.max(8, Math.round(10 * (sx + sy) * 0.5));
  const bw = block * scaleX / sx;
  const bh = block * scaleY / sy;
  for (let y = ry; y < ry + rh; y += bh) {
    for (let x = rx; x < rx + rw; x += bw) {
      const px = Math.max(0, Math.min(frameW - 1, Math.round((offsetX + x / scaleX) * sx + block / 2)));
      const py = Math.max(0, Math.min(frameH - 1, Math.round((offsetY + y / scaleY) * sy + block / 2)));
      const idx = (py * frameW + px) * 4;
      ctx.fillStyle = `rgb(${rgba[idx] ?? 20}, ${rgba[idx + 1] ?? 20}, ${rgba[idx + 2] ?? 20})`;
      ctx.fillRect(x, y, Math.min(bw, rx + rw - x), Math.min(bh, ry + rh - y));
    }
  }
}

function drawLoupeCallout(
  ctx: CanvasRenderingContext2D,
  s: AnnotationShape,
  originCssX: number,
  originCssY: number,
  scaleX: number,
  scaleY: number,
  rgba: Uint8ClampedArray<ArrayBuffer> | null,
  frameW: number,
  frameH: number,
  viewportW: number,
  viewportH: number,
  selection: LogicalRect
) {
  if (!rgba || frameW <= 0 || frameH <= 0 || viewportW <= 0 || viewportH <= 0) return;
  const g = getLoupeGeometry(s);
  const avgScale = (scaleX + scaleY) * 0.5;
  const halo = haloColorForStroke(s.color);

  // Canvas draw coordinates (work seamlessly for both 1x CSS overlay & 1:1 physical export!)
  const sx = (g.srcX - originCssX) * scaleX;
  const sy = (g.srcY - originCssY) * scaleY;
  const sw = g.srcW * scaleX;
  const sh = g.srcH * scaleY;

  const ox = (g.outX - originCssX) * scaleX;
  const oy = (g.outY - originCssY) * scaleY;
  const ow = g.outW * scaleX;
  const oh = g.outH * scaleY;

  // Map logical CSS source box -> exact physical pixel coordinates in `rgba`
  const physScaleX = frameW / viewportW;
  const physScaleY = frameH / viewportH;
  const px0 = Math.max(0, Math.min(frameW - 1, Math.round(g.srcX * physScaleX)));
  const py0 = Math.max(0, Math.min(frameH - 1, Math.round(g.srcY * physScaleY)));
  const pw = Math.max(1, Math.min(frameW - px0, Math.round(g.srcW * physScaleX)));
  const ph = Math.max(1, Math.min(frameH - py0, Math.round(g.srcH * physScaleY)));

  // Extract crisp raw physical pixels of source region onto tiny offscreen canvas
  const patchCanvas = document.createElement("canvas");
  patchCanvas.width = pw;
  patchCanvas.height = ph;
  const pctx = patchCanvas.getContext("2d");
  if (!pctx) return;
  // Never read outside the current selection, even after it is resized.
  const l = Math.max(px0, Math.ceil(selection.x * physScaleX));
  const t = Math.max(py0, Math.ceil(selection.y * physScaleY));
  const r = Math.min(px0 + pw, Math.floor((selection.x + selection.width) * physScaleX));
  const b = Math.min(py0 + ph, Math.floor((selection.y + selection.height) * physScaleY));
  if (r > l && b > t) {
    const rows = rgba.subarray(t * frameW * 4, b * frameW * 4);
    pctx.putImageData(new ImageData(rows, frameW, b-t), -px0, t-py0, l, 0, r-l, b-t);
  }

  // 1. Connector line between source center and callout center
  const scx = sx + sw * 0.5;
  const scy = sy + sh * 0.5;
  const ocx = ox + ow * 0.5;
  const ocy = oy + oh * 0.5;

  ctx.save();
  ctx.lineCap = "round";
  ctx.beginPath();
  ctx.moveTo(scx, scy);
  ctx.lineTo(ocx, ocy);
  ctx.strokeStyle = halo;
  ctx.lineWidth = Math.max(3.5, 4 * avgScale);
  ctx.stroke();
  ctx.strokeStyle = s.color;
  ctx.lineWidth = Math.max(1.8, 2 * avgScale);
  ctx.stroke();
  ctx.restore();

  // 2. Source focus outline
  ctx.save();
  ctx.lineWidth = Math.max(1.8, 2 * avgScale);
  if (g.shape === "circle") {
    ctx.beginPath();
    ctx.ellipse(scx, scy, sw * 0.5, sh * 0.5, 0, 0, Math.PI * 2);
  } else {
    ctx.beginPath();
    ctx.roundRect(sx, sy, sw, sh, Math.max(4, 6 * avgScale));
  }
  ctx.strokeStyle = halo;
  ctx.lineWidth = Math.max(3.5, 4 * avgScale);
  ctx.stroke();
  ctx.strokeStyle = s.color;
  ctx.lineWidth = Math.max(1.8, 2 * avgScale);
  ctx.setLineDash([4 * avgScale, 3 * avgScale]);
  ctx.stroke();
  ctx.restore();

  // 3. Elevated Magnified PiP Callout (drop shadow + clipped zoomed image + crisp colored ring + zoom badge)
  const traceCalloutPath = () => {
    ctx.beginPath();
    if (g.shape === "circle") {
      ctx.ellipse(ocx, ocy, ow * 0.5, oh * 0.5, 0, 0, Math.PI * 2);
    } else {
      ctx.roundRect(ox, oy, ow, oh, Math.max(10, 14 * avgScale));
    }
  };

  ctx.save();
  traceCalloutPath();
  ctx.shadowColor = "rgba(2, 6, 23, 0.52)";
  ctx.shadowBlur = Math.max(14, 22 * avgScale);
  ctx.shadowOffsetY = Math.max(4, 6 * avgScale);
  ctx.fillStyle = "#0F172A";
  ctx.fill();
  ctx.restore();

  ctx.save();
  traceCalloutPath();
  ctx.clip();
  ctx.imageSmoothingEnabled = g.zoom < 2.2;
  ctx.imageSmoothingQuality = "high";
  ctx.drawImage(patchCanvas, 0, 0, pw, ph, ox, oy, ow, oh);
  ctx.restore();

  // Crisp accent border + subtle outer contrast halo
  ctx.save();
  traceCalloutPath();
  ctx.strokeStyle = halo;
  ctx.lineWidth = Math.max(4.5, 5.2 * avgScale);
  ctx.stroke();
  ctx.strokeStyle = s.color;
  ctx.lineWidth = Math.max(2.4, 2.8 * avgScale);
  ctx.stroke();

  // Compact zoom badge pill inside bottom-right (rect) or bottom-center (circle)
  const badgeText = `${g.zoom.toFixed(1).replace(/\.0$/, "")}×`;
  const bFont = Math.max(10, Math.round(11 * avgScale));
  ctx.font = `700 ${bFont}px "Segoe UI", sans-serif`;
  const tw = ctx.measureText(badgeText).width;
  const bw = tw + 10 * avgScale;
  const bh = bFont + 6 * avgScale;
  const bx = g.shape === "circle" ? ocx - bw * 0.5 : ox + ow - bw - 8 * avgScale;
  const by = oy + oh - bh - 8 * avgScale;
  ctx.beginPath();
  ctx.roundRect(bx, by, bw, bh, bh * 0.5);
  ctx.fillStyle = "rgba(15, 23, 42, 0.82)";
  ctx.fill();
  ctx.fillStyle = "#F8FAFC";
  ctx.textAlign = "center";
  ctx.textBaseline = "middle";
  ctx.fillText(badgeText, bx + bw * 0.5, by + bh * 0.5 + 0.5 * avgScale);
  ctx.restore();
}

export function renderShapesOntoContext(
  ctx: CanvasRenderingContext2D,
  originCssX: number,
  originCssY: number,
  scaleX: number,
  scaleY: number,
  shapes: AnnotationShape[],
  rgba: Uint8ClampedArray<ArrayBuffer> | null,
  frameW: number,
  frameH: number,
  highlightedId?: number | null,
  viewportW?: number,
  viewportH?: number,
  selection: LogicalRect = {x:0,y:0,width:frameW/scaleX,height:frameH/scaleY}
) {
  const avgScale = (scaleX + scaleY) * 0.5;
  const effVw = viewportW ?? (frameW > 0 ? frameW / Math.max(0.01, scaleX) : 1);
  const effVh = viewportH ?? (frameH > 0 ? frameH / Math.max(0.01, scaleY) : 1);

  // Intersect inverse clips so overlapping spotlights stay bright.
  const lights = shapes.filter(s=>(s.tool==="spotlight"||s.spotlight) && Math.abs(s.x1-s.x2)>1 && Math.abs(s.y1-s.y2)>1);
  if (lights.length) {
    const x=(selection.x-originCssX)*scaleX, y=(selection.y-originCssY)*scaleY;
    const w=selection.width*scaleX, h=selection.height*scaleY;
    ctx.save();
    ctx.beginPath(); ctx.rect(x,y,w,h); ctx.clip();
    for (const light of lights) {
      ctx.beginPath();
      ctx.rect(x,y,w,h);
      if(light.tool==="ellipse"){
        const cx=((light.x1+light.x2)/2-originCssX)*scaleX,cy=((light.y1+light.y2)/2-originCssY)*scaleY;
        const rx=Math.abs(light.x1-light.x2)*scaleX/2,ry=Math.abs(light.y1-light.y2)*scaleY/2;
        ctx.moveTo(cx+rx,cy);ctx.ellipse(cx,cy,rx,ry,0,0,Math.PI*2);
      }else ctx.rect((light.x1-originCssX)*scaleX,(light.y1-originCssY)*scaleY,(light.x2-light.x1)*scaleX,(light.y2-light.y1)*scaleY);
      ctx.clip("evenodd");
    }
    ctx.fillStyle="rgba(4, 9, 17, 0.56)";
    ctx.fillRect(x,y,w,h);
    ctx.restore();
  }
  for (const s of shapes) {
    const x1 = (s.x1 - originCssX) * scaleX;
    const y1 = (s.y1 - originCssY) * scaleY;
    const x2 = (s.x2 - originCssX) * scaleX;
    const y2 = (s.y2 - originCssY) * scaleY;
    const lw = s.strokeWidth * avgScale;
    const halo = haloColorForStroke(s.color);

    if (s.tool === "loupe") {
      drawLoupeCallout(
        ctx,
        s,
        originCssX,
        originCssY,
        scaleX,
        scaleY,
        rgba,
        frameW,
        frameH,
        effVw,
        effVh, selection
      );
    } else if (s.tool === "mosaic") {
      const rx = Math.min(x1, x2);
      const ry = Math.min(y1, y2);
      const rw = Math.abs(x2 - x1);
      const rh = Math.abs(y2 - y1);
      drawMosaicRect(ctx, rx, ry, rw, rh, originCssX, originCssY, scaleX, scaleY, rgba, frameW, frameH, effVw, effVh);
    } else if ((s.tool==="rect"&&!s.spotlight) || (s.tool==="spotlight" && s.spotlightBorder)) {
      const rx = Math.min(x1, x2);
      const ry = Math.min(y1, y2);
      const rw = Math.abs(x2 - x1);
      const rh = Math.abs(y2 - y1);
      ctx.save();
      ctx.lineJoin = "round";
      ctx.strokeStyle = halo;
      ctx.lineWidth = lw + Math.max(2.5, lw * 0.55);
      ctx.strokeRect(rx, ry, rw, rh);
      ctx.strokeStyle = s.color;
      ctx.lineWidth = lw;
      ctx.strokeRect(rx, ry, rw, rh);
      ctx.restore();
    } else if (s.tool === "ellipse"&&!s.spotlight) {
      const cx = (x1 + x2) * 0.5;
      const cy = (y1 + y2) * 0.5;
      const rx = Math.max(1, Math.abs(x2 - x1) * 0.5);
      const ry = Math.max(1, Math.abs(y2 - y1) * 0.5);
      ctx.save();
      ctx.beginPath();
      ctx.ellipse(cx, cy, rx, ry, 0, 0, Math.PI * 2);
      ctx.strokeStyle = halo;
      ctx.lineWidth = lw + Math.max(2.5, lw * 0.55);
      ctx.stroke();
      ctx.beginPath();
      ctx.ellipse(cx, cy, rx, ry, 0, 0, Math.PI * 2);
      ctx.strokeStyle = s.color;
      ctx.lineWidth = lw;
      ctx.stroke();
      ctx.restore();
    } else if (s.tool === "arrow") {
      drawTaperedArrow(ctx, x1, y1, x2, y2, s.strokeWidth*avgScale, s.color,avgScale);
    } else if (s.tool === "pen" && s.points && s.points.length > 1) {
      ctx.save();
      ctx.lineCap = "round";
      ctx.lineJoin = "round";
      ctx.beginPath();
      ctx.moveTo((s.points[0].x - originCssX) * scaleX, (s.points[0].y - originCssY) * scaleY);
      for (let i = 1; i < s.points.length; i++) {
        ctx.lineTo((s.points[i].x - originCssX) * scaleX, (s.points[i].y - originCssY) * scaleY);
      }
      ctx.strokeStyle = halo;
      ctx.lineWidth = lw + Math.max(2.5, lw * 0.55);
      ctx.stroke();
      ctx.strokeStyle = s.color;
      ctx.lineWidth = lw;
      ctx.stroke();
      ctx.restore();
    } else if (s.tool === "eraser") {
      if (s.inpaintPatch && frameW > 0 && frameH > 0) {
        const img = preloadInpaintPatch(s.inpaintPatch.dataUrl);
        if (img.complete && img.naturalWidth > 0) {
          const physToCssX = (viewportW ?? frameW) / frameW;
          const physToCssY = (viewportH ?? frameH) / frameH;
          const dx = (s.inpaintPatch.x * physToCssX - originCssX) * scaleX;
          const dy = (s.inpaintPatch.y * physToCssY - originCssY) * scaleY;
          const dw = s.inpaintPatch.width * physToCssX * scaleX;
          const dh = s.inpaintPatch.height * physToCssY * scaleY;
          ctx.drawImage(img, dx, dy, dw, dh);
        }
      } else if (s.points && s.points.length > 0) {
        const radiusPx = Math.max(4, (s.size ?? 14) * avgScale);
        ctx.save();
        ctx.lineCap = "round";
        ctx.lineJoin = "round";
        ctx.beginPath();
        ctx.moveTo((s.points[0].x - originCssX) * scaleX, (s.points[0].y - originCssY) * scaleY);
        if (s.points.length === 1) {
          ctx.lineTo((s.points[0].x - originCssX) * scaleX + 0.1, (s.points[0].y - originCssY) * scaleY);
        } else {
          for (let i = 1; i < s.points.length; i++) {
            ctx.lineTo((s.points[i].x - originCssX) * scaleX, (s.points[i].y - originCssY) * scaleY);
          }
        }
        ctx.strokeStyle = "rgba(56, 189, 248, 0.42)";
        ctx.lineWidth = radiusPx * 2;
        ctx.stroke();
        ctx.setLineDash([4, 3]);
        ctx.strokeStyle = "rgba(255, 255, 255, 0.85)";
        ctx.lineWidth = Math.max(1.2, 1.4 * avgScale);
        ctx.stroke();
        ctx.restore();
      }
    } else if (s.tool === "step") {
      const d = (s.size ?? 28) * avgScale;
      const r = d * 0.5;
      const [cr, cg, cb] = parseHexRgb(s.color);
      const numTextColor = relativeLuminance(cr, cg, cb) > 0.48 ? "#0F172A" : "#FFFFFF";
      ctx.save();
      ctx.shadowColor = "rgba(2, 6, 23, 0.36)";
      ctx.shadowBlur = Math.max(4, 6 * avgScale);
      ctx.shadowOffsetY = Math.max(1, 2 * avgScale);
      ctx.beginPath();
      ctx.arc(x1, y1, r, 0, Math.PI * 2);
      ctx.fillStyle = s.color;
      ctx.fill();
      ctx.shadowColor = "transparent";
      ctx.lineWidth = Math.max(2, 2.2 * avgScale);
      ctx.strokeStyle = halo;
      ctx.stroke();

      const label = String(s.stepNumber ?? 1);
      const fontPx = Math.round(d * (label.length >= 2 ? 0.52 : 0.6));
      ctx.font = `700 ${fontPx}px "Segoe UI", "Microsoft YaHei UI", sans-serif`;
      ctx.fillStyle = numTextColor;
      ctx.textAlign = "center";
      ctx.textBaseline = "middle";
      ctx.fillText(label, x1, y1 + avgScale * 0.5);
      ctx.restore();
    } else if (s.tool === "emoji" && s.emoji) {
      const fontPx = Math.round((s.size ?? 40) * avgScale);
      ctx.save();
      ctx.shadowColor = "rgba(2, 6, 23, 0.34)";
      ctx.shadowBlur = Math.max(4, 8 * avgScale);
      ctx.shadowOffsetY = Math.max(1, 2 * avgScale);
      ctx.font = `${fontPx}px "Segoe UI Emoji", "Apple Color Emoji", "Noto Color Emoji", sans-serif`;
      ctx.textAlign = "center";
      ctx.textBaseline = "middle";
      ctx.fillText(s.emoji, x1, y1 + avgScale);
      ctx.restore();
    } else if (s.tool === "text" && s.text) {
      const fontPx = textSizeOf(s) * avgScale;
      const lines = s.text.split(/\r?\n/);
      const lineH = fontPx * 1.24;
      ctx.save();
      ctx.font = `600 ${fontPx}px "Segoe UI", "Microsoft YaHei UI", sans-serif`;
      ctx.textBaseline = "top";
      ctx.lineJoin = "round";
      ctx.lineWidth = Math.max(3, fontPx * 0.18);
      ctx.strokeStyle = halo;
      if (s.textBgEnabled) {
        const maxW = Math.max(8, ...lines.map((l) => ctx.measureText(l).width));
        const totalH = lines.length > 1 ? (lines.length - 1) * lineH + fontPx : fontPx;
        const w = maxW + 0.96 * fontPx;
        const h = totalH + 0.48 * fontPx;
        ctx.beginPath();
        ctx.roundRect(
          x1 - 0.48 * fontPx,
          y1 - 0.24 * fontPx,
          w,
          h,
          Math.min(w, h) * 0.5 * Math.max(0, Math.min(1, s.textBgRadiusRatio ?? 0.35))
        );
        ctx.fillStyle = s.color;
        ctx.fill();
        ctx.fillStyle = contrast(s.color);
        lines.forEach((line, idx) => ctx.fillText(line, x1, y1 + idx * lineH));
      } else {
        ctx.fillStyle = s.color;
        lines.forEach((line, idx) => {
          const ly = y1 + idx * lineH;
          ctx.strokeText(line, x1, ly);
          ctx.fillText(line, x1, ly);
        });
      }
      ctx.restore();
    }

    // Subtle drag-selection indicator when hovering in Move mode
    if (highlightedId === s.id) {
      const b = getShapeBounds(s);
      ctx.save();
      ctx.setLineDash([4, 3]);
      ctx.strokeStyle = "#38BDF8";
      ctx.lineWidth = 1.5 * avgScale;
      ctx.strokeRect(
        (b.x - originCssX) * scaleX,
        (b.y - originCssY) * scaleY,
        b.width * scaleX,
        b.height * scaleY
      );
      ctx.restore();
    }
  }
}

/**
 * Lossless 1:1 physical-pixel composite export:
 * - If outside annotations or custom backdrop are active, renders:
 *   1) Blurred & tinted light/dark frosted backdrop outside the selection
 *   2) Crisp unblurred original selection with subtle elevated focus shadow
 *   3) All annotations (inside, crossing, and outside) with auto-contrast halos
 */
function buildCompositeExportCanvas(
  rgba: Uint8ClampedArray<ArrayBuffer>,
  frameW: number,
  frameH: number,
  viewportW: number,
  viewportH: number,
  selection: LogicalRect,
  exportRect: LogicalRect,
  useOutsideBackdrop: boolean,
  backdropIsLight: boolean,
  backdropOpacity: number,
  shapes: AnnotationShape[],
  watermark?: WatermarkConfig,
  radiusPx = 0
): HTMLCanvasElement | null {
  const sx = frameW / Math.max(1, viewportW);
  const sy = frameH / Math.max(1, viewportH);

  const ex = Math.max(0, Math.min(frameW - 1, Math.round(exportRect.x * sx)));
  const ey = Math.max(0, Math.min(frameH - 1, Math.round(exportRect.y * sy)));
  const ew = Math.max(1, Math.min(frameW - ex, Math.round(exportRect.width * sx)));
  const eh = Math.max(1, Math.min(frameH - ey, Math.round(exportRect.height * sy)));

  const off = document.createElement("canvas");
  off.width = ew;
  off.height = eh;
  const ctx = off.getContext("2d");
  if (!ctx) return null;

  // Extract raw physical pixels of export region
  const rawCanvas = document.createElement("canvas");
  rawCanvas.width = ew;
  rawCanvas.height = eh;
  const rawCtx = rawCanvas.getContext("2d");
  if (!rawCtx) return null;

  putFrameRegion(rawCtx, rgba, frameW, ex, ey, ew, eh);

  if (useOutsideBackdrop) {
    // 1. Blurred periphery backdrop (slight overscan draw prevents dark edge bleed)
    ctx.save();
    ctx.fillStyle = backdropIsLight ? "#F8FAFC" : "#070B14";
    ctx.fillRect(0, 0, ew, eh);
    ctx.filter = `blur(${Math.round(11 * ((sx + sy) * 0.5))}px)`;
    ctx.drawImage(rawCanvas, 0, 0);
    ctx.restore();

    // 2. Smart light/dark translucent glass tint over periphery
    ctx.fillStyle = backdropIsLight
      ? `rgba(255, 255, 255, ${backdropOpacity})`
      : `rgba(8, 12, 22, ${backdropOpacity})`;
    ctx.fillRect(0, 0, ew, eh);

    // 3. Sharp unblurred core selection popped cleanly above the frosted periphery
    const selRelX = Math.round((selection.x - exportRect.x) * sx);
    const selRelY = Math.round((selection.y - exportRect.y) * sy);
    const selW = Math.max(1, Math.round(selection.width * sx));
    const selH = Math.max(1, Math.round(selection.height * sy));

    ctx.save();
    ctx.shadowColor = backdropIsLight ? "rgba(15, 23, 42, 0.24)" : "rgba(0, 0, 0, 0.58)";
    ctx.shadowBlur = Math.round(22 * ((sx + sy) * 0.5));
    ctx.shadowOffsetY = Math.round(6 * sy);
    ctx.fillStyle = "#000000";
    ctx.fillRect(selRelX, selRelY, selW, selH);
    ctx.restore();

    ctx.drawImage(rawCanvas, selRelX, selRelY, selW, selH, selRelX, selRelY, selW, selH);

    // Crisp hairline border separating focused subject from frosted periphery
    ctx.strokeStyle = backdropIsLight
      ? "rgba(15, 23, 42, 0.16)"
      : "rgba(255, 255, 255, 0.22)";
    ctx.lineWidth = Math.max(1, Math.round(sx));
    ctx.strokeRect(selRelX + 0.5, selRelY + 0.5, selW - 1, selH - 1);
  } else {
    ctx.drawImage(rawCanvas, 0, 0);
  }

  // 4. Composite all annotations (inside, crossing, outside) at 1:1 physical scale
  renderShapesOntoContext(
    ctx,
    exportRect.x,
    exportRect.y,
    sx,
    sy,
    shapes,
    rgba,
    frameW,
    frameH,
    null,
    viewportW,
    viewportH, selection
  );

  // 5. Non-destructive custom watermark overlay (if enabled) with per-tile smart local contrast
  if (watermark?.enabled) {
    drawWatermarkOnCanvas(
      ctx,
      0,
      0,
      ew,
      eh,
      watermark,
      (sx + sy) * 0.5,
      (cx, cy) => sampleRgbaLuminance(rgba, frameW, frameH, ex + cx, ey + cy)
    );
  }

  if (radiusPx > 0) {
    ctx.setTransform(1,0,0,1,0,0)
    ctx.globalCompositeOperation = "destination-in"
    ctx.fillStyle = "#fff"
    ctx.beginPath()
    ctx.roundRect(0,0,ew,eh,Math.min(radiusPx,ew/2,eh/2))
    ctx.fill()
  }
  return off;
}

export function compositeExportWithBackdrop(
  rgba: Uint8ClampedArray<ArrayBuffer>,
  frameW: number,
  frameH: number,
  viewportW: number,
  viewportH: number,
  selection: LogicalRect,
  exportRect: LogicalRect,
  useOutsideBackdrop: boolean,
  backdropIsLight: boolean,
  backdropOpacity: number,
  shapes: AnnotationShape[],
  watermark?: WatermarkConfig,
  radiusPx = 0
): string {
  const off = buildCompositeExportCanvas(
    rgba, frameW, frameH, viewportW, viewportH, selection, exportRect,
    useOutsideBackdrop, backdropIsLight, backdropOpacity, shapes, watermark, radiusPx
  );
  return off ? off.toDataURL("image/png") : "";
}

/**
 * Non-blocking async PNG export using Chromium's off-thread `canvas.toBlob`,
 * preventing 150–400ms main-thread UI stalls on 4K high-DPI annotated captures.
 */
export async function compositeExportWithBackdropAsync(
  rgba: Uint8ClampedArray<ArrayBuffer>,
  frameW: number,
  frameH: number,
  viewportW: number,
  viewportH: number,
  selection: LogicalRect,
  exportRect: LogicalRect,
  useOutsideBackdrop: boolean,
  backdropIsLight: boolean,
  backdropOpacity: number,
  shapes: AnnotationShape[],
  watermark?: WatermarkConfig,
  radiusPx = 0
): Promise<string> {
  const off = buildCompositeExportCanvas(
    rgba, frameW, frameH, viewportW, viewportH, selection, exportRect,
    useOutsideBackdrop, backdropIsLight, backdropOpacity, shapes, watermark, radiusPx
  );
  if (!off) return "";
  const blob = await new Promise<Blob | null>((resolve) => {
    if (typeof off.toBlob === "function") {
      off.toBlob((b) => resolve(b), "image/png");
    } else {
      resolve(null);
    }
  });
  if (!blob) return off.toDataURL("image/png");
  return new Promise<string>((resolve) => {
    const reader = new FileReader();
    reader.onloadend = () =>
      resolve(typeof reader.result === "string" ? reader.result : off.toDataURL("image/png"));
    reader.onerror = () => resolve(off.toDataURL("image/png"));
    reader.readAsDataURL(blob);
  });
}

export interface BinaryCompositeExport {
  bytes: Uint8Array;
  format: "rgba" | "png";
  width: number;
  height: number;
}

/**
 * Stage 6 Scenario-Specific Binary Annotated Export (zero Base64 inflation):
 * - For Copy on small/medium selections (`!preferPng && width * height <= 1_200_000`), transfers
 *   raw RGBA bytes directly so both Chromium PNG compression and Rust PNG decompression are skipped.
 * - For Save (`preferPng === true`) or large >1.2MP / 4K selections, encodes PNG off-thread via
 *   `canvas.toBlob` and returns the raw `Uint8Array` PNG bytes directly without Base64 conversion.
 */
export async function compositeExportBinaryAsync(
  rgba: Uint8ClampedArray<ArrayBuffer>,
  frameW: number,
  frameH: number,
  viewportW: number,
  viewportH: number,
  selection: LogicalRect,
  exportRect: LogicalRect,
  useOutsideBackdrop: boolean,
  backdropIsLight: boolean,
  backdropOpacity: number,
  shapes: AnnotationShape[],
  watermark?: WatermarkConfig,
  radiusPx = 0,
  preferPng = false
): Promise<BinaryCompositeExport | null> {
  const started = performance.now();
  const off = buildCompositeExportCanvas(
    rgba,
    frameW,
    frameH,
    viewportW,
    viewportH,
    selection,
    exportRect,
    useOutsideBackdrop,
    backdropIsLight,
    backdropOpacity,
    shapes,
    watermark,
    radiusPx
  );
  if (!off) return null;
  captureTiming("compose", started);
  const encoding = performance.now();
  const ew = off.width;
  const eh = off.height;

  if (!preferPng && ew * eh <= 1_200_000) {
    const ctx = off.getContext("2d");
    if (ctx) {
      const imgData = ctx.getImageData(0, 0, ew, eh);
      captureTiming("rgba-read", encoding);
      return {
        bytes: new Uint8Array(imgData.data.buffer, imgData.data.byteOffset, imgData.data.byteLength),
        format: "rgba",
        width: ew,
        height: eh,
      };
    }
  }

  const blob = await new Promise<Blob | null>((resolve) => {
    if (typeof off.toBlob === "function") {
      off.toBlob((b) => resolve(b), "image/png");
    } else {
      resolve(null);
    }
  });
  if (blob) {
    const ab = await blob.arrayBuffer();
    captureTiming("png-encode-read", encoding);
    return {
      bytes: new Uint8Array(ab),
      format: "png",
      width: ew,
      height: eh,
    };
  }

  const ctx = off.getContext("2d");
  if (!ctx) return null;
  const imgData = ctx.getImageData(0, 0, ew, eh);
  captureTiming("rgba-read", encoding);
  return {
    bytes: new Uint8Array(imgData.data.buffer, imgData.data.byteOffset, imgData.data.byteLength),
    format: "rgba",
    width: ew,
    height: eh,
  };
}

export const AnnotationLayer: React.FC<AnnotationLayerProps> = ({
  viewportWidth,
  viewportHeight,
  selection,
  snapPoint, cardAt,
  activeTool,spotlight,textBgEnabled,textBgRadiusRatio,spotlightBorder,
  color,
  strokeWidth,
  nextStepNumber = 1,
  activeEmoji = "✅",
  loupeZoom = 2.5,
  loupeShape = "rect",
  eraserRadius = 14,
  watermark,
  watermarkRect = selection,
  shapes,
  onOutsideChange,onAddShape,
  onUpdateShape,
  onDeleteShape,
  onCommitEraser,
  rgba,
  frameWidth,
  frameHeight,
}) => {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const [draft, publishDraft] = useState<AnnotationShape | null>(null);
  useEffect(()=>{onOutsideChange?.(!!draft && hasOutsideAnnotations([draft],selection))},[draft,selection,onOutsideChange]);
  const currentDraft = useRef<AnnotationShape | null>(null);
  const setDraft = (next: AnnotationShape | null) => {
    currentDraft.current = next;
    publishDraft(next);
  };
  const [hoveredShapeId, setHoveredShapeId] = useState<number | null>(null);
  const [textInput,setTextInput]=useState<{x:number;y:number;value:string;original?:AnnotationShape}|null>(null);
  const inputRef=useRef<HTMLTextAreaElement>(null), mountedAt=useRef(0), textCancelRef=useRef(false);
  const editing=!!textInput;
  useEffect(()=>{if(editing){textCancelRef.current=false;mountedAt.current=performance.now();const id=requestAnimationFrame(()=>inputRef.current?.focus());return ()=>cancelAnimationFrame(id)}},[editing]);
  const [selectedId,selectId]=useState<number>();
  const cornerAnchorRef = useRef<{ ax: number; ay: number } | null>(null);
  useEffect(() => {
    if (activeTool !== "select") {
      selectId(undefined);
      cornerAnchorRef.current = null;
    }
  }, [activeTool]);
  const selectedShape=activeTool==="select"?shapes.find(s=>s.id===selectedId):undefined;
  const selectedText=selectedShape?.tool==="text"?selectedShape:undefined;
  const bounds=selectedText&&getShapeBounds(selectedText);
  const font=textInput?.original?textSizeOf(textInput.original):Math.round(13+strokeWidth*2.5);
  const bg=textInput?.original?.textBgEnabled??textBgEnabled;
  const ink=textInput?.original?.color??color;
  const [patchRev, setPatchRev] = useState(0);

  // Delete currently selected annotation via Delete / Backspace in select mode
  useEffect(() => {
    if (activeTool !== "select" || selectedId === undefined || editing) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Delete" && e.key !== "Backspace") return;
      const target = e.target as HTMLElement | null;
      if (target?.closest("input,textarea,select,[contenteditable='true']")) return;
      e.preventDefault();
      e.stopPropagation();
      onDeleteShape(selectedId);
      selectId(undefined);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [activeTool, selectedId, editing, onDeleteShape]);

  // Trigger clean canvas repaint whenever a freshly computed Push-Pull eraser PNG finishes decoding
  useEffect(() => {
    for (const s of shapes) {
      if (s.tool === "eraser" && s.inpaintPatch) {
        const img = preloadInpaintPatch(s.inpaintPatch.dataUrl, () => {
          setPatchRev((v) => v + 1);
        });
        if (img.complete && img.naturalWidth > 0) {
          // already ready
        }
      }
    }
  }, [shapes]);

  const moveDragRef = useRef<{
    id: number;
    lastX: number;
    lastY: number;
    loupePart?: "callout" | "source";
  } | null>(null);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const dpr = window.devicePixelRatio || 1;
    const width = Math.max(1, Math.round(viewportWidth * dpr));
    const height = Math.max(1, Math.round(viewportHeight * dpr));
    if (canvas.width !== width) canvas.width = width;
    if (canvas.height !== height) canvas.height = height;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;

    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, viewportWidth, viewportHeight);

    const all = textInput?.original ? shapes.filter(s=>s.id!==textInput.original!.id) : draft ? [...shapes,draft] : shapes;
    renderShapesOntoContext(
      ctx,
      0,
      0,
      1,
      1,
      all,
      rgba,
      frameWidth,
      frameHeight,
      activeTool === "select" ? hoveredShapeId : null,
      viewportWidth,
      viewportHeight, selection
    );

    if (watermark?.enabled && selection.width > 4 && selection.height > 4) {
      const sx = frameWidth / Math.max(1, viewportWidth);
      const sy = frameHeight / Math.max(1, viewportHeight);
      drawWatermarkOnCanvas(
        ctx,
        watermarkRect.x,
        watermarkRect.y,
        watermarkRect.width,
        watermarkRect.height,
        watermark,
        1,
        (cx, cy) => sampleRgbaLuminance(rgba, frameWidth, frameHeight, cx * sx, cy * sy)
      );
    }
  }, [
    textInput,
    viewportWidth,
    viewportHeight,
    selection,
    shapes,
    draft,
    rgba,
    frameWidth,
    frameHeight,
    activeTool,
    hoveredShapeId,
    watermark,
    watermarkRect,
    patchRev,
  ]);

  const commitText = () => {
    if (!textInput) return;
    const trimmed = textInput.value.trim();
    if(trimmed&&textInput.original) onUpdateShape(textInput.original.id,s=>({...s,text:trimmed}));
    else if (trimmed) {
      onAddShape({
        id: Date.now(),
        tool: "text",textBgEnabled,textBgRadiusRatio,
        color,
        strokeWidth,
        x1: textInput.x,
        y1: textInput.y,
        x2: textInput.x,
        y2: textInput.y,
        text: trimmed,
      });
    }
    setTextInput(null);
  };

  const findTopShapeAt = (x: number, y: number): AnnotationShape | null => {
    for (let i = shapes.length - 1; i >= 0; i--) {
      if (hitTestShape(shapes[i], x, y)) return shapes[i];
    }
    return null;
  };

  const focusPoint = (x:number,y:number,free:boolean)=>{
    const p = !free && snapPoint ? snapPoint(x,y) : {x,y};
    return {
      x:Math.max(selection.x,Math.min(selection.x+selection.width,p.x)),
      y:Math.max(selection.y,Math.min(selection.y+selection.height,p.y))
    };
  };
  const onMouseDown = (e: React.MouseEvent<HTMLCanvasElement>) => {
    if (activeTool === "none") return;
    flushMove();

    if (e.button !== 0) return;
    e.stopPropagation();

    let lx = e.clientX, ly = e.clientY;
    if(spotlight||activeTool==="loupe" || activeTool==="spotlight"){
      if(lx<selection.x || ly<selection.y || lx>selection.x+selection.width || ly>selection.y+selection.height) return;
      ({x:lx,y:ly}=focusPoint(lx,ly,e.altKey));
    }

    if (activeTool === "select") {
      const hit = findTopShapeAt(lx, ly);selectId(hit?.id);
      if (hit) {
        const loupePart = hit.tool === "loupe" ? hitTestLoupePart(hit, lx, ly) ?? "callout" : undefined;
        moveDragRef.current = { id: hit.id, lastX: lx, lastY: ly, loupePart };
        setHoveredShapeId(hit.id);
      }
      return;
    }

    if (activeTool === "step") {
      const size = strokeWidth <= 2 ? 24 : strokeWidth <= 4 ? 30 : 38;
      onAddShape({
        id: Date.now(),
        tool: "step",
        color,
        strokeWidth,
        x1: lx,
        y1: ly,
        x2: lx,
        y2: ly,
        stepNumber: nextStepNumber,
        size,
      });
      return;
    }

    if (activeTool === "emoji") {
      const size = strokeWidth <= 2 ? 32 : strokeWidth <= 4 ? 44 : 58;
      onAddShape({
        id: Date.now(),
        tool: "emoji",
        color,
        strokeWidth,
        x1: lx,
        y1: ly,
        x2: lx,
        y2: ly,
        emoji: activeEmoji,
        size,
      });
      return;
    }

    if (activeTool === "text") {
      e.preventDefault();commitText();requestAnimationFrame(()=>inputRef.current?.focus());
      const existing=findTopShapeAt(lx,ly);
      if(existing?.tool==="text"){
        if(e.detail>=2)setTextInput({original:existing,x:existing.x1,y:existing.y1,value:existing.text??""});
        return;
      }
      setTextInput({ x: lx, y: ly, value: "" });
      return;
    }

    setDraft({
      id: Date.now(),
      tool: activeTool, spotlightBorder,spotlight:!!spotlight&&(activeTool==="rect"||activeTool==="ellipse"),
      color,
      strokeWidth,
      x1: lx,
      y1: ly,
      x2: lx,
      y2: ly,
      points: activeTool === "pen" || activeTool === "eraser" ? [{ x: lx, y: ly }] : undefined,
      size: activeTool === "eraser" ? eraserRadius : undefined,
      loupeZoom: activeTool === "loupe" ? loupeZoom : undefined,
      loupeShape: activeTool === "loupe" ? loupeShape : undefined,
    });
  };

  const raf = useRef<number | null>(null);
  const pending = useRef<{ x: number; y: number; shift: boolean } | null>(null);
  const penPoints = useRef<{ x: number; y: number }[]>([]);
  React.useLayoutEffect(() => () => {
    if (raf.current !== null) cancelAnimationFrame(raf.current);
    raf.current = null;
    pending.current = null;
    penPoints.current = [];
  }, [activeTool]);

  const flushMove = () => {
    if (raf.current !== null) cancelAnimationFrame(raf.current);
    raf.current = null;
    const move = pending.current;
    if (!move) return;
    pending.current = null;
    const { x: lx, y: ly, shift } = move;

    if (moveDragRef.current) {
      const { id, lastX, lastY, loupePart } = moveDragRef.current;
      const dx = lx - lastX;
      const dy = ly - lastY;
      moveDragRef.current.lastX = lx;
      moveDragRef.current.lastY = ly;

      onUpdateShape(id, (s) => {
        if (s.tool === "loupe" && loupePart === "callout") {
          const g = getLoupeGeometry(s);
          return {
            ...s,
            calloutX: g.outX + g.outW * 0.5 + dx,
            calloutY: g.outY + g.outH * 0.5 + dy,
          };
        }
        if (s.tool === "loupe" && loupePart === "source") {
          const g=getLoupeGeometry(s);
          const dx=Math.max(selection.x-g.srcX, Math.min(lx-lastX,selection.x+selection.width-g.srcX-g.srcW));
          const dy=Math.max(selection.y-g.srcY, Math.min(ly-lastY,selection.y+selection.height-g.srcY-g.srcH));
          return {
            ...s,
            x1: s.x1 + dx,
            y1: s.y1 + dy,
            x2: s.x2 + dx,
            y2: s.y2 + dy,
          };
        }
        return {
          ...s,
          x1: s.x1 + dx,
          y1: s.y1 + dy,
          x2: s.x2 + dx,
          y2: s.y2 + dy,
          points: s.points?.map((p) => ({ x: p.x + dx, y: p.y + dy })),
        };
      });
      return;
    }

    if (activeTool === "select") {
      const hit = findTopShapeAt(lx, ly);
      setHoveredShapeId(hit ? hit.id : null);
      return;
    }

    const prev = currentDraft.current;
    if (!prev) return;
    if(shift&&prev.tool==="pen"){
      const slope=Math.tan(Math.PI/36),dx=Math.abs(lx-prev.x1),dy=Math.abs(ly-prev.y1);
      const x=dx<=dy*slope?prev.x1:lx,y=dy<=dx*slope?prev.y1:ly;
      penPoints.current=[];setDraft({...prev,x2:x,y2:y,points:[{x:prev.x1,y:prev.y1},{x,y}]});
    }else if (prev.tool === "pen" || prev.tool === "eraser") {
      setDraft({ ...prev, x2: lx, y2: ly, points: [...(prev.points ?? []), ...penPoints.current] });
      penPoints.current = [];
    } else if (shift && (prev.tool === "rect" || prev.tool === "spotlight" || prev.tool === "ellipse")) {
      const dx = lx - prev.x1;
      const dy = ly - prev.y1;
      const side = Math.max(Math.abs(dx), Math.abs(dy));
      setDraft({
        ...prev,
        x2: prev.x1 + (dx >= 0 ? side : -side),
        y2: prev.y1 + (dy >= 0 ? side : -side),
      });
    } else {
      setDraft({ ...prev, x2: lx, y2: ly });
    }
  };

  const onMouseMove = (e: React.MouseEvent<HTMLCanvasElement>) => {
    if (moveDragRef.current || currentDraft.current) e.stopPropagation();
    else if (activeTool !== "select") return;
    const focus = currentDraft.current?.tool;
    const {x,y} = currentDraft.current?.spotlight || focus==="loupe" || focus==="spotlight" ? focusPoint(e.clientX,e.clientY,e.altKey) : {x:e.clientX,y:e.clientY};
    if (currentDraft.current?.tool === "pen" || currentDraft.current?.tool === "eraser") {
      penPoints.current.push({ x, y });
    }
    pending.current = { x, y, shift: e.shiftKey };
    if (raf.current === null) raf.current = requestAnimationFrame(flushMove);
  };

  const onMouseUp = (e: React.MouseEvent<HTMLCanvasElement>) => {
    // A fast stroke can end before the next animation frame, and the
    // mouseup position may be newer than the final mousemove.
    const last = pending.current;
    const drag = moveDragRef.current;
    const shape = currentDraft.current;
    const x = last?.x ?? drag?.lastX ?? shape?.x2;
    const y = last?.y ?? drag?.lastY ?? shape?.y2;
    if (e.type === "mouseup" && (drag || shape) && (x !== e.clientX || y !== e.clientY)) {
      onMouseMove(e);
    }
    flushMove();
    if (moveDragRef.current) {
      e.stopPropagation();
      moveDragRef.current = null;
      return;
    }
    const draft = currentDraft.current;
    if (!draft) return;
    e.stopPropagation();
    if (draft.tool === "loupe") {
      // Allow either dragging a box OR single-clicking a detail point (auto 64x64 focus box!)
      const rawW = Math.abs(draft.x2 - draft.x1);
      const rawH = Math.abs(draft.y2 - draft.y1);
      let finalized: AnnotationShape =
        rawW < 10 && rawH < 10
          ? {
              ...draft,
              x1: draft.x1 - 32,
              y1: draft.y1 - 32,
              x2: draft.x1 + 32,
              y2: draft.y1 + 32,
            }
          : draft;
      if(rawW<10 && rawH<10 && !e.altKey && draft.loupeShape!=="circle"){
        const card=cardAt?.(e.clientX,e.clientY);
        if(card && Math.max(card.width,card.height)<=280 &&
          card.x>=selection.x && card.y>=selection.y &&
          card.x+card.width<=selection.x+selection.width && card.y+card.height<=selection.y+selection.height){
          finalized={...draft,x1:card.x,y1:card.y,x2:card.x+card.width,y2:card.y+card.height};
        }
      }
      const source = getLoupeGeometry(finalized);
      const width = Math.min(source.srcW, selection.width, source.shape==="circle"?selection.height:Infinity);
      const height = source.shape==="circle"?width:Math.min(source.srcH,selection.height);
      const x1=Math.max(selection.x,Math.min(source.srcX,selection.x+selection.width-width));
      const y1=Math.max(selection.y,Math.min(source.srcY,selection.y+selection.height-height));
      finalized={...finalized,x1,y1,x2:x1+width,y2:y1+height};
      const g = getLoupeGeometry(finalized);
      // Place callout cleanly beside the source detail without going off-screen
      const srcCx = g.srcX + g.srcW * 0.5;
      const srcCy = g.srcY + g.srcH * 0.5;
      let cx = srcCx + g.srcW * 0.5 + g.outW * 0.5 + 28;
      if (cx + g.outW * 0.5 > viewportWidth - 16) {
        cx = Math.max(g.outW * 0.5 + 16, srcCx - g.srcW * 0.5 - g.outW * 0.5 - 28);
      }
      const cy = Math.max(g.outH * 0.5 + 16, Math.min(viewportHeight - g.outH * 0.5 - 16, srcCy - 12));
      onAddShape({ ...finalized, calloutX: cx, calloutY: cy });
      setDraft(null);
      return;
    }

    if (draft.tool === "eraser") {
      const pts = draft.points && draft.points.length > 0 ? draft.points : [{ x: draft.x1, y: draft.y1 }];
      const finalized: AnnotationShape = { ...draft, points: pts };
      onAddShape(finalized);
      if (onCommitEraser) onCommitEraser(finalized);
      setDraft(null);
      return;
    }

    const moved =
      draft.tool === "pen"
        ? (draft.points?.length ?? 0) > 1
        : Math.hypot(draft.x2 - draft.x1, draft.y2 - draft.y1) >= 3;
    if (moved) {
      onAddShape(draft);
    }
    setDraft(null);
  };

  const onContextMenu = (e: React.MouseEvent<HTMLCanvasElement>) => {
    if (activeTool === "none") return;
    const hit = findTopShapeAt(e.clientX, e.clientY);
    if (hit) {
      e.preventDefault();
      e.stopPropagation();
      // Delete after hit testing this event. Deleting on mousedown lets
      // contextmenu hit the empty backdrop and close the whole capture.
      if (e.button === 2) onDeleteShape(hit.id);
    }
  };

  const onCanvasWheel = (e: React.WheelEvent<HTMLCanvasElement>) => {
    if (activeTool !== "select" || hoveredShapeId === null) return;
    const target = shapes.find((s) => s.id === hoveredShapeId);
    if (!target) return;
    if(target.tool==="text"&&target.id===selectedId){
      e.stopPropagation();onUpdateShape(target.id,s=>({...s,fontSize:Math.min(120,Math.max(10,textSizeOf(s)+(e.deltaY<0?2:-2)))}));return;
    }
    if (target.tool === "loupe") {
      e.preventDefault();
      e.stopPropagation();
      const dz = e.deltaY < 0 ? 0.5 : -0.5;
      onUpdateShape(target.id, (s) => ({
        ...s,
        loupeZoom: Math.max(1.5, Math.min(5, Number(((s.loupeZoom ?? 2.5) + dz).toFixed(1)))),
      }));
      return;
    }
    if (target.tool !== "emoji" && target.tool !== "step") return;
    e.preventDefault();
    e.stopPropagation();
    const delta = e.deltaY < 0 ? 4 : -4;
    onUpdateShape(target.id, (s) => ({
      ...s,
      size: Math.max(18, Math.min(120, (s.size ?? (s.tool === "emoji" ? 40 : 28)) + delta)),
    }));
  };

  return (
    <div
      className={`fixed inset-0 z-25 ${
        activeTool === "none"
          ? "pointer-events-none"
          : activeTool === "select"
            ? hoveredShapeId
              ? "pointer-events-auto cursor-move"
              : "pointer-events-auto cursor-default"
            : "pointer-events-auto cursor-crosshair"
      }`}
    >
      <canvas
        ref={canvasRef}
        className="h-full w-full"
        onDoubleClick={e=>{
          const original=findTopShapeAt(e.clientX,e.clientY);
          if(original?.tool==="text"&&(activeTool==="select"||activeTool==="text")){
            selectId(undefined);setTextInput({original,x:original.x1,y:original.y1,value:original.text!})
          }
        }}
        onMouseDown={onMouseDown}
        onMouseMove={onMouseMove}
        onMouseUp={onMouseUp}
        onMouseLeave={onMouseUp}
        onWheel={onCanvasWheel}
        onContextMenu={onContextMenu}
      />

      {bounds&&selectedText&&<div className="fixed pointer-events-none border border-dashed border-sky-400" style={{left:bounds.x,top:bounds.y,width:bounds.width,height:bounds.height}}>
        {[0,1,2,3].map(i=><i key={i} className="absolute pointer-events-auto bg-white border border-sky-500" style={{width:8,height:8,left:(i&1?bounds.width:0)-4,top:(i&2?bounds.height:0)-4,cursor:i===0||i===3?"nwse-resize":"nesw-resize"}}
          onMouseDown={e=>e.stopPropagation()} onPointerDown={e=>{e.stopPropagation();e.currentTarget.setPointerCapture(e.pointerId)}}
          onPointerMove={e=>{
            if(!e.currentTarget.hasPointerCapture(e.pointerId))return;
            const ox=bounds.x+(i&1?0:bounds.width),oy=bounds.y+(i&2?0:bounds.height);
            const size=Math.max(10,Math.min(120,textSizeOf(selectedText)*Math.hypot(e.clientX-ox,e.clientY-oy)/Math.hypot(bounds.width,bounds.height)));
            const next={...selectedText,fontSize:size},box=getShapeBounds(next);
            const x=ox-(i&1?0:box.width)+next.x1-box.x,y=oy-(i&2?0:box.height)+next.y1-box.y;
            onUpdateShape(next.id,()=>({...next,x1:x,x2:x,y1:y,y2:y}))
          }}/>)}
      </div>}

      {/* Arrow endpoint drag handles in Select mode */}
      {selectedShape && selectedShape.tool === "arrow" && (
        <>
          {(
            [
              ["start", selectedShape.x1, selectedShape.y1],
              ["end", selectedShape.x2, selectedShape.y2],
            ] as const
          ).map(([endKey, hx, hy]) => (
            <div
              key={endKey}
              title={endKey === "start" ? "拖动调整箭头起点" : "拖动调整箭头终点"}
              className="fixed z-30 h-3 w-3 -translate-x-1/2 -translate-y-1/2 cursor-grab rounded-full border-2 border-sky-500 bg-white shadow active:cursor-grabbing"
              style={{ left: hx, top: hy }}
              onMouseDown={(e) => e.stopPropagation()}
              onPointerDown={(e) => {
                e.stopPropagation();
                e.currentTarget.setPointerCapture(e.pointerId);
              }}
              onPointerMove={(e) => {
                if (!e.currentTarget.hasPointerCapture(e.pointerId)) return;
                onUpdateShape(selectedShape.id, (s) =>
                  endKey === "start"
                    ? { ...s, x1: e.clientX, y1: e.clientY }
                    : { ...s, x2: e.clientX, y2: e.clientY }
                );
              }}
            />
          ))}
        </>
      )}

      {/* Rect / Ellipse / Mosaic / Spotlight 4-corner resize handles in Select mode */}
      {selectedShape &&
        (selectedShape.tool === "rect" ||
          selectedShape.tool === "ellipse" ||
          selectedShape.tool === "mosaic" ||
          selectedShape.tool === "spotlight") && (() => {
          const minX = Math.min(selectedShape.x1, selectedShape.x2);
          const minY = Math.min(selectedShape.y1, selectedShape.y2);
          const maxX = Math.max(selectedShape.x1, selectedShape.x2);
          const maxY = Math.max(selectedShape.y1, selectedShape.y2);
          const w = Math.max(4, maxX - minX);
          const h = Math.max(4, maxY - minY);
          const clampSpot = (cx: number, cy: number) =>
            selectedShape.tool === "spotlight" || selectedShape.spotlight
              ? {
                  x: Math.max(selection.x, Math.min(selection.x + selection.width, cx)),
                  y: Math.max(selection.y, Math.min(selection.y + selection.height, cy)),
                }
              : { x: cx, y: cy };
          return (
            <div
              className="pointer-events-none fixed z-30 border border-dashed border-sky-400/90"
              style={{ left: minX, top: minY, width: w, height: h }}
            >
              {([0, 1, 2, 3] as const).map((i) => {
                const isRight = Boolean(i & 1);
                const isBottom = Boolean(i & 2);
                return (
                  <i
                    key={i}
                    className="pointer-events-auto absolute border border-sky-500 bg-white shadow"
                    style={{
                      width: 9,
                      height: 9,
                      left: (isRight ? w : 0) - 4.5,
                      top: (isBottom ? h : 0) - 4.5,
                      cursor: i === 0 || i === 3 ? "nwse-resize" : "nesw-resize",
                    }}
                    onMouseDown={(e) => e.stopPropagation()}
                    onPointerDown={(e) => {
                      e.stopPropagation();
                      const l = Math.min(selectedShape.x1, selectedShape.x2);
                      const r = Math.max(selectedShape.x1, selectedShape.x2);
                      const t = Math.min(selectedShape.y1, selectedShape.y2);
                      const b = Math.max(selectedShape.y1, selectedShape.y2);
                      cornerAnchorRef.current = {
                        ax: isRight ? l : r,
                        ay: isBottom ? t : b,
                      };
                      e.currentTarget.setPointerCapture(e.pointerId);
                    }}
                    onPointerMove={(e) => {
                      if (!e.currentTarget.hasPointerCapture(e.pointerId)) return;
                      const anchor = cornerAnchorRef.current;
                      if (!anchor) return;
                      const pt = clampSpot(e.clientX, e.clientY);
                      let nx2 = pt.x;
                      let ny2 = pt.y;
                      if (e.shiftKey) {
                        const dx = pt.x - anchor.ax;
                        const dy = pt.y - anchor.ay;
                        const side = Math.max(Math.abs(dx), Math.abs(dy));
                        nx2 = anchor.ax + (dx >= 0 ? side : -side);
                        ny2 = anchor.ay + (dy >= 0 ? side : -side);
                        const clamped = clampSpot(nx2, ny2);
                        nx2 = clamped.x;
                        ny2 = clamped.y;
                      }
                      onUpdateShape(selectedShape.id, (s) => ({
                        ...s,
                        x1: anchor.ax,
                        y1: anchor.ay,
                        x2: nx2,
                        y2: ny2,
                      }));
                    }}
                    onPointerUp={() => {
                      cornerAnchorRef.current = null;
                    }}
                    onLostPointerCapture={() => {
                      cornerAnchorRef.current = null;
                    }}
                  />
                );
              })}
            </div>
          );
        })()}

      {textInput && (
        <textarea
          ref={inputRef}
          data-annotation-input
          autoFocus
          rows={Math.max(1, textInput.value.split(/\r?\n/).length)}
          value={textInput.value}
          onChange={(e) => setTextInput({ ...textInput, value: e.target.value })}
          onKeyDown={(e) => {
            e.stopPropagation();
            if (e.nativeEvent.isComposing || e.keyCode === 229) return;
            if (e.key === "Enter" && !e.shiftKey) {
              e.preventDefault();
              textCancelRef.current = true;
              commitText();
            } else if (e.key === "Escape") {
              e.preventDefault();
              textCancelRef.current = true;
              setTextInput(null);
            }
          }}
          onBlur={(e) => {
            if (textCancelRef.current) {
              textCancelRef.current = false;
              return;
            }
            if ((e.relatedTarget as HTMLElement | null)?.closest("[data-text-radius]")) return;
            if (performance.now() - mountedAt.current < 150) {
              requestAnimationFrame(() => inputRef.current?.focus());
            } else {
              commitText();
            }
          }}
          onMouseDown={(e) => e.stopPropagation()}
          placeholder="输入批注文字（Enter 确认 · Shift+Enter 换行）"
          className="fixed z-50 min-w-12 resize-none overflow-hidden whitespace-pre rounded-lg bg-slate-950/85 font-semibold ring-1 ring-sky-400 outline-none [field-sizing:content]"
          style={{
            left: textInput.x - (bg ? 0.48 * font : 0),
            top: textInput.y - (bg ? 0.24 * font : 0),
            fontSize: font,
            lineHeight: 1.24,
            color: bg ? contrast(ink) : ink,
            background: bg ? ink : undefined,
            padding: bg ? ".24em .48em" : 0,
            borderRadius: bg
              ? font * 0.74 * (textInput.original?.textBgRadiusRatio ?? textBgRadiusRatio ?? 0.35)
              : 0,
          }}
        />
      )}
    </div>
  );
};
