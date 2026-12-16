import React, { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { currentMonitor } from "@tauri-apps/api/window";
import { PhysicalPosition, PhysicalSize } from "@tauri-apps/api/dpi";
import { save as saveDialog } from "@tauri-apps/plugin-dialog";
import {
  Check,
  Columns2,
  Copy,
  Download,
  FolderDown,
  Layers,
  Maximize2,
  Rows2,
  Trash2,
  X,
} from "lucide-react";
import { ImageLightbox } from "@/components/common/ImageLightbox";

interface StagedClipDto {
  isCollage: boolean;
  id: string;
  depth: number;
  width: number;
  height: number;
  createdLabel: string;
}

const clipName = (clip: StagedClipDto) => clip.isCollage ? '拼图' : 'L' + clip.depth + ' 截图';

function getStagedUrl(id: string): string {
  const isWin = navigator.userAgent.includes("Windows");
  return isWin ? `http://capture.localhost/staged/${id}` : `capture://localhost/staged/${id}`;
}

export const StagedTrayApp: React.FC = () => {
  const [clips, setClips] = useState<StagedClipDto[]>([]);
  const sourceCount = clips.filter(c => !c.isCollage).length;
  const [feedback, setFeedback] = useState<string | null>(null);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [previewClip, setPreviewClip] = useState<StagedClipDto | null>(null);
  const [alignMax, setAlignMax] = useState<boolean>(true);
  const savedBoundsRef = useRef<{ pos: PhysicalPosition; size: PhysicalSize } | null>(null);

  const openLightbox = async (clip: StagedClipDto) => {
    try {
      const win = getCurrentWebviewWindow();
      const pos = await win.outerPosition();
      const size = await win.innerSize();
      savedBoundsRef.current = { pos, size };

      // Clamp strictly within the tray's current physical monitor so Lightbox NEVER spans across dual monitors!
      const mon = await currentMonitor();
      if (mon) {
        const sf = mon.scaleFactor || window.devicePixelRatio || 1;
        const maxW = Math.max(480, Math.round(mon.size.width * 0.82));
        const maxH = Math.max(380, Math.round(mon.size.height * 0.82));
        const minW = Math.min(maxW, Math.round(680 * sf));
        const minH = Math.min(maxH, Math.round(480 * sf));
        const targetW = Math.min(Math.max(clip.width + Math.round(72 * sf), minW), maxW);
        const targetH = Math.min(Math.max(clip.height + Math.round(112 * sf), minH), maxH);
        const cx = mon.position.x + Math.max(12, Math.round((mon.size.width - targetW) / 2));
        const cy = mon.position.y + Math.max(12, Math.round((mon.size.height - targetH) / 2));
        await win.setSize(new PhysicalSize(targetW, targetH));
        await win.setPosition(new PhysicalPosition(cx, cy));
      } else {
        const dpr = window.devicePixelRatio || 1;
        const targetW = Math.min(Math.max(clip.width + 80, Math.round(680 * dpr)), Math.round(window.screen.availWidth * dpr * 0.82));
        const targetH = Math.min(Math.max(clip.height + 120, Math.round(480 * dpr)), Math.round(window.screen.availHeight * dpr * 0.82));
        await win.setSize(new PhysicalSize(targetW, targetH));
      }
    } catch {
      // ignore window resize errors
    }
    setPreviewClip(clip);
  };

  const closeLightbox = async () => {
    setPreviewClip(null);
    const saved = savedBoundsRef.current;
    savedBoundsRef.current = null;
    if (saved) {
      try {
        const win = getCurrentWebviewWindow();
        await win.setSize(saved.size);
        await win.setPosition(saved.pos);
      } catch {
        // ignore restore errors
      }
    }
  };

  const flash = (msg: string) => {
    setFeedback(msg);
    window.setTimeout(() => setFeedback((p) => (p === msg ? null : p)), 1800);
  };

  useEffect(() => {
    let active = true;
    void invoke<StagedClipDto[]>("get_staged_clips").then((list) => {
      if (active) setClips(list);
    });

    const unlistenPromise = listen<StagedClipDto[]>("staged-clips-updated", (ev) => {
      if (active) setClips(ev.payload);
    });

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        if (savedBoundsRef.current) return;
        void invoke("clear_staged_clips");
      }
    };
    window.addEventListener("keydown", onKeyDown);

    return () => {
      active = false;
      window.removeEventListener("keydown", onKeyDown);
      void unlistenPromise.then((fn) => fn());
    };
  }, []);

  const handleCopy = async (clip: StagedClipDto) => {
    try {
      const msg = await invoke<string>("copy_staged_clip", { id: clip.id });
      setCopiedId(clip.id);
      flash(msg);
      window.setTimeout(() => setCopiedId((p) => (p === clip.id ? null : p)), 1200);
    } catch (err) {
      flash(`复制失败：${String(err)}`);
    }
  };

  const handleSave = async (clip: StagedClipDto) => {
    try {
      await invoke<string>("save_staged_clip", { id: clip.id, customPath: null });
      flash(`${clipName(clip)}已保存到默认目录`);
    } catch (err) {
      flash(`保存失败：${String(err)}`);
    }
  };

  const handleSaveAs = async (clip: StagedClipDto) => {
    try {
      const picked = await saveDialog({
        defaultPath: `YeahShot_${clip.isCollage ? 'Collage' : 'L'+clip.depth}_${Date.now()}.png`,
        filters: [{ name: "PNG 图像", extensions: ["png"] }],
      });
      if (!picked) return;
      await invoke<string>("save_staged_clip", { id: clip.id, customPath: picked });
      flash(`${clipName(clip)}已另存`);
    } catch (err) {
      flash(`另存失败：${String(err)}`);
    }
  };

  const handleRemove = async (id: string) => {
    const rest = await invoke<StagedClipDto[]>("remove_staged_clip", { id });
    setClips(rest);
  };

  const handleStitchCollage = async (
    direction: "vertical" | "horizontal",
    action: "copy" | "save"
  ) => {
    try {
      const msg = await invoke<string>("stitch_staged_clips", {
        direction,
        action,
        customPath: null,
        alignMax,
      });
      flash(msg);
    } catch (err) {
      flash(`拼图失败：${String(err)}`);
    }
  };

  return (
    <div className="ys-hud-shell flex h-screen w-screen flex-col overflow-hidden text-slate-100">
      {/* Unified Liquid Glass Draggable Header */}
      <div
        data-tauri-drag-region
        className="ys-hud-bar flex shrink-0 cursor-move items-center justify-between border-b px-3.5 py-2.5"
      >
        <div className="pointer-events-none flex items-center gap-2.5">
          <div className="flex h-7 w-7 items-center justify-center rounded-xl border border-sky-400/35 bg-sky-500/20 text-sky-300">
            <Layers className="h-4 w-4" strokeWidth={1.9} />
          </div>
          <div>
            <div className="text-xs font-semibold text-white">多图收集箱</div>
            <div className="text-[10px] text-slate-400">
              共 {clips.length} 张 · 点击预览大图 · 支持纵横拼图
            </div>
          </div>
        </div>

        <button
          type="button"
          onClick={() => void invoke("clear_staged_clips")}
          className="flex h-7 w-7 items-center justify-center rounded-xl text-rose-400 transition hover:bg-rose-500/20 hover:text-rose-300"
          title="清空并关闭收集箱"
        >
          <X className="h-4 w-4" strokeWidth={2.2} />
        </button>
      </div>

      {/* Direction A: One-Click Vertical / Horizontal Collage Bar when >= 2 clips collected! */}
      {sourceCount >= 2 && (
        <div className="shrink-0 space-y-1.5 border-b border-white/10 bg-white/[0.025] px-3 py-2 text-[11px]">
          <div className="grid grid-cols-2 gap-1.5">
            <button
              type="button"
              onClick={() => void handleStitchCollage("vertical", "copy")}
              onContextMenu={(e) => {
                e.preventDefault();
                void handleStitchCollage("vertical", "save");
              }}
              className="glass-btn active:bg-sky-500/40 flex h-8 items-center justify-center gap-1.5 rounded-xl font-medium"
              title="左键：纵向拼图并复制 · 右键：保存"
            >
              <Rows2 className="h-3.5 w-3.5" strokeWidth={1.9} />
              <span>纵向拼图 ({sourceCount})</span>
            </button>
            <button
              type="button"
              onClick={() => void handleStitchCollage("horizontal", "copy")}
              onContextMenu={(e) => {
                e.preventDefault();
                void handleStitchCollage("horizontal", "save");
              }}
              className="glass-btn active:bg-sky-500/40 flex h-8 items-center justify-center gap-1.5 rounded-xl font-medium"
              title="左键：横向拼图并复制 · 右键：保存"
            >
              <Columns2 className="h-3.5 w-3.5" strokeWidth={1.9} />
              <span>横向拼图 ({sourceCount})</span>
            </button>
          </div>
          <div className="flex items-center justify-between px-0.5 text-[10px] text-slate-400">
            <span>{alignMax ? "按最大分辨率等比齐边（推荐）" : "保持各图原始像素居中"}</span>
            <button
              type="button"
              onClick={() => setAlignMax((v) => !v)}
              className={`rounded-lg px-2 py-0.5 font-medium transition ${
                alignMax
                  ? "bg-sky-500/20 text-sky-200 ring-1 ring-sky-400/40"
                  : "bg-white/[0.06] text-slate-300 hover:bg-white/[0.12]"
              }`}
            >
              {alignMax ? "等比齐边：开" : "原尺寸居中"}
            </button>
          </div>
        </div>
      )}

      {feedback && (
        <div className="shrink-0 border-b border-emerald-400/20 bg-emerald-500/15 px-3 py-1.5 text-center text-[11px] text-emerald-200">
          {feedback}
        </div>
      )}

      {/* Staged Clips List */}
      <div className="flex-1 space-y-2.5 overflow-y-auto p-3">
        {clips.map((clip) => (
          <div
            key={clip.id}
            className="overflow-hidden rounded-xl border border-white/12 bg-white/[0.03] p-2.5 transition hover:border-violet-400/40"
          >
            <div className="mb-2 flex items-center justify-between text-[11px]">
              <div className="flex items-center gap-1.5">
                <span
                  className={`rounded-md px-1.5 py-0.5 font-mono text-[10px] font-semibold ${
                    clip.depth >= 3
                      ? "bg-amber-500/25 text-amber-200"
                      : "bg-violet-500/25 text-violet-200"
                  }`}
                >
                  {clip.isCollage ? '拼图' : 'L'+clip.depth}
                </span>
                <span className="font-mono text-slate-300">
                  {clip.width} × {clip.height}
                </span>
                <span className="text-slate-500">{clip.createdLabel}</span>
              </div>

              <button
                type="button"
                onClick={() => void handleRemove(clip.id)}
                className="rounded p-1 text-slate-500 hover:bg-rose-500/20 hover:text-rose-300"
                title="移除此项"
              >
                <Trash2 className="h-3.5 w-3.5" />
              </button>
            </div>

            <button
              type="button"
              onClick={() => void openLightbox(clip)}
              className="group relative mb-2.5 flex w-full items-center justify-center overflow-hidden rounded-lg border border-white/10 bg-black/45 p-1 transition hover:border-sky-400/60"
              title="点击查看大图（支持缩放与 1:1 原寸）"
            >
              <img
                src={getStagedUrl(clip.id)}
                alt={`${clipName(clip)}`}
                className="max-h-28 max-w-full rounded object-contain transition group-hover:scale-[1.02]"
                draggable={false}
              />
              <span className="absolute right-1.5 top-1.5 flex items-center gap-1 rounded-md bg-slate-950/80 px-1.5 py-0.5 text-[10px] text-sky-200 opacity-0 shadow backdrop-blur-md transition group-hover:opacity-100">
                <Maximize2 className="h-3 w-3" />
                <span>大图</span>
              </span>
            </button>

            <div className="grid grid-cols-4 gap-1.5 text-[11px]">
              <button
                type="button"
                onClick={() => void handleCopy(clip)}
                className="glass-btn-sky col-span-2 flex items-center justify-center gap-1 rounded-lg py-1.5 font-medium"
              >
                {copiedId === clip.id ? (
                  <Check className="h-3.5 w-3.5" />
                ) : (
                  <Copy className="h-3.5 w-3.5" />
                )}
                <span>{copiedId === clip.id ? "已复制" : "复制"}</span>
              </button>

              <button
                type="button"
                onClick={() => void handleSave(clip)}
                className="glass-btn flex items-center justify-center gap-1 rounded-lg py-1.5"
                title="快速保存到默认截图目录"
              >
                <Download className="h-3.5 w-3.5" />
                <span>保存</span>
              </button>

              <button
                type="button"
                onClick={() => void handleSaveAs(clip)}
                className="glass-btn flex items-center justify-center gap-1 rounded-lg py-1.5"
                title="另存为 PNG..."
              >
                <FolderDown className="h-3.5 w-3.5" />
                <span>另存</span>
              </button>
            </div>
          </div>
        ))}
      </div>

      {previewClip && (
        <ImageLightbox
          src={getStagedUrl(previewClip.id)}
          title={`${clipName(previewClip)} · ${previewClip.createdLabel}`}
          framelessWindow
          onClose={() => void closeLightbox()}
          onCopy={() => handleCopy(previewClip)}
          onSave={() => handleSaveAs(previewClip)}
        />
      )}
    </div>
  );
};
