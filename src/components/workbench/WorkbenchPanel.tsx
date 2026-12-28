import React, { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import {
  BookOpen,
  Check,
  ClipboardPaste,
  Copy,
  FileImage,
  Globe,
  Languages,
  Loader2,
  ScanEye,
  Sparkles,
  Trash2,
  Upload,
} from "lucide-react";
import { PROMPT_TEMPLATES } from "@/lib/providers";
import type { ClipboardSnapshotDto, WorkbenchTranslateResult } from "@/lib/types";
import { captureDataTransferSync, resolveDropPayloads } from "@/windows/staged/boardDrop";

export interface WorkbenchDraft {
  targetLang: string;
  promptId: string;
  useVlm: boolean;
  useLlm: boolean;
  inputText: string;
  imagePreviewUrl: string | null;
  imageLabel: string;
  result: WorkbenchTranslateResult | null;
  errorMsg: string | null;
  explainText: string | null;
}

interface WorkbenchPanelProps {
  draft: React.MutableRefObject<WorkbenchDraft | null>;
  defaultTargetLang: string;
  defaultPromptTemplateId: string;
  vlmEnabled: boolean;
  clipboardTriggerSeq: number;
  handledClipboardSeq: React.MutableRefObject<number>;
  canRelease: React.MutableRefObject<boolean>;
}

export const WorkbenchPanel: React.FC<WorkbenchPanelProps> = ({
  defaultTargetLang,
  defaultPromptTemplateId,
  vlmEnabled,
  clipboardTriggerSeq,
  handledClipboardSeq,
  canRelease,
  draft,
}) => {
  const saved = draft.current;
  const [targetLang, setTargetLang] = useState(saved?.targetLang ?? (defaultTargetLang || "auto"));
  const [promptId, setPromptId] = useState(saved?.promptId ?? (defaultPromptTemplateId || "general"));
  const [useVlm, setUseVlm] = useState(saved?.useVlm ?? false);
  const [useLlm, setUseLlm] = useState(saved?.useLlm ?? false);

  const requestId = React.useRef(0);
  const [importing, setImporting] = useState(0);
  const [inputText, setInputText] = useState(saved?.inputText ?? "");
  const [imagePreviewUrl, setImagePreviewUrl] = useState<string | null>(saved?.imagePreviewUrl ?? null);
  const [imageLabel, setImageLabel] = useState<string>(saved?.imageLabel ?? "");
  const [isDragOver, setIsDragOver] = useState(false);

  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<WorkbenchTranslateResult | null>(saved?.result ?? null);
  const [errorMsg, setErrorMsg] = useState<string | null>(saved?.errorMsg ?? null);

  const [explaining, setExplaining] = useState(false);
  const [explainText, setExplainText] = useState<string | null>(saved?.explainText ?? null);
  const [copiedFlag, setCopiedFlag] = useState(false);

  const defaults = React.useRef({ defaultTargetLang, defaultPromptTemplateId });
  useEffect(() => {
    if (defaults.current.defaultTargetLang !== defaultTargetLang) setTargetLang(defaultTargetLang || "auto");
    if (defaults.current.defaultPromptTemplateId !== defaultPromptTemplateId) setPromptId(defaultPromptTemplateId || "general");
    defaults.current = { defaultTargetLang, defaultPromptTemplateId };
  }, [defaultTargetLang, defaultPromptTemplateId]);

  React.useLayoutEffect(() => {
    draft.current = { targetLang, promptId, useVlm, useLlm, inputText, imagePreviewUrl,
      imageLabel, result, errorMsg, explainText };
    canRelease.current = !busy && !explaining && !isDragOver && importing === 0 &&
      clipboardTriggerSeq === handledClipboardSeq.current;
    return () => { canRelease.current = false; };
  });

  const runTextTranslate = useCallback(
    async (textOverride?: string) => {
      const src = (textOverride ?? inputText).trim();
      if (!src) return;
      const id = ++requestId.current;
      setBusy(true);
      setErrorMsg(null);
      setExplainText(null);
      try {
        const res = await invoke<WorkbenchTranslateResult>("translate_plain_text", {
          text: src,
          targetLang,
          promptTemplateId: promptId,
          useLlm,
        });
        if (id !== requestId.current) return;
        setResult(res);
      } catch (err) {
        if (id === requestId.current) setErrorMsg(String(err));
      } finally {
        if (id === requestId.current) setBusy(false);
      }
    },
    [inputText, targetLang, promptId, useLlm]
  );

  const runImageBase64Translate = useCallback(
    async (dataUrl: string, label: string, forceVlm?: boolean) => {
      setImagePreviewUrl(dataUrl);
      setImageLabel(label);
      const id = ++requestId.current;
      setBusy(true);
      setErrorMsg(null);
      setExplainText(null);
      try {
        const res = await invoke<WorkbenchTranslateResult>("translate_image_base64", {
          dataUrl,
          targetLang,
          useVlm: forceVlm ?? useVlm,
          useLlm,
          promptTemplateId: promptId,
        });
        if (id !== requestId.current) return;
        setResult(res);
        setInputText(res.sourceText);
      } catch (err) {
        if (id === requestId.current) setErrorMsg(String(err));
      } finally {
        if (id === requestId.current) setBusy(false);
      }
    },
    [targetLang, useVlm, useLlm, promptId]
  );

  const handleReadClipboard = useCallback(async () => {
    const id = ++requestId.current;
    setBusy(true);
    setErrorMsg(null);
    try {
      const snap = await invoke<ClipboardSnapshotDto>("read_clipboard_content");
      if (id !== requestId.current) return;
      if (snap.kind === "image" && snap.imageDataUrl) {
        await runImageBase64Translate(
          snap.imageDataUrl,
          `剪贴板图片 (${snap.width}×${snap.height})`
        );
      } else if (snap.kind === "text" && snap.text) {
        setImagePreviewUrl(null);
        setImageLabel("");
        setInputText(snap.text);
        await runTextTranslate(snap.text);
      } else {
        setErrorMsg("当前剪贴板为空，请先复制任意图片或文字后再试。");
      }
    } catch (err) {
      if (id === requestId.current) setErrorMsg(String(err));
    } finally {
      if (id === requestId.current) setBusy(false);
    }
  }, [runImageBase64Translate, runTextTranslate]);

  // Auto-trigger when user presses global Alt+V or tray "剪贴板快速翻译"
  useEffect(() => {
    if (clipboardTriggerSeq > handledClipboardSeq.current) {
      handledClipboardSeq.current = clipboardTriggerSeq;
      void handleReadClipboard();
    }
  }, [clipboardTriggerSeq, handledClipboardSeq, handleReadClipboard]);

  const handlePickLocalImage = async () => {
    canRelease.current = false;
    setImporting((n) => n + 1);
    const picked = await openDialog({
      multiple: false,
      filters: [{ name: "图片文件", extensions: ["png", "jpg", "jpeg", "bmp", "webp"] }],
    }).finally(() => { setImporting((n) => n - 1); });
    if (typeof picked !== "string") return;
    const id = ++requestId.current;
    setBusy(true);
    setErrorMsg(null);
    setExplainText(null);
    setImagePreviewUrl(null);
    setImageLabel(picked.split(/[\\/]/).pop() || picked);
    try {
      const res = await invoke<WorkbenchTranslateResult>("translate_image_file", {
        path: picked,
        targetLang,
        useVlm,
        useLlm,
        promptTemplateId: promptId,
      });
      if (id !== requestId.current) return;
      setResult(res);
      setInputText(res.sourceText);
    } catch (err) {
      if (id === requestId.current) setErrorMsg(String(err));
    } finally {
      if (id === requestId.current) setBusy(false);
    }
  };

  const readFileAsDataUrl = (file: File) => {
    if (!file.type.startsWith("image/")) {
      setErrorMsg("请拖入 PNG / JPG / BMP / WebP 格式的图片文件");
      return;
    }
    const reader = new FileReader();
    canRelease.current = false;
    setImporting((n) => n + 1);
    reader.onloadend = () => { setImporting((n) => n - 1); };
    reader.onload = () => {
      if (typeof reader.result === "string") {
        void runImageBase64Translate(reader.result, file.name || "拖入图片");
      }
    };
    reader.readAsDataURL(file);
  };

  const handleDrop = (e: React.DragEvent) => {
    e.preventDefault();
    setIsDragOver(false);
    const captured = captureDataTransferSync(e.dataTransfer);
    void (async () => {
      try {
        const { payloads } = await resolveDropPayloads(captured);
        if (!payloads.length) {
          setErrorMsg("未识别到可翻译的图片、网页图或文字内容");
          return;
        }
        const first = payloads[0];
        if (first.type === "media") {
          const mime = first.mime || "image/png";
          await runImageBase64Translate(
            `data:${mime};base64,${first.base64}`,
            first.name || "拖入图片",
          );
          return;
        }
        if (first.type === "url") {
          setBusy(true);
          setErrorMsg(null);
          try {
            const dataUrl = await invoke<string | null>("fetch_remote_image_data_url", {
              url: first.url,
              referer: first.referer ?? null,
            });
            if (dataUrl) {
              await runImageBase64Translate(dataUrl, first.alt || "网页图片");
              return;
            }
          } catch (err) {
            setErrorMsg(String(err));
            setBusy(false);
            return;
          }
          // Non-image URL: populate as text and translate cleanly
          setImagePreviewUrl(null);
          setImageLabel("");
          setInputText(first.url);
          await runTextTranslate(first.url);
          return;
        }
        if (first.type === "text" && first.text.trim()) {
          setImagePreviewUrl(null);
          setImageLabel("");
          setInputText(first.text);
          await runTextTranslate(first.text);
        }
      } catch (err) {
        setErrorMsg(String(err));
      }
    })();
  };

  const handlePaste = (e: React.ClipboardEvent) => {
    const items = e.clipboardData?.items;
    if (!items) return;
    for (let i = 0; i < items.length; i++) {
      if (items[i].type.startsWith("image/")) {
        const file = items[i].getAsFile();
        if (file) {
          e.preventDefault();
          readFileAsDataUrl(file);
          return;
        }
      }
    }
  };

  const handleExplain = async () => {
    const selected = window.getSelection()?.toString().trim();
    const target = selected || inputText.trim() || result?.translatedText?.trim() || "";
    if (!target) return;
    setExplaining(true);
    setExplainText(null);
    try {
      const res = await invoke<string>("explain_text_snippet", {
        snippet: target.slice(0, 200),
        context: inputText.slice(0, 600),
      });
      setExplainText(res);
    } catch (err) {
      setExplainText(String(err));
    } finally {
      setExplaining(false);
    }
  };

  const handleCopyResult = async () => {
    if (!result?.translatedText) return;
    await invoke("copy_text", { text: result.translatedText });
    setCopiedFlag(true);
    window.setTimeout(() => setCopiedFlag(false), 1200);
  };

  return (
    <div
      className="space-y-4"
      onDragOver={(e) => {
        e.preventDefault();
        setIsDragOver(true);
      }}
      onDragLeave={() => setIsDragOver(false)}
      onDrop={handleDrop}
      onPaste={handlePaste}
    >
      {/* Top Action Controls */}
      <div className="prism-glass-card flex flex-wrap items-center justify-between gap-2.5 rounded-2xl p-4">
        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            onClick={() => void handleReadClipboard()}
            disabled={busy}
            className="glass-btn-sky flex items-center gap-1.5 rounded-xl px-3 py-1.5 text-xs font-medium disabled:opacity-50"
          >
            <ClipboardPaste className="h-3.5 w-3.5" />
            <span>翻译剪贴板</span>
          </button>

          <button
            type="button"
            onClick={() => void handlePickLocalImage()}
            disabled={busy}
            className="ys-pill-btn flex items-center gap-1.5 px-3 py-1.5 text-xs disabled:opacity-50"
          >
            <FileImage className="h-3.5 w-3.5 text-sky-300" />
            <span>导入图片</span>
          </button>

          <label
            className={`flex cursor-pointer items-center gap-1.5 px-2.5 py-1.5 text-[11px] ${
              useLlm ? "ys-pill-btn-active" : "ys-pill-btn"
            }`}
          >
            <input
              type="checkbox"
              checked={useLlm}
              onChange={(e) => setUseLlm(e.target.checked)}
              className="accent-sky-400"
            />
            <Sparkles className="h-3.5 w-3.5" />
            <span>AI 精翻</span>
          </label>

          <label
            className={`flex cursor-pointer items-center gap-1.5 px-2.5 py-1.5 text-[11px] ${
              useVlm ? "ys-pill-btn-active" : "ys-pill-btn"
            }`}
          >
            <input
              type="checkbox"
              checked={useVlm}
              onChange={(e) => setUseVlm(e.target.checked)}
              className="accent-sky-400"
            />
            <ScanEye className="h-3.5 w-3.5" />
            <span>视觉翻译{vlmEnabled ? "" : "（需配置）"}</span>
          </label>
        </div>

        <div className="flex items-center gap-2">
          <select
            value={targetLang}
            onChange={(e) => setTargetLang(e.target.value)}
            className="ys-glass-input px-2.5 py-1.5 text-xs"
          >
            <option value="auto">中↔英</option>
            <option value="zh">简体中文</option>
            <option value="en">English</option>
            <option value="ja">日本語</option>
            <option value="ko">한국어</option>
          </select>

          <select
            value={promptId}
            onChange={(e) => setPromptId(e.target.value)}
            className="ys-glass-input px-2.5 py-1.5 text-xs"
          >
            {PROMPT_TEMPLATES.map((tpl) => (
              <option key={tpl.id} value={tpl.id}>
                场景：{tpl.name}
              </option>
            ))}
          </select>
        </div>
      </div>

      {/* Image Dropzone / Preview Banner */}
      <div
        className={`rounded-2xl border border-dashed p-3.5 transition ${
          isDragOver
            ? "border-sky-400 bg-sky-500/15"
            : "border-white/12 bg-white/[0.02]"
        }`}
      >
        {imagePreviewUrl ? (
          <div className="flex items-center gap-4">
            <img
              src={imagePreviewUrl}
              alt="待翻译图片"
              className="max-h-24 max-w-[180px] rounded-lg border border-white/10 object-contain bg-black/40"
            />
            <div className="min-w-0 flex-1 space-y-1.5">
              <div className="truncate text-xs font-medium text-slate-200">{imageLabel}</div>
              <div className="flex flex-wrap gap-2">
                <button
                  type="button"
                  onClick={() => void runImageBase64Translate(imagePreviewUrl, imageLabel, false)}
                  disabled={busy}
                  className="rounded-lg border border-white/10 bg-white/[0.06] px-2.5 py-1 text-[11px] text-slate-200 hover:bg-white/[0.12]"
                >
                  OCR 重译
                </button>
                <button
                  type="button"
                  onClick={() => void runImageBase64Translate(imagePreviewUrl, imageLabel, true)}
                  disabled={busy}
                  className="flex items-center gap-1 rounded-lg border border-violet-400/35 bg-violet-500/20 px-2.5 py-1 text-[11px] text-violet-200 hover:bg-violet-500/35"
                >
                  <ScanEye className="h-3 w-3" />
                  <span>视觉翻译</span>
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setImagePreviewUrl(null);
                    setImageLabel("");
                  }}
                  className="rounded-lg px-2 py-1 text-[11px] text-slate-400 hover:text-rose-300"
                >
                  清除图片
                </button>
              </div>
            </div>
          </div>
        ) : (
          <div className="flex items-center justify-between gap-3 text-xs text-slate-400">
            <div className="flex items-center gap-2.5">
              <Upload className="h-4 w-4 text-sky-400" />
              <span>直接拖入本地图片，或在任意位置按 Ctrl+V 粘贴截图即可离线识别并翻译</span>
            </div>
            <span className="hidden rounded-md bg-white/[0.05] px-2 py-0.5 font-mono text-[10px] text-slate-400 sm:inline">
              PNG / JPG / WebP
            </span>
          </div>
        )}
      </div>

      {/* Dual Pane Text Input + Output */}
      <div className="grid grid-cols-1 gap-3.5 lg:grid-cols-2">
        <div className="prism-glass-card flex min-w-0 flex-col rounded-2xl p-4">
          <div className="mb-2 flex items-center justify-between">
            <span className="text-xs font-medium text-slate-300">原文 / 粘贴文本</span>
            <div className="flex items-center gap-1.5">
              {inputText && (
                <button
                  type="button"
                  onClick={() => {
                    requestId.current++;
                    setBusy(false);
                    setInputText("");
                    setResult(null);
                    setExplainText(null);
                    setErrorMsg(null);
                  }}
                  className="rounded-lg p-1 text-slate-400 hover:bg-white/[0.08] hover:text-slate-200"
                  title="清空"
                >
                  <Trash2 className="h-3.5 w-3.5" />
                </button>
              )}
              <button
                type="button"
                onClick={() => void runTextTranslate()}
                disabled={busy || !inputText.trim()}
                className="flex items-center gap-1 rounded-lg bg-sky-500/85 px-2.5 py-1 text-[11px] font-medium text-white transition hover:bg-sky-400 disabled:opacity-40"
              >
                {busy ? (
                  <Loader2 className="h-3 w-3 animate-spin" />
                ) : (
                  <Languages className="h-3 w-3" />
                )}
                <span>立即翻译</span>
              </button>
            </div>
          </div>

          <textarea
            value={inputText}
            onChange={(e) => {
              requestId.current++;
              setBusy(false);
              setInputText(e.target.value);
            }}
            onKeyDown={(e) => {
              if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
                e.preventDefault();
                void runTextTranslate();
              }
            }}
            placeholder="在此输入或粘贴需要翻译的文本（Ctrl+Enter 快捷翻译，也支持 Ctrl+V 直接粘贴图片）..."
            className="min-h-[168px] flex-1 resize-none rounded-xl border border-white/[0.06] bg-slate-800/45 p-3 text-[13px] leading-relaxed text-slate-100 outline-none focus:border-sky-400/50"
          />
        </div>

        <div className="prism-glass-card flex min-w-0 flex-col rounded-2xl p-4">
          <div className="mb-2 flex items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <span className="text-xs font-medium text-slate-300">译文结果</span>
              {result && (
                <span className="rounded-full bg-emerald-500/15 px-2 py-0.5 text-[10px] text-emerald-300">
                  {result.targetLang} · {result.engineLabel} · {(result.elapsedMs / 1000).toFixed(1)}s
                </span>
              )}
            </div>

            <div className="flex items-center gap-1.5">
              <button
                type="button"
                onClick={() => void handleExplain()}
                disabled={explaining || (!inputText.trim() && !result?.translatedText)}
                className="ys-pill-btn flex items-center gap-1 px-2.5 py-1 text-[11px] disabled:opacity-40"
                title="划选词句后点击解释"
              >
                {explaining ? (
                  <Loader2 className="h-3 w-3 animate-spin" />
                ) : (
                  <BookOpen className="h-3 w-3" />
                )}
                <span>解释</span>
              </button>

              {result?.translatedText && (
                <>
                  <button
                    type="button"
                    onClick={() => {
                      const q = (window.getSelection()?.toString().trim() || result.sourceText).slice(
                        0,
                        80
                      );
                      void invoke("open_search_popup", {
                        url: `https://cn.bing.com/search?q=${encodeURIComponent(q)}`,
                        title: `搜索：${q.slice(0, 22)}`,
                      });
                    }}
                    className="rounded-lg border border-white/10 bg-white/[0.05] p-1 text-slate-300 hover:bg-white/[0.1]"
                    title="搜索"
                  >
                    <Globe className="h-3.5 w-3.5" />
                  </button>
                  <button
                    type="button"
                    onClick={() => void handleCopyResult()}
                    className="glass-btn-sky flex items-center gap-1 rounded-lg px-2.5 py-1 text-[11px] font-medium"
                  >
                    {copiedFlag ? (
                      <Check className="h-3 w-3 text-emerald-300" />
                    ) : (
                      <Copy className="h-3 w-3" />
                    )}
                    <span>{copiedFlag ? "已复制" : "复制"}</span>
                  </button>
                </>
              )}
            </div>
          </div>

          <div className="min-h-[168px] flex-1 overflow-y-auto rounded-xl border border-white/[0.06] bg-slate-800/45 p-3 text-[13px] leading-relaxed text-slate-100">
            {busy ? (
              <div className="flex h-full items-center justify-center gap-2 text-xs text-sky-300">
                <Loader2 className="h-4 w-4 animate-spin" />
                <span>正在识别并流式翻译中…</span>
              </div>
            ) : errorMsg ? (
              <div className="rounded-xl border border-rose-400/30 bg-rose-500/10 p-3 text-xs text-rose-200">
                {errorMsg}
              </div>
            ) : result ? (
              <div className="select-text whitespace-pre-wrap">{result.translatedText}</div>
            ) : (
              <div className="flex h-full flex-col items-center justify-center gap-1.5 text-center text-xs text-slate-500">
                <Sparkles className="h-5 w-5 text-slate-600" />
                <span>译文将显示在这里</span>
                <span className="text-[11px] text-slate-600">
                  划选任意词句后点击「解释」查看语境说明
                </span>
              </div>
            )}
          </div>
        </div>
      </div>

      {/* Inline AI Explanation Card */}
      {explainText && (
        <div className="rounded-2xl border border-violet-400/30 bg-violet-500/[0.08] p-3.5">
          <div className="mb-1.5 flex items-center justify-between">
            <span className="flex items-center gap-1.5 text-xs font-medium text-violet-200">
              <BookOpen className="h-3.5 w-3.5" />
              解释
            </span>
            <button
              type="button"
              onClick={() => void invoke("copy_text", { text: explainText })}
              className="rounded-lg px-2 py-0.5 text-[11px] text-violet-200 hover:bg-white/10"
            >
              复制释义
            </button>
          </div>
          <div className="select-text whitespace-pre-wrap text-xs leading-relaxed text-slate-200">
            {explainText}
          </div>
        </div>
      )}
    </div>
  );
};
