import { useState } from "react";
import { Pipette } from "lucide-react";

type IconProps = { className?: string };
export const MosaicIcon = ({ className }: IconProps) => (
  <svg className={className} viewBox="0 0 24 24">
    {Array.from({ length: 16 }, (_, i) => (
      <rect
        key={i}
        x={2 + 5 * (i % 4)}
        y={2 + 5 * Math.floor(i / 4)}
        width="4.6"
        height="4.6"
        rx="1"
        fill="currentColor"
        opacity={(i + Math.floor(i / 4)) % 2 ? 1 : 0.38}
      />
    ))}
  </svg>
);
export const TaperedArrowIcon = ({ className }: IconProps) => (
  <svg className={className} viewBox="0 0 24 24">
    <path fill="currentColor" d="M2 22L12 8 8 5 22 2 19 16 16 12Z" />
  </svg>
);
export const LoupeCalloutIcon = ({ className }: IconProps) => (
  <svg
    className={className}
    viewBox="0 0 24 24"
    stroke="currentColor"
    strokeWidth="1.8"
    fill="none"
  >
    <circle cx="10" cy="10" r="7.5" />
    <path strokeLinecap="round" d="M15.5 15.5 21.5 21.5M6.6 10h6.8M10 6.6v6.8" />
  </svg>
);

export function ColorPickerPopover({
  color,
  choose,
  sample,
}: {
  color: string;
  choose: (hex: string) => void;
  sample: () => void;
}) {
  const [h, hue] = useState(0),
    [hex, set] = useState(color);
  const [recent, save] = useState<string[]>(
    () => localStorage.getItem("ys.colors")?.split(",").filter(Boolean) ?? [],
  );
  function remember(value: string) {
    const next = [value, ...recent.filter((c) => c !== value)].slice(0, 5);
    save(next);
    localStorage.setItem("ys.colors", next.join(","));
  }
  function pick(e: React.PointerEvent<HTMLDivElement>) {
    const r = e.currentTarget.getBoundingClientRect();
    const unit = (n: number) => Math.min(1, Math.max(0, n));
    const s = unit((e.clientX - r.x) / r.width),
      v = unit(1 - (e.clientY - r.y) / r.height);
    const value =
      "#" +
      [5, 3, 1]
        .map((n) => {
          const k = (n + h / 60) % 6;
          return Math.round(255 * v * (1 - s * unit(Math.min(k, 4 - k))))
            .toString(16)
            .padStart(2, "0");
        })
        .join("");
    set(value);
    choose(value);
  }
  return (
    <div
      className="ys-hud-shell w-[240px] p-3 text-white grid gap-2"
      onKeyDown={(e) => {
        if (e.key === "Escape") (e.target as HTMLElement).blur();
        else e.stopPropagation();
      }}
    >
      <div
        className="h-[132px] rounded-lg cursor-crosshair"
        style={{
          background:
            "linear-gradient(transparent,black),linear-gradient(to right,white,hsl(" +
            h +
            " 100% 50%))",
        }}
        onPointerDown={(e) => {
          e.currentTarget.setPointerCapture(e.pointerId);
          pick(e);
        }}
        onPointerMove={(e) => {
          if (e.buttons === 1) pick(e);
        }}
        onPointerUp={() => remember(color)}
      />
      <input
        aria-label="色相"
        type="range"
        min={0}
        max={360}
        value={h}
        onChange={(e) => hue(+e.target.value)}
      />
      <div className="flex items-center gap-3">
        <i className="w-6 h-6 rounded-md" style={{ background: color }} />
        <input
          aria-label="HEX"
          type="text"
          value={hex}
          className="w-28 bg-black/40 rounded-lg p-1"
          onBlur={() => remember(color)}
          onChange={(e) => {
            set(e.target.value);
            const v = e.target.value.trim().replace(/^#/, "");
            if (/^([a-f0-9]{3}|[a-f0-9]{6})$/i.test(v))
              choose(
                "#" + (v.length === 3 ? v.replace(/./g, (x) => x + x) : v),
              );
          }}
        />
        <button title="屏幕吸色" onClick={sample}>
          <Pipette size={18} />
        </button>
      </div>
      <div className="flex gap-2">
        {recent.map((c) => (
          <button
            key={c}
            className="w-5 h-5 rounded-full"
            style={{ background: c }}
            title={c}
            onClick={() => {
              set(c);
              choose(c);
            }}
          />
        ))}
      </div>
    </div>
  );
}
