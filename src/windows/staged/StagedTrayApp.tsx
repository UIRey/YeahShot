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
  History,
  Loader2,
  Layers,
  Maximize2,
  Rows2,
  Trash2,
  X,
} from "lucide-react";
import { ImageLightbox } from "@/components/common/ImageLightbox";
import { useCaptureHotkeys } from "@/lib/useCaptureHotkeys";

interface StagedClipDto {
  isCollage: boolean;
  id: string;
  depth: number;
  width: number;
  height: number;
  createdLabel: string;
}

const clipName = (clip: StagedClipDto) =>
  clip.isCollage ? "拼图" : "L" + clip.depth + " 截图";

function getStagedUrl(id: string): string {
  const isWin = navigator.userAgent.includes("Windows");
  return isWin
    ? `http://capture.localhost/staged/${id}`
    : `capture://localhost/staged/${id}`;
}

export const StagedTrayApp: React.FC = () => {
  useCaptureHotkeys();
  const [clips, setClips] = useState<StagedClipDto[]>([]);
  const saving = useRef(false);
  const [batch, setBatch] = useState<"save" | "view" | null>(null);
  const sourceCount = clips.filter((c) => !c.isCollage).length;
  const [feedback, setFeedback] = useState<string | null>(null);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [previewClip, setPreviewClip] = useState<StagedClipDto | null>(null);
  const [alignMax, setAlignMax] = useState<boolean>(true);
  const savedBoundsRef = useRef<{
    pos: PhysicalPosition;
    size: PhysicalSize;
  } | null>(null);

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
        const targetW = Math.min(
          Math.max(clip.width + Math.round(72 * sf), minW),
          maxW,
        );
        const targetH = Math.min(
          Math.max(clip.height + Math.round(112 * sf), minH),
          maxH,
        );
        const cx =
          mon.position.x +
          Math.max(12, Math.round((mon.size.width - targetW) / 2));
        const cy =
          mon.position.y +
          Math.max(12, Math.round((mon.size.height - targetH) / 2));
        await win.setSize(new PhysicalSize(targetW, targetH));
        await win.setPosition(new PhysicalPosition(cx, cy));
      } else {
        const dpr = window.devicePixelRatio || 1;
        const targetW = Math.min(
          Math.max(clip.width + 80, Math.round(680 * dpr)),
          Math.round(window.screen.availWidth * dpr * 0.82),
        );
        const targetH = Math.min(
          Math.max(clip.height + 120, Math.round(480 * dpr)),
          Math.round(window.screen.availHeight * dpr * 0.82),
        );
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

  const flash = (msg: string, delay = 1800) => {
    setFeedback(msg);
    window.setTimeout(() => setFeedback((p) => (p === msg ? null : p)), delay);
  };

  useEffect(() => {
    let active = true;
    void invoke<StagedClipDto[]>("get_staged_clips").then((list) => {
      if (active) setClips(list);
    });

    const unlistenPromise = listen<StagedClipDto[]>(
      "staged-clips-updated",
      (ev) => {
        if (active) setClips(ev.payload);
      },
    );

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        if (savedBoundsRef.current || saving.current) return;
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

  const saveAll = async (view: boolean) => {
    if (saving.current || !clips.length) return;
    saving.current = true;
    setBatch(view ? "view" : "save");
    try {
      const result = await invoke<{
        saved: number;
        failed: string[];
        indexed: number;
        incognito: boolean;
      }>("save_all_staged_clips", { view });
      const { saved, failed, indexed, incognito } = result;
      if (failed.length) {
        flash(
          `已保存 ${saved} 张，${failed.length} 张失败。${failed[0]}`,
          5000,
        );
      } else if (incognito) {
        flash(`已保存 ${saved} 张，无痕模式下不写入历史`, 3600);
      } else if (indexed < saved) {
        flash(`已保存 ${saved} 张，${saved - indexed} 张未写入历史`, 3600);
      } else if (!view) flash(`已保存 ${saved} 张`);
    } catch (err) {
      flash("保存失败：" + String(err));
    } finally {
      saving.current = false;
      setBatch(null);
    }
  };

  const handleCopy = async (clip: StagedClipDto) => {
    try {
      const msg = await invoke<string>("copy_staged_clip", { id: clip.id });
      setCopiedId(clip.id);
      flash(msg);
      window.setTimeout(
        () => setCopiedId((p) => (p === clip.id ? null : p)),
        1200,
      );
    } catch (err) {
      flash(`复制失败：${String(err)}`);
    }
  };

  const handleSave = async (clip: StagedClipDto) => {
    try {
      await invoke<string>("save_staged_clip", {
        id: clip.id,
        customPath: null,
      });
      flash(`${clipName(clip)}已保存到默认目录`);
    } catch (err) {
      flash(`保存失败：${String(err)}`);
    }
  };

  const handleSaveAs = async (clip: StagedClipDto) => {
    try {
      const picked = await saveDialog({
        defaultPath: `YeahShot_${clip.isCollage ? "Collage" : "L" + clip.depth}_${Date.now()}.png`,
        filters: [{ name: "PNG 图像", extensions: ["png"] }],
      });
      if (!picked) return;
      await invoke<string>("save_staged_clip", {
        id: clip.id,
        customPath: picked,
      });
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
    action: "copy" | "save",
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
              {sourceCount} 张截图
              {clips.length > sourceCount &&
                ` · ${clips.length - sourceCount} 张拼图`}
            </div>
          </div>
        </div>

        <button
          type="button"
          disabled={!!batch}
          onClick={() => void invoke("clear_staged_clips")}
          className="flex h-7 w-7 items-center justify-center rounded-xl text-rose-400 transition hover:bg-rose-500/20 hover:text-rose-300"
          title="清空并关闭收集箱"
        >
          <X className="h-4 w-4" strokeWidth={2.2} />
        </button>
      </div>

      {feedback && (
        <div
          role="status"
          className="max-h-16 shrink-0 overflow-auto break-all border-b border-sky-400/20 bg-sky-500/10 px-3 py-1.5 text-center text-[11px] text-sky-100"
        >
          {feedback}
        </div>
      )}

      {/* Staged Clips List */}
      <div
        inert={!!batch}
        className="min-h-0 flex-1 space-y-2.5 overflow-y-auto p-3"
      >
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
                  {clip.isCollage ? "拼图" : "L" + clip.depth}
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

      <footer className="shrink-0 space-y-2.5 border-t border-white/10 bg-slate-950/20 px-3 py-3 text-xs">
        {sourceCount >= 2 && (
          <div className="grid grid-cols-3 items-center gap-2">
            {(["vertical", "horizontal"] as const).map((direction) => {
              const vertical = direction === "vertical";
              const Icon = vertical ? Rows2 : Columns2;
              const label = vertical ? "纵向拼图" : "横向拼图";
              return (
                <button
                  type="button"
                  key={direction}
                  disabled={!!batch}
                  onClick={() => void handleStitchCollage(direction, "copy")}
                  onContextMenu={(e) => {
                    e.preventDefault();
                    if (!saving.current)
                      void handleStitchCollage(direction, "save");
                  }}
                  title={label + "并复制，右键保存"}
                  className="glass-btn flex h-8 items-center justify-center gap-1 whitespace-nowrap rounded-[10px] text-[11px]"
                >
                  <Icon size={14} />
                  {label}
                </button>
              );
            })}
            <button
              type="button"
              role="switch"
              aria-checked={alignMax}
              disabled={!!batch}
              title={alignMax ? "按最大边等比缩放" : "保留原尺寸并居中"}
              onClick={() => setAlignMax((v) => !v)}
              className="flex h-8 items-center justify-center gap-1.5 whitespace-nowrap rounded-lg text-[11px] text-slate-200 transition hover:bg-white/10"
            >
              等比齐边
              <span
                className={`flex h-4 w-7 shrink-0 items-center rounded-full p-0.5 transition-colors ${alignMax ? "bg-sky-500" : "bg-slate-500"}`}
              >
                <span
                  className={`h-3 w-3 rounded-full bg-white shadow transition-transform ${alignMax ? "translate-x-3" : ""}`}
                />
              </span>
            </button>
          </div>
        )}
        <div className="grid grid-cols-[1fr_1.3fr] gap-2">
          {(["save", "view"] as const).map((action) => {
            const view = action === "view";
            const Icon = view ? History : Download;
            return (
              <button
                key={action}
                type="button"
                disabled={!clips.length || !!batch}
                onClick={() => void saveAll(view)}
                title={
                  view
                    ? "全部保存并打开历史记录"
                    : "保存所有截图和拼图到默认目录"
                }
                className={`flex h-9 items-center justify-center gap-1.5 whitespace-nowrap rounded-xl font-medium disabled:opacity-60 ${view ? "glass-btn-sky" : "glass-btn"}`}
              >
                {batch === action ? (
                  <>
                    <Loader2 size={15} className="animate-spin" />
                    保存中…
                  </>
                ) : (
                  <>
                    <Icon size={15} />
                    {view ? "全部保存并查看" : "全部保存"}
                  </>
                )}
              </button>
            );
          })}
        </div>
      </footer>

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
