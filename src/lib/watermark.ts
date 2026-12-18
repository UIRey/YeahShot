import { relativeLuminance } from "@/lib/color";

export type WatermarkMode = "tile" | "corner-br" | "corner-bl" | "corner-tr" | "corner-tl";
export type WatermarkColorMode = "auto" | "light" | "dark" | "custom";

export interface WatermarkConfig {
  enabled: boolean;
  mode: WatermarkMode;
  text: string;
  /** 0.08 .. 0.65 */
  opacity: number;
  /** 1 (sparse) .. 5 (dense) */
  density: number;
  /** Base font size in logical CSS px (12 .. 42) */
  fontSize: number;
  /** Rotation degrees for tiled mode (-45 .. 45) */
  angle: number;
  colorMode: WatermarkColorMode;
  customColor: string;
}

export interface WatermarkPreset {
  id: string;
  name: string;
  patch: Partial<WatermarkConfig>;
}

export const WATERMARK_PRESETS: WatermarkPreset[] = [
  {
    id: "internal",
    name: "内部评审",
    patch: {
      mode: "tile",
      text: "内部资料 · 严禁外传 · {date}",
      opacity: 0.2,
      density: 3,
      fontSize: 18,
      angle: -28,
      colorMode: "auto",
    },
  },
  {
    id: "idcard",
    name: "证件防盗",
    patch: {
      mode: "tile",
      text: "仅用于业务办理 · 他用无效 · {date}",
      opacity: 0.28,
      density: 4,
      fontSize: 16,
      angle: -30,
      colorMode: "auto",
    },
  },
  {
    id: "signature",
    name: "角标署名",
    patch: {
      mode: "corner-br",
      text: "YeahShot · {date}",
      opacity: 0.45,
      density: 3,
      fontSize: 15,
      angle: 0,
      colorMode: "auto",
    },
  },
];

export const DEFAULT_WATERMARK_CONFIG: WatermarkConfig = {
  enabled: false,
  mode: "tile",
  text: "内部资料 · 严禁外传 · {date}",
  opacity: 0.2,
  density: 3,
  fontSize: 18,
  angle: -28,
  colorMode: "auto",
  customColor: "#38BDF8",
};

const STORAGE_KEY = "yeahshot.watermark.v1";
const LEGACY_STORAGE_KEY = "prismshot.watermark.v1";

export function loadWatermarkConfig(): WatermarkConfig {
  try {
    let raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) {
      raw = window.localStorage.getItem(LEGACY_STORAGE_KEY);
      if (raw) {
        try {
          const migrated = JSON.parse(raw) as Partial<WatermarkConfig>;
          if (migrated.text === "PrismShot · {date}") {
            migrated.text = "YeahShot · {date}";
          }
          const upgraded = JSON.stringify(migrated);
          window.localStorage.setItem(STORAGE_KEY, upgraded);
          raw = upgraded;
        } catch {
          // ignore malformed legacy watermark payload
        }
      }
    }
    if (!raw) return { ...DEFAULT_WATERMARK_CONFIG };
    const parsed = JSON.parse(raw) as Partial<WatermarkConfig>;
    return {
      ...DEFAULT_WATERMARK_CONFIG,
      ...parsed,
      // Keep user's saved wording/style, always default `enabled` to persisted preference
      enabled: Boolean(parsed.enabled),
      opacity: Math.max(0.06, Math.min(0.7, Number(parsed.opacity ?? DEFAULT_WATERMARK_CONFIG.opacity))),
      density: Math.max(1, Math.min(5, Math.round(Number(parsed.density ?? DEFAULT_WATERMARK_CONFIG.density)))),
      fontSize: Math.max(11, Math.min(48, Math.round(Number(parsed.fontSize ?? DEFAULT_WATERMARK_CONFIG.fontSize)))),
      angle: Math.max(-45, Math.min(45, Math.round(Number(parsed.angle ?? DEFAULT_WATERMARK_CONFIG.angle)))),
    };
  } catch {
    return { ...DEFAULT_WATERMARK_CONFIG };
  }
}

