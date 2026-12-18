import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  ArrowUp,
  ArrowDown,
  ArrowLeft,
  ArrowRight,
  Pause,
  Play,
  Scan,
  X,
} from "lucide-react";
import type { StitchStatusDto } from "@/lib/types";

const directions = [
  ["up", "向上", ArrowUp, "top-1.5 left-1/2 -translate-x-1/2"],
  ["down", "向下", ArrowDown, "bottom-1.5 left-1/2 -translate-x-1/2"],
  ["left", "向左", ArrowLeft, "left-1.5 top-1/2 -translate-y-1/2"],
  ["right", "向右", ArrowRight, "right-1.5 top-1/2 -translate-y-1/2"],
] as const;
const delay = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));
export function Assist({
  status,
  busy,
}: {
  status: StitchStatusDto;
  busy: boolean;
}) {
  const pan = status.mode === "pan2d";
  const [running, setRunning] = useState("");
  const [message, tell] = useState("");
  const [hover, aim] = useState("");
  const [detail, show] = useState("");
  const focus = useRef([0, 0]);
  const panel = useRef<HTMLDivElement>(null);
  const [overlap, measure] = useState(101);
  useEffect(() => {
    const off = listen<boolean>("stitch-masked", (e) => {
      if (e.payload) tell("预览窗遮挡部分选区，移开后可补拍");
    });
    return () => {
      void off.then((fn) => fn());
    };
  }, []);
  const [hd, quality] = useState(false);
  const current = useRef(status);
  current.current = status;
  const sequence = useRef(0),
    active = useRef(false),
    held = useRef(false);
  const stop = () => {
    held.current = false;
    sequence.current++;
    active.current = false;
    setRunning("");
  };
  const disabled = busy || status.paused;
  useEffect(() => {
    if (disabled) stop();
  }, [disabled]);
  useEffect(() => {
    const off = listen<number>("stitch-overlap", (e) => measure(e.payload));
    return () => {
      sequence.current++;
      held.current = false;
      void off.then((fn) => fn());
    };
  }, []);
  useEffect(
    () => () => {
      if (detail) URL.revokeObjectURL(detail);
    },
    [detail],
  );
  useEffect(() => {
    if (!message) return;
    const timer = setTimeout(() => tell(""), 3400);
    return () => clearTimeout(timer);
  }, [message]);
  async function move(dir: string, repeat = false) {
    if (active.current || disabled || detail) return;
    const id = ++sequence.current;
    active.current = true;
    held.current = repeat;
    setRunning(dir);
    tell("");
    let detents = 1;
    try {
      for (let step = 0; step < 80; step++) {
        const before = current.current;
        if (before.paused || sequence.current !== id) break;
        const ver = await invoke<number>("stitch_step", {
          direction: dir,
          first: step === 0,
          detents,
        });
        let accepted = false;
        for (let i = 0; i < 24; i++) {
          await delay(100);
          if (sequence.current !== id) return;
          const next = current.current;
          if (
            next.previewVersion > ver &&
            next.frameCount > before.frameCount
          ) {
            if (!pan) {
              const dy = next.canvasHeight - before.canvasHeight;
              if (dy <= 0) break;
              detents = Math.max(
                1,
                Math.min(
                  4,
                  Math.round(
                    (detents * next.canvasHeight * next.vpNormH * 0.54) / dy,
                  ),
                ),
              );
            }
            accepted = true;
            break;
          }
        }
        if (!accepted) {
          tell(
            pan
              ? "未确认移动，请手动拖动画布"
              : "页面到底或无法继续，请检查后保存",
          );
          break;
        }
        if (pan && !held.current) break;
        await delay(hd ? 500 : 260);
        if (pan && !held.current) break;
        if (step === 79) tell("已达连续移动上限");
      }
    } catch (e) {
      if (sequence.current === id) tell(String(e));
    } finally {
      if (sequence.current === id) stop();
    }
  }
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape" && (active.current || detail)) {
        e.stopImmediatePropagation();
        e.preventDefault();
        stop();
        show("");
        return;
      }
      if (
        pan &&
        !detail &&
        e.key.startsWith("Arrow") &&
        !e.repeat &&
        !e.ctrlKey &&
        !e.altKey &&
        !e.metaKey
      ) {
        e.preventDefault();
        void move(e.key.slice(5).toLowerCase());
      }
    };
    const release = () => {
      held.current = false;
    };
    const interrupt = () => {
      if (active.current) stop();
    };
    window.addEventListener("keydown", key, true);
    window.addEventListener("blur", interrupt);
    window.addEventListener("pointerup", release);
    window.addEventListener("pointercancel", release);
    return () => {
      window.removeEventListener("keydown", key, true);
      window.removeEventListener("blur", interrupt);
      window.removeEventListener("pointerup", release);
      window.removeEventListener("pointercancel", release);
    };
  });
  async function inspect(x: number, y: number) {
    try {
      const bytes = await invoke<ArrayBuffer>("stitch_detail", { x, y });
      focus.current = [x * status.canvasWidth, y * status.canvasHeight];
      show(URL.createObjectURL(new Blob([bytes], { type: "image/png" })));
    } catch (e) {
      tell(String(e));
    }
  }
  const chip =
    "absolute z-20 flex items-center justify-center gap-1 rounded-full border border-white/25 bg-slate-900/80 text-[11px] text-white backdrop-blur-md transition hover:border-sky-300 hover:bg-sky-700 disabled:opacity-40";
  const image = panel.current?.parentElement?.querySelector("img");
  const offset =
    hover === "right"
      ? [0.52, 0]
      : hover === "left"
        ? [-0.52, 0]
        : hover === "up"
          ? [0, -0.52]
          : [0, 0.52];
  return (
    <>
      {pan ? (
        <>
          {hover && image && (
            <div
              className="pointer-events-none absolute overflow-hidden"
              style={{ width: image.clientWidth, height: image.clientHeight }}
            >
              <div
                className="absolute rounded-sm border border-dashed border-sky-200 bg-sky-400/15"
                style={{
                  left:
                    (status.vpNormX + offset[0] * status.vpNormW) * 100 + "%",
                  top:
                    (status.vpNormY + offset[1] * status.vpNormH) * 100 + "%",
                  width: status.vpNormW * 100 + "%",
                  height: status.vpNormH * 100 + "%",
                }}
              />
            </div>
          )}
          {directions.map(([dir, label, Icon, pos]) => (
            <button
              key={dir}
              disabled={disabled}
              aria-label={label}
              title={label + "移动 · 仅用于左键可拖动的画布，长按连续移动"}
              className={
                chip +
                " h-7 w-7 " +
                pos +
                (running === dir
                  ? " ring-2 ring-sky-400"
                  : " opacity-65 hover:opacity-100 group-hover:opacity-100")
              }
              onMouseEnter={() => aim(dir)}
              onMouseLeave={() => aim("")}
              onPointerDown={(e) => {
                if (e.button === 0) {
                  e.currentTarget.setPointerCapture(e.pointerId);
                  void move(dir, true);
                }
              }}
              onClick={(e) => {
                if (e.detail === 0) void move(dir);
              }}
            >
              <Icon size={15} />
            </button>
          ))}
          <button
            className={chip + " left-2 top-2 h-6 px-2"}
            title="高清优先会等待画面稳定并优选清晰帧，耗时更长"
            disabled={!!running || busy}
            onClick={() =>
              void invoke("stitch_quality", { hd: !hd })
                .then(() => quality(!hd))
                .catch((e) => tell(String(e)))
            }
          >
            <Scan size={12} />
            {hd ? "高清优先" : "均衡"}
          </button>
        </>
      ) : (
        <button
          className={chip + " bottom-2 left-1/2 h-8 -translate-x-1/2 px-4"}
          disabled={disabled}
          onClick={() => (running ? stop() : void move("down"))}
        >
          {running ? <Pause size={14} /> : <Play size={14} />}
          {running ? "停止滚动" : "自动滚动"}
        </button>
      )}
      <button
        className={chip + " right-2 top-2 h-6 px-2"}
        disabled={!!running || busy}
        title="查看取景区域中心的原始像素，也可点击预览图指定位置"
        onClick={() =>
          void inspect(
            status.vpNormX + status.vpNormW / 2,
            status.vpNormY + status.vpNormH / 2,
          )
        }
      >
        1:1
      </button>
      <div
        ref={panel}
        className="absolute inset-0 z-10 cursor-zoom-in"
        onClick={(e) => {
          if (running) return;
          const img = e.currentTarget.parentElement
            ?.querySelector("img")
            ?.getBoundingClientRect();
          if (
            img &&
            e.clientX >= img.left &&
            e.clientX <= img.right &&
            e.clientY >= img.top &&
            e.clientY <= img.bottom
          )
            void inspect(
              (e.clientX - img.left) / img.width,
              (e.clientY - img.top) / img.height,
            );
        }}
      />
      {(message || overlap <= 100) && (
        <div
          role="status"
          className={
            "pointer-events-none absolute z-30 rounded-xl bg-slate-950/95 px-3 py-2 text-xs " +
            (overlap < 25
              ? "text-orange-400"
              : overlap < 40
                ? "text-amber-300"
                : "text-sky-200")
          }
        >
          {overlap <= 100
            ? "重叠 " + overlap + "%" + (overlap < 25 ? " · 请移回" : "")
            : message}
        </div>
      )}
      {detail && (
        <div className="absolute inset-0 z-30 overflow-hidden bg-slate-950">
          <div className="h-full overflow-auto">
            <img
              src={detail}
              className="max-w-none"
              alt="局部原图"
              onLoad={(e) => {
                const img = e.currentTarget;
                img.style.width = img.naturalWidth / devicePixelRatio + "px";
                const box = img.parentElement!;
                const center = (
                  n: number,
                  size: number,
                  total: number,
                  viewport: number,
                ) =>
                  (n -
                    Math.max(
                      0,
                      Math.min(total - size, Math.floor(n) - size / 2),
                    )) /
                    devicePixelRatio -
                  viewport / 2;
                box.scrollLeft = center(
                  focus.current[0],
                  img.naturalWidth,
                  status.canvasWidth,
                  box.clientWidth,
                );
                box.scrollTop = center(
                  focus.current[1],
                  img.naturalHeight,
                  status.canvasHeight,
                  box.clientHeight,
                );
              }}
            />
          </div>
          <button
            className={chip + " right-2 top-2 h-7 w-7"}
            aria-label="关闭原图"
            onClick={() => show("")}
          >
            <X size={15} />
          </button>
        </div>
      )}
    </>
  );
}
