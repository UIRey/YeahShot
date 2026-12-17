import type { ParagraphBlock } from "./types";
const clamp = (n: number, a: number, b: number) => Math.min(b, Math.max(a, n));

function wrapLines(
  ctx: CanvasRenderingContext2D,
  text: string,
  maxW: number,
): string[] {
  const wrapped: string[] = [];
  let cur = "";
  for (const ch of Array.from(text)) {
    if (ch === "\n") {
      wrapped.push(cur);
      cur = "";
      continue;
    }
    const test = cur + ch;
    if (ctx.measureText(test).width > maxW && cur.length > 0) {
      wrapped.push(cur);
      cur = ch;
    } else {
      cur = test;
    }
  }
  if (cur || !wrapped.length) wrapped.push(cur);
  return wrapped;
}

export function translatedImage(
  img: HTMLImageElement | HTMLCanvasElement,
  blocks: ParagraphBlock[],
  translations: Record<number, string>,
) {
  const off = document.createElement("canvas");
  off.width = img instanceof HTMLCanvasElement ? img.width : img.naturalWidth;
  off.height = img instanceof HTMLCanvasElement ? img.height : img.naturalHeight;
  const ctx = off.getContext("2d")!;
  ctx.drawImage(img, 0, 0);
  if (off.width === 0 || off.height === 0) return "";

  // Paint each translated paragraph block at exact 1:1 physical coordinates, clamped inside canvas.
  for (const block of blocks) {
    const text = (translations[block.id] ?? "").trim() || block.rawText;
    if (!text) continue;
    if (
      !Number.isFinite(block.x) ||
      !Number.isFinite(block.y) ||
      !Number.isFinite(block.width) ||
      !Number.isFinite(block.height)
    ) {
      continue;
    }
    const bx = clamp(block.x, 0, Math.max(0, off.width - 1));
    const by = clamp(block.y, 0, Math.max(0, off.height - 1));
    const bw = clamp(Math.max(18, block.width), 1, Math.max(1, off.width - bx));
    const bh = clamp(Math.max(12, block.height), 1, Math.max(1, off.height - by));
    const pad = 2;

    const bgX = Math.max(0, bx - pad);
    const bgY = Math.max(0, by - pad);
    const bgW = Math.min(off.width - bgX, bw + pad * 2 + 4);
    const bgH = Math.min(off.height - bgY, bh + pad * 2);

    const bgColor =
      typeof block.bgColor === "string" && block.bgColor
        ? block.bgColor
        : "#ffffff";
    const textColor =
      typeof block.textColor === "string" && block.textColor
        ? block.textColor
        : "#0f172a";

    const complexDark =
      bgColor.startsWith("#") &&
      parseInt(bgColor.slice(1, 3), 16) < 128;

    ctx.save();
    ctx.fillStyle = block.isComplexBg
      ? complexDark
        ? "rgba(15, 23, 42, 0.94)"
        : "rgba(248, 250, 252, 0.96)"
      : bgColor;
    ctx.beginPath();
    ctx.roundRect(bgX, bgY, bgW, bgH, 3);
    ctx.fill();
    // Clip text drawing strictly inside this block's background box so long translations
    // never bleed over neighboring paragraphs or get half-clipped outside the canvas.
    ctx.clip();

    const len = Math.max(1, text.length);
    const cjkRatio =
      (text.match(/[\u4E00-\u9FFF\u3040-\u30FF]/g)?.length ?? 0) / len;
    const avgLineH =
      Number.isFinite(block.avgLineHeightPx) && block.avgLineHeightPx > 0
        ? block.avgLineHeightPx
        : bh;
    const measuredPx = Math.max(
      10,
      block.fontSizePx ?? avgLineH * 0.66,
    );
    let fontPx = clamp(
      Math.round(measuredPx * (cjkRatio > 0.35 ? 0.94 : 1.0)),
      10,
      48,
    );
    const minFontPx = Math.min(fontPx, 9);
    const maxW = Math.max(bgW - pad * 2, 24);
    const availH = Math.max(bgH - pad * 2, fontPx);
    const lineCount =
      Number.isFinite(block.lineCount) && block.lineCount > 0
        ? block.lineCount
        : 1;

    let lineH = fontPx * 1.18;
    let wrapped: string[] = [];
    while (true) {
      ctx.font = `${block.fontWeight ?? 400} ${fontPx}px "Segoe UI", "Microsoft YaHei UI", sans-serif`;
      wrapped = wrapLines(ctx, text, maxW);
      lineH =
        wrapped.length > 1
          ? clamp(
              lineCount > 1
                ? (bh - fontPx) / Math.max(1, lineCount - 1)
                : fontPx * 1.18,
              fontPx * 1.12,
              fontPx * 1.65,
            )
          : fontPx * 1.18;
      const totalH =
        wrapped.length <= 1
          ? fontPx
          : (wrapped.length - 1) * lineH + fontPx;
      if (totalH <= availH + 2 || fontPx <= minFontPx) break;
      fontPx = Math.max(minFontPx, fontPx - 1);
    }

    // If still taller than available box height at minimum font size, tighten lineH and ellipsize last visible line.
    if (wrapped.length > 1 && (wrapped.length - 1) * lineH + fontPx > availH + 2) {
      lineH = Math.max(fontPx * 1.05, lineH);
      const maxLines = Math.max(1, Math.floor((availH - fontPx) / lineH) + 1);
      if (wrapped.length > maxLines) {
        wrapped = wrapped.slice(0, maxLines);
        let last = wrapped[maxLines - 1];
        while (last.length > 1 && ctx.measureText(last + "…").width > maxW) {
          last = last.slice(0, -1);
        }
        wrapped[maxLines - 1] = last + "…";
      }
    }

    ctx.fillStyle = textColor;
    ctx.textBaseline = "top";
    const totalDrawH =
      wrapped.length <= 1 ? fontPx : (wrapped.length - 1) * lineH + fontPx;
    const startY =
      wrapped.length > 1
        ? bgY + pad
        : bgY + Math.max(pad, (bgH - totalDrawH) * 0.5);
    const drawX = Math.max(bgX + pad, bx);
    wrapped.forEach((lineStr, idx) => {
      ctx.fillText(lineStr, drawX, startY + idx * lineH);
    });
    ctx.restore();
  }

  return off.toDataURL("image/png");
}