export function saveWatermarkConfig(cfg: WatermarkConfig): void {
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(cfg));
  } catch {
    // ignore storage quota errors
  }
}

export function resolveWatermarkText(template: string): string {
  const now = new Date();
  const y = now.getFullYear();
  const m = String(now.getMonth() + 1).padStart(2, "0");
  const d = String(now.getDate()).padStart(2, "0");
  const hh = String(now.getHours()).padStart(2, "0");
  const mm = String(now.getMinutes()).padStart(2, "0");
  return template
    .replace(/\{date\}/gi, `${y}-${m}-${d}`)
    .replace(/\{time\}/gi, `${hh}:${mm}`);
}

/** Samples O(1) relative luminance (0..1) from an RGBA frame buffer at a normalized or pixel coordinate */
export function sampleRgbaLuminance(
  rgba: Uint8ClampedArray | null,
  frameW: number,
  frameH: number,
  px: number,
  py: number
): number {
  if (!rgba || frameW <= 0 || frameH <= 0) return 0.5;
  const cx = Math.max(0, Math.min(frameW - 1, Math.round(px)));
  const cy = Math.max(0, Math.min(frameH - 1, Math.round(py)));
  const i = (cy * frameW + cx) * 4;
  if (i + 2 >= rgba.length) return 0.5;
  return relativeLuminance(rgba[i], rgba[i + 1], rgba[i + 2]);
}

function hexToRgbTuple(hex: string): [number, number, number] {
  const clean = hex.replace("#", "");
  if (clean.length === 6) {
    return [
      parseInt(clean.slice(0, 2), 16) || 56,
      parseInt(clean.slice(2, 4), 16) || 189,
      parseInt(clean.slice(4, 6), 16) || 248,
    ];
  }
  return [56, 189, 248];
}

function resolveFillAndStroke(
  cfg: WatermarkConfig,
  bgLum: number
): { fill: string; stroke: string } {
  const a = Math.max(0.06, Math.min(0.75, cfg.opacity));
  if (cfg.colorMode === "light") {
    return {
      fill: `rgba(248, 250, 252, ${a})`,
      stroke: `rgba(15, 23, 42, ${a * 0.35})`,
    };
  }
  if (cfg.colorMode === "dark") {
    return {
      fill: `rgba(15, 23, 42, ${a})`,
      stroke: `rgba(255, 255, 255, ${a * 0.35})`,
    };
  }
  if (cfg.colorMode === "custom") {
    const [r, g, b] = hexToRgbTuple(cfg.customColor);
    const fgLum = relativeLuminance(r, g, b);
    const outline = fgLum > 0.45 ? `rgba(15, 23, 42, ${a * 0.4})` : `rgba(255, 255, 255, ${a * 0.4})`;
    return { fill: `rgba(${r}, ${g}, ${b}, ${a})`, stroke: outline };
  }
  // Smart Auto-Invert Contrast: dark text on bright spots, crisp white text on dark spots!
  if (bgLum > 0.46) {
    return {
      fill: `rgba(15, 23, 42, ${a})`,
      stroke: `rgba(255, 255, 255, ${a * 0.32})`,
    };
  }
  return {
    fill: `rgba(248, 250, 252, ${a})`,
    stroke: `rgba(2, 6, 23, ${a * 0.4})`,
  };
}

/**
 * Renders non-destructive tiled or corner watermark strictly clipped to `(rx, ry, rw, rh)`.
 * `sampleLum` receives canvas coordinates `(cx, cy)` and returns background luminance in `[0, 1]`.
 */
