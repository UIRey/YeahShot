import {appearance,chooseAppearance} from "@/lib/appearance"
import {ClipboardList} from "lucide-react";
import {ClipboardPanel, type ClipboardFilters} from "@/components/clipboard/ClipboardPanel";
import { formatKeyEventToShortcut } from "@/lib/shortcut";
import { useCaptureHotkeys } from "@/lib/useCaptureHotkeys";
import React, { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import {
  Activity,
  AlertTriangle,
  Bookmark,
  Camera,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Clock,
  Cpu,
  Download,
  EyeOff,
  FileDown,
  FolderOpen,
  History,
  Keyboard,
  Languages,
  LayoutGrid,
  Loader2,
  Monitor,
  Pipette,
  Plus,
  RefreshCw,
  Repeat,
  Save,
  ScanEye,
  ShieldCheck,

  Trash2,
  X,
  Zap,
} from "lucide-react";
import {
  findProviderPreset,
  findVlmPreset,
  MODEL_PROVIDER_PRESETS,
  PROMPT_TEMPLATES,
  VLM_PROVIDER_PRESETS,
} from "@/lib/providers";
import { WorkbenchPanel, type WorkbenchDraft } from "@/components/workbench/WorkbenchPanel";
import { HistoryPanel, type HistoryFilters } from "@/components/history/HistoryPanel";
import type {
  ApiTestResult,
  ColorFormat,
  ExportImageFormat,
  ExportScaleMode,
  GlassTier,
  MonitorInfo,
  OcrModelDownloadProgress,
  OcrModelsStatusDto,
  OcrTier,
  RuntimeGlassStatus,
  SettingsDto,
  UpdateSettingsPayload,
} from "@/lib/types";

type IdleDraft = {
  workbench: WorkbenchDraft | null;
  history: HistoryFilters | null;
  clipboard: ClipboardFilters | null;
};

type SettingsTab = "home" | "clipboard" | "history" | "model" | "general";

export const SettingsApp: React.FC = () => {
  const [historyVersion, refreshHistory] = useState(0);
  const [activeTab, setActiveTab] = useState<SettingsTab>("home");
  const [settings, setSettings] = useState<SettingsDto | null>(null);
  const [monitors, setMonitors] = useState<MonitorInfo[]>([]);
  const [warnings, setWarnings] = useState<string[]>([]);
  const [theme,setTheme]=useState(appearance)
  const [glassStatus, setGlassStatus] = useState<RuntimeGlassStatus | null>(null);

  const [apiKeyInput, setApiKeyInput] = useState("");
  const [clearApiKey, setClearApiKey] = useState(false);
  const [vlmApiKeyInput, setVlmApiKeyInput] = useState("");
  const [clearVlmApiKey, setClearVlmApiKey] = useState(false);

  const [newProfileName, setNewProfileName] = useState("");
  const [profilesExpanded, setProfilesExpanded] = useState(false);
  const [llmDetailsExpanded, setLlmDetailsExpanded] = useState(true);
  const [proxyEnabled, setProxyEnabled] = useState(false);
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
  const handledClipboardSeq = useRef(0);
  const [clipboardTriggerSeq, setClipboardTriggerSeq] = useState(0);
  const [recordingField, setRecordingField] = useState<
    | "translateCapture"
    | "screenshotCapture"
    | "nestedCapture"
    | "colorPicker"
    | "repeatTranslate"
    | "clipboardTranslate" | "clipboardHistory"
    | null
  >(null);

  const activeTabRef = useRef(activeTab);
  React.useLayoutEffect(() => { activeTabRef.current = activeTab; }, [activeTab]);
  const persisted = useRef<SettingsDto | null>(null);
  const draft = useRef<WorkbenchDraft | null>(null);
  const historyFilters = useRef<HistoryFilters | null>(null);
  const clipboardFilters = useRef<ClipboardFilters | null>(null);
  const pickingDirectory = useRef(false);
  const restore = useRef<Promise<IdleDraft | null> | null>(null);
  const workbenchIdle = useRef(false);
  const cleanTab = useRef<SettingsTab|null>(null);
  const panelIdle = useRef(false);
  React.useLayoutEffect(() => {
    cleanTab.current =
      !!settings && settings === persisted.current &&
      !apiKeyInput && !clearApiKey && !vlmApiKeyInput && !clearVlmApiKey &&
      !newProfileName && !saving && !testingApi && !testingVlm && !downloadingTier && !ocrBusyTier &&
      !recordingField ? activeTab : null;
    return () => { cleanTab.current = null; };
  });

  useEffect(() => {
    let active = true;
    const check = listen<number>("settings-idle-check", ({ payload }) => {
      const tab=cleanTab.current;
      if (!active || !tab || pickingDirectory.current) return;
      if (!workbenchIdle.current || ((tab === "history" || tab === "clipboard") && !panelIdle.current)) return;
      const snapshot: IdleDraft = {
        workbench: draft.current,
        history: tab === "history" ? historyFilters.current : null,
        clipboard: tab === "clipboard" ? clipboardFilters.current : null,
      };
      void invoke("release_clean_settings", { ticket: payload, tab, draft: snapshot });
    });
    const hidden = listen("settings-hidden", () => {
      if (active) setRecordingField(null);
    });
    const ocrProg = listen<OcrModelDownloadProgress>("ocr-model-download-progress", ({ payload }) => {
      if (!active) return;
      if (payload.phase === "done" || payload.phase === "cancelled") {
        setOcrDownload(null);
      } else {
        setOcrDownload(payload);
      }
    });
    return () => {
      active = false;
      void check.then((off) => off());
      void hidden.then((off) => off());
      void ocrProg.then((off) => off());
    };
  }, []);

  const flashStatus = useCallback((msg: string, ms = 3000) => {
    setStatusMsg(msg);
    window.setTimeout(() => setStatusMsg((prev) => (prev === msg ? null : prev)), ms);
  }, []);

  const [loadFailed, setLoadFailed] = useState(false);
  const loadGeneration = useRef(0);
  const loadAll = useCallback(async () => {
    const id = ++loadGeneration.current;
    const current = () => id === loadGeneration.current;
    setLoadFailed(false);
    // Ancillary queries must not hold up the workbench or overwrite a newer refresh.
    void invoke<MonitorInfo[]>("get_monitors_info").then(m => { if (current()) setMonitors(m) }).catch(() => {});
    void invoke<string[]>("get_hotkey_warnings").then(w => { if (current()) setWarnings(w) }).catch(() => {});
    void invoke<RuntimeGlassStatus>("get_runtime_glass_status").then(g => { if (current()) setGlassStatus(g) }).catch(() => {});
    void invoke<OcrModelsStatusDto | null>("get_ocr_models_status").then(m => { if (current() && m && Array.isArray(m.tiers)) setOcrModels(m) }).catch(() => {});
    let timeout = 0;
    try {
      // Reuse the same read across StrictMode effects. Never persist workbench content to disk.
      restore.current ??= invoke<IdleDraft | null>("take_idle_draft").catch(() => null);
      const [s, saved] = await Promise.race([
        Promise.all([invoke<SettingsDto>("get_settings"), restore.current]),
        new Promise<never>((_, reject) => { timeout = window.setTimeout(() => reject(new Error("timeout")), 5000); })
      ]);
      if (!current()) return;
      if (!persisted.current && saved) {
        draft.current = saved.workbench;
        historyFilters.current = saved.history;
        clipboardFilters.current = saved.clipboard;
      }
      restore.current = Promise.resolve(null);
      setProxyEnabled(Boolean(s.proxyUrl?.trim()));
      setProfilesExpanded(Boolean(s.modelProfiles?.length));
      setLlmDetailsExpanded(s.providerId !== "builtin_free" && !s.hasApiKey);
      persisted.current = s;
      setSettings(s);
    } catch {
      if (current()) setLoadFailed(true);
    } finally {
      window.clearTimeout(timeout);
    }
  }, []);

  useEffect(() => {
    void loadAll();
    return () => { loadGeneration.current++; };
  }, [loadAll]);

  const ready = !!settings || loadFailed;
  useEffect(() => {
    if (!ready) return;
    // Hidden WebViews may suspend requestAnimationFrame. The native window also
    // has a dark backing color and a bounded fallback if this bridge fails.
    void invoke("settings_ready").catch(() => {});
  }, [ready]);

  // Always exit hotkey recording if user switches tabs so strict hook can never stay paused
  useEffect(() => {
    setRecordingField(null);
  }, [activeTab]);

  // Refresh adaptive glass status when viewing General tab
  useEffect(() => {
    if (activeTab !== "general") return;
    void invoke<RuntimeGlassStatus>("get_runtime_glass_status")
      .then(setGlassStatus)
      .catch(() => {});
  }, [activeTab]);

  // Pause Win32 low-level hotkey hook while recording a new shortcut so F1/Alt+F1 can be captured cleanly
  useCaptureHotkeys(recordingField !== null);
  useEffect(() => {
    void invoke("set_hotkey_recording", { paused: recordingField !== null }).catch(() => {});
    return () => {
      if (recordingField !== null) {
        void invoke("set_hotkey_recording", { paused: false }).catch(() => {});
      }
    };
  }, [recordingField]);


  useEffect(()=>{
    const go = () => invoke<SettingsTab | null>("take_tab").then(tab => {
      if (tab === "history") {
        if (activeTabRef.current === "history") historyFilters.current = null;
        refreshHistory(v => v + 1);
      }
      if (tab) setActiveTab(tab);
    });
    const nav=listen("navigate-tab",go);
    void nav.then(go).catch(()=>{});
    const update=listen("settings-updated",async()=>{
      const next=await invoke<SettingsDto>("get_settings");
      setSettings(s=>{
        if(!s||s.incognitoMode===next.incognitoMode)return s;
        if(s===persisted.current){persisted.current=next;return next}
        return {...s,incognitoMode:next.incognitoMode}
      })
    });
    return ()=>{void nav.then(f=>f());void update.then(f=>f())}
  },[]);

  useEffect(() => {
    let active = true;
    const consume = async () => {
      if (!active || !(await invoke<boolean>("take_workbench_trigger")) || !active) return;
      setActiveTab("home");
      setClipboardTriggerSeq((n) => n + 1);
    };
    const unlistenPromise = listen("workbench-clipboard-translate", () => void consume());
    void unlistenPromise.then(consume);
    return () => {
      active = false;
      void unlistenPromise.then((fn) => fn());
    };
  }, []);

  const handleSave = async () => {
    if (!settings) return;
    setSaving(true);
    setStatusMsg(null);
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
        incognitoMode: settings.incognitoMode, paperPins:settings.paperPins, clipboardHistoryEnabled:settings.clipboardHistoryEnabled,clipboardLimit:settings.clipboardLimit,clipboardMb:settings.clipboardMb,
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
      persisted.current = updated;
      setSettings(updated);
      setWarnings(newWarnings);
      setApiKeyInput("");
      setClearApiKey(false);
      setVlmApiKeyInput("");
      setClearVlmApiKey(false);
      const gs = await invoke<RuntimeGlassStatus>("get_runtime_glass_status");
      setGlassStatus(gs);
      flashStatus(newWarnings.length === 0 ? "已保存" : "已保存（存在热键冲突）");
    } catch (err) {
      flashStatus(`保存失败：${String(err)}`, 4500);
    } finally {
      setSaving(false);
    }
  };

  const handleTestApi = async () => {
    if (!settings) return;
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

  const formatMb = (bytes: number) => `${(bytes / (1024 * 1024)).toFixed(bytes >= 100 * 1024 * 1024 ? 0 : 1)} MB`;

  const syncOcrStatus = useCallback((status: OcrModelsStatusDto) => {
    setOcrModels(status);
    setSettings((prev) => {
      if (!prev) return prev;
      const next = { ...prev, ocrTier: status.activeTier };
      if (prev === persisted.current) persisted.current = next;
      return next;
    });
  }, []);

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
      if (!msg.includes("已取消")) {
        flashStatus(`下载失败：${msg}`, 5000);
      } else {
        flashStatus("已取消模型下载");
      }
      setOcrDownload(null);
      void invoke<OcrModelsStatusDto | null>("get_ocr_models_status")
        .then((m) => { if (m && Array.isArray(m.tiers)) setOcrModels(m); })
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
    if (!settings) return;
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
    if (!settings || !newProfileName.trim()) return;
    try {
      // Save current fields first so profile snapshots latest URL/model
      await handleSave();
      const updated = await invoke<SettingsDto>("save_model_profile", {
        name: newProfileName.trim(),
        apiKeyPlain: apiKeyInput.trim() ? apiKeyInput.trim() : null,
      });
      persisted.current = updated;
      setSettings(updated);
      setNewProfileName("");
      flashStatus("已保存预设");
    } catch (err) {
      flashStatus(`保存预设失败：${String(err)}`);
    }
  };

  const handleActivateProfile = async (profileId: string) => {
    try {
      const updated = await invoke<SettingsDto>("activate_model_profile", { profileId });
      persisted.current = updated;
      setSettings(updated);
      setApiTestResult(null);
      flashStatus("已切换预设");
    } catch (err) {
      flashStatus(`切换失败：${String(err)}`);
    }
  };

  const handleDeleteProfile = async (profileId: string) => {
    try {
      const updated = await invoke<SettingsDto>("delete_model_profile", { profileId });
      persisted.current = updated;
      setSettings(updated);
      flashStatus("已删除预设");
    } catch (err) {
      flashStatus(`删除失败：${String(err)}`);
    }
  };

  const handleSelectProvider = (providerId: string) => {
    if (!settings) return;
    const preset = findProviderPreset(providerId);
    setApiTestResult(null);
    setSettings({
      ...settings,
      providerId: preset.id,
      apiBaseUrl: preset.id === "custom" ? settings.apiBaseUrl : preset.baseUrl,
      apiModel: preset.id === "custom" ? settings.apiModel : preset.defaultModel,
    });
  };

  const handleSelectVlmProvider = (providerId: string) => {
    if (!settings) return;
    const preset = findVlmPreset(providerId);
    setVlmTestResult(null);
    setSettings({
      ...settings,
      vlmProviderId: preset.id,
      vlmBaseUrl: preset.id === "custom_v" ? settings.vlmBaseUrl : preset.baseUrl,
      vlmModel: preset.id === "custom_v" ? settings.vlmModel : preset.defaultModel,
    });
  };

  const pickScreenshotDir = async () => {
    pickingDirectory.current = true;
    const selected = await openDialog({ directory: true, multiple: false })
      .finally(() => { pickingDirectory.current = false; });
    if (typeof selected === "string" && settings) {
      setSettings({ ...settings, screenshotDir: selected });
    }
  };

  const handleExportDiagnostics = async () => {
    try {
      const path = await invoke<string>("export_diagnostics");
      flashStatus(`诊断报告已导出：${path}`, 5000);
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

  const triggerMode = async (
    mode: "screenshot" | "translate" | "color_picker" | "repeat_translate"
  ) => {
    try {
      await invoke("start_capture", { mode });
    } catch (err) {
      flashStatus("截图失败：" + String(err), 4000);
    }
  };

  if (!settings) {
    return (
      <div className="prism-shell-bg flex h-screen items-center justify-center text-xs text-slate-400">
        {loadFailed ? <div role="alert" className="space-y-3 text-center">
          <p>暂时无法读取设置</p>
          <button className="glass-btn-sky rounded-xl px-4 py-2" onClick={() => void loadAll()}>重试</button>
        </div> : "正在打开 YeahShot…"}
      </div>
    );
  }

  const activePreset = findProviderPreset(settings.providerId);
  const activeVlmPreset = findVlmPreset(settings.vlmProviderId);
  const cnPresets = MODEL_PROVIDER_PRESETS.filter((p) => p.region === "cn");
  const localPresets = MODEL_PROVIDER_PRESETS.filter((p) => p.region === "local");
  const globalPresets = MODEL_PROVIDER_PRESETS.filter((p) => p.region === "global");

  const vlmCnPresets = VLM_PROVIDER_PRESETS.filter((p) => p.region === "cn");
  const vlmGlobalPresets = VLM_PROVIDER_PRESETS.filter((p) => p.region === "global");
  const vlmLocalPresets = VLM_PROVIDER_PRESETS.filter((p) => p.region === "local");

  const navItems: Array<{ id: SettingsTab; label: string; icon: React.FC<{ className?: string }> }> =
    [
      { id: "home", label: "工作台", icon: LayoutGrid },
      { id: "history", label: "历史记录", icon: History },
      {id:"clipboard",label:"剪贴板",icon:ClipboardList},
      { id: "model", label: "翻译与视觉", icon: Cpu },
      { id: "general", label: "通用设置", icon: Keyboard },
    ];

  return (
    <div className="ys-settings prism-shell-bg flex h-screen select-none overflow-hidden text-slate-100">
      {/* Unified Liquid Glass Sidebar Navigation */}
      <aside className="flex w-54 shrink-0 flex-col justify-between border-r border-white/12 bg-[#1e1f21]/82 px-3.5 py-5 backdrop-blur-xl">
        <div className="space-y-6">
          {/* Brand Identity */}
          <div className="flex items-center gap-3 px-1.5">
<img src={new URL("../../../src-tauri/icons/128x128.png",import.meta.url).href} alt="" className="size-9 shrink-0" />
            <div>
              <div className="flex items-center gap-1.5">
                <span className="text-sm font-semibold tracking-tight text-white">YeahShot</span>
                <span className="rounded-md border border-sky-400/25 bg-sky-500/15 px-1.5 py-0.5 font-mono text-[9px] font-semibold text-sky-300">
                  V{settings.appVersion || "2.11.8"}
                </span>
              </div>
              <p className="text-[11px] text-slate-400">截图 · 标注 · 文字与翻译</p>
            </div>
          </div>

          {/* Navigation Items */}
          <nav className="space-y-1">
            {navItems.map((item) => {
              const Icon = item.icon;
              const active = activeTab === item.id;
              return (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => setActiveTab(item.id)}
                  className={`flex w-full items-center gap-2.5 rounded-xl px-3 py-2.5 text-left text-[13px] font-medium transition ${
                    active
                      ? "bg-sky-500/18 text-sky-200 ring-1 ring-sky-400/40 shadow-[inset_0_1px_0_rgba(255,255,255,0.18)]"
                      : "text-slate-400 hover:bg-white/[0.06] hover:text-slate-100"
                  }`}
                >
                  <Icon className={`h-4 w-4 ${active ? "text-sky-300" : "text-slate-500"}`} />
                  <span>{item.label}</span>
                </button>
              );
            })}
          </nav>
        </div>

        {/* Bottom Status Glass Card */}
        <div className="prism-glass-card space-y-2 rounded-2xl p-3 text-[11px]">
          <div className="flex items-center justify-between text-slate-400">
            <span>默认翻译</span>
            <span className="font-medium text-sky-300">内置翻译</span>
          </div>
          <div className="flex items-center justify-between text-slate-400">
            <span>AI 精翻</span>
            <span className="max-w-[100px] truncate font-medium text-slate-200">
              {settings.providerId === "builtin_free" ||
              (!settings.hasApiKey && settings.providerId !== "ollama")
                ? "未配置"
                : activePreset.name}
            </span>
          </div>
          <div className="flex items-center justify-between text-slate-400">
            <span>视觉翻译</span>
            <span className={settings.vlmEnabled ? "font-medium text-sky-300" : "text-slate-500"}>
              {settings.vlmEnabled ? "已启用" : "未开启"}
            </span>
          </div>
          <div className="flex items-center justify-between text-slate-400">
            <span>文字识别</span>
            <span className="text-slate-200">本地</span>
          </div>
          <div className="flex items-center justify-between text-slate-400">
            <span>运行模式</span>
            <span className="text-slate-300">
              {settings.incognitoMode
                ? "无痕模式"
                : settings.isPortable
                  ? "便携版"
                  : "安装版"}
            </span>
          </div>
        </div>
      </aside>

      {/* Main Content Area */}
      <div className="flex min-w-0 flex-1 flex-col">
        {/* Unified Liquid Glass Top Header */}
        <header className="ys-hud-bar flex shrink-0 items-center justify-between border-b px-7 py-4 backdrop-blur-xl">
          <div>
            <h1 className="text-base font-semibold tracking-tight text-white">
              {activeTab === "home" && "工作台"}
              {activeTab === "history" && "历史记录"}{activeTab==="clipboard"&&"剪贴板"}
              {activeTab === "model" && "翻译与视觉"}
              {activeTab === "general" && "通用设置"}
            </h1>

          </div>

          <div className="flex items-center gap-3">
            {statusMsg && (
              <span className="max-w-[260px] truncate rounded-xl bg-emerald-500/15 px-3 py-1.5 text-xs text-emerald-300 ring-1 ring-emerald-400/30">
                {statusMsg}
              </span>
            )}
            {(activeTab === "model" || activeTab === "general") && (
              <button
                type="button"
                onClick={() => void handleSave()}
                disabled={saving}
                className="glass-btn-sky flex items-center gap-1.5 rounded-xl px-4 py-2 text-xs font-medium disabled:opacity-50"
              >
                {saving ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <Save className="h-3.5 w-3.5" />
                )}
                <span>保存更改</span>
              </button>
            )}
          </div>
        </header>

        {/* Scrollable Body */}
        <main className="flex-1 overflow-y-auto px-7 py-5">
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

          {/* TAB 1: WORKBENCH & QUICK LAUNCH */}
          <div hidden={activeTab !== "home"} className="space-y-5">
              <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
                <button
                  type="button"
                  onClick={() => void triggerMode("translate")}
                  className="prism-glass-card group rounded-2xl p-3.5 text-left transition hover:border-sky-400/45 hover:bg-sky-500/[0.08]"
                >
                  <div className="mb-2 flex items-center justify-between">
                    <div className="flex h-8 w-8 items-center justify-center rounded-xl border border-sky-400/30 bg-sky-500/18 text-sky-300">
                      <Languages className="h-4 w-4" />
                    </div>
                    <kbd className="rounded-md border border-white/10 bg-black/30 px-1.5 py-0.5 font-mono text-[10px] text-slate-300">
                      {settings.hotkeys.translateCapture}
                    </kbd>
                  </div>
                  <div className="text-[13px] font-semibold text-white">截图翻译</div>
                  <p className="mt-0.5 text-[11px] text-slate-400">独立结果窗 · 对照与分词</p>
                </button>

                <button
                  type="button"
                  onClick={() => void triggerMode("repeat_translate")}
                  className="prism-glass-card group rounded-2xl p-3.5 text-left transition hover:border-sky-400/45 hover:bg-sky-500/[0.08]"
                >
                  <div className="mb-2 flex items-center justify-between">
                    <div className="flex h-8 w-8 items-center justify-center rounded-xl border border-white/12 bg-white/[0.07] text-slate-200 transition group-hover:border-sky-400/30 group-hover:bg-sky-500/18 group-hover:text-sky-300">
                      <Repeat className="h-4 w-4" />
                    </div>
                    <kbd className="rounded-md border border-white/10 bg-black/30 px-1.5 py-0.5 font-mono text-[10px] text-slate-300">
                      {settings.hotkeys.repeatTranslate?.trim() || "未设置"}
                    </kbd>
                  </div>
                  <div className="text-[13px] font-semibold text-white">重译上次选区</div>
                  <p className="mt-0.5 text-[11px] text-slate-400">重截原位置</p>
                </button>

                <button
                  type="button"
                  onClick={() => void triggerMode("screenshot")}
                  className="prism-glass-card group rounded-2xl p-3.5 text-left transition hover:border-sky-400/45 hover:bg-sky-500/[0.08]"
                >
                  <div className="mb-2 flex items-center justify-between">
                    <div className="flex h-8 w-8 items-center justify-center rounded-xl border border-white/12 bg-white/[0.07] text-slate-200 transition group-hover:border-sky-400/30 group-hover:bg-sky-500/18 group-hover:text-sky-300">
                      <Camera className="h-4 w-4" />
                    </div>
                    <kbd className="rounded-md border border-white/10 bg-black/30 px-1.5 py-0.5 font-mono text-[10px] text-slate-300">
                      {settings.hotkeys.screenshotCapture}
                    </kbd>
                  </div>
                  <div className="text-[13px] font-semibold text-white">截图</div>
                  <p className="mt-0.5 text-[11px] text-slate-400">标注 · 长截图 · GIF</p>
                </button>

                <button
                  type="button"
                  onClick={() => void triggerMode("color_picker")}
                  className="prism-glass-card group rounded-2xl p-3.5 text-left transition hover:border-sky-400/45 hover:bg-sky-500/[0.08]"
                >
                  <div className="mb-2 flex items-center justify-between">
                    <div className="flex h-8 w-8 items-center justify-center rounded-xl border border-white/12 bg-white/[0.07] text-slate-200 transition group-hover:border-sky-400/30 group-hover:bg-sky-500/18 group-hover:text-sky-300">
                      <Pipette className="h-4 w-4" />
                    </div>
                    <kbd className="rounded-md border border-white/10 bg-black/30 px-1.5 py-0.5 font-mono text-[10px] text-slate-300">
                      {settings.hotkeys.colorPicker}
                    </kbd>
                  </div>
                  <div className="text-[13px] font-semibold text-white">屏幕取色</div>
                  <p className="mt-0.5 text-[11px] text-slate-400">复制颜色或钉住色卡</p>
                </button>
              </div>

              {/* V2.0 Multi-Entry Translation Workbench */}
              <WorkbenchPanel
                defaultTargetLang={settings.targetLang}
                defaultPromptTemplateId={settings.promptTemplateId}
                vlmEnabled={settings.vlmEnabled}
                clipboardTriggerSeq={clipboardTriggerSeq}
                handledClipboardSeq={handledClipboardSeq}
                draft={draft}
                canRelease={workbenchIdle}
              />

              {/* Compact Monitor Topology */}
              <section className="rounded-2xl border border-white/[0.07] bg-white/[0.02] p-4">
                <div className="mb-2.5 flex items-center justify-between">
                  <div className="flex items-center gap-2 text-xs font-medium text-slate-300">
                    <Monitor className="h-3.5 w-3.5 text-sky-400" />
                    <span>显示器 · {monitors.length} 台</span>
                  </div>
                  <button
                    type="button"
                    onClick={() => void loadAll()}
                    className="flex items-center gap-1 rounded-lg px-2 py-1 text-[11px] text-slate-400 hover:bg-white/[0.06] hover:text-slate-200"
                  >
                    <RefreshCw className="h-3 w-3" />
                    <span>刷新</span>
                  </button>
                </div>
                <div className="flex flex-wrap gap-2">
                  {monitors.map((m) => (
                    <div
                      key={m.id}
                      className="flex items-center gap-2 rounded-xl border border-white/[0.06] bg-black/25 px-3 py-1.5 text-[11px]"
                    >
                      <span className="font-medium text-slate-200">
                        {m.name} {m.isPrimary && <span className="text-sky-400">· 主屏</span>}
                      </span>
                      <span className="font-mono text-slate-400">
                        {m.width}×{m.height} · {Math.round(m.scaleFactor * 100)}%
                      </span>
                    </div>
                  ))}
                </div>
              </section>
          </div>

          {/* TAB 2: UNIFIED HISTORY LIBRARY */}
          {activeTab === "history" && <HistoryPanel filters={historyFilters} key={historyVersion} canRelease={panelIdle} incognitoMode={settings.incognitoMode} />}
          {activeTab==="clipboard"&&<ClipboardPanel savedFilters={clipboardFilters} canRelease={panelIdle}/>}

          {/* TAB 3: TRANSLATION ENGINE, PROFILES, PROMPTS & VLM */}
          {activeTab === "model" && (
            <div className="max-w-3xl space-y-5">
              {/* Local Offline OCR Engine & 3-Tier Model Switcher */}
              <section className="space-y-3.5 rounded-2xl prism-glass-card p-5">
                <div className="flex flex-wrap items-start justify-between gap-2">
                  <div className="flex items-start gap-2.5">
                    <div className="mt-0.5 flex h-8 w-8 shrink-0 items-center justify-center rounded-xl border border-sky-400/30 bg-sky-500/15 text-sky-300">
                      <Cpu className="h-4 w-4" />
                    </div>
                    <div>
                      <div className="text-xs font-semibold text-slate-100">
                        文字识别
                      </div>
                      <p className="mt-0.5 text-[11px] text-slate-400">
                        在本机识别文字，无需联网。
                      </p>
                    </div>
                  </div>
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
                  {(ocrModels?.tiers ?? [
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
                  ]).map((item) => {
                    const isDownloading = downloadingTier === item.tier;
                    const isBusy = ocrBusyTier === item.tier;
                    const prog = isDownloading && ocrDownload?.tier === item.tier ? ocrDownload : null;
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
                          <div className="text-[10px] text-slate-500">
                            内存 {item.memoryHint}
                          </div>
                        </div>

                        <div className="mt-3 pt-2.5 border-t border-white/[0.06]">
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
                              {prog && prog.totalBytes > 0 && (
                                <div className="font-mono text-[10px] text-slate-500">
                                  {formatMb(prog.downloadedBytes)} / {formatMb(prog.totalBytes)}
                                </div>
                              )}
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
                              <span>下载并启用（{formatMb(item.totalBytes)}）</span>
                            </button>
                          )}
                        </div>
                      </div>
                    );
                  })}
                </div>
              </section>

              {/* Saved Multi-Model Profiles (Collapsible when empty) */}
              <section className="space-y-3 rounded-2xl prism-glass-card p-4">
                <button
                  type="button"
                  onClick={() => setProfilesExpanded((v) => !v)}
                  className="flex w-full items-center justify-between text-left"
                >
                  <div className="flex items-center gap-2 text-xs font-medium text-slate-200">
                    <Bookmark className="h-3.5 w-3.5 text-sky-400" />
                    <span>翻译预设</span>
                    <span className="text-[11px] font-normal text-slate-500">
                      {settings.modelProfiles.length > 0
                        ? `已保存 ${settings.modelProfiles.length} 组配置`
                        : "保存常用的翻译配置"}
                    </span>
                  </div>
                  {profilesExpanded ? (
                    <ChevronUp className="h-4 w-4 text-slate-400" />
                  ) : (
                    <ChevronDown className="h-4 w-4 text-slate-400" />
                  )}
                </button>

                {profilesExpanded && (
                  <div className="space-y-3 border-t border-white/[0.06] pt-3">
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
                        disabled={!newProfileName.trim()}
                        className="flex items-center gap-1 rounded-xl border border-sky-400/35 bg-sky-500/15 px-3 py-1.5 text-xs font-medium text-sky-200 transition hover:bg-sky-500/25 disabled:opacity-40"
                      >
                        <Plus className="h-3.5 w-3.5" />
                        <span>存为预设</span>
                      </button>
                    </div>
                  </div>
                )}
              </section>

              {/* Main LLM Provider Config (Progressive Disclosure: default is ultra-fast built-in; LLM is manual AI 精翻) */}
              <section className="space-y-4 rounded-2xl prism-glass-card p-5">
                <div className="flex flex-wrap items-center justify-between gap-3">
                  <div>
                    <div className="flex items-center gap-2 text-xs font-semibold text-white">
                      <span>翻译服务</span>
                      {settings.providerId !== "builtin_free" &&
                        !settings.hasApiKey &&
                        !apiKeyInput.trim() &&
                        settings.providerId !== "ollama" && (
                          <span className="rounded-md bg-amber-500/20 px-1.5 py-0.5 text-[10px] font-medium text-amber-200 ring-1 ring-amber-400/35">
                            请填写密钥
                          </span>
                        )}
                    </div>
                    <div className="mt-0.5 text-[11px] text-slate-400">
                      {settings.providerId === "builtin_free"
                        ? "默认使用内置翻译，配置后可使用 AI 精翻。"
                        : `精翻服务 · ${activePreset.name}`}
                    </div>
                  </div>
                  <div className="flex items-center gap-3">
                    {settings.providerId !== "builtin_free" && (
                      <button
                        type="button"
                        onClick={() => setLlmDetailsExpanded((v) => !v)}
                        className="flex items-center gap-1 rounded-lg border border-white/10 bg-white/[0.04] px-2.5 py-1 text-[11px] text-slate-300 transition hover:bg-white/[0.09]"
                      >
                        <span>{llmDetailsExpanded ? "收起参数" : "展开参数"}</span>
                        {llmDetailsExpanded ? (
                          <ChevronUp className="h-3.5 w-3.5" />
                        ) : (
                          <ChevronDown className="h-3.5 w-3.5" />
                        )}
                      </button>
                    )}
                    <label className="flex cursor-pointer items-center gap-2 text-xs text-sky-200">
                      <input
                        type="checkbox"
                        checked={settings.providerId !== "builtin_free"}
                        onChange={(e) => {
                          if (e.target.checked) {
                            handleSelectProvider("deepseek");
                            setLlmDetailsExpanded(true);
                          } else {
                            handleSelectProvider("builtin_free");
                            setLlmDetailsExpanded(false);
                          }
                        }}
                        className="h-4 w-4 accent-sky-500"
                      />
                      <span>启用 AI 精翻</span>
                    </label>
                  </div>
                </div>

                <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                  {settings.providerId !== "builtin_free" && (
                    <label className="space-y-1.5 text-xs">
                      <span className="font-medium text-slate-300">翻译服务商</span>
                      <select
                        value={settings.providerId}
                        onChange={(e) => {
                          handleSelectProvider(e.target.value);
                          setLlmDetailsExpanded(true);
                        }}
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

                  <label className="space-y-1.5 text-xs">
                    <span className="font-medium text-slate-300">默认目标语言</span>
                    <select
                      value={settings.targetLang}
                      onChange={(e) => setSettings({ ...settings, targetLang: e.target.value })}
                      className="w-full rounded-xl border border-white/10 bg-[#202123] px-3 py-2 text-xs text-slate-100 outline-none focus:border-sky-400/60"
                    >
                      <option value="auto">中英互译</option>
                      <option value="zh">始终翻译为 简体中文</option>
                      <option value="en">始终翻译为 English</option>
                      <option value="ja">始终翻译为 日本語</option>
                      <option value="ko">始终翻译为 한국어</option>
                    </select>
                  </label>
                </div>

                {settings.providerId !== "builtin_free" && llmDetailsExpanded && (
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
                            setSettings({ ...settings, apiBaseUrl: e.target.value })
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
                          onChange={(e) => setSettings({ ...settings, apiModel: e.target.value })}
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
                            onClick={() => setSettings({ ...settings, apiModel: m })}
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
                              onClick={() => setClearApiKey(true)}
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
              </section>

              {/* Scene Prompt Templates */}
              <section className="space-y-3.5 rounded-2xl prism-glass-card p-5">
                <div className="flex items-center justify-between">
                  <span className="text-xs font-medium text-slate-200">
                    翻译场景
                  </span>
                </div>
                <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
                  {PROMPT_TEMPLATES.map((tpl) => {
                    const active = settings.promptTemplateId === tpl.id;
                    return (
                      <button
                        key={tpl.id}
                        type="button"
                        onClick={() => setSettings({ ...settings, promptTemplateId: tpl.id })}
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
                    onChange={(e) => setSettings({ ...settings, customPrompt: e.target.value })}
                    placeholder="例如，保留英文技术术语"
                    className="min-h-[80px] w-full rounded-xl border border-white/10 bg-[#151618] p-3 text-xs text-slate-100 outline-none focus:border-sky-400/60"
                  />
                )}

                <label className="flex cursor-pointer items-center justify-between rounded-xl border border-white/10 bg-white/[0.03] px-3.5 py-2.5 text-xs">
                  <div>
                    <div className="font-medium text-slate-100">
                      双语对照时启用词级高亮联动
                    </div>
                    <div className="mt-0.5 text-[11px] text-slate-400">
                      选词后高亮对应译文，需配置 AI 精翻。
                    </div>
                  </div>
                  <input
                    type="checkbox"
                    checked={settings.aiPhraseAlign}
                    onChange={(e) => setSettings({ ...settings, aiPhraseAlign: e.target.checked })}
                    className="h-4 w-4 accent-sky-400"
                  />
                </label>
              </section>

              {/* Visual Translation Fallback (Only expands full config when enabled!) */}
              <section className="prism-glass-card space-y-4 rounded-2xl p-5">
                <div className="flex items-center justify-between">
                  <div className="flex items-center gap-2">
                    <ScanEye className="h-4 w-4 text-sky-300" />
                    <div>
                      <div className="text-xs font-semibold text-white">
                        视觉翻译
                      </div>
                      <div className="text-[11px] text-slate-400">
                        识别失败时，将截图发送给所选服务商进行翻译。
                      </div>
                    </div>
                  </div>
                  <label className="flex cursor-pointer items-center gap-2 text-xs text-slate-200">
                    <input
                      type="checkbox"
                      checked={settings.vlmEnabled}
                      onChange={(e) => setSettings({ ...settings, vlmEnabled: e.target.checked })}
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
                        setSettings({ ...settings, vlmMaxEdgePx: Number(e.target.value) || 1280 })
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
                      onChange={(e) => setSettings({ ...settings, vlmBaseUrl: e.target.value })}
                      className="w-full rounded-xl border border-white/10 bg-[#151618] px-3 py-2 font-mono text-xs text-slate-100 outline-none focus:border-violet-400/60"
                    />
                  </label>
                  <label className="space-y-1.5 text-xs">
                    <span className="font-medium text-slate-300">模型名称</span>
                    <input
                      type="text"
                      value={settings.vlmModel}
                      onChange={(e) => setSettings({ ...settings, vlmModel: e.target.value })}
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
                        onClick={() => setSettings({ ...settings, vlmModel: m })}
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
                    <span className="font-medium text-slate-300">
                      API 密钥
                    </span>
                    {settings.hasVlmApiKey && !clearVlmApiKey && (
                      <span className="flex items-center gap-2 text-[11px] text-emerald-300">
                        已加密存储
                        <button
                          type="button"
                          onClick={() => setClearVlmApiKey(true)}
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
                    <span
                      className={`text-xs ${vlmTestResult.ok ? "text-emerald-300" : "text-rose-300"}`}
                    >
                      {vlmTestResult.message}
                    </span>
                  )}
                </div>
                  </div>
                )}
              </section>

              {/* Network Proxy (Collapsible until enabled!) */}
              <section className="space-y-3 rounded-2xl prism-glass-card p-5">
                <div className="flex items-center justify-between">
                  <div>
                    <div className="text-xs font-medium text-slate-200">自定义网络代理（HTTP / SOCKS5）</div>
                    <div className="mt-0.5 text-[11px] text-slate-500">
                      无法直接连接服务时再开启
                    </div>
                  </div>
                  <label className="flex cursor-pointer items-center gap-2 text-xs text-sky-200">
                    <input
                      type="checkbox"
                      checked={proxyEnabled}
                      onChange={(e) => {
                        const checked = e.target.checked;
                        setProxyEnabled(checked);
                        if (!checked) {
                          setSettings({ ...settings, proxyUrl: "" });
                        }
                      }}
                      className="h-4 w-4 accent-sky-500"
                    />
                    <span>启用代理</span>
                  </label>
                </div>
                {proxyEnabled && (
                  <input
                    type="text"
                    value={settings.proxyUrl}
                    onChange={(e) => setSettings({ ...settings, proxyUrl: e.target.value })}
                    placeholder="例如 http://127.0.0.1:7890 或 socks5://127.0.0.1:1080"
                    className="w-full rounded-xl border border-white/10 bg-[#151618] px-3 py-2 font-mono text-xs text-slate-100 outline-none focus:border-sky-400/60"
                  />
                )}
              </section>
            </div>
          )}

          {/* TAB 4: HOTKEYS, ADAPTIVE GLASS, PRIVACY & DIAGNOSTICS */}
          {activeTab === "general" && (
            <div className="max-w-3xl space-y-5">
              <section className="prism-glass-card flex items-center justify-between gap-3 rounded-2xl p-5 text-xs">
                <h2 className="font-medium">外观</h2>
                <div className="ys-theme flex gap-1 rounded-xl p-1" role="group" aria-label="外观">
                  {([["light","浅色"],["dark","深色"],["auto","自动"]] as const).map(([mode,name])=>
                    <button type="button" key={mode} title={mode==="auto"?"跟随系统":name}
                      aria-pressed={theme===mode} className="rounded-lg px-4 py-2"
                      onClick={()=>{chooseAppearance(mode);setTheme(mode)}}>{name}</button>)}
                </div>
              </section>
              {/* 5 Global Hotkeys */}
              <section className="space-y-3 rounded-2xl prism-glass-card p-5">
                <h2 className="text-xs font-medium text-slate-300">快捷键</h2>
                <div className="divide-y divide-white/[0.05]">
                  {(
                    [
                      ["translateCapture", "截图翻译", "框选后直接翻译"],
                      ["repeatTranslate", "重译上次选区", "重新截取同一区域"],
                      ["clipboardTranslate", "剪贴板快速翻译", "直接翻译剪贴板中的图片或纯文本"],
                      ["clipboardHistory","剪贴板历史","快速选择并粘贴最近的记录"],
                      ["screenshotCapture", "截图", "框选、标注或钉图"],
                      ["nestedCapture", "多层截图", "在当前截图上继续截图，最多三层"],
                      ["colorPicker", "取色", "放大并复制屏幕颜色"],
                    ] as const
                  ).map(([field, title, desc]) => (
                    <div key={field} className="flex items-center justify-between gap-4 py-3 first:pt-1 last:pb-1">
                      <div>
                        <div className="text-xs font-medium text-slate-200">{title}</div>
                        <div className="text-[11px] text-slate-500">{desc}</div>
                      </div>
                      <button
                        type="button"
                        onClick={() => setRecordingField(field)}
                        onKeyDown={(e) => {
                          if (recordingField !== field) return; if(e.key==="Escape"){setRecordingField(null);return}
                          e.preventDefault();
                          const sc = formatKeyEventToShortcut(e);
                          if (sc) {
                            if (Object.entries(settings.hotkeys).some(([k,v]) => k !== field && v?.trim().toLowerCase() === sc.toLowerCase())) {
                              setRecordingField(null);
                              flashStatus("此快捷键已被其他功能使用，请换一个组合键");
                              return;
                            }
                            setSettings({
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
                        {recordingField === field ? "请按下组合键..." : settings.hotkeys[field]?.trim() || "未设置"}
                      </button>
                    </div>
                  ))}
                </div>

                {/* Strict Low-Level Hotkey Interception Toggle (prevents F1 leaking to Browser/Explorer Help!) */}
                <label className="mt-2 flex cursor-pointer items-center justify-between gap-3 rounded-xl border border-sky-400/20 bg-sky-500/[0.06] px-3.5 py-2.5 text-xs">
                  <div>
                    <div className="font-medium text-sky-100">
                      热键防穿透模式（推荐开启）
                    </div>
                    <div className="mt-0.5 text-[11px] text-slate-400">
                      避免同时触发其他软件的快捷键
                    </div>
                  </div>
                  <input
                    type="checkbox"
                    checked={settings.strictHotkeyHook}
                    onChange={(e) =>
                      setSettings({ ...settings, strictHotkeyHook: e.target.checked })
                    }
                    className="h-4 w-4 shrink-0 accent-sky-500"
                  />
                </label>
              </section>

              {/* Screenshot Export Format, Quality & HiDPI Resolution Settings */}
              <section className="space-y-4 rounded-2xl prism-glass-card p-5">
                <div>
                  <div className="text-xs font-medium text-slate-200">
                    图片导出
                  </div>
                  <div className="text-[11px] text-slate-500">
                    保留透明圆角请选择 PNG 或 WebP。
                  </div>
                </div>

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
                          onClick={() => setSettings({ ...settings, imageFormat: fmt })}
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
                          onClick={() => setSettings({ ...settings, exportScaleMode: mode })}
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
                      <span className="text-slate-300">JPEG 压缩质量（越接近 100% 越清晰）</span>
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
                        setSettings({ ...settings, imageQuality: Number(e.target.value) })
                      }
                      className="h-1.5 w-full accent-sky-400"
                    />
                  </div>
                )}
              </section>

              {/* Liquid Glass & Adaptive GPU Downgrade */}
              <section className="space-y-4 rounded-2xl prism-glass-card p-5">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div>
                    <div className="text-xs font-medium text-slate-200">
                      界面透明效果
                    </div>
                    <div className="text-[11px] text-slate-500">
                      选择浮窗和工具栏的背景
                    </div>
                  </div>
                  {glassStatus && (
                    <span className="flex items-center gap-1.5 rounded-full border border-sky-400/25 bg-sky-500/10 px-2.5 py-1 font-mono text-[11px] text-sky-300">
                      <Activity className="h-3 w-3" />
                      {glassStatus.activeTier==="L2"?"玻璃":glassStatus.activeTier==="L1"?"磨砂":"纯色"}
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
                      onClick={() => setSettings({ ...settings, glassTier: tier })}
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
                    onChange={(e) => setSettings({ ...settings, adaptiveGlass: e.target.checked })}
                    className="h-4 w-4 accent-sky-500"
                  />
                </label>
              </section>

              <section className="prism-glass-card flex items-center justify-between rounded-2xl p-5 text-xs">
                <div><div className="font-medium text-slate-100">贴图外观</div><div className="mt-1 text-slate-400">应用于新钉住的截图</div></div>
                <div className="flex rounded-xl bg-slate-950/50 p-1">
                  {[false,true].map(paper=><button key={String(paper)} type="button" aria-pressed={settings.paperPins===paper}
                    className="rounded-lg px-3 py-1.5 hover:bg-white/10 aria-pressed:bg-sky-500" onClick={()=>setSettings({...settings,paperPins:paper})}>{paper?"玻璃":"简洁"}</button>)}
                </div>
              </section>
              {/* Privacy & History Storage Governance */}
              <section className="space-y-4 rounded-2xl prism-glass-card p-5">
                <div className="flex items-center justify-between">
                  <div className="flex items-center gap-2">
                    <EyeOff className="h-4 w-4 text-amber-300" />
                    <div>
                      <div className="text-xs font-medium text-slate-200">隐私与历史记录</div>
                      <div className="text-[11px] text-slate-500">
                        开启无痕模式后不保存任何历史译文、截图缩略图与取色记录
                      </div>
                    </div>
                  </div>
                  <label className="flex cursor-pointer items-center gap-2 text-xs text-amber-200">
                    <input
                      type="checkbox"
                      checked={settings.incognitoMode}
                      onChange={(e) =>
                        setSettings({ ...settings, incognitoMode: e.target.checked })
                      }
                      className="h-4 w-4 accent-amber-500"
                    />
                    <span>无痕模式</span>
                  </label>
                </div>

                <div className="flex flex-wrap gap-4 text-xs">
                  <label><input type="checkbox" checked={settings.clipboardHistoryEnabled} onChange={e=>setSettings({...settings,clipboardHistoryEnabled:e.target.checked})}/> 在本机保存剪贴板历史（含文本和图片）</label>
                  {(["clipboardLimit","clipboardMb"] as const).map(k=><label key={k}>{k==="clipboardLimit"?"保留条数":"空间上限 MB"} <input className="w-20 rounded bg-black/30 p-1" type="number" min={1} max={k==="clipboardLimit"?5000:4096} value={settings[k]} onChange={e=>setSettings({...settings,[k]:+e.target.value})}/></label>)}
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
                        setSettings({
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
                      自动清理过期天数（0 = 永不过期，收藏项始终保留）
                    </span>
                    <input
                      type="number"
                      min={0}
                      max={365}
                      value={settings.historyRetentionDays}
                      onChange={(e) =>
                        setSettings({
                          ...settings,
                          historyRetentionDays: Number(e.target.value) || 0,
                        })
                      }
                      className="w-full rounded-xl border border-white/10 bg-[#151618] px-3 py-2 font-mono text-xs text-slate-100 outline-none focus:border-sky-400/60"
                    />
                  </label>
                </div>
                )}
              </section>

              {/* General Storage, OCR Idle & Diagnostics */}
              <section className="space-y-4 rounded-2xl prism-glass-card p-5">
                <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                  <label className="space-y-1.5 text-xs">
                    <span className="text-slate-300">默认色值格式</span>
                    <select
                      value={settings.colorFormat}
                      onChange={(e) =>
                        setSettings({ ...settings, colorFormat: e.target.value as ColorFormat })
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
                    <span className="text-slate-300">识别闲置多久后释放内存（秒，0 为不释放）</span>
                    <input
                      type="number"
                      min={0}
                      max={3600}
                      value={settings.ocrIdleUnloadSecs}
                      onChange={(e) =>
                        setSettings({
                          ...settings,
                          ocrIdleUnloadSecs: Math.max(0, Math.min(3600, Math.trunc(Number(e.target.value)))),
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
                      onChange={(e) => setSettings({ ...settings, screenshotDir: e.target.value })}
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
                    onChange={(e) => setSettings({ ...settings, autostart: e.target.checked })}
                    className="h-4 w-4 accent-sky-500"
                  />
                </label>

                <div className="flex flex-wrap items-center justify-between gap-2 border-t border-white/[0.06] pt-3">
                  <div className="text-[11px] text-slate-400">
                    YeahShot v{settings.appVersion || "2.9.0"} ·{" "}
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
              </section>
            </div>
          )}
        </main>
      </div>
    </div>
  );
};
