import { forwardRef, memo, useCallback, useEffect, useImperativeHandle, useRef } from "react";
import { formatColor, readSampledRgb, readableTextColor, rgbToHex } from "@/lib/color";
import type { ColorFormat, ColorSampleSize } from "@/lib/types";

export interface PixelMagnifierHandle {
  updatePointer: (
    cssX: number,
    cssY: number,
    pxX: number,
    pxY: number,
    selectionPhysSize?: { width: number; height: number } | null
  ) => void;
}

interface PixelMagnifierProps {
  bgCanvas: HTMLCanvasElement | null;
  rgba: Uint8ClampedArray | null;
  frameWidth: number;
  frameHeight: number;
  cursorCssX: number;
  cursorCssY: number;
  cursorPxX: number;
  cursorPxY: number;
  viewportWidth: number;
  viewportHeight: number;
  colorFormat: ColorFormat;
  sampleSize: ColorSampleSize;
  selectionPhysSize?: { width: number; height: number } | null;
  isColorPickerMode?: boolean;
}

const GRID_CELLS = 11;
const CELL_SIZE = 14;
const GRID_PX = GRID_CELLS * CELL_SIZE; // 154px
const CARD_W = 180;
const CARD_H = 256;

export const PixelMagnifier = memo(
  forwardRef<PixelMagnifierHandle, PixelMagnifierProps>(function PixelMagnifier(
    {
      bgCanvas,
      rgba,
      frameWidth,
      frameHeight,
      cursorCssX,
      cursorCssY,
      cursorPxX,
      cursorPxY,
      viewportWidth,
      viewportHeight,
      colorFormat,
      sampleSize,
      selectionPhysSize = null,
      isColorPickerMode = false,
    },
    ref
  ) {
    const rootRef = useRef<HTMLDivElement | null>(null);
    const zoomCanvasRef = useRef<HTMLCanvasElement | null>(null);
    const coordSpanRef = useRef<HTMLSpanElement | null>(null);
    const selBoxRef = useRef<HTMLDivElement | null>(null);
    const swatchRef = useRef<HTMLDivElement | null>(null);
    const colorTextRef = useRef<HTMLSpanElement | null>(null);

    const latestPointerRef = useRef({
      cssX: cursorCssX,
      cssY: cursorCssY,
      pxX: cursorPxX,
      pxY: cursorPxY,
      sel: selectionPhysSize,
    });

    const propsRef = useRef({
      bgCanvas,
      rgba,
      frameWidth,
      frameHeight,
      viewportWidth,
      viewportHeight,
      colorFormat,
      sampleSize,
    });
    propsRef.current = {
      bgCanvas,
      rgba,
      frameWidth,
      frameHeight,
      viewportWidth,
      viewportHeight,
      colorFormat,
      sampleSize,
    };

    const paint = useCallback(
      (
        cssX: number,
        cssY: number,
        pxX: number,
        pxY: number,
        selSize: { width: number; height: number } | null | undefined
      ) => {
        const {
          bgCanvas: curBg,
          rgba: curRgba,
          frameWidth: fw,
          frameHeight: fh,
          viewportWidth: vw,
          viewportHeight: vh,
          colorFormat: fmt,
          sampleSize: sSize,
        } = propsRef.current;

        const offset = 22;
        let left = cssX + offset;
        let top = cssY + offset;
        if (left + CARD_W > vw - 10) {
          left = cssX - CARD_W - offset;
        }
        if (top + CARD_H > vh - 10) {
          top = cssY - CARD_H - offset;
        }
        left = Math.max(8, Math.min(vw - CARD_W - 8, left));
        top = Math.max(8, Math.min(vh - CARD_H - 8, top));

        if (rootRef.current) {
          rootRef.current.style.transform = `translate3d(${Math.round(left)}px, ${Math.round(top)}px, 0)`;
        }
        if (coordSpanRef.current) {
          coordSpanRef.current.textContent = `(${pxX}, ${pxY})`;
        }
        if (selBoxRef.current) {
          if (selSize) {
            selBoxRef.current.style.display = "";
            selBoxRef.current.textContent = `选区 ${selSize.width} × ${selSize.height} px`;
          } else {
            selBoxRef.current.style.display = "none";
          }
        }

        const [r, g, b] = readSampledRgb(curRgba, fw, fh, pxX, pxY, sSize);
        const formatted = formatColor(r, g, b, fmt);
        const hex = rgbToHex(r, g, b);
        const textCol = readableTextColor(r, g, b);

        if (swatchRef.current) {
          swatchRef.current.style.backgroundColor = hex;
          swatchRef.current.style.color = textCol;
        }
        if (colorTextRef.current) {
          colorTextRef.current.textContent = formatted;
        }

        const canvas = zoomCanvasRef.current;
        if (!canvas || !curBg || fw <= 0 || fh <= 0) return;
        const ctx = canvas.getContext("2d");
        if (!ctx) return;

        const half = Math.floor(GRID_CELLS / 2);
        ctx.fillStyle = "#090d16";
        ctx.fillRect(0, 0, GRID_PX, GRID_PX);

        // Single GPU-accelerated nearest-neighbor blit
        ctx.imageSmoothingEnabled = false;
        const sx = pxX - half;
        const sy = pxY - half;
        const srcX = Math.max(0, sx);
        const srcY = Math.max(0, sy);
        const srcRight = Math.min(fw, sx + GRID_CELLS);
        const srcBottom = Math.min(fh, sy + GRID_CELLS);
        const sw = srcRight - srcX;
        const sh = srcBottom - srcY;
        if (sw > 0 && sh > 0) {
          const dstX = (srcX - sx) * CELL_SIZE;
          const dstY = (srcY - sy) * CELL_SIZE;
          ctx.drawImage(curBg, srcX, srcY, sw, sh, dstX, dstY, sw * CELL_SIZE, sh * CELL_SIZE);
        }

        // Crisp pixel grid lines
        ctx.strokeStyle = "rgba(255, 255, 255, 0.14)";
        ctx.lineWidth = 1;
        ctx.beginPath();
        for (let i = 1; i < GRID_CELLS; i++) {
          const pos = i * CELL_SIZE + 0.5;
          ctx.moveTo(pos, 0);
          ctx.lineTo(pos, GRID_PX);
          ctx.moveTo(0, pos);
          ctx.lineTo(GRID_PX, pos);
        }
        ctx.stroke();

        // Dynamic 1x1 / 3x3 / 5x5 sampling reticle
        const sampleHalf = Math.floor(sSize / 2);
        const boxOrigin = (half - sampleHalf) * CELL_SIZE;
        const boxSize = sSize * CELL_SIZE;

        ctx.strokeStyle = "rgba(15, 23, 42, 0.9)";
        ctx.lineWidth = 3;
        ctx.strokeRect(boxOrigin + 0.5, boxOrigin + 0.5, boxSize - 1, boxSize - 1);

        ctx.strokeStyle = "#38BDF8";
        ctx.lineWidth = 1.6;
        ctx.strokeRect(boxOrigin + 0.5, boxOrigin + 0.5, boxSize - 1, boxSize - 1);
      },
      []
    );

    useImperativeHandle(
      ref,
      () => ({
        updatePointer(cssX, cssY, pxX, pxY, nextSel) {
          const sel = nextSel !== undefined ? nextSel : latestPointerRef.current.sel;
          latestPointerRef.current = { cssX, cssY, pxX, pxY, sel };
          paint(cssX, cssY, pxX, pxY, sel);
        },
      }),
      [paint]
    );

    useEffect(() => {
      latestPointerRef.current = {
        cssX: cursorCssX,
        cssY: cursorCssY,
        pxX: cursorPxX,
        pxY: cursorPxY,
        sel: selectionPhysSize,
      };
      paint(cursorCssX, cursorCssY, cursorPxX, cursorPxY, selectionPhysSize);
    }, [
      bgCanvas,
      rgba,
      frameWidth,
      frameHeight,
      cursorCssX,
      cursorCssY,
      cursorPxX,
      cursorPxY,
      viewportWidth,
      viewportHeight,
      colorFormat,
      sampleSize,
      selectionPhysSize,
      paint,
    ]);

    const [r, g, b] = readSampledRgb(rgba, frameWidth, frameHeight, cursorPxX, cursorPxY, sampleSize);
    const formatted = formatColor(r, g, b, colorFormat);
    const hex = rgbToHex(r, g, b);
    const textCol = readableTextColor(r, g, b);

    const offset = 22;
    let left = cursorCssX + offset;
    let top = cursorCssY + offset;
    if (left + CARD_W > viewportWidth - 10) left = cursorCssX - CARD_W - offset;
    if (top + CARD_H > viewportHeight - 10) top = cursorCssY - CARD_H - offset;
    left = Math.max(8, Math.min(viewportWidth - CARD_W - 8, left));
    top = Math.max(8, Math.min(viewportHeight - CARD_H - 8, top));

    return (
      <div
        ref={rootRef}
        className="pointer-events-none fixed left-0 top-0 z-50 will-change-transform"
        style={{
          width: CARD_W,
          transform: `translate3d(${Math.round(left)}px, ${Math.round(top)}px, 0)`,
        }}
      >
        {/* Ultra-lightweight frosted glass shell (avoids heavy 30MB WebGL texture uploads during fast mouse drag!) */}
        <div className="rounded-2xl border border-white/25 bg-slate-950/84 p-2.5 shadow-2xl backdrop-blur-md">
          <div className="overflow-hidden rounded-xl border border-white/20 bg-slate-950/60">
            <canvas
              ref={zoomCanvasRef}
              width={GRID_PX}
              height={GRID_PX}
              className="block h-[154px] w-[154px]"
            />
          </div>

          <div className="mt-2 space-y-1.5 text-[11px] leading-tight text-slate-100">
            <div className="flex items-center justify-between gap-1.5">
              <span ref={coordSpanRef} className="font-mono text-slate-300">
                ({cursorPxX}, {cursorPxY})
              </span>
              <span className="rounded bg-white/10 px-1.5 py-0.5 font-mono text-[10px] text-sky-300">
                {sampleSize}×{sampleSize}
              </span>
            </div>

            <div
              ref={selBoxRef}
              className="font-mono text-[10px] text-sky-200"
              style={{ display: selectionPhysSize ? "" : "none" }}
            >
              {selectionPhysSize
                ? `选区 ${selectionPhysSize.width} × ${selectionPhysSize.height} px`
                : ""}
            </div>

            <div
              ref={swatchRef}
              className="flex items-center justify-between gap-1.5 rounded-lg px-2 py-1 font-mono text-[11px] font-semibold shadow-inner"
              style={{ backgroundColor: hex, color: textCol }}
            >
              <span ref={colorTextRef} className="truncate">
                {formatted}
              </span>
              <span className="shrink-0 rounded bg-black/15 px-1 text-[9px] uppercase opacity-90">
                {colorFormat}
              </span>
            </div>

            <div className="flex items-center justify-between text-[10px] text-slate-300/90">
              <span>{isColorPickerMode ? "左键/C 取色 · T 钉选" : "C 取色 · Tab 均值"}</span>
              <span>Shift 格式</span>
            </div>
          </div>
        </div>
      </div>
    );
  })
);