export function drawWatermarkOnCanvas(
  ctx: CanvasRenderingContext2D,
  rx: number,
  ry: number,
  rw: number,
  rh: number,
  cfg: WatermarkConfig,
  scaleFactor = 1,
  sampleLum?: (cx: number, cy: number) => number
): void {
  if (!cfg.enabled || rw <= 4 || rh <= 4) return;
  const label = resolveWatermarkText(cfg.text).trim();
  if (!label) return;

  const fontPx = Math.max(10, Math.round(cfg.fontSize * scaleFactor));
  ctx.save();
  ctx.beginPath();
  ctx.rect(rx, ry, rw, rh);
  ctx.clip();

  ctx.font = `600 ${fontPx}px "Microsoft YaHei UI", "Segoe UI", system-ui, sans-serif`;
  ctx.textBaseline = "middle";
  ctx.lineJoin = "round";

  const metrics = ctx.measureText(label);
  const textW = Math.max(fontPx * 2, metrics.width);

  if (cfg.mode !== "tile") {
    const padX = Math.max(14, Math.round(16 * scaleFactor));
    const padY = Math.max(12, Math.round(14 * scaleFactor));
    const isRight = cfg.mode === "corner-br" || cfg.mode === "corner-tr";
    const isBottom = cfg.mode === "corner-br" || cfg.mode === "corner-bl";
    const tx = isRight ? rx + rw - padX : rx + padX;
    const ty = isBottom ? ry + rh - padY - fontPx * 0.35 : ry + padY + fontPx * 0.35;
    ctx.textAlign = isRight ? "right" : "left";

    const sampleX = isRight ? tx - textW * 0.5 : tx + textW * 0.5;
    const lum = sampleLum ? sampleLum(sampleX, ty) : 0.5;
    const { fill, stroke } = resolveFillAndStroke(cfg, lum);
    ctx.lineWidth = Math.max(1, 1.5 * scaleFactor);
    ctx.strokeStyle = stroke;
    ctx.fillStyle = fill;
    ctx.strokeText(label, tx, ty);
    ctx.fillText(label, tx, ty);
    ctx.restore();
    return;
  }

  // Tiled diagonal watermark grid with staggered brick offset & per-tile local smart contrast!
  ctx.textAlign = "center";
  // Density 1..5 -> multiplier from 2.2 (sparse) down to 0.72 (dense)
  const densityScale = [2.2, 1.65, 1.22, 0.92, 0.72][Math.max(0, Math.min(4, cfg.density - 1))];
  const stepX = Math.max(textW + Math.round(48 * scaleFactor * densityScale), Math.round(110 * scaleFactor * densityScale));
  const stepY = Math.max(Math.round(fontPx * 4.2 * densityScale), Math.round(68 * scaleFactor * densityScale));
  const rad = (cfg.angle * Math.PI) / 180;

  // Tile in text space. Rotating the grid as a unit preserves the gaps at every angle.
  const cos = Math.cos(rad), sin = Math.sin(rad)
  const halfX = (Math.abs(cos)*rw + Math.abs(sin)*rh + textW)/2
  const halfY = (Math.abs(sin)*rw + Math.abs(cos)*rh + fontPx*1.6)/2
  const centerX = rx + rw/2, centerY = ry + rh/2
  ctx.translate(centerX, centerY)
  ctx.rotate(rad)
  ctx.lineWidth = Math.max(0.8, 1.1 * scaleFactor)
  const rows = Math.floor(halfY / stepY)
  for(let row=-rows;row<=rows;row++){
    const y=row*stepY
    const shift=(Math.abs(row)%2)*stepX/2
    for(let col=Math.ceil((-halfX-shift)/stepX);col*stepX+shift<=halfX;col++){
      const x=col*stepX+shift
      const cx=Math.max(rx, Math.min(rx+rw-1, centerX+x*cos-y*sin))
      const cy=Math.max(ry, Math.min(ry+rh-1, centerY+x*sin+y*cos))
      const {fill,stroke}=resolveFillAndStroke(cfg,sampleLum?.(cx,cy)??0.5)
      ctx.strokeStyle=stroke
      ctx.fillStyle=fill
      ctx.strokeText(label,x,y)
      ctx.fillText(label,x,y)
    }
  }
  ctx.restore()
}
