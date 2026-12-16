import type { ColorFormat, ColorPinInfo, ColorSampleSize } from "./types";

const COLOR_FORMATS: ColorFormat[] = ["HEX", "RGB", "HSL", "OKLCH"];
const SAMPLE_SIZES: ColorSampleSize[] = [1, 3, 5];

export function nextColorFormat(current: ColorFormat): ColorFormat {
  const idx = COLOR_FORMATS.indexOf(current);
  return COLOR_FORMATS[(idx + 1) % COLOR_FORMATS.length];
}

export function nextSampleSize(current: ColorSampleSize): ColorSampleSize {
  const idx = SAMPLE_SIZES.indexOf(current);
  return SAMPLE_SIZES[(idx + 1) % SAMPLE_SIZES.length];
}

export function rgbToHex(r: number, g: number, b: number): string {
  const hex = (n: number) =>
    Math.max(0, Math.min(255, Math.round(n)))
      .toString(16)
      .padStart(2, "0");
  return `#${hex(r)}${hex(g)}${hex(b)}`.toUpperCase();
}

export function rgbToHsl(r: number, g: number, b: number): [number, number, number] {
  const rn = r / 255;
  const gn = g / 255;
  const bn = b / 255;
  const max = Math.max(rn, gn, bn);
  const min = Math.min(rn, gn, bn);
  const l = (max + min) / 2;
  let h = 0;
  let s = 0;

  if (max !== min) {
    const d = max - min;
    s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
    switch (max) {
      case rn:
        h = (gn - bn) / d + (gn < bn ? 6 : 0);
        break;
      case gn:
        h = (bn - rn) / d + 2;
        break;
      default:
        h = (rn - gn) / d + 4;
        break;
    }
    h *= 60;
  }

  return [Math.round(h), Math.round(s * 100), Math.round(l * 100)];
}

function srgbToLinear(c: number): number {
  const v = c / 255;
  return v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4);
}

/** Exact sRGB -> Oklab -> OKLCH conversion */
export function rgbToOklch(r: number, g: number, b: number): [number, number, number] {
  const lr = srgbToLinear(r);
  const lg = srgbToLinear(g);
  const lb = srgbToLinear(b);

  const l = Math.cbrt(0.4122214708 * lr + 0.5363325363 * lg + 0.0514459929 * lb);
  const m = Math.cbrt(0.2119034982 * lr + 0.6806995451 * lg + 0.1073969566 * lb);
  const s = Math.cbrt(0.0883024619 * lr + 0.2817188376 * lg + 0.6299787005 * lb);

  const L = 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s;
  const a = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s;
  const bk = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s;

  const C = Math.sqrt(a * a + bk * bk);
  let H = (Math.atan2(bk, a) * 180) / Math.PI;
  if (H < 0) H += 360;

  return [Number(L.toFixed(3)), Number(C.toFixed(3)), C < 0.0005 ? 0 : Number(H.toFixed(1))];
}

export function formatColor(r: number, g: number, b: number, format: ColorFormat): string {
  switch (format) {
    case "HEX":
      return rgbToHex(r, g, b);
    case "RGB":
      return `rgb(${r}, ${g}, ${b})`;
    case "HSL": {
      const [h, s, l] = rgbToHsl(r, g, b);
      return `hsl(${h}, ${s}%, ${l}%)`;
    }
    case "OKLCH": {
      const [L, C, H] = rgbToOklch(r, g, b);
      return `oklch(${L} ${C} ${H})`;
    }
  }
}

export function relativeLuminance(r: number, g: number, b: number): number {
  return 0.2126 * srgbToLinear(r) + 0.7152 * srgbToLinear(g) + 0.0722 * srgbToLinear(b);
}

export function wcagContrastRatio(
  r1: number,
  g1: number,
  b1: number,
  r2: number,
  g2: number,
  b2: number
): number {
  const l1 = relativeLuminance(r1, g1, b1);
  const l2 = relativeLuminance(r2, g2, b2);
  const lighter = Math.max(l1, l2);
  const darker = Math.min(l1, l2);
  return (lighter + 0.05) / (darker + 0.05);
}

export function readableTextColor(r: number, g: number, b: number): "#0F172A" | "#F8FAFC" {
  return relativeLuminance(r, g, b) > 0.42 ? "#0F172A" : "#F8FAFC";
}

export function buildColorPinInfo(r: number, g: number, b: number): ColorPinInfo {
  const cw = wcagContrastRatio(r, g, b, 255, 255, 255);
  const cb = wcagContrastRatio(r, g, b, 0, 0, 0);
  return {
    hex: formatColor(r, g, b, "HEX"),
    rgb: formatColor(r, g, b, "RGB"),
    hsl: formatColor(r, g, b, "HSL"),
    oklch: formatColor(r, g, b, "OKLCH"),
    textColor: readableTextColor(r, g, b),
    contrastWhite: `${cw.toFixed(2)}:1`,
    contrastBlack: `${cb.toFixed(2)}:1`,
  };
}

/** Reads exact 1x1, 3x3, or 5x5 average RGB around physical pixel (px, py). */
export function readSampledRgb(
  rgba: Uint8ClampedArray | null,
  width: number,
  height: number,
  px: number,
  py: number,
  sampleSize: ColorSampleSize = 1
): [number, number, number] {
  if (!rgba || width <= 0 || height <= 0) return [0, 0, 0];
  const half = Math.floor(sampleSize / 2);
  let rSum = 0;
  let gSum = 0;
  let bSum = 0;
  let count = 0;

  for (let dy = -half; dy <= half; dy++) {
    for (let dx = -half; dx <= half; dx++) {
      const cx = Math.max(0, Math.min(width - 1, Math.round(px + dx)));
      const cy = Math.max(0, Math.min(height - 1, Math.round(py + dy)));
      const idx = (cy * width + cx) * 4;
      rSum += rgba[idx] ?? 0;
      gSum += rgba[idx + 1] ?? 0;
      bSum += rgba[idx + 2] ?? 0;
      count++;
    }
  }

  if (count === 0) return [0, 0, 0];
  return [Math.round(rSum / count), Math.round(gSum / count), Math.round(bSum / count)];
}
