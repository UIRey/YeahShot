import React, { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { safeListen as listen } from "@/lib/safeListen";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import {
  Activity,
  AlertTriangle,
  Bookmark,
  CheckCircle2,
  ChevronDown,
  Clock,
  Copy,
  Cpu,
  Download,
  EyeOff,
  FileDown,
  FolderOpen,
  Globe,
  Keyboard,
  Languages,
  Layers,
  Loader2,
  Mail,
  MessagesSquare,
  Palette,
  Plus,
  ScanEye,
  ScanText,
  ShieldCheck,
  TextQuote,
  Trash2,
  X,
  Zap,
} from "lucide-react";
import { appearance, chooseAppearance } from "@/lib/appearance";
import {
  findProviderPreset,
  findVlmPreset,
  MODEL_PROVIDER_PRESETS,
  PROMPT_TEMPLATES,
  VLM_PROVIDER_PRESETS,
} from "@/lib/providers";
import { formatKeyEventToShortcut } from "@/lib/shortcut";
import type {
  ApiTestResult,
  ColorFormat,
  ExportImageFormat,
  ExportScaleMode,
  GlassTier,
  OcrModelDownloadProgress,
  OcrModelsStatusDto,
  OcrTier,
  RuntimeGlassStatus,
  SettingsDto,
  UpdateSettingsPayload,
} from "@/lib/types";

export type SettingsSection = "model" | "general";

const feedbackContacts = [
  { label: "反馈邮箱", text: "nexrey777@gmail.com", icon: Mail },
  { label: "QQ群", text: "1108882660", icon: MessagesSquare },
];

function SettingGroup({
  icon: Icon,
  title,
  value,
  children,
}: {
  icon: typeof Cpu;
  title: string;
  value: string;
  children: React.ReactNode;
}) {
  return (
    <details className="group">
      <summary className="flex cursor-pointer list-none items-center gap-3 rounded-xl px-5 py-4 text-[13px] text-slate-100 hover:bg-white/5 focus-visible:outline-sky-400">
        <Icon className="h-4 w-4 shrink-0 text-sky-400" />
        <span className="shrink-0 font-medium">{title}</span>
        <span className="ml-auto truncate text-xs text-slate-400">{value}</span>
        <ChevronDown className="h-4 w-4 shrink-0 text-slate-400 transition-transform group-open:rotate-180" />
      </summary>
      <div className="space-y-4 px-5 pb-5 pt-1">{children}</div>
    </details>
  );
}

export interface SettingsModalProps {
  section: SettingsSection;
  settings: SettingsDto;
  persistedRef: React.MutableRefObject<SettingsDto | null>;
  warnings: string[];
  onChangeSection: (section: SettingsSection) => void;
  onSettingsChange: React.Dispatch<React.SetStateAction<SettingsDto | null>>;
  onWarningsChange: (warnings: string[]) => void;
  onRecordingChange: (recording: boolean) => void;
  onDirtyChange: (busyOrDirty: boolean) => void;
  onClose: () => void;
}

export const SettingsModal: React.FC<SettingsModalProps> = ({
  section,
  settings,
  persistedRef,
  warnings,
  onChangeSection,
  onSettingsChange,
  onWarningsChange,
  onRecordingChange,
  onDirtyChange,
  onClose,
}) => {
  const [theme, setTheme] = useState(appearance);
  const [glassStatus, setGlassStatus] = useState<RuntimeGlassStatus | null>(null);
  const [apiKeyInput, setApiKeyInput] = useState("");
  const [clearApiKey, setClearApiKey] = useState(false);
  const [vlmApiKeyInput, setVlmApiKeyInput] = useState("");
  const [clearVlmApiKey, setClearVlmApiKey] = useState(false);
  const [newProfileName, setNewProfileName] = useState("");
  const [proxyEnabled, setProxyEnabled] = useState(Boolean(settings.proxyUrl?.trim()));
  const [editing, setEditing] = useState(false);
  const [profileBusy, setProfileBusy] = useState(false);
  const [saving, setSaving] = useState(false);
  const [testingApi, setTestingApi] = useState(false);
  const [apiTestResult, setApiTestResult] = useState<ApiTestResult | null>(null);
  const [testingVlm, setTestingVlm] = useState(false);
  const [vlmTestResult, setVlmTestResult] = useState<ApiTestResult | null>(null);
  const [ocrModels, setOcrModels] = useState<OcrModelsStatusDto | null>(null);
  const [ocrDownload, setOcrDownload] = useState<OcrModelDownloadProgress | null>(null);
  const [downloadingTier, setDownloadingTier] = useState<OcrTier | null>(null);
  const [ocrBusyTier, setOcrBusyTier] = useState<OcrTier | null>(null);
  const [statusMsg, setStatusMsg] = useState<string | null>(null);
  const [saveError, setSaveError] = useState("");
  const [confirmClose, setConfirmClose] = useState(false);
  const [recordingField, setRecordingField] = useState<
    | "translateCapture"
    | "screenshotCapture"
    | "nestedCapture"
    | "gifStop" | "gifPause" | "boardTrace"
    | "boardToggle"
    | "colorPicker"
    | "repeatTranslate"
    | "clipboardTranslate"
    | "clipboardHistory"
    | null
  >(null);

  const writing = useRef(false);
  const pickingDirectory = useRef(false);

  const flashStatus = useCallback((msg: string, ms = 3000) => {
    setStatusMsg(msg);
    window.setTimeout(() => setStatusMsg((prev) => (prev === msg ? null : prev)), ms);
  }, []);

  useEffect(() => {
    void invoke<RuntimeGlassStatus>("get_runtime_glass_status")
      .then(setGlassStatus)
      .catch(() => {});
    void invoke<OcrModelsStatusDto | null>("get_ocr_models_status")
      .then((m) => {
        if (m && Array.isArray(m.tiers)) setOcrModels(m);
      })
      .catch(() => {});
    const unlistenProg = listen<OcrModelDownloadProgress>(
      "ocr-model-download-progress",
      ({ payload }) => {
        if (payload.phase === "done" || payload.phase === "cancelled") {
          setOcrDownload(null);
        } else {
          setOcrDownload(payload);
        }
      },
    );
    const unlistenHidden = listen("settings-hidden", () => {
      setRecordingField(null);
      setEditing(false);
    });
    return () => {
      void unlistenProg.then((f) => f());
      void unlistenHidden.then((f) => f());
    };
  }, []);

  useEffect(() => {
    if (section === "general") {
      void invoke<RuntimeGlassStatus>("get_runtime_glass_status")
        .then(setGlassStatus)
        .catch(() => {});
    }
    setRecordingField(null);
    setEditing(false);
  }, [section]);

  useEffect(() => {
    onRecordingChange(recordingField !== null);
    void invoke("set_hotkey_recording", { paused: recordingField !== null }).catch(() => {});
    return () => {
      onRecordingChange(false);
      if (recordingField !== null) {
        void invoke("set_hotkey_recording", { paused: false }).catch(() => {});
      }
    };
  }, [recordingField, onRecordingChange]);

  const dirty =
    settings !== persistedRef.current ||
    Boolean(apiKeyInput.trim()) ||
    clearApiKey ||
    Boolean(vlmApiKeyInput.trim()) ||
    clearVlmApiKey;

  const hasPendingWork =
    dirty ||
    Boolean(newProfileName.trim()) ||
    profileBusy ||
    saving ||
    testingApi ||
    testingVlm ||
    Boolean(downloadingTier) ||
    Boolean(ocrBusyTier) ||
    recordingField !== null ||
    pickingDirectory.current;

  useEffect(() => {
    onDirtyChange(hasPendingWork);
    return () => onDirtyChange(false);
  }, [hasPendingWork, onDirtyChange]);

  useEffect(() => setSaveError(""), [settings, apiKeyInput, clearApiKey, vlmApiKeyInput, clearVlmApiKey]);

  const handleSave = useCallback(async () => {
    if (!dirty) return true;
    if (writing.current) return false;
    writing.current = true;
    setSaving(true);
    setSaveError("");
    try {
      const payload: UpdateSettingsPayload = {
        hotkeys: settings.hotkeys,
        screenshotDir: settings.screenshotDir,
        glassTier: settings.glassTier,
        adaptiveGlass: settings.adaptiveGlass,
        colorFormat: settings.colorFormat,
        ocrIdleUnloadSecs: settings.ocrIdleUnloadSecs,
        ocrTier: settings.ocrTier || "fast",
        targetLang: settings.targetLang,
        providerId: settings.providerId,
        apiBaseUrl: settings.apiBaseUrl,
        apiModel: settings.apiModel,
        apiKeyPlain: apiKeyInput.trim() ? apiKeyInput.trim() : undefined,
        clearApiKey,
        proxyUrl: settings.proxyUrl,
        autostart: settings.autostart,
        promptTemplateId: settings.promptTemplateId,
        customPrompt: settings.customPrompt,
        aiPhraseAlign: settings.aiPhraseAlign,
        vlmEnabled: settings.vlmEnabled,
        vlmProviderId: settings.vlmProviderId,
        vlmBaseUrl: settings.vlmBaseUrl,
        vlmModel: settings.vlmModel,
        vlmApiKeyPlain: vlmApiKeyInput.trim() ? vlmApiKeyInput.trim() : undefined,
        clearVlmApiKey,
        vlmMaxEdgePx: settings.vlmMaxEdgePx,
        incognitoMode: settings.incognitoMode,
        paperPins: settings.paperPins,
        clipboardHistoryEnabled: settings.clipboardHistoryEnabled,
        clipboardLimit: settings.clipboardLimit,
        clipboardMb: settings.clipboardMb,
        historyMaxMb: settings.historyMaxMb,
        historyRetentionDays: settings.historyRetentionDays,
        strictHotkeyHook: settings.strictHotkeyHook,
        imageFormat: settings.imageFormat,
        imageQuality: settings.imageQuality,
        exportScaleMode: settings.exportScaleMode,
      };
      const [updated, newWarnings] = await invoke<[SettingsDto, string[]]>("save_settings", {
        payload,
      });
      persistedRef.current = updated;
      onSettingsChange((current) => (current === settings ? updated : current));
      onWarningsChange(newWarnings);
      setApiKeyInput((current) => (current === apiKeyInput ? "" : current));
      setVlmApiKeyInput((current) => (current === vlmApiKeyInput ? "" : current));
      if (clearApiKey) setClearApiKey(false);
      if (clearVlmApiKey) setClearVlmApiKey(false);
      void invoke<RuntimeGlassStatus>("get_runtime_glass_status")
        .then(setGlassStatus)
        .catch(() => {});
      return true;
    } catch (err) {
      setSaveError("自动保存失败，" + String(err));
      return false;
    } finally {
      writing.current = false;
      setSaving(false);
    }
  }, [
    settings,
    dirty,
    apiKeyInput,
    clearApiKey,
    vlmApiKeyInput,
    clearVlmApiKey,
    persistedRef,
    onSettingsChange,
    onWarningsChange,
  ]);

  // Debounced auto-save (never commits mid-password or transient retention number while focused)
  useEffect(() => {
    if (!dirty || editing || saving || profileBusy || ocrBusyTier || saveError) return;
    const timer = window.setTimeout(() => void handleSave(), 180);
    return () => window.clearTimeout(timer);
  }, [dirty, editing, handleSave, profileBusy, ocrBusyTier, saving, saveError]);

  const requestClose = useCallback(async () => {
    if (downloadingTier) {
      setConfirmClose(true);
      return;
    }
    if (dirty && !saveError) {
      const ok = await handleSave();
      if (!ok) {
        setConfirmClose(true);
        return;
      }
    }
    if (saveError || newProfileName.trim()) {
      setConfirmClose(true);
      return;
    }
    onClose();
  }, [dirty, downloadingTier, handleSave, newProfileName, onClose, saveError]);

  // Intercept Esc at modal level (only one layer!)
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      if (recordingField) return;
      e.stopPropagation();
      if (confirmClose) {
        setConfirmClose(false);
      } else {
        void requestClose();
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [confirmClose, recordingField, requestClose]);

  const handleTestApi = async () => {
    setTestingApi(true);
    setApiTestResult(null);
    try {
      const res = await invoke<ApiTestResult>("test_api_connection", {
        baseUrl: settings.apiBaseUrl,
        model: settings.apiModel,
        apiKeyOverride: apiKeyInput.trim() ? apiKeyInput.trim() : null,
        proxyUrl: settings.proxyUrl,
      });
      setApiTestResult(res);
    } catch (err) {
      setApiTestResult({ ok: false, latencyMs: 0, message: String(err) });
    } finally {
      setTestingApi(false);
    }
  };

  const formatMb = (bytes: number) =>
    `${(bytes / (1024 * 1024)).toFixed(bytes >= 100 * 1024 * 1024 ? 0 : 1)} MB`;

  const syncOcrStatus = useCallback(
    (status: OcrModelsStatusDto) => {
      setOcrModels(status);
      onSettingsChange((prev) => {
        if (!prev) return prev;
        const next = { ...prev, ocrTier: status.activeTier };
        if (prev === persistedRef.current) persistedRef.current = next;
        return next;
      });
    },
    [onSettingsChange, persistedRef],
  );

  const handleSelectOcrTier = async (tier: OcrTier) => {
    if (downloadingTier || ocrBusyTier) return;
    setOcrBusyTier(tier);
    try {
      const status = await invoke<OcrModelsStatusDto>("set_ocr_tier", { tier });
      syncOcrStatus(status);
      flashStatus("已切换识别模式");
    } catch (err) {
      flashStatus(String(err), 4500);
    } finally {
      setOcrBusyTier(null);
    }
  };

  const handleDownloadOcrTier = async (tier: OcrTier) => {
    if (downloadingTier || ocrBusyTier) return;
    setDownloadingTier(tier);
    setOcrDownload({
      tier,
      fileName: "",
      fileIndex: 0,
      fileCount: 3,
      downloadedBytes: 0,
      totalBytes: ocrModels?.tiers.find((t) => t.tier === tier)?.totalBytes ?? 0,
      percent: 0,
      phase: "downloading",
      message: null,
    });
    try {
      const status = await invoke<OcrModelsStatusDto>("download_ocr_model", { tier });
      syncOcrStatus(status);
      setOcrDownload(null);
      flashStatus("已下载并启用");
    } catch (err) {
      const msg = String(err);
      flashStatus(msg.includes("已取消") ? "已取消模型下载" : `下载失败：${msg}`, 5000);
      setOcrDownload(null);
      void invoke<OcrModelsStatusDto | null>("get_ocr_models_status")
        .then((m) => {
          if (m && Array.isArray(m.tiers)) setOcrModels(m);
        })
        .catch(() => {});
    } finally {
      setDownloadingTier(null);
    }
  };

  const handleCancelOcrDownload = async () => {
    try {
      await invoke("cancel_ocr_model_download");
    } catch {
      // ignore
    }
  };

  const handleDeleteOcrTier = async (tier: OcrTier) => {
    if (downloadingTier || ocrBusyTier) return;
    setOcrBusyTier(tier);
    try {
      const status = await invoke<OcrModelsStatusDto>("delete_ocr_model", { tier });
      syncOcrStatus(status);
      flashStatus("已删除模型");
    } catch (err) {
      flashStatus(`删除失败：${String(err)}`, 4500);
    } finally {
      setOcrBusyTier(null);
    }
  };

  const handleUnloadOcrEngine = async () => {
    try {
      const status = await invoke<OcrModelsStatusDto>("unload_ocr_engine");
      setOcrModels(status);
      flashStatus("已释放内存");
    } catch {
      // ignore
    }
  };

  const handleTestVlm = async () => {
    setTestingVlm(true);
    setVlmTestResult(null);
    try {
      const res = await invoke<ApiTestResult>("test_vlm_connection", {
        baseUrl: settings.vlmBaseUrl,
        model: settings.vlmModel,
        apiKeyOverride: vlmApiKeyInput.trim() ? vlmApiKeyInput.trim() : null,
        proxyUrl: settings.proxyUrl,
      });
      setVlmTestResult(res);
    } catch (err) {
      setVlmTestResult({ ok: false, latencyMs: 0, message: String(err) });
    } finally {
      setTestingVlm(false);
    }
  };

  const handleSaveProfile = async () => {
    if (!newProfileName.trim() || saving || profileBusy) return;
    setProfileBusy(true);
    try {
      if (!(await handleSave())) return;
      const updated = await invoke<SettingsDto>("save_model_profile", {
        name: newProfileName.trim(),
        apiKeyPlain: null,
      });
      persistedRef.current = updated;
      onSettingsChange(updated);
      setNewProfileName("");
      flashStatus("已保存预设");
    } catch (err) {
      flashStatus(`保存预设失败：${String(err)}`);
    } finally {
      setProfileBusy(false);
    }
  };

  const handleActivateProfile = async (profileId: string) => {
    if (saving || profileBusy) return;
    setProfileBusy(true);
    try {
      if (!(await handleSave())) return;
      const updated = await invoke<SettingsDto>("activate_model_profile", { profileId });
      persistedRef.current = updated;
      onSettingsChange(updated);
      setApiTestResult(null);
      flashStatus("已切换预设");
    } catch (err) {
      flashStatus(`切换失败：${String(err)}`);
    } finally {
      setProfileBusy(false);
    }
  };

  const handleDeleteProfile = async (profileId: string) => {
    if (saving || profileBusy) return;
    setProfileBusy(true);
    try {
      if (!(await handleSave())) return;
      const updated = await invoke<SettingsDto>("delete_model_profile", { profileId });
      persistedRef.current = updated;
      onSettingsChange(updated);
      flashStatus("已删除预设");
    } catch (err) {
      flashStatus(`删除失败：${String(err)}`);
    } finally {
      setProfileBusy(false);
    }
  };

  const handleSelectProvider = (providerId: string) => {
    const preset = findProviderPreset(providerId);
    setApiTestResult(null);
    onSettingsChange({
      ...settings,
      providerId: preset.id,
      apiBaseUrl: preset.id === "custom" ? settings.apiBaseUrl : preset.baseUrl,
      apiModel: preset.id === "custom" ? settings.apiModel : preset.defaultModel,
    });
  };

  const handleSelectVlmProvider = (providerId: string) => {
    const preset = findVlmPreset(providerId);
    setVlmTestResult(null);
    onSettingsChange({
      ...settings,
      vlmProviderId: preset.id,
      vlmBaseUrl: preset.id === "custom_v" ? settings.vlmBaseUrl : preset.baseUrl,
      vlmModel: preset.id === "custom_v" ? settings.vlmModel : preset.defaultModel,
    });
  };

  const pickScreenshotDir = async () => {
    pickingDirectory.current = true;
    const selected = await openDialog({ directory: true, multiple: false }).finally(() => {
      pickingDirectory.current = false;
    });
    if (typeof selected === "string") {
      onSettingsChange({ ...settings, screenshotDir: selected });
    }
  };

  const handleExportDiagnostics = async () => {
    try {
      const p = await invoke<string>("export_diagnostics");
      flashStatus(`诊断报告已导出：${p}`, 5000);
    } catch (err) {
      flashStatus(`导出失败：${String(err)}`, 4000);
    }
  };

  const handleOpenLogs = async () => {
    try {
      await invoke("open_logs_folder");
    } catch (err) {
      flashStatus(`打开日志目录失败：${String(err)}`);
    }
  };

  const activePreset = findProviderPreset(settings.providerId);
  const activeVlmPreset = findVlmPreset(settings.vlmProviderId);
  const cnPresets = MODEL_PROVIDER_PRESETS.filter((p) => p.region === "cn");
  const localPresets = MODEL_PROVIDER_PRESETS.filter((p) => p.region === "local");
  const globalPresets = MODEL_PROVIDER_PRESETS.filter((p) => p.region === "global");
  const vlmCnPresets = VLM_PROVIDER_PRESETS.filter((p) => p.region === "cn");
  const vlmGlobalPresets = VLM_PROVIDER_PRESETS.filter((p) => p.region === "global");
  const vlmLocalPresets = VLM_PROVIDER_PRESETS.filter((p) => p.region === "local");

  return (
    <div
      className="fixed inset-0 z-40 flex items-center justify-center bg-black/55 p-4 backdrop-blur-sm"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) void requestClose();
      }}
    >
      <div className="ys-settings prism-shell-bg flex h-[86vh] max-h-[760px] w-full max-w-3xl flex-col overflow-hidden rounded-2xl border border-white/15 shadow-2xl">
        {/* Modal Top Bar (no <header> tag to keep semantics clean & compact) */}
        <div className="flex h-12 shrink-0 items-center justify-between border-b border-white/10 px-5">
          <div className="flex items-center gap-2">
            {(
              [
                ["model", "翻译与视觉", Cpu],
                ["general", "通用设置", Keyboard],
              ] as const
            ).map(([id, label, Icon]) => {
              const active = section === id;
              return (
                <button
                  key={id}
                  type="button"
                  onClick={() => onChangeSection(id)}
                  className={`flex items-center gap-2 rounded-xl px-3 py-1.5 text-xs font-medium transition ${
                    active
                      ? "bg-sky-500/20 text-sky-200 ring-1 ring-sky-400/40"
                      : "text-slate-400 hover:bg-white/[0.06] hover:text-slate-100"
                  }`}
                >
                  <Icon className="h-3.5 w-3.5" />
                  <span>{label}</span>
                </button>
              );
            })}
          </div>
          <div className="flex items-center gap-2">
            {saving && <span className="text-[11px] text-slate-400">保存中…</span>}
            <button
              type="button"
              onClick={() => void requestClose()}
              className="flex h-7 w-7 items-center justify-center rounded-lg text-slate-400 transition hover:bg-white/10 hover:text-white"
              title="关闭设置 (Esc)"
            >
              <X className="h-4 w-4" />
            </button>
          </div>
        </div>

        {statusMsg && (
          <div role="status" className="px-6 pt-3 text-xs text-sky-300">
            {statusMsg}
          </div>
        )}
        {saveError && (
          <div role="alert" className="px-6 pt-3 text-xs text-rose-300">
            {saveError}{" "}
            <button className="underline" onClick={() => void handleSave()}>
              重试
            </button>
          </div>
        )}
        {confirmClose && (
          <div className="mx-6 mt-3 flex items-center justify-between gap-3 rounded-xl border border-amber-400/35 bg-amber-500/12 px-4 py-2.5 text-xs text-amber-100">
            <span>
              {downloadingTier
                ? "模型正在下载中，关闭窗口会继续后台下载或中断当前页面状态。"
                : "尚有未保存或保存失败的更改，确定放弃并关闭吗？"}
            </span>
            <div className="flex shrink-0 items-center gap-2">
              <button
                type="button"
                onClick={() => setConfirmClose(false)}
                className="rounded-lg bg-white/10 px-2.5 py-1 hover:bg-white/20"
              >
                继续编辑
              </button>
              <button
                type="button"
                onClick={() => {
                  setConfirmClose(false);
                  onClose();
                }}
                className="rounded-lg bg-rose-500/30 px-2.5 py-1 text-rose-100 hover:bg-rose-500/45"
              >
                直接关闭
              </button>
            </div>
          </div>
        )}

        <main
          className="min-h-0 flex-1 overflow-y-auto px-6 py-5"
          onFocusCapture={(e) =>
            setEditing(e.target.matches("input[type=password],input[type=number]"))
          }
          onBlurCapture={() => setEditing(false)}
          onKeyDown={(e) => {
            if (editing && e.key === "Enter" && e.target instanceof HTMLInputElement) e.target.blur();
          }}
        >
          {warnings.length > 0 && (
            <div className="mb-4 flex items-start gap-2.5 rounded-xl border border-amber-400/30 bg-amber-500/10 p-3 text-xs text-amber-200">
              <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-amber-400" />
              <div className="space-y-0.5">
                {warnings.map((w, i) => (
                  <p key={i}>{w}</p>
                ))}
              </div>
            </div>
          )}

          {section === "model" && (
            <fieldset disabled={profileBusy} className="min-w-0 space-y-5">
              <section className="prism-glass-card divide-y divide-white/10 rounded-2xl">
                <label className="flex items-center justify-between gap-3 px-5 py-4 text-[13px] font-medium text-slate-100">
                  <span className="flex items-center gap-3">
                    <Languages className="h-4 w-4 text-sky-400" />
                    默认目标语言
                  </span>
                  <select
                    value={settings.targetLang}
                    onChange={(e) => onSettingsChange({ ...settings, targetLang: e.target.value })}
                    className="min-w-36 rounded-xl border border-white/10 bg-[#202123] px-3 py-2 text-xs text-slate-100 outline-none focus:border-sky-400/60"
                  >
                    <option value="auto">中英互译</option>
                    <option value="zh">简体中文</option>
                    <option value="en">English</option>
                    <option value="ja">日本語</option>
                    <option value="ko">한국어</option>
                  </select>
                </label>

                <SettingGroup
                  icon={Cpu}
                  title="AI 精翻"
                  value={
                    settings.providerId === "builtin_free"
                      ? "未开启"
                      : activePreset.name +
                        (activePreset.requiresKey && !settings.hasApiKey ? " · 待配置" : "")
                  }
                >
                  <label className="flex cursor-pointer items-center justify-between gap-3 text-xs text-slate-200">
                    <span>启用 AI 精翻</span>
                    <input
                      type="checkbox"
                      checked={settings.providerId !== "builtin_free"}
                      onChange={(e) =>
                        handleSelectProvider(e.target.checked ? "deepseek" : "builtin_free")
                      }
                      className="h-4 w-4 accent-sky-500"
                    />
                  </label>
                  {settings.providerId !== "builtin_free" && (
                    <label className="block space-y-1.5 text-xs">
                      <span className="font-medium text-slate-300">翻译服务商</span>
                      <select
                        value={settings.providerId}
                        onChange={(e) => handleSelectProvider(e.target.value)}
                        className="w-full rounded-xl border border-white/10 bg-[#202123] px-3 py-2 text-xs text-slate-100 outline-none focus:border-sky-400/60"
                      >
                        <optgroup label="国内服务">
                          {cnPresets.map((p) => (
                            <option key={p.id} value={p.id}>
                              {p.name}
                              {p.badge ? ` (${p.badge})` : ""}
                            </option>
                          ))}
                        </optgroup>
                        <optgroup label="本地模型">
                          {localPresets
                            .filter((p) => p.id !== "builtin_free")
                            .map((p) => (
                              <option key={p.id} value={p.id}>
                                {p.name}
                                {p.badge ? ` (${p.badge})` : ""}
                              </option>
                            ))}
                        </optgroup>
                        <optgroup label="海外及自定义服务">
                          {globalPresets.map((p) => (
                            <option key={p.id} value={p.id}>
                              {p.name}
                            </option>
                          ))}
                        </optgroup>
                      </select>
                    </label>
                  )}
                  {settings.providerId !== "builtin_free" && (
                    <div className="space-y-4 border-t border-white/[0.06] pt-4">
                      <p className="rounded-xl bg-black/25 px-3 py-2 text-[11px] leading-relaxed text-slate-400">
                        {activePreset.hint}
                      </p>
                      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                        <label className="space-y-1.5 text-xs">
                          <span className="font-medium text-slate-300">服务地址</span>
                          <input
                            type="text"
                            value={settings.apiBaseUrl}
                            onChange={(e) =>
                              onSettingsChange({ ...settings, apiBaseUrl: e.target.value })
                            }
                            placeholder="https://api.deepseek.com/v1"
                            className="w-full rounded-xl border border-white/10 bg-[#151618] px-3 py-2 font-mono text-xs text-slate-100 outline-none focus:border-sky-400/60"
                          />
                        </label>
                        <label className="space-y-1.5 text-xs">
                          <span className="font-medium text-slate-300">模型名称</span>
                          <input
                            type="text"
                            value={settings.apiModel}
                            onChange={(e) =>
                              onSettingsChange({ ...settings, apiModel: e.target.value })
                            }
                            placeholder="deepseek-chat"
                            className="w-full rounded-xl border border-white/10 bg-[#151618] px-3 py-2 font-mono text-xs text-slate-100 outline-none focus:border-sky-400/60"
                          />
                        </label>
                      </div>
                      {activePreset.suggestedModels.length > 0 && (
                        <div className="flex flex-wrap items-center gap-1.5 text-[11px]">
                          <span className="text-slate-500">常用模型：</span>
                          {activePreset.suggestedModels.map((m) => (
                            <button
                              key={m}
                              type="button"
                              onClick={() => onSettingsChange({ ...settings, apiModel: m })}
                              className={`rounded-lg px-2 py-0.5 font-mono transition ${
                                settings.apiModel === m
                                  ? "bg-sky-500/20 text-sky-300 ring-1 ring-sky-400/40"
                                  : "bg-white/[0.04] text-slate-400 hover:text-slate-200"
                              }`}
                            >
                              {m}
                            </button>
                          ))}
                        </div>
                      )}
                      <div className="space-y-1.5 text-xs">
                        <div className="flex items-center justify-between">
                          <span className="flex items-center gap-1.5 font-medium text-slate-300">
                            <ShieldCheck className="h-3.5 w-3.5 text-emerald-400" />
                            API 密钥
                          </span>
                          {settings.hasApiKey && !clearApiKey && (
                            <span className="flex items-center gap-2 text-[11px] text-emerald-300">
                              已安全加密存储
                              <button
                                type="button"
                                onClick={() => {
                                  setApiKeyInput("");
                                  setClearApiKey(true);
                                }}
                                className="text-rose-300 underline hover:text-rose-200"
                              >
                                清除
                              </button>
                            </span>
                          )}
                        </div>
                        <input
                          type="password"
                          value={apiKeyInput}
                          onChange={(e) => {
                            setApiKeyInput(e.target.value);
                            setClearApiKey(false);
                          }}
                          placeholder={
                            settings.hasApiKey && !clearApiKey
                              ? "已保存，留空不更改"
                              : activePreset.requiresKey
                                ? "填写服务商提供的密钥"
                                : "本地服务可留空"
                          }
                          className="w-full rounded-xl border border-white/10 bg-[#151618] px-3 py-2 font-mono text-xs text-slate-100 outline-none focus:border-sky-400/60"
                        />
                      </div>
                      <div className="flex flex-wrap items-center gap-3 pt-1">
                        <button
                          type="button"
                          onClick={() => void handleTestApi()}
                          disabled={testingApi}
                          className="flex items-center gap-1.5 rounded-xl border border-white/10 bg-white/[0.05] px-3.5 py-1.5 text-xs text-slate-200 transition hover:bg-white/[0.1] disabled:opacity-50"
                        >
                          {testingApi ? (
                            <Loader2 className="h-3.5 w-3.5 animate-spin text-sky-400" />
                          ) : (
                            <Zap className="h-3.5 w-3.5 text-sky-400" />
                          )}
                          <span>测试连接</span>
                        </button>
                        {apiTestResult && (
                          <span
                            className={`flex items-center gap-1.5 text-xs ${
                              apiTestResult.ok ? "text-emerald-300" : "text-rose-300"
                            }`}
                          >
                            {apiTestResult.ok && <CheckCircle2 className="h-3.5 w-3.5" />}
                            <span>{apiTestResult.message}</span>
                          </span>
                        )}
                      </div>
                    </div>
                  )}
                </SettingGroup>

                <SettingGroup
                  icon={TextQuote}
                  title="翻译场景"
                  value={PROMPT_TEMPLATES.find((t) => t.id === settings.promptTemplateId)?.name ?? "通用"}
                >
                  <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
                    {PROMPT_TEMPLATES.map((tpl) => {
                      const active = settings.promptTemplateId === tpl.id;
                      return (
                        <button
                          key={tpl.id}
                          type="button"
                          onClick={() => onSettingsChange({ ...settings, promptTemplateId: tpl.id })}
                          className={`rounded-xl border p-2.5 text-left transition ${
                            active
                              ? "border-sky-400/50 bg-sky-500/15 text-sky-100"
                              : "border-white/[0.06] bg-[#151618] text-slate-400 hover:border-white/20 hover:text-slate-200"
                          }`}
                        >
                          <div className="text-xs font-medium">{tpl.name}</div>
                          <div className="mt-0.5 line-clamp-2 text-[10px] opacity-75">{tpl.desc}</div>
                        </button>
                      );
                    })}
                  </div>
                  {settings.promptTemplateId === "custom" && (
                    <textarea
                      value={settings.customPrompt}
                      onChange={(e) => onSettingsChange({ ...settings, customPrompt: e.target.value })}
                      placeholder="例如，保留英文技术术语"
                      className="min-h-[80px] w-full rounded-xl border border-white/10 bg-[#151618] p-3 text-xs text-slate-100 outline-none focus:border-sky-400/60"
                    />
                  )}
                  <label className="flex cursor-pointer items-center justify-between rounded-xl border border-white/10 bg-white/[0.03] px-3.5 py-2.5 text-xs">
                    <div>
                      <div className="font-medium text-slate-100">双语对照时启用词级高亮联动</div>
                      <div className="mt-0.5 text-[11px] text-slate-400">
                        仅在 AI 精翻时请求模型对齐，可能产生额外费用。
                      </div>
                    </div>
                    <input
                      type="checkbox"
                      checked={settings.aiPhraseAlign}
                      onChange={(e) =>
                        onSettingsChange({ ...settings, aiPhraseAlign: e.target.checked })
                      }
                      className="h-4 w-4 accent-sky-400"
                    />
                  </label>
                </SettingGroup>

                <SettingGroup
                  icon={Bookmark}
                  title="翻译预设"
                  value={
                    settings.modelProfiles.find((p) => p.id === settings.activeProfileId)?.name ||
                    (settings.modelProfiles.length ? settings.modelProfiles.length + " 组" : "暂无预设")
                  }
                >
                  {settings.modelProfiles.length > 0 && (
                    <div className="flex flex-wrap gap-2">
                      {settings.modelProfiles.map((prof) => {
                        const active = settings.activeProfileId === prof.id;
                        return (
                          <div
                            key={prof.id}
                            className={`flex items-center gap-1.5 rounded-xl border px-3 py-1.5 text-xs transition ${
                              active
                                ? "border-sky-400/50 bg-sky-500/18 text-sky-100"
                                : "border-white/10 bg-[#151618] text-slate-300 hover:border-white/25"
                            }`}
                          >
                            <button
                              type="button"
                              disabled={saving}
                              onClick={() => void handleActivateProfile(prof.id)}
                              className="flex items-center gap-1.5"
                            >
                              <span className="font-medium">{prof.name}</span>
                              <span className="font-mono text-[10px] text-slate-400">
                                ({prof.apiModel || prof.providerId})
                              </span>
                            </button>
                            <button
                              type="button"
                              disabled={saving}
                              onClick={() => void handleDeleteProfile(prof.id)}
                              className="ml-1 rounded p-0.5 text-slate-500 hover:text-rose-300"
                              title="删除此预设"
                            >
                              <Trash2 className="h-3 w-3" />
                            </button>
                          </div>
                        );
                      })}
                    </div>
                  )}
                  <div className="flex gap-2">
                    <input
                      type="text"
                      value={newProfileName}
                      onChange={(e) => setNewProfileName(e.target.value)}
                      placeholder="预设名称"
                      className="flex-1 rounded-xl border border-white/10 bg-[#151618] px-3 py-1.5 text-xs text-slate-100 outline-none focus:border-sky-400/60"
                    />
                    <button
                      type="button"
                      onClick={() => void handleSaveProfile()}
                      disabled={saving || !newProfileName.trim()}
                      className="flex items-center gap-1 rounded-xl border border-sky-400/35 bg-sky-500/15 px-3 py-1.5 text-xs font-medium text-sky-200 transition hover:bg-sky-500/25 disabled:opacity-40"
                    >
                      <Plus className="h-3.5 w-3.5" />
                      <span>存为预设</span>
                    </button>
                  </div>
                </SettingGroup>
              </section>

              <section className="prism-glass-card divide-y divide-white/10 rounded-2xl">
                <SettingGroup
                  icon={ScanText}
                  title="文字识别"
                  value={
                    downloadingTier
                      ? "下载中"
                      : "本地 · " +
                        ({ fast: "轻量", balanced: "均衡", ultra: "精细" }[settings.ocrTier] || "轻量")
                  }
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-xs text-slate-400">在本机识别文字，无需联网</span>
                    <div className="flex items-center gap-2">
                      <span
                        className={`rounded-full border px-2.5 py-0.5 text-[11px] ${
                          ocrModels?.engineLoaded
                            ? "border-emerald-400/30 bg-emerald-500/12 text-emerald-300"
                            : "border-white/10 bg-white/[0.04] text-slate-400"
                        }`}
                      >
                        {ocrModels?.engineLoaded ? "就绪" : "待机"}
                      </span>
                      {ocrModels?.engineLoaded && (
                        <button
                          type="button"
                          onClick={() => void handleUnloadOcrEngine()}
                          className="rounded-lg border border-white/10 bg-white/[0.04] px-2 py-1 text-[11px] text-slate-300 transition hover:bg-white/[0.1] hover:text-white"
                        >
                          释放内存
                        </button>
                      )}
                    </div>
                  </div>

                  <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-3">
                    {(
                      ocrModels?.tiers ?? [
                        {
                          tier: "fast" as OcrTier,
                          title: "轻量",
                          summary: "适合日常截图",
                          memoryHint: "约 150 MB",
                          bundled: true,
                          installed: true,
                          active: (settings.ocrTier || "fast") === "fast",
                          totalBytes: 15_629_724,
                          diskBytes: 15_629_724,
                        },
                        {
                          tier: "balanced" as OcrTier,
                          title: "均衡",
                          summary: "适合中英混排和生僻字",
                          memoryHint: "约 260 MB",
                          bundled: false,
                          installed: false,
                          active: settings.ocrTier === "balanced",
                          totalBytes: 31_114_837,
                          diskBytes: 0,
                        },
                        {
                          tier: "ultra" as OcrTier,
                          title: "精细",
                          summary: "适合小字和密集文档",
                          memoryHint: "约 520 MB",
                          bundled: false,
                          installed: false,
                          active: settings.ocrTier === "ultra",
                          totalBytes: 138_662_763,
                          diskBytes: 0,
                        },
                      ]
                    ).map((item) => {
                      const isDownloading = downloadingTier === item.tier;
                      const isBusy = ocrBusyTier === item.tier;
                      const prog =
                        isDownloading && ocrDownload?.tier === item.tier ? ocrDownload : null;
                      return (
                        <div
                          key={item.tier}
                          className={`flex flex-col justify-between rounded-xl border p-3.5 transition ${
                            item.active
                              ? "border-sky-400/55 bg-sky-500/[0.12] shadow-[0_0_20px_rgba(56,189,248,0.12)]"
                              : "border-white/10 bg-white/[0.03] hover:border-white/20"
                          }`}
                        >
                          <div className="space-y-1.5">
                            <div className="flex items-center justify-between gap-1.5">
                              <span className="text-xs font-semibold text-white">{item.title}</span>
                              {item.active ? (
                                <span className="shrink-0 rounded-md bg-sky-500/25 px-1.5 py-0.5 text-[10px] font-medium text-sky-200">
                                  当前使用
                                </span>
                              ) : item.bundled ? (
                                <span className="shrink-0 rounded-md bg-white/[0.07] px-1.5 py-0.5 text-[10px] text-slate-300">
                                  内置
                                </span>
                              ) : item.installed ? (
                                <span className="shrink-0 rounded-md bg-emerald-500/18 px-1.5 py-0.5 text-[10px] text-emerald-300">
                                  已下载
                                </span>
                              ) : (
                                <span className="shrink-0 rounded-md bg-white/[0.05] px-1.5 py-0.5 text-[10px] text-slate-400">
                                  {formatMb(item.totalBytes)}
                                </span>
                              )}
                            </div>
                            <p className="text-[11px] leading-relaxed text-slate-400">{item.summary}</p>
                            <div className="text-[10px] text-slate-500">内存 {item.memoryHint}</div>
                          </div>

                          <div className="mt-3 border-t border-white/[0.06] pt-2.5">
                            {isDownloading ? (
                              <div className="space-y-1.5">
                                <div className="flex items-center justify-between text-[10px] text-sky-200">
                                  <span className="truncate">
                                    {prog?.phase === "verifying"
                                      ? "正在验证文件…"
                                      : `下载中 ${prog?.percent ?? 0}%`}
                                  </span>
                                  <button
                                    type="button"
                                    onClick={() => void handleCancelOcrDownload()}
                                    className="flex items-center gap-0.5 text-slate-400 hover:text-rose-300"
                                  >
                                    <X className="h-3 w-3" />
                                    <span>取消</span>
                                  </button>
                                </div>
                                <div className="h-1.5 w-full overflow-hidden rounded-full bg-black/40">
                                  <div
                                    className="h-full rounded-full bg-gradient-to-r from-sky-400 to-cyan-300 transition-all duration-150"
                                    style={{ width: `${Math.max(4, prog?.percent ?? 0)}%` }}
                                  />
                                </div>
                              </div>
                            ) : item.installed ? (
                              <div className="flex items-center gap-1.5">
                                <button
                                  type="button"
                                  disabled={item.active || Boolean(downloadingTier) || isBusy}
                                  onClick={() => void handleSelectOcrTier(item.tier)}
                                  className={`flex-1 rounded-lg px-2.5 py-1.5 text-[11px] font-medium transition ${
                                    item.active
                                      ? "cursor-default bg-sky-500/20 text-sky-200"
                                      : "bg-white/[0.07] text-slate-200 hover:bg-sky-500/25 hover:text-white disabled:opacity-50"
                                  }`}
                                >
                                  {isBusy ? "切换中..." : item.active ? "已启用" : "启用"}
                                </button>
                                {!item.bundled && (
                                  <button
                                    type="button"
                                    disabled={Boolean(downloadingTier) || isBusy}
                                    onClick={() => void handleDeleteOcrTier(item.tier)}
                                    title="删除模型"
                                    className="rounded-lg border border-white/10 bg-white/[0.03] p-1.5 text-slate-400 transition hover:border-rose-400/40 hover:bg-rose-500/15 hover:text-rose-300 disabled:opacity-40"
                                  >
                                    <Trash2 className="h-3.5 w-3.5" />
                                  </button>
                                )}
                              </div>
                            ) : (
                              <button
                                type="button"
                                disabled={Boolean(downloadingTier) || Boolean(ocrBusyTier)}
                                onClick={() => void handleDownloadOcrTier(item.tier)}
                                className="flex w-full items-center justify-center gap-1.5 rounded-lg border border-sky-400/35 bg-sky-500/15 px-2.5 py-1.5 text-[11px] font-medium text-sky-100 transition hover:bg-sky-500/28 disabled:opacity-40"
                              >
                                <Download className="h-3.5 w-3.5" />
                                <span>下载并启用</span>
                              </button>
                            )}
                          </div>
                        </div>
                      );
                    })}
                  </div>
                </SettingGroup>

                <SettingGroup
                  icon={ScanEye}
                  title="视觉翻译"
                  value={settings.vlmEnabled ? activeVlmPreset.name : "未开启"}
                >
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <span className="text-xs text-slate-400">
                      识别失败时，将截图发送给所选服务商翻译。
                    </span>
                    <label className="flex cursor-pointer items-center gap-2 text-xs text-slate-200">
                      <input
                        type="checkbox"
                        checked={settings.vlmEnabled}
                        onChange={(e) =>
                          onSettingsChange({ ...settings, vlmEnabled: e.target.checked })
                        }
                        className="h-4 w-4 accent-sky-400"
                      />
                      <span>识别失败时自动使用</span>
                    </label>
                  </div>
                  {settings.vlmEnabled && (
                    <div className="space-y-4 border-t border-white/10 pt-4">
                      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                        <label className="space-y-1.5 text-xs">
                          <span className="font-medium text-slate-300">视觉模型服务商</span>
                          <select
                            value={settings.vlmProviderId}
                            onChange={(e) => handleSelectVlmProvider(e.target.value)}
                            className="ys-glass-input w-full px-3 py-2 text-xs"
                          >
                            <optgroup label="国内服务">
                              {vlmCnPresets.map((p) => (
                                <option key={p.id} value={p.id}>
                                  {p.name}
                                  {p.badge ? ` (${p.badge})` : ""}
                                </option>
                              ))}
                            </optgroup>
                            <optgroup label="海外服务">
                              {vlmGlobalPresets.map((p) => (
                                <option key={p.id} value={p.id}>
                                  {p.name}
                                </option>
                              ))}
                            </optgroup>
                            <optgroup label="本地服务">
                              {vlmLocalPresets.map((p) => (
                                <option key={p.id} value={p.id}>
                                  {p.name}
                                </option>
                              ))}
                            </optgroup>
                          </select>
                        </label>
                        <label className="space-y-1.5 text-xs">
                          <span className="font-medium text-slate-300">上传图片最长边</span>
                          <select
                            value={settings.vlmMaxEdgePx}
                            onChange={(e) =>
                              onSettingsChange({
                                ...settings,
                                vlmMaxEdgePx: Number(e.target.value) || 1280,
                              })
                            }
                            className="w-full rounded-xl border border-white/10 bg-[#202123] px-3 py-2 text-xs text-slate-100 outline-none focus:border-violet-400/60"
                          >
                            <option value={1024}>1024 px（节省流量）</option>
                            <option value={1280}>1280 px（推荐平衡）</option>
                            <option value={1600}>1600 px（小字和公式）</option>
                          </select>
                        </label>
                      </div>
                      <p className="rounded-xl bg-black/25 px-3 py-2 text-[11px] text-slate-400">
                        {activeVlmPreset.hint}
                      </p>
                      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                        <label className="space-y-1.5 text-xs">
                          <span className="font-medium text-slate-300">服务地址</span>
                          <input
                            type="text"
                            value={settings.vlmBaseUrl}
                            onChange={(e) =>
                              onSettingsChange({ ...settings, vlmBaseUrl: e.target.value })
                            }
                            className="w-full rounded-xl border border-white/10 bg-[#151618] px-3 py-2 font-mono text-xs text-slate-100 outline-none focus:border-violet-400/60"
                          />
                        </label>
                        <label className="space-y-1.5 text-xs">
                          <span className="font-medium text-slate-300">模型名称</span>
                          <input
                            type="text"
                            value={settings.vlmModel}
                            onChange={(e) =>
                              onSettingsChange({ ...settings, vlmModel: e.target.value })
                            }
                            className="w-full rounded-xl border border-white/10 bg-[#151618] px-3 py-2 font-mono text-xs text-slate-100 outline-none focus:border-violet-400/60"
                          />
                        </label>
                      </div>
                      {activeVlmPreset.suggestedModels.length > 0 && (
                        <div className="flex flex-wrap items-center gap-1.5 text-[11px]">
                          <span className="text-slate-500">常用模型</span>
                          {activeVlmPreset.suggestedModels.map((m) => (
                            <button
                              key={m}
                              type="button"
                              onClick={() => onSettingsChange({ ...settings, vlmModel: m })}
                              className={`rounded-lg px-2 py-0.5 font-mono transition ${
                                settings.vlmModel === m
                                  ? "bg-violet-500/25 text-violet-200 ring-1 ring-violet-400/40"
                                  : "bg-white/[0.04] text-slate-400 hover:text-slate-200"
                              }`}
                            >
                              {m}
                            </button>
                          ))}
                        </div>
                      )}
                      <div className="space-y-1.5 text-xs">
                        <div className="flex items-center justify-between">
                          <span className="font-medium text-slate-300">API 密钥</span>
                          {settings.hasVlmApiKey && !clearVlmApiKey && (
                            <span className="flex items-center gap-2 text-[11px] text-emerald-300">
                              已加密存储
                              <button
                                type="button"
                                onClick={() => {
                                  setVlmApiKeyInput("");
                                  setClearVlmApiKey(true);
                                }}
                                className="text-rose-300 underline"
                              >
                                清除
                              </button>
                            </span>
                          )}
                        </div>
                        <input
                          type="password"
                          value={vlmApiKeyInput}
                          onChange={(e) => {
                            setVlmApiKeyInput(e.target.value);
                            setClearVlmApiKey(false);
                          }}
                          placeholder={
                            settings.hasVlmApiKey && !clearVlmApiKey
                              ? "已保存，留空不更改"
                              : "地址相同时可留空，使用翻译密钥"
                          }
                          className="w-full rounded-xl border border-white/10 bg-[#151618] px-3 py-2 font-mono text-xs text-slate-100 outline-none focus:border-violet-400/60"
                        />
                      </div>
                      <div className="flex flex-wrap items-center gap-3">
                        <button
                          type="button"
                          onClick={() => void handleTestVlm()}
                          disabled={testingVlm}
                          className="flex items-center gap-1.5 rounded-xl border border-violet-400/30 bg-violet-500/15 px-3.5 py-1.5 text-xs text-violet-200 transition hover:bg-violet-500/25 disabled:opacity-50"
                        >
                          {testingVlm ? (
                            <Loader2 className="h-3.5 w-3.5 animate-spin" />
                          ) : (
                            <Zap className="h-3.5 w-3.5" />
                          )}
                          <span>测试连接</span>
                        </button>
                        {vlmTestResult && (
                          <span className={`text-xs ${vlmTestResult.ok ? "text-emerald-300" : "text-rose-300"}`}>
                            {vlmTestResult.message}
                          </span>
                        )}
                      </div>
                    </div>
                  )}
                </SettingGroup>

                <SettingGroup
                  icon={Globe}
                  title="网络代理"
                  value={proxyEnabled ? (settings.proxyUrl.trim() ? "自定义代理" : "待配置") : "自动跟随系统"}
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-xs text-slate-400">
                      未开启时自动跟随 Windows 系统代理，开启后可手动覆盖（HTTP / SOCKS5）
                    </span>
                    <label className="flex shrink-0 cursor-pointer items-center gap-2 text-xs text-sky-200">
                      <input
                        type="checkbox"
                        checked={proxyEnabled}
                        onChange={(e) => {
                          const checked = e.target.checked;
                          setProxyEnabled(checked);
                          if (!checked) onSettingsChange({ ...settings, proxyUrl: "" });
                        }}
                        className="h-4 w-4 accent-sky-500"
                      />
                      <span>手动代理</span>
                    </label>
                  </div>
                  {proxyEnabled && (
                    <input
                      type="text"
                      value={settings.proxyUrl}
                      onChange={(e) => onSettingsChange({ ...settings, proxyUrl: e.target.value })}
                      placeholder="例如 http://127.0.0.1:7890 或 socks5://127.0.0.1:1080"
                      className="w-full rounded-xl border border-white/10 bg-[#151618] px-3 py-2 font-mono text-xs text-slate-100 outline-none focus:border-sky-400/60"
                    />
                  )}
                </SettingGroup>
              </section>
            </fieldset>
          )}

          {section === "general" && (
            <div className="space-y-5">
              <section className="prism-glass-card divide-y divide-white/10 rounded-2xl">
                <div className="flex items-center justify-between gap-3 px-5 py-4 text-xs">
                  <h2 className="flex items-center gap-3 text-[13px] font-medium text-slate-100">
                    <Palette className="h-4 w-4 text-sky-400" />
                    外观
                  </h2>
                  <div className="ys-theme flex gap-1 rounded-xl p-1" role="group" aria-label="外观">
                    {(
                      [
                        ["light", "浅色"],
                        ["dark", "深色"],
                        ["auto", "自动"],
                      ] as const
                    ).map(([mode, name]) => (
                      <button
                        type="button"
                        key={mode}
                        title={mode === "auto" ? "跟随系统" : name}
                        aria-pressed={theme === mode}
                        className="rounded-lg px-4 py-2"
                        onClick={() => {
                          chooseAppearance(mode);
                          setTheme(mode);
                        }}
                      >
                        {name}
                      </button>
                    ))}
                  </div>
                </div>

                <SettingGroup
                  icon={Keyboard}
                  title="快捷键"
                  value={
                    settings.hotkeys.screenshotCapture
                      ? "截图 · " + settings.hotkeys.screenshotCapture
                      : "未设置"
                  }
                >
                  <div className="divide-y divide-white/[0.05]">
                    {(
                      [
                        ["translateCapture", "截图翻译", "框选后直接翻译"],
                        ["repeatTranslate", "重译上次选区", "重新截取同一区域"],
                        ["clipboardTranslate", "剪贴板快速翻译", "直接翻译剪贴板中的图片或纯文本"],
                        ["clipboardHistory", "剪贴板历史", "快速选择并粘贴最近的记录"],
                        ["screenshotCapture", "截图", "框选、标注或钉图"],
                        ["nestedCapture", "多层截图", "在当前截图上继续截图，最多三层"],
                        ["gifStop", "停止录制", "仅录制 GIF 时生效"],
                        ["gifPause", "暂停 / 继续", "仅录制 GIF 时生效"],
                        ["boardTrace", "恢复画板交互", "仅画板穿透时生效"],
                        ["boardToggle", "画板", "打开或隐藏无限画布主窗口"],
                        ["colorPicker", "取色", "放大并复制屏幕颜色"],
                      ] as const
                    ).map(([field, title, desc]) => (
                      <div
                        key={field}
                        className="flex items-center justify-between gap-4 py-3 first:pt-1 last:pb-1"
                      >
                        <div>
                          <div className="text-xs font-medium text-slate-200">{title}</div>
                          <div className="text-[11px] text-slate-500">{desc}</div>
                        </div>
                        <button
                          type="button"
                          onClick={() => setRecordingField(field)}
                          onKeyDown={(e) => {
                            if (recordingField !== field) return;
                            if (e.key === "Escape") {
                              e.stopPropagation();
                              setRecordingField(null);
                              return;
                            }
                            e.preventDefault();
                            const sc = formatKeyEventToShortcut(e);
                            if (sc) {
                              if (
                                Object.entries(settings.hotkeys).some(
                                  ([k, v]) =>
                                    k !== field && v?.trim().toLowerCase() === sc.toLowerCase(),
                                )
                              ) {
                                setRecordingField(null);
                                flashStatus("此快捷键已被其他功能使用，请换一个组合键");
                                return;
                              }
                              onSettingsChange({
                                ...settings,
                                hotkeys: { ...settings.hotkeys, [field]: sc },
                              });
                              setRecordingField(null);
                            }
                          }}
                          onBlur={() => setRecordingField(null)}
                          className={`min-h-[30px] min-w-[126px] rounded-xl border px-3 py-1.5 font-mono text-xs transition ${
                            recordingField === field
                              ? "border-sky-400 bg-sky-500/20 text-sky-200"
                              : "border-white/10 bg-[#151618] text-slate-200 hover:border-white/25"
                          }`}
                        >
                          {recordingField === field
                            ? "请按下组合键..."
                            : settings.hotkeys[field]?.trim() || "未设置"}
                        </button>
                      </div>
                    ))}
                  </div>
                  <label className="mt-2 flex cursor-pointer items-center justify-between gap-3 rounded-xl border border-sky-400/20 bg-sky-500/[0.06] px-3.5 py-2.5 text-xs">
                    <div>
                      <div className="font-medium text-sky-100">热键防穿透模式（推荐开启）</div>
                      <div className="mt-0.5 text-[11px] text-slate-400">
                        避免同时触发其他软件的快捷键
                      </div>
                    </div>
                    <input
                      type="checkbox"
                      checked={settings.strictHotkeyHook}
                      onChange={(e) =>
                        onSettingsChange({ ...settings, strictHotkeyHook: e.target.checked })
                      }
                      className="h-4 w-4 shrink-0 accent-sky-500"
                    />
                  </label>
                </SettingGroup>

                <SettingGroup
                  icon={FileDown}
                  title="图片导出"
                  value={(settings.imageFormat || "png").toUpperCase()}
                >
                  <p className="text-xs text-slate-400">保留透明圆角请选择 PNG 或 WebP。</p>
                  <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                    <div className="space-y-1.5 text-xs">
                      <span className="text-slate-300">默认保存格式</span>
                      <div className="grid grid-cols-3 gap-1.5">
                        {(
                          [
                            ["png", "PNG", "保留透明"],
                            ["jpeg", "JPEG", "体积小"],
                            ["webp", "WebP", "无损压缩"],
                          ] as Array<[ExportImageFormat, string, string]>
                        ).map(([fmt, title, desc]) => (
                          <button
                            key={fmt}
                            type="button"
                            onClick={() => onSettingsChange({ ...settings, imageFormat: fmt })}
                            className={`rounded-xl border px-2.5 py-2 text-left transition ${
                              settings.imageFormat === fmt
                                ? "border-sky-400/55 bg-sky-500/15 text-sky-100"
                                : "border-white/[0.07] bg-[#151618] text-slate-400 hover:border-white/20"
                            }`}
                          >
                            <div className="font-mono text-xs font-semibold">{title}</div>
                            <div className="text-[10px] opacity-75">{desc}</div>
                          </button>
                        ))}
                      </div>
                    </div>
                    <div className="space-y-1.5 text-xs">
                      <span className="text-slate-300">高分屏导出分辨率</span>
                      <div className="grid grid-cols-2 gap-1.5">
                        {(
                          [
                            ["physical", "原始尺寸", "保留细节"],
                            ["logical", "按屏幕缩放", "文件更小"],
                          ] as Array<[ExportScaleMode, string, string]>
                        ).map(([mode, title, desc]) => (
                          <button
                            key={mode}
                            type="button"
                            onClick={() => onSettingsChange({ ...settings, exportScaleMode: mode })}
                            className={`rounded-xl border px-2.5 py-2 text-left transition ${
                              settings.exportScaleMode === mode
                                ? "border-sky-400/55 bg-sky-500/15 text-sky-100"
                                : "border-white/[0.07] bg-[#151618] text-slate-400 hover:border-white/20"
                            }`}
                          >
                            <div className="text-xs font-semibold">{title}</div>
                            <div className="text-[10px] opacity-75">{desc}</div>
                          </button>
                        ))}
                      </div>
                    </div>
                  </div>
                  {settings.imageFormat === "jpeg" && (
                    <div className="space-y-1.5 rounded-xl border border-white/[0.06] bg-black/20 px-3.5 py-2.5 text-xs">
                      <div className="flex items-center justify-between">
                        <span className="text-slate-300">JPEG 压缩质量</span>
                        <span className="font-mono font-semibold text-sky-300">
                          {settings.imageQuality}%
                        </span>
                      </div>
                      <input
                        type="range"
                        min={60}
                        max={100}
                        step={1}
                        value={settings.imageQuality}
                        onChange={(e) =>
                          onSettingsChange({ ...settings, imageQuality: Number(e.target.value) })
                        }
                        className="h-1.5 w-full accent-sky-400"
                      />
                    </div>
                  )}
                </SettingGroup>

                <SettingGroup
                  icon={Layers}
                  title="浮窗与贴图"
                  value={settings.glassTier === "L2" ? "玻璃" : settings.glassTier === "L1" ? "磨砂" : "纯色"}
                >
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div>
                      <div className="text-xs font-medium text-slate-200">界面透明效果</div>
                      <div className="text-[11px] text-slate-500">选择浮窗和工具栏的背景</div>
                    </div>
                    {glassStatus && (
                      <span className="flex items-center gap-1.5 rounded-full border border-sky-400/25 bg-sky-500/10 px-2.5 py-1 font-mono text-[11px] text-sky-300">
                        <Activity className="h-3 w-3" />
                        {glassStatus.activeTier === "L2"
                          ? "玻璃"
                          : glassStatus.activeTier === "L1"
                            ? "磨砂"
                            : "纯色"}
                      </span>
                    )}
                  </div>
                  <div className="grid grid-cols-3 gap-2.5">
                    {(
                      [
                        ["L2", "玻璃", "背景折射"],
                        ["L1", "磨砂", "轻度模糊"],
                        ["L0", "纯色", "不透明"],
                      ] as Array<[GlassTier, string, string]>
                    ).map(([tier, title, desc]) => (
                      <button
                        key={tier}
                        type="button"
                        onClick={() => onSettingsChange({ ...settings, glassTier: tier })}
                        className={`rounded-xl border p-3 text-left transition ${
                          settings.glassTier === tier
                            ? "ys-pill-btn-active"
                            : "border-white/10 bg-white/[0.03] text-slate-400 hover:border-white/20 hover:bg-white/[0.07] hover:text-slate-200"
                        }`}
                      >
                        <div className="text-xs font-semibold">{title}</div>
                        <div className="mt-0.5 text-[10px] opacity-75">{desc}</div>
                      </button>
                    ))}
                  </div>
                  <label className="flex cursor-pointer items-center justify-between rounded-xl border border-white/10 bg-white/[0.03] px-3.5 py-2.5 text-xs">
                    <span className="text-slate-300">卡顿时减弱透明效果</span>
                    <input
                      type="checkbox"
                      checked={settings.adaptiveGlass}
                      onChange={(e) =>
                        onSettingsChange({ ...settings, adaptiveGlass: e.target.checked })
                      }
                      className="h-4 w-4 accent-sky-500"
                    />
                  </label>
                  <section className="flex items-center justify-between border-t border-white/10 pt-4 text-xs">
                    <div>
                      <div className="font-medium text-slate-100">贴图外观</div>
                      <div className="mt-1 text-slate-400">应用于新钉住的截图</div>
                    </div>
                    <div className="flex rounded-xl bg-slate-950/50 p-1">
                      {[false, true].map((paper) => (
                        <button
                          key={String(paper)}
                          type="button"
                          aria-pressed={settings.paperPins === paper}
                          className="rounded-lg px-3 py-1.5 hover:bg-white/10 aria-pressed:bg-sky-500"
                          onClick={() => onSettingsChange({ ...settings, paperPins: paper })}
                        >
                          {paper ? "玻璃" : "简洁"}
                        </button>
                      ))}
                    </div>
                  </section>
                </SettingGroup>
              </section>

              <section className="prism-glass-card divide-y divide-white/10 rounded-2xl">
                <SettingGroup
                  icon={ShieldCheck}
                  title="隐私与历史记录"
                  value={settings.incognitoMode ? "无痕模式" : "本地存储"}
                >
                  <div className="flex items-center justify-between">
                    <div className="flex items-center gap-2">
                      <EyeOff className="h-4 w-4 text-amber-300" />
                      <div>
                        <div className="text-xs font-medium text-slate-200">无痕模式</div>
                        <div className="text-[11px] text-slate-500">
                          开启后不保存新的历史译文、截图缩略图与取色记录
                        </div>
                      </div>
                    </div>
                    <label className="flex cursor-pointer items-center gap-2 text-xs text-amber-200">
                      <input
                        type="checkbox"
                        checked={settings.incognitoMode}
                        onChange={(e) =>
                          onSettingsChange({ ...settings, incognitoMode: e.target.checked })
                        }
                        className="h-4 w-4 accent-amber-500"
                      />
                      <span>无痕模式</span>
                    </label>
                  </div>
                  <div className="flex flex-wrap gap-4 text-xs">
                    <label>
                      <input
                        type="checkbox"
                        checked={settings.clipboardHistoryEnabled}
                        onChange={(e) =>
                          onSettingsChange({
                            ...settings,
                            clipboardHistoryEnabled: e.target.checked,
                          })
                        }
                      />{" "}
                      在本机保存剪贴板历史（含文本和图片）
                    </label>
                    {(["clipboardLimit", "clipboardMb"] as const).map((k) => (
                      <label key={k}>
                        {k === "clipboardLimit" ? "保留条数" : "空间上限 MB"}{" "}
                        <input
                          className="w-20 rounded bg-black/30 p-1"
                          type="number"
                          min={1}
                          max={k === "clipboardLimit" ? 5000 : 4096}
                          value={settings[k]}
                          onChange={(e) =>
                            onSettingsChange({ ...settings, [k]: +e.target.value })
                          }
                        />
                      </label>
                    ))}
                  </div>
                  {!settings.incognitoMode && (
                    <div className="grid grid-cols-1 gap-4 border-t border-white/[0.06] pt-4 sm:grid-cols-2">
                      <label className="space-y-1.5 text-xs">
                        <span className="text-slate-300">历史记录空间上限（MB）</span>
                        <input
                          type="number"
                          min={20}
                          max={2048}
                          value={settings.historyMaxMb}
                          onChange={(e) =>
                            onSettingsChange({
                              ...settings,
                              historyMaxMb: Number(e.target.value) || 200,
                            })
                          }
                          className="w-full rounded-xl border border-white/10 bg-[#151618] px-3 py-2 font-mono text-xs text-slate-100 outline-none focus:border-sky-400/60"
                        />
                      </label>
                      <label className="space-y-1.5 text-xs">
                        <span className="flex items-center gap-1 text-slate-300">
                          <Clock className="h-3.5 w-3.5 text-slate-400" />
                          自动清理过期天数（0 = 永不过期）
                        </span>
                        <input
                          type="number"
                          min={0}
                          max={365}
                          value={settings.historyRetentionDays}
                          onChange={(e) =>
                            onSettingsChange({
                              ...settings,
                              historyRetentionDays: Number(e.target.value) || 0,
                            })
                          }
                          className="w-full rounded-xl border border-white/10 bg-[#151618] px-3 py-2 font-mono text-xs text-slate-100 outline-none focus:border-sky-400/60"
                        />
                      </label>
                    </div>
                  )}
                </SettingGroup>

                <SettingGroup
                  icon={FolderOpen}
                  title="存储与系统"
                  value={settings.autostart ? "开机启动" : "手动启动"}
                >
                  <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                    <label className="space-y-1.5 text-xs">
                      <span className="text-slate-300">默认色值格式</span>
                      <select
                        value={settings.colorFormat}
                        onChange={(e) =>
                          onSettingsChange({
                            ...settings,
                            colorFormat: e.target.value as ColorFormat,
                          })
                        }
                        className="w-full rounded-xl border border-white/10 bg-[#202123] px-3 py-2 text-xs text-slate-100 outline-none"
                      >
                        <option value="HEX">HEX (#RRGGBB)</option>
                        <option value="RGB">RGB (r, g, b)</option>
                        <option value="HSL">HSL (h, s%, l%)</option>
                        <option value="OKLCH">OKLCH (l c h)</option>
                      </select>
                    </label>
                    <label className="space-y-1.5 text-xs">
                      <span className="text-slate-300">识别闲置释放内存（秒，0 为不释放）</span>
                      <input
                        type="number"
                        min={0}
                        max={3600}
                        value={settings.ocrIdleUnloadSecs}
                        onChange={(e) =>
                          onSettingsChange({
                            ...settings,
                            ocrIdleUnloadSecs: Math.max(
                              0,
                              Math.min(3600, Math.trunc(Number(e.target.value))),
                            ),
                          })
                        }
                        className="w-full rounded-xl border border-white/10 bg-[#151618] px-3 py-2 font-mono text-xs text-slate-100 outline-none"
                      />
                    </label>
                  </div>
                  <div className="space-y-1.5 text-xs">
                    <span className="text-slate-300">默认截图保存目录</span>
                    <div className="flex gap-2">
                      <input
                        type="text"
                        value={settings.screenshotDir}
                        onChange={(e) =>
                          onSettingsChange({ ...settings, screenshotDir: e.target.value })
                        }
                        className="flex-1 rounded-xl border border-white/10 bg-[#151618] px-3 py-2 font-mono text-xs text-slate-100 outline-none"
                      />
                      <button
                        type="button"
                        onClick={() => void pickScreenshotDir()}
                        className="flex items-center gap-1.5 rounded-xl border border-white/10 bg-white/[0.05] px-3 py-2 text-xs text-slate-200 hover:bg-white/[0.1]"
                      >
                        <FolderOpen className="h-3.5 w-3.5" />
                        <span>浏览</span>
                      </button>
                    </div>
                  </div>
                  <label className="flex cursor-pointer items-center justify-between rounded-xl border border-white/[0.06] bg-black/20 px-3.5 py-2.5 text-xs">
                    <span className="text-slate-300">开机启动</span>
                    <input
                      type="checkbox"
                      checked={settings.autostart}
                      onChange={(e) =>
                        onSettingsChange({ ...settings, autostart: e.target.checked })
                      }
                      className="h-4 w-4 accent-sky-500"
                    />
                  </label>
                </SettingGroup>

                <SettingGroup
                  icon={Activity}
                  title="关于与反馈"
                  value={settings.appVersion ? "v" + settings.appVersion : "YeahShot"}
                >
                  <div className="grid gap-2">
                    {feedbackContacts.map(({ label, text, icon: Icon }) => (
                      <button
                        key={label}
                        type="button"
                        title={`复制${label}`}
                        aria-label={`复制${label} ${text}`}
                        onClick={() => void invoke("copy_text", { text }).then(
                          () => flashStatus(`${label}已复制`),
                          () => flashStatus("复制失败，请重试"),
                        )}
                        className="flex flex-wrap items-center gap-2 rounded-xl border border-white/10 bg-white/[0.04] px-3 py-2 text-xs text-slate-100 hover:bg-white/[0.09] focus-visible:outline-sky-400"
                      >
                        <Icon className="h-4 w-4" />
                        <span>{label}</span>
                        <span className="ml-auto break-all">{text}</span>
                        <Copy className="h-3.5 w-3.5 text-slate-400" />
                      </button>
                    ))}
                  </div>
                  <div className="flex flex-wrap items-center justify-between gap-2 border-t border-white/[0.06] pt-3">
                    <div className="text-[11px] text-slate-400">
                      YeahShot ·{" "}
                      {settings.isPortable ? "便携版" : "安装版"}
                    </div>
                    <div className="flex items-center gap-2">
                      <button
                        type="button"
                        onClick={() => void handleOpenLogs()}
                        className="flex items-center gap-1.5 rounded-xl border border-white/10 bg-white/[0.04] px-3 py-1.5 text-xs text-slate-300 hover:bg-white/[0.09]"
                      >
                        <FolderOpen className="h-3.5 w-3.5" />
                        <span>日志目录</span>
                      </button>
                      <button
                        type="button"
                        onClick={() => void handleExportDiagnostics()}
                        className="flex items-center gap-1.5 rounded-xl border border-sky-400/30 bg-sky-500/15 px-3 py-1.5 text-xs text-sky-200 hover:bg-sky-500/25"
                      >
                        <FileDown className="h-3.5 w-3.5" />
                        <span>导出脱敏诊断报告</span>
                      </button>
                    </div>
                  </div>
                </SettingGroup>
              </section>
            </div>
          )}
        </main>
      </div>
    </div>
  );
};

export default SettingsModal;
