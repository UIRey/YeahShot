import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { save } from "@tauri-apps/plugin-dialog";
import {
  Play,
  Pause,
  RotateCcw,
  Copy,
  Download,
  FolderDown,
  Layers,
  Check,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
} from "lucide-react";
import type { GifRecStatusDto } from "@/lib/types";
import "./editor.css";

const mb = 1048576;
const fmt = (bytes: number) =>
  bytes < mb
    ? (bytes / 1024).toFixed(1) + " KB"
    : (bytes / mb).toFixed(2) + " MB";
const speeds = [0.75, 1, 1.25, 1.5, 2];
const base = navigator.userAgent.includes("Windows")
  ? "http://capture.localhost"
  : "capture://localhost";
export function GifEditor({
  status: s,
  lock,
}: {
  status: GifRecStatusDto;
  lock: (on: boolean) => void;
}) {
  const delays = s.frameDelaysMs,
    last = delays.length - 1,
    ver = s.previewVersion;
  const [start, left] = useState(0),
    [end, right] = useState(last),
    [pos, seek] = useState(0),
    [speed, rate] = useState(1);
  const [playing, play] = useState(true),
    [drag, handle] = useState<number | null>(null);

  const [input, setInput] = useState("10");
  const limit = Number(input);
  const valid =
    /^(?:[0-9]+\.?[0-9]*|\.[0-9]+)$/.test(input) && limit >= 0.5 && limit <= 50;
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const speedRoot = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const outside = (e: PointerEvent) => {
      if (!speedRoot.current?.contains(e.target as Node)) setOpen(false);
    };
    speedRoot.current
      ?.querySelector<HTMLButtonElement>('[aria-checked="true"]')
      ?.focus();
    document.addEventListener("pointerdown", outside);
    return () => document.removeEventListener("pointerdown", outside);
  }, [open]);
  const [progress, percent] = useState<number | null>(null),
    [message, tell] = useState("");
  const [success, done] = useState(false);
  const pending = useRef(false),
    rail = useRef<HTMLDivElement>(null);
  const busy = progress !== null,
    whole = start === 0 && end === last;
  const [still, setStill] = useState(0);
  const scrub = useRef(0);
  const duration =
    delays.slice(start, end + 1).reduce((n, d) => n + d, 0) / speed;
  const estimate =
    ((s.finalBytes * (end - start + 1)) / delays.length) *
    (speed > 1 ? 1 / Math.sqrt(speed) : 1);
  const url = (kind: string, idx: number) =>
    base + "/gif-" + kind + "/" + ver + "/" + idx;
  const frame = Math.min(end, Math.max(start, pos));
  useEffect(() => {
    if (drag !== null) {
      const timer = setTimeout(
        () => {
          scrub.current = performance.now();
          setStill(frame);
        },
        Math.max(0, 24 - (performance.now() - scrub.current)),
      );
      return () => clearTimeout(timer);
    }
    setStill(frame);
    if (!playing || busy || last === 0) return;
    const timer = setTimeout(
      () => seek(frame >= end ? start : frame + 1),
      Math.max(20, delays[frame] / speed),
    );
    return () => clearTimeout(timer);
  }, [playing, frame, start, end, drag, speed, busy, delays, last]);
  useEffect(() => {
    const off = listen<[number, number]>("gif-export-progress", (e) => {
      if (e.payload[0] === ver && pending.current) percent(e.payload[1]);
    });
    return () => {
      void off.then((f) => f());
    };
  }, [ver]);
  function move(side: number, value: number) {
    const n =
      side === 0
        ? Math.max(0, Math.min(end, value))
        : Math.min(last, Math.max(start, value));
    if (side === 0) left(n);
    else right(n);
    seek(n);
    tell("");
  }
  function pointer(side: number, x: number) {
    const r = rail.current!.getBoundingClientRect();
    move(side, Math.round(((x - r.left - 7) / (r.width - 14)) * last));
  }
  async function finish(action: "copy" | "save" | "saveAs" | "board") {
    if (pending.current || !valid) return;
    pending.current = true;
    lock(true);
    tell("");
    percent(0);
    try {
      const customPath =
        action === "saveAs"
          ? await save({
              defaultPath: "YeahShot_" + Date.now() + ".gif",
              filters: [{ name: "GIF", extensions: ["gif"] }],
            })
          : null;
      if (action === "saveAs" && !customPath) {
        percent(null);
        pending.current = false;
        lock(false);
        return;
      }
      const bytes = await invoke<number>("finish_gif_session", {
        action: action === "copy" ? "copy" : action === "board" ? "board" : "save",
        customPath,
        options: {
          version: ver,
          startFrame: start,
          endFrame: end,
          speed,
          targetMaxBytes: Math.floor(limit * mb),
          sizePreset: "custom",
        },
      });
      percent(100);
      done(true);
      tell(
        (action === "copy"
          ? "已复制"
          : action === "board"
            ? "已加入画板"
            : "已保存") +
          " · " +
          fmt(bytes) +
          " · " +
          speed +
          "×",
      );
      setTimeout(
        () =>
          void invoke("dismiss_gif", { version: ver }).catch((e) => {
            lock(false);
            tell(String(e));
          }),
        1200,
      );
    } catch (e) {
      pending.current = false;
      lock(false);
      percent(null);
      tell(String(e));
    }
  }
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (e.isComposing || e.repeat || pending.current) return;
      if (
        e.key === "Escape" &&
        (open || e.target instanceof HTMLInputElement)
      ) {
        if (open) {
          setOpen(false);
          trigger.current?.focus();
        } else if (e.target instanceof HTMLInputElement) e.target.blur();
        e.preventDefault();
        e.stopImmediatePropagation();
        return;
      }
      if ((e.target as Element).closest?.("button,input,select")) return;
      if (e.key === "Enter") {
        e.preventDefault();
        void finish("copy");
      }
      if (e.code === "Space") {
        e.preventDefault();
        play(!playing);
      }
    };
    window.addEventListener("keydown", key, true);
    return () => window.removeEventListener("keydown", key, true);
  });
  const step = (d: number) => {
    play(false);
    seek(Math.max(start, Math.min(end, frame + d)));
  };
  const overlap =
    (end - start) * Math.max(1, (rail.current?.clientWidth ?? 300) - 14) <
    12 * Math.max(last, 1);
  const at = (n: number) =>
    7 +
    "px + " +
    (100 * n) / Math.max(1, last) +
    "% - " +
    (14 * n) / Math.max(1, last) +
    "px";
  return (
    <div className="gifEdit">
      <div className="gifScreen">
        <img
          alt="动图预览"
          draggable={false}
          src={
            whole && playing && drag === null && speed === 1 && !busy
              ? base + "/gif-preview/" + ver
              : url("frame", drag === null ? frame : still)
          }
        />
        <div className="gifTools">
          <button
            title={playing ? "暂停" : "播放"}
            disabled={busy}
            onClick={() => play(!playing)}
          >
            {playing ? <Pause /> : <Play />}
          </button>
          <button
            title="上一帧"
            disabled={busy || frame === start}
            onClick={() => step(-1)}
          >
            <ChevronLeft />
          </button>
          <button
            title="下一帧"
            disabled={busy || frame === end}
            onClick={() => step(1)}
          >
            <ChevronRight />
          </button>
          <span>{(duration / 1000).toFixed(2)} s</span>
          <span
            style={{
              color: limit && estimate > limit * mb ? "#fcd34d" : "inherit",
            }}
          >
            {whole && speed === 1 ? "" : "≈"}
            {fmt(estimate)}
          </span>
        </div>
      </div>
      <div className="gifStrip" ref={rail}>
        {Array.from({ length: s.stripCount }, (_, i) => (
          <img key={i} draggable={false} src={url("strip", i)} alt="" />
        ))}
        <div
          className="gifRange"
          style={{
            left: "calc(" + at(start) + " - 6px)",
            right: "calc(" + at(last - end) + " - 6px)",
          }}
        />
        {[start, end].map((n, i) => (
          <button
            key={i}
            className="gifGrip"
            role="slider"
            aria-label={i ? "结束帧" : "起始帧"}
            aria-valuemin={i ? start + 1 : 1}
            aria-valuemax={i ? last + 1 : end + 1}
            aria-valuenow={n + 1}
            disabled={busy || !last}
            style={{
              left: "calc(" + at(n) + " - 6px)",
              top: overlap ? (i ? "50%" : "0") : "0",
              height: overlap ? "50%" : "100%",
            }}
            onPointerDown={(e) => {
              e.currentTarget.setPointerCapture(e.pointerId);
              handle(i);
              seek(n);
              setStill(n);
            }}
            onPointerMove={(e) => {
              if (e.currentTarget.hasPointerCapture(e.pointerId))
                pointer(i, e.clientX);
            }}
            onLostPointerCapture={() => {
              handle(null);
              if (playing) seek(start);
            }}
            onKeyDown={(e) => {
              if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
                e.preventDefault();
                play(false);
                move(i, n + (e.key === "ArrowLeft" ? -1 : 1));
              }
            }}
          />
        ))}
      </div>
      <div className="gifMeta">
        <span>
          第 {start + 1} – {end + 1} 帧
        </span>
        <span>
          {frame + 1} / {last + 1}
        </span>
        <button
          disabled={whole || busy}
          onClick={() => {
            left(0);
            right(last);
            seek(0);
            tell("");
          }}
        >
          还原
        </button>
      </div>
      {busy ? (
        <div className="gifProgress" role="status">
          {success ? message : "正在导出 · " + speed + "× · " + progress + "%"}
          <progress value={progress ?? 0} max={100} />
        </div>
      ) : (
        <>
          {message && (
            <div className="gifError" role="alert" onClick={() => tell("")}>
              {message}
            </div>
          )}

          <div className="gifSettings">
            <div
              ref={speedRoot}
              className="gifSpeed"
              onBlur={(e) => {
                if (!e.currentTarget.contains(e.relatedTarget)) setOpen(false);
              }}
            >
              <button
                ref={trigger}
                className="gifField"
                aria-haspopup="menu"
                aria-expanded={open}
                aria-label={"倍速 " + speed + "×"}
                onClick={() => setOpen(!open)}
                onKeyDown={(e) => {
                  if (["ArrowDown", "ArrowUp"].includes(e.key)) {
                    e.preventDefault();
                    setOpen(true);
                  }
                }}
              >
                <span>倍速</span>
                <b>{speed}×</b>
                <ChevronDown />
              </button>
              {open && (
                <div className="gifSpeeds" role="menu" aria-label="倍速">
                  {speeds.map((n, i) => (
                    <button
                      key={n}
                      role="menuitemradio"
                      aria-checked={speed === n}
                      onKeyDown={(e) => {
                        const delta =
                          e.key === "ArrowDown"
                            ? 1
                            : e.key === "ArrowUp"
                              ? -1
                              : 0;
                        if (delta) {
                          e.preventDefault();
                          (
                            e.currentTarget.parentElement!.children[
                              (i + delta + speeds.length) % speeds.length
                            ] as HTMLButtonElement
                          ).focus();
                        }
                      }}
                      onClick={() => {
                        rate(n);
                        tell("");
                        setOpen(false);
                        trigger.current?.focus();
                      }}
                    >
                      {n}×{n === speed && <Check />}
                    </button>
                  ))}
                </div>
              )}
            </div>
            <label className="gifField gifSize" title="体积上限 0.5–50 MB">
              <span>体积上限</span>
              <input
                aria-label="体积上限（MB）"
                aria-invalid={!valid}
                inputMode="decimal"
                value={input}
                onFocus={(e) => e.target.select()}
                onChange={(e) => {
                  setInput(e.target.value);
                  tell("");
                }}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && valid) e.currentTarget.blur();
                }}
              />
              MB
              {!valid && <small role="alert">请输入 0.5–50 MB</small>}
            </label>
          </div>
          <div className="gifRow">
            <button
              onClick={() =>
                void invoke("rerecord_gif_session").catch((e) =>
                  tell(String(e)),
                )
              }
            >
              <RotateCcw />
              重录
            </button>
            <div className="gifSave">
              <button disabled={!valid} onClick={() => finish("save")}>
                <Download />
                保存
              </button>
              <button
                disabled={!valid}
                title="另存为"
                aria-label="另存为"
                onClick={() => finish("saveAs")}
              >
                <FolderDown />
              </button>
            </div>
            <button
              className="glass-btn-sky"
              disabled={!valid}
              onClick={() => finish("copy")}
            >
              <Copy />
              复制
            </button>
          </div>
          <div className="gifBoardRow">
            <button disabled={!valid} onClick={() => finish("board")}>
              <Layers />
              加入画板
            </button>
          </div>
        </>
      )}
    </div>
  );
}
