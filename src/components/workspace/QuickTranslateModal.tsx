import React from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  Camera,
  Languages,
  Monitor,
  Pipette,
  RefreshCw,
  Repeat,
  X,
} from "lucide-react";
import { WorkbenchPanel, type WorkbenchDraft } from "@/components/workbench/WorkbenchPanel";
import type { MonitorInfo, SettingsDto } from "@/lib/types";

export interface QuickTranslateModalProps {
  settings: SettingsDto;
  monitors: MonitorInfo[];
  clipboardTriggerSeq: number;
  handledClipboardSeq: React.MutableRefObject<number>;
  draft: React.MutableRefObject<WorkbenchDraft | null>;
  canRelease: React.MutableRefObject<boolean>;
  onRefreshMonitors: () => void;
  onClose: () => void;
  onFlash: (msg: string, ms?: number) => void;
}

export const QuickTranslateModal: React.FC<QuickTranslateModalProps> = ({
  settings,
  monitors,
  clipboardTriggerSeq,
  handledClipboardSeq,
  draft,
  canRelease,
  onRefreshMonitors,
  onClose,
  onFlash,
}) => {
  const triggerMode = async (
    mode: "screenshot" | "translate" | "color_picker" | "repeat_translate",
  ) => {
    try {
      await invoke("start_capture", { mode });
    } catch (err) {
      onFlash("截图失败：" + String(err), 4000);
    }
  };

  return (
    <div
      className="fixed inset-0 z-40 flex items-center justify-center bg-black/55 p-4 backdrop-blur-sm"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div className="ys-quick prism-shell-bg flex max-h-[88vh] w-full max-w-3xl flex-col overflow-hidden rounded-2xl border border-white/15 shadow-2xl">
        <div className="flex h-11 shrink-0 items-center justify-between border-b border-white/10 px-4">
          <div className="flex items-center gap-2 text-xs font-semibold text-slate-100">
            <Languages className="h-4 w-4 text-sky-400" />
            <span>快译</span>
            <span className="text-[11px] font-normal text-slate-400">
              粘贴文字、拖图翻译与快捷动作
            </span>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="flex h-7 w-7 items-center justify-center rounded-lg text-slate-400 transition hover:bg-white/10 hover:text-white"
            title="关闭 (Esc)"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="min-h-0 flex-1 space-y-4 overflow-y-auto p-5">
          {/* Quick Capture Strip */}
          <div className="grid grid-cols-2 gap-2.5 sm:grid-cols-4">
            <button
              type="button"
              onClick={() => void triggerMode("translate")}
              className="prism-glass-card rounded-xl p-3 text-left transition hover:border-sky-400/45 hover:bg-sky-500/[0.08]"
            >
              <div className="mb-1.5 flex items-center justify-between">
                <Languages className="h-4 w-4 text-sky-300" />
                <kbd className="rounded bg-slate-800/60 px-1.5 py-0.5 font-mono text-[10px] text-slate-300">
                  {settings.hotkeys.translateCapture}
                </kbd>
              </div>
              <div className="text-xs font-semibold text-slate-100">截图翻译</div>
            </button>

            <button
              type="button"
              onClick={() => void triggerMode("repeat_translate")}
              className="prism-glass-card rounded-xl p-3 text-left transition hover:border-sky-400/45 hover:bg-sky-500/[0.08]"
            >
              <div className="mb-1.5 flex items-center justify-between">
                <Repeat className="h-4 w-4 text-sky-300" />
                <kbd className="rounded bg-slate-800/60 px-1.5 py-0.5 font-mono text-[10px] text-slate-300">
                  {settings.hotkeys.repeatTranslate?.trim() || "未设置"}
                </kbd>
              </div>
              <div className="text-xs font-semibold text-slate-100">重译上次选区</div>
            </button>

            <button
              type="button"
              onClick={() => void triggerMode("screenshot")}
              className="prism-glass-card rounded-xl p-3 text-left transition hover:border-sky-400/45 hover:bg-sky-500/[0.08]"
            >
              <div className="mb-1.5 flex items-center justify-between">
                <Camera className="h-4 w-4 text-sky-300" />
                <kbd className="rounded bg-slate-800/60 px-1.5 py-0.5 font-mono text-[10px] text-slate-300">
                  {settings.hotkeys.screenshotCapture}
                </kbd>
              </div>
              <div className="text-xs font-semibold text-slate-100">截图</div>
            </button>

            <button
              type="button"
              onClick={() => void triggerMode("color_picker")}
              className="prism-glass-card rounded-xl p-3 text-left transition hover:border-sky-400/45 hover:bg-sky-500/[0.08]"
            >
              <div className="mb-1.5 flex items-center justify-between">
                <Pipette className="h-4 w-4 text-sky-300" />
                <kbd className="rounded bg-slate-800/60 px-1.5 py-0.5 font-mono text-[10px] text-slate-300">
                  {settings.hotkeys.colorPicker}
                </kbd>
              </div>
              <div className="text-xs font-semibold text-slate-100">屏幕取色</div>
            </button>
          </div>

          <WorkbenchPanel
            defaultTargetLang={settings.targetLang}
            defaultPromptTemplateId={settings.promptTemplateId}
            vlmEnabled={settings.vlmEnabled}
            clipboardTriggerSeq={clipboardTriggerSeq}
            handledClipboardSeq={handledClipboardSeq}
            draft={draft}
            canRelease={canRelease}
          />

          {monitors.length > 0 && (
            <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-white/10 bg-slate-800/45 px-3.5 py-2 text-[11px] text-slate-400">
              <div className="flex flex-wrap items-center gap-2">
                <Monitor className="h-3.5 w-3.5 text-sky-400" />
                {monitors.map((m) => (
                  <span key={m.id} className="font-mono">
                    {m.name} {m.width}×{m.height} ({Math.round(m.scaleFactor * 100)}%)
                  </span>
                ))}
              </div>
              <button
                type="button"
                onClick={onRefreshMonitors}
                className="flex items-center gap-1 rounded px-1.5 py-0.5 hover:bg-white/10 hover:text-slate-200"
              >
                <RefreshCw className="h-3 w-3" />
                <span>刷新</span>
              </button>
            </div>
          )}
        </div>
      </div>
    </div>
  );
};

export default QuickTranslateModal;
