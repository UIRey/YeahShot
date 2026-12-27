import "@/lib/appearance";
import React, { Suspense, lazy, startTransition, useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  ClipboardList,
  History,
  Languages,
  MoreHorizontal,
  Pencil,
  Pin,
  Redo2,
  Settings,
  Star,
  Trash2,
  Undo2,
} from "lucide-react";
import { useCaptureHotkeys } from "@/lib/useCaptureHotkeys";
import type { ClipboardFilters } from "@/components/clipboard/ClipboardPanel";
import type { HistoryFilters } from "@/components/history/HistoryPanel";
import type { WorkbenchDraft } from "@/components/workbench/WorkbenchPanel";
import type { SidebarTab } from "@/components/workspace/AssetSidebar";
import type { SettingsSection } from "@/components/settings/SettingsModal";
import {
  AssetDragProvider,
  useAssetDrag,
  type DragAssetPayload,
} from "@/components/workspace/AssetDragContext";
import { StagedTrayApp, type BoardHandle } from "@/windows/staged/StagedTrayApp";
import { useBoardStore, type BoardHistorySnapshot } from "@/windows/staged/boardStore";
import type { BoardStateDto, MonitorInfo, SettingsDto } from "@/lib/types";

const LazyAssetSidebar = lazy(() => import("@/components/workspace/AssetSidebar"));
const LazySettingsModal = lazy(() => import("@/components/settings/SettingsModal"));
const LazyQuickTranslateModal = lazy(() => import("@/components/workspace/QuickTranslateModal"));

type NavigationTarget =
  | "board"
  | "home"
  | "clipboard"
  | "history"
  | "favorites"
  | "model"
  | "general";

type IdleDraft = {
  workbench: WorkbenchDraft | null;
  history: HistoryFilters | null;
  clipboard: ClipboardFilters | null;
  sidebarOpen?: boolean;
  sidebarTab?: SidebarTab;
  boardUndo?: {
    past: BoardHistorySnapshot[];
    future: BoardHistorySnapshot[];
  };
};

const SIDEBAR_WIDTH_KEY = "ys_sidebar_width";
const SIDEBAR_TAB_KEY = "ys_sidebar_tab";

function loadSavedSidebarWidth(): number {
  try {
    const n = Number(localStorage.getItem(SIDEBAR_WIDTH_KEY));
    if (Number.isFinite(n) && n >= 256 && n <= 440) return Math.round(n);
  } catch {
    // ignore
  }
  return 304;
}

function loadSavedSidebarTab(): SidebarTab {
  try {
    const v = localStorage.getItem(SIDEBAR_TAB_KEY);
    if (v === "clipboard" || v === "history" || v === "favorites") return v;
  } catch {
    // ignore
  }
  return "history";
}

const WorkspaceStage: React.FC<{
  boardRef: React.RefObject<BoardHandle | null>;
  shortcutsDisabled: boolean;
}> = ({ boardRef, shortcutsDisabled }) => {
  const { dragging } = useAssetDrag();
  return (
    <StagedTrayApp
      embedded
      boardRef={boardRef}
      shortcutsDisabled={shortcutsDisabled}
      dropHighlight={Boolean(dragging?.overCanvas)}
    />
  );
};

export const SettingsApp: React.FC = () => {
  const [settings, setSettings] = useState<SettingsDto | null>(null);
  const [monitors, setMonitors] = useState<MonitorInfo[]>([]);
  const [warnings, setWarnings] = useState<string[]>([]);
  const [loadFailed, setLoadFailed] = useState(false);

  const [sidebarOpen, setSidebarOpen] = useState(false);
  const [sidebarTab, setSidebarTab] = useState<SidebarTab>(loadSavedSidebarTab);
  const [sidebarWidth, setSidebarWidth] = useState<number>(loadSavedSidebarWidth);
  const [narrowWindow, setNarrowWindow] = useState(
    typeof window !== "undefined" ? window.innerWidth < 860 : false,
  );
  const [autoFocusSearch, setAutoFocusSearch] = useState(false);
  const [historyVersion, refreshHistory] = useState(0);

  const [settingsSection, setSettingsSection] = useState<SettingsSection | null>(null);
  const [quickTranslateOpen, setQuickTranslateOpen] = useState(false);
  const [topMenuOpen, setTopMenuOpen] = useState(false);
  const [recordingHotkey, setRecordingHotkey] = useState(false);
  const [clipboardTriggerSeq, setClipboardTriggerSeq] = useState(0);
  const [renamingBoard, setRenamingBoard] = useState(false);
  const [boardNameDraft, setBoardNameDraft] = useState("");
  const boardNameSkipBlurRef = useRef(false);

  const boardRef = useRef<BoardHandle | null>(null);
  const topMenuRef = useRef<HTMLDivElement | null>(null);
  const persistedRef = useRef<SettingsDto | null>(null);
  const workbenchDraftRef = useRef<WorkbenchDraft | null>(null);
  const historyFiltersRef = useRef<HistoryFilters | null>(null);
  const clipboardFiltersRef = useRef<ClipboardFilters | null>(null);
  const handledClipboardSeq = useRef(0);
  const workbenchIdleRef = useRef(true);
  const panelIdleRef = useRef(true);
  const settingsDirtyRef = useRef(false);
  const restorePromiseRef = useRef<Promise<IdleDraft | null> | null>(null);
  const loadGenRef = useRef(0);
  const sidebarStateRef = useRef({ open: false, tab: sidebarTab, width: sidebarWidth, narrow: narrowWindow });
  sidebarStateRef.current = { open: sidebarOpen, tab: sidebarTab, width: sidebarWidth, narrow: narrowWindow };

  // Reactive board header metadata
  const boardName = useBoardStore((s) => s.boardName);
  const boardItemCount = useBoardStore((s) => s.items.length);
  const arrangeMode = useBoardStore((s) => s.arrangeMode);
  const alwaysOnTop = useBoardStore((s) => s.alwaysOnTop);
  const canRedo = useBoardStore((s) => s.future.length > 0);
  const hideOnCapture = useBoardStore((s) => s.hideOnCapture);
  const showGrid = useBoardStore((s) => s.showGrid);
  const immersion = useBoardStore((s) => s.immersion);
  const canUndo = useBoardStore((s) => s.past.length > 0);

  useCaptureHotkeys(recordingHotkey);

  useEffect(() => {
    const onResize = () => setNarrowWindow(window.innerWidth < 860);
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);

  const setSidebarOpenAnchored = useCallback((nextOpen: boolean, nextTab?: SidebarTab) => {
    const prev = sidebarStateRef.current;
    if (prev.open !== nextOpen && !prev.narrow) {
      boardRef.current?.compensateSidebarDelta(nextOpen ? prev.width : -prev.width);
    }
    startTransition(() => {
      if (nextTab) {
        setSidebarTab(nextTab);
        try {
          localStorage.setItem(SIDEBAR_TAB_KEY, nextTab);
        } catch {
          // ignore
        }
      }
      if (prev.open !== nextOpen) {
        setSidebarOpen(nextOpen);
      }
    });
  }, []);

  const handleResizeSidebarWidth = useCallback((nextW: number) => {
    const prev = sidebarStateRef.current;
    const delta = nextW - prev.width;
    if (prev.open && !prev.narrow && delta !== 0) {
      boardRef.current?.compensateSidebarDelta(delta);
    }
    setSidebarWidth(nextW);
    try {
      localStorage.setItem(SIDEBAR_WIDTH_KEY, String(nextW));
    } catch {
      // ignore
    }
  }, []);

  const loadAll = useCallback(async () => {
    const id = ++loadGenRef.current;
    const current = () => id === loadGenRef.current;
    setLoadFailed(false);
    void invoke<MonitorInfo[]>("get_monitors_info")
      .then((m) => {
        if (current()) setMonitors(m);
      })
      .catch(() => {});
    void invoke<string[]>("get_hotkey_warnings")
      .then((w) => {
        if (current()) setWarnings(w);
      })
      .catch(() => {});

    let timeout = 0;
    try {
      restorePromiseRef.current ??= invoke<IdleDraft | null>("take_idle_draft").catch(() => null);
      const [s, saved] = await Promise.race([
        Promise.all([invoke<SettingsDto>("get_settings"), restorePromiseRef.current]),
        new Promise<never>((_, reject) => {
          timeout = window.setTimeout(() => reject(new Error("timeout")), 5000);
        }),
      ]);
      if (!current()) return;
      if (!persistedRef.current && saved) {
        workbenchDraftRef.current = saved.workbench;
        historyFiltersRef.current = saved.history;
        clipboardFiltersRef.current = saved.clipboard;
        if (saved.sidebarTab) setSidebarTab(saved.sidebarTab);
        if (saved.sidebarOpen) setSidebarOpen(true);
        if (saved.boardUndo && !s.incognitoMode) {
          useBoardStore
            .getState()
            .restoreUndoState(saved.boardUndo.past, saved.boardUndo.future);
        }
      }
      restorePromiseRef.current = Promise.resolve(null);
      persistedRef.current = s;
      setSettings(s);
    } catch {
      if (current()) setLoadFailed(true);
    } finally {
      window.clearTimeout(timeout);
    }
  }, []);

  useEffect(() => {
    void loadAll();
    return () => {
      loadGenRef.current++;
    };
  }, [loadAll]);

  const ready = Boolean(settings) || loadFailed;
  useEffect(() => {
    if (!ready) return;
    void invoke("settings_ready").catch(() => {});
  }, [ready]);

  // Unified deep-link navigation ("从哪里打开，就到哪里")
  const applyNavigation = useCallback(
    (target: NavigationTarget | null) => {
      if (!target) return;
      setTopMenuOpen(false);
      if (target === "board") {
        setSettingsSection(null);
        setQuickTranslateOpen(false);
        return;
      }
      if (target === "home") {
        startTransition(() => {
          setSettingsSection(null);
          setQuickTranslateOpen(true);
        });
        return;
      }
      if (target === "model" || target === "general") {
        startTransition(() => {
          setQuickTranslateOpen(false);
          setSettingsSection(target);
        });
        return;
      }
      if (target === "history") {
        setSettingsSection(null);
        setQuickTranslateOpen(false);
        if (sidebarStateRef.current.open && sidebarStateRef.current.tab === "history") {
          historyFiltersRef.current = null;
        }
        refreshHistory((v) => v + 1);
        setAutoFocusSearch(true);
        setSidebarOpenAnchored(true, "history");
        return;
      }
      if (target === "clipboard" || target === "favorites") {
        setSettingsSection(null);
        setQuickTranslateOpen(false);
        setAutoFocusSearch(true);
        setSidebarOpenAnchored(true, target);
      }
    },
    [setSidebarOpenAnchored],
  );

  useEffect(() => {
    const consumeTab = () =>
      invoke<NavigationTarget | null>("take_tab")
        .then((tab) => applyNavigation(tab))
        .catch(() => {});
    const navP = listen("navigate-tab", () => void consumeTab());
    void navP.then(consumeTab).catch(() => {});

    const settingsUpdatedP = listen("settings-updated", async () => {
      if (settingsDirtyRef.current) return;
      try {
        const next = await invoke<SettingsDto>("get_settings");
        setSettings((cur) => {
          if (
            !cur ||
            (cur.incognitoMode === next.incognitoMode &&
              cur.clipboardHistoryEnabled === next.clipboardHistoryEnabled)
          ) {
            return cur;
          }
          if (cur === persistedRef.current) {
            persistedRef.current = next;
            return next;
          }
          return {
            ...cur,
            incognitoMode: next.incognitoMode,
            clipboardHistoryEnabled: next.clipboardHistoryEnabled,
          };
        });
      } catch {
        // ignore
      }
    });

    const consumeWorkbench = async () => {
      try {
        if (await invoke<boolean>("take_workbench_trigger")) {
          setSettingsSection(null);
          setQuickTranslateOpen(true);
          setClipboardTriggerSeq((n) => n + 1);
        }
      } catch {
        // ignore
      }
    };
    const wbP = listen("workbench-clipboard-translate", () => void consumeWorkbench());
    void consumeWorkbench();

    // Flush board layout immediately when main window hides so zero edits are ever lost
    const hiddenP = listen("settings-hidden", () => {
      setTopMenuOpen(false);
      void boardRef.current?.persistNow().catch(() => {});
    });

    // Unified Idle Release Check (Board + Sidebar + QuickTranslate + Settings)
    const idleCheckP = listen<number>("settings-idle-check", async ({ payload: ticket }) => {
      if (settingsDirtyRef.current || recordingHotkey) return;
      if (boardRef.current?.isBusy()) return;
      if (quickTranslateOpen && !workbenchIdleRef.current) return;
      if (sidebarStateRef.current.open && !panelIdleRef.current) return;
      try {
        await boardRef.current?.persistNow();
      } catch {
        return;
      }
      const remember: NavigationTarget = settingsSection
        ? settingsSection
        : quickTranslateOpen
          ? "home"
          : sidebarStateRef.current.open
            ? sidebarStateRef.current.tab
            : "board";
      const boardState = useBoardStore.getState();
      const snapshot: IdleDraft = {
        workbench: workbenchDraftRef.current,
        history: sidebarStateRef.current.tab === "history" ? historyFiltersRef.current : null,
        clipboard:
          sidebarStateRef.current.tab === "clipboard" ? clipboardFiltersRef.current : null,
        sidebarOpen: sidebarStateRef.current.open,
        sidebarTab: sidebarStateRef.current.tab,
        boardUndo:
          !boardState.incognito && (boardState.past.length > 0 || boardState.future.length > 0)
            ? {
                past: boardState.past.slice(-20),
                future: boardState.future.slice(0, 10),
              }
            : undefined,
      };
      void invoke("release_clean_settings", { ticket, tab: remember, draft: snapshot });
    });

    return () => {
      void navP.then((f) => f());
      void settingsUpdatedP.then((f) => f());
      void wbP.then((f) => f());
      void hiddenP.then((f) => f());
      void idleCheckP.then((f) => f());
    };
  }, [applyNavigation, quickTranslateOpen, recordingHotkey, settingsSection]);

  // Dismiss top-bar three-dots menu whenever the user clicks anywhere outside it (or window blurs)
  useEffect(() => {
    if (!topMenuOpen) return;
    const onPointerDown = (e: PointerEvent) => {
      const target = e.target as Node | null;
      if (target && topMenuRef.current?.contains(target)) return;
      setTopMenuOpen(false);
    };
    const onBlur = () => setTopMenuOpen(false);
    window.addEventListener("pointerdown", onPointerDown, true);
    window.addEventListener("blur", onBlur);
    return () => {
      window.removeEventListener("pointerdown", onPointerDown, true);
      window.removeEventListener("blur", onBlur);
    };
  }, [topMenuOpen]);

  // Layered Escape handling for top menu & QuickTranslate modal
  // (SettingsModal handles its own Escape with unsaved-edit check; Board handles its own immersion/selection)
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      if (settingsSection) return; // Handled by SettingsModal
      if (topMenuOpen) {
        e.stopPropagation();
        setTopMenuOpen(false);
      } else if (quickTranslateOpen) {
        e.stopPropagation();
        setQuickTranslateOpen(false);
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [quickTranslateOpen, settingsSection, topMenuOpen]);

  // Asset Ingestion into Embedded Board (Pointer Drop or Click "加入画板")
  const addAssetToBoard = useCallback(
    async (
      source: "history" | "clipboard",
      id: string,
      anchor: { x: number; y: number } | null,
      preferImage?: boolean,
    ) => {
      const cmd =
        source === "history" ? "add_history_item_to_board" : "add_clipboard_item_to_board";
      try {
        const dto = await invoke<BoardStateDto>(cmd, {
          id,
          ...(source === "history" ? { preferImage: Boolean(preferImage) } : {}),
          anchorX: anchor ? anchor.x : null,
          anchorY: anchor ? anchor.y : null,
        });
        useBoardStore.getState().hydrate(dto, true);
        boardRef.current?.flashMessage("已加入画板");
      } catch (err) {
        boardRef.current?.flashMessage(String(err), 3200);
      }
    },
    [],
  );

  const handleDropAssetOnCanvas = useCallback(
    (asset: DragAssetPayload, clientX: number, clientY: number) => {
      const world = boardRef.current?.screenToWorld(clientX, clientY) ?? null;
      void addAssetToBoard(asset.source, asset.id, world, asset.preferImage);
    },
    [addAssetToBoard],
  );

  const handleClickAddHistory = useCallback(
    (id: string) => {
      void addAssetToBoard("history", id, null);
    },
    [addAssetToBoard],
  );

  const handleClickAddClipboard = useCallback(
    (id: string) => {
      void addAssetToBoard("clipboard", id, null);
    },
    [addAssetToBoard],
  );

  const handleRailClick = (tab: SidebarTab) => {
    setAutoFocusSearch(false);
    if (sidebarOpen && sidebarTab === tab) {
      setSidebarOpenAnchored(false);
    } else {
      if (tab === "history") refreshHistory((v) => v + 1);
      setSidebarOpenAnchored(true, tab);
    }
  };

  if (!settings) {
    return (
      <div className="prism-shell-bg flex h-screen items-center justify-center text-xs text-slate-400">
        {loadFailed ? (
          <div role="alert" className="space-y-3 text-center">
            <p>暂时无法读取设置</p>
            <button className="glass-btn-sky rounded-xl px-4 py-2" onClick={() => void loadAll()}>
              重试
            </button>
          </div>
        ) : (
          "正在打开 YeahShot…"
        )}
      </div>
    );
  }

  const modalActive = Boolean(settingsSection) || quickTranslateOpen;

  return (
    <AssetDragProvider
      getDropRect={() => boardRef.current?.getStageRect() ?? null}
      onDropOnCanvas={handleDropAssetOnCanvas}
    >
      <div className="prism-shell-bg relative flex h-screen w-screen flex-col overflow-hidden select-none text-slate-100">
        {/* Unified Top Bar (hidden in Tab immersion mode) */}
        {!immersion && (
          <div
            role="banner"
            className="relative z-30 flex h-11 shrink-0 items-center justify-between border-b border-white/10 bg-[#1e1f22]/90 px-3 backdrop-blur-xl"
          >
            {/* Left: Brand + Current Board Info */}
            <div className="flex min-w-0 items-center gap-2.5">
              <img
                src={new URL("../../../src-tauri/icons/128x128.png", import.meta.url).href}
                alt=""
                className="size-6 shrink-0"
              />
              <span className="text-xs font-semibold tracking-tight text-white">YeahShot</span>
              <span className="h-3.5 w-px bg-white/15" />
              {renamingBoard ? (
                <input
                  type="text"
                  autoFocus
                  maxLength={32}
                  value={boardNameDraft}
                  onChange={(e) => setBoardNameDraft(e.target.value)}
                  onBlur={() => {
                    if (boardNameSkipBlurRef.current) {
                      boardNameSkipBlurRef.current = false;
                      return;
                    }
                    const next = boardNameDraft.trim() || "临时收集";
                    setRenamingBoard(false);
                    if (next !== boardName) {
                      useBoardStore.getState().setBoardName(next);
                      void invoke<BoardStateDto>("rename_board", { name: next }).catch(() => {});
                    }
                  }}
                  onKeyDown={(e) => {
                    if (e.key === "Escape") {
                      e.preventDefault();
                      e.stopPropagation();
                      boardNameSkipBlurRef.current = true;
                      setRenamingBoard(false);
                    } else if (e.key === "Enter") {
                      e.preventDefault();
                      e.stopPropagation();
                      boardNameSkipBlurRef.current = true;
                      const next = boardNameDraft.trim() || "临时收集";
                      setRenamingBoard(false);
                      if (next !== boardName) {
                        useBoardStore.getState().setBoardName(next);
                        void invoke<BoardStateDto>("rename_board", { name: next }).catch(() => {});
                      }
                    }
                  }}
                  className="w-36 rounded-lg border border-sky-400/60 bg-slate-950/90 px-2 py-0.5 text-[11.5px] font-medium text-white outline-none"
                />
              ) : (
                <button
                  type="button"
                  onClick={() => {
                    boardNameSkipBlurRef.current = false;
                    setBoardNameDraft(boardName || "临时收集");
                    setRenamingBoard(true);
                  }}
                  title="点击重命名画板"
                  className="group flex items-center gap-1.5 rounded-lg border border-white/10 bg-white/[0.05] px-2 py-1 text-[11.5px] font-medium text-slate-100 transition hover:border-sky-400/40 hover:bg-white/[0.09]"
                >
                  <span className="max-w-[160px] truncate">{boardName || "临时收集"}</span>
                  <Pencil className="h-2.5 w-2.5 opacity-45 transition group-hover:opacity-90" />
                </button>
              )}
              <span className="rounded-md bg-white/[0.07] px-1.5 py-0.5 font-mono text-[10.5px] text-slate-300">
                {boardItemCount} 张
              </span>
              <span className="hidden rounded-md border border-white/10 bg-white/[0.03] px-1.5 py-0.5 text-[10px] text-slate-400 sm:inline-block">
                {arrangeMode === "auto" ? "自动排列" : "自由排列"}
              </span>
              {settings.incognitoMode && (
                <span className="rounded-md bg-amber-500/20 px-1.5 py-0.5 text-[10px] text-amber-200">
                  无痕
                </span>
              )}
            </div>

            {/* Right: Board quick controls + Quick Translate + Settings */}
            <div className="flex items-center gap-1">
              {canUndo && (
                <button
                  type="button"
                  onClick={() => boardRef.current?.undo()}
                  className="flex h-7 w-7 items-center justify-center rounded-lg text-slate-300 transition hover:bg-white/10 hover:text-white"
                  title="撤销 (Ctrl+Z)"
                >
                  <Undo2 size={14} />
                </button>
              )}
              {canRedo && (
                <button
                  type="button"
                  onClick={() => boardRef.current?.redo()}
                  className="flex h-7 w-7 items-center justify-center rounded-lg text-slate-300 transition hover:bg-white/10 hover:text-white"
                  title="重做 (Ctrl+Y)"
                >
                  <Redo2 size={14} />
                </button>
              )}

              <button
                type="button"
                onClick={() => void boardRef.current?.toggleAlwaysOnTop()}
                className={`flex h-7 items-center gap-1 rounded-lg px-2 text-[11px] transition ${
                  alwaysOnTop
                    ? "bg-sky-500/25 text-sky-200 ring-1 ring-sky-400/40"
                    : "text-slate-300 hover:bg-white/10 hover:text-white"
                }`}
                title={alwaysOnTop ? "已置顶（点击取消）" : "置顶主窗口"}
              >
                <Pin size={12.5} />
                <span className="hidden sm:inline">置顶</span>
              </button>

              <div ref={topMenuRef} className="relative">
                <button
                  type="button"
                  aria-haspopup="menu"
                  aria-expanded={topMenuOpen}
                  onClick={() => setTopMenuOpen((v) => !v)}
                  className="flex h-7 w-7 items-center justify-center rounded-lg text-slate-300 transition hover:bg-white/10 hover:text-white"
                  title="画板选项"
                >
                  <MoreHorizontal size={15} />
                </button>
                {topMenuOpen && (
                  <div
                    role="menu"
                    className="absolute right-0 top-9 z-50 w-48 rounded-xl border border-white/20 bg-slate-950/95 p-1.5 text-xs shadow-2xl backdrop-blur-xl"
                  >
                    <button
                      type="button"
                      onClick={() => {
                        void boardRef.current?.toggleHideOnCapture();
                        setTopMenuOpen(false);
                      }}
                      className="flex w-full items-center justify-between rounded-lg px-2.5 py-2 text-left hover:bg-white/10"
                    >
                      <span>截图时自动隐藏</span>
                      <span className={hideOnCapture ? "text-sky-300" : "text-slate-500"}>
                        {hideOnCapture ? "开" : "关"}
                      </span>
                    </button>
                    <button
                      type="button"
                      onClick={() => {
                        boardRef.current?.toggleGrid();
                        setTopMenuOpen(false);
                      }}
                      className="flex w-full items-center justify-between rounded-lg px-2.5 py-2 text-left hover:bg-white/10"
                    >
                      <span>点阵背景</span>
                      <span className={showGrid ? "text-sky-300" : "text-slate-500"}>
                        {showGrid ? "显示" : "关闭"}
                      </span>
                    </button>
                    <button
                      type="button"
                      onClick={() => {
                        useBoardStore.getState().setImmersion(true);
                        setTopMenuOpen(false);
                      }}
                      className="flex w-full items-center justify-between rounded-lg px-2.5 py-2 text-left hover:bg-white/10"
                    >
                      <span>沉浸模式</span>
                      <span className="font-mono text-[10px] text-slate-400">Tab</span>
                    </button>
                    <div className="my-1 border-t border-white/10" />
                    <button
                      type="button"
                      disabled={boardItemCount === 0}
                      onClick={() => {
                        void boardRef.current?.clearBoard();
                        setTopMenuOpen(false);
                      }}
                      className="flex w-full items-center gap-2 rounded-lg px-2.5 py-2 text-left text-rose-300 hover:bg-rose-500/20 disabled:opacity-40"
                    >
                      <Trash2 size={13} />
                      <span>清空画板</span>
                    </button>
                  </div>
                )}
              </div>

              <span className="mx-0.5 h-4 w-px bg-white/12" />

              <button
                type="button"
                onClick={() => {
                  startTransition(() => {
                    setSettingsSection(null);
                    setQuickTranslateOpen((v) => !v);
                  });
                }}
                className={`flex h-7 items-center gap-1.5 rounded-lg px-2.5 text-[11.5px] font-medium transition ${
                  quickTranslateOpen
                    ? "bg-sky-500/25 text-sky-200 ring-1 ring-sky-400/40"
                    : "text-slate-200 hover:bg-white/10"
                }`}
                title="快译（文字、拖图与剪贴板翻译）"
              >
                <Languages size={13.5} className="text-sky-300" />
                <span>快译</span>
              </button>

              <button
                type="button"
                onClick={() => {
                  startTransition(() => {
                    setQuickTranslateOpen(false);
                    setSettingsSection((cur) => (cur ? null : "model"));
                  });
                }}
                className={`flex h-7 items-center gap-1.5 rounded-lg px-2.5 text-[11.5px] font-medium transition ${
                  settingsSection
                    ? "bg-sky-500/25 text-sky-200 ring-1 ring-sky-400/40"
                    : "text-slate-200 hover:bg-white/10"
                }`}
                title="设置"
              >
                <Settings size={13.5} className="text-slate-300" />
                <span>设置</span>
              </button>
            </div>
          </div>
        )}

        {/* Main Split Body: Slim Icon Rail + Collapsible Asset Sidebar + Infinite Canvas */}
        <div className="relative flex min-h-0 flex-1 overflow-hidden">
          {/* Left Icon Rail (always compact 44px; hidden in Tab immersion mode) */}
          {!immersion && (
            <nav
              aria-label="素材侧栏切换"
              className="z-30 flex w-11 shrink-0 flex-col items-center gap-1.5 border-r border-white/10 bg-[#1a1b1e]/95 py-2.5"
            >
              {(
                [
                  ["clipboard", "剪贴板", ClipboardList],
                  ["history", "历史", History],
                  ["favorites", "收藏", Star],
                ] as const
              ).map(([tab, label, Icon]) => {
                const active = sidebarOpen && sidebarTab === tab;
                return (
                  <button
                    key={tab}
                    type="button"
                    onClick={() => handleRailClick(tab)}
                    title={label}
                    aria-label={label}
                    aria-pressed={active}
                    className={`flex h-9 w-9 flex-col items-center justify-center rounded-xl transition ${
                      active
                        ? "bg-sky-500/22 text-sky-200 ring-1 ring-sky-400/40"
                        : "text-slate-400 hover:bg-white/[0.08] hover:text-slate-100"
                    }`}
                  >
                    <Icon className="h-4 w-4" />
                  </button>
                );
              })}
            </nav>
          )}

          {/* Collapsible Asset Sidebar (unmounted when collapsed for zero background DOM/RAM) */}
          {!immersion && sidebarOpen && (
            <Suspense
              fallback={
                <aside
                  style={{ width: sidebarWidth }}
                  className="flex h-full shrink-0 items-center justify-center border-r border-white/10 bg-[#1e1f22]/90 text-xs text-slate-400"
                >
                  加载素材栏…
                </aside>
              }
            >
              <LazyAssetSidebar
                tab={sidebarTab}
                width={sidebarWidth}
                overlayMode={narrowWindow}
                incognitoMode={settings.incognitoMode}
                historyVersion={historyVersion}
                autoFocusSearch={autoFocusSearch}
                historyFilters={historyFiltersRef}
                clipboardFilters={clipboardFiltersRef}
                panelIdle={panelIdleRef}
                onChangeTab={(nextTab) => {
                  setAutoFocusSearch(false);
                  if (nextTab === "history") refreshHistory((v) => v + 1);
                  setSidebarOpenAnchored(true, nextTab);
                }}
                onCollapse={() => setSidebarOpenAnchored(false)}
                onResizeWidth={handleResizeSidebarWidth}
                onAddHistoryToBoard={handleClickAddHistory}
                onAddClipboardToBoard={handleClickAddClipboard}
              />
            </Suspense>
          )}

          {/* Center Infinite Canvas Stage */}
          <div className="relative flex min-h-0 min-w-0 flex-1 flex-col">
            <WorkspaceStage boardRef={boardRef} shortcutsDisabled={modalActive} />
          </div>
        </div>

        {/* On-Demand Lazy Quick Translate Modal */}
        {quickTranslateOpen && (
          <Suspense fallback={null}>
            <LazyQuickTranslateModal
              settings={settings}
              monitors={monitors}
              clipboardTriggerSeq={clipboardTriggerSeq}
              handledClipboardSeq={handledClipboardSeq}
              draft={workbenchDraftRef}
              canRelease={workbenchIdleRef}
              onRefreshMonitors={() =>
                void invoke<MonitorInfo[]>("get_monitors_info")
                  .then(setMonitors)
                  .catch(() => {})
              }
              onClose={() => setQuickTranslateOpen(false)}
              onFlash={(msg, ms) => boardRef.current?.flashMessage(msg, ms)}
            />
          </Suspense>
        )}

        {/* On-Demand Lazy Settings Overlay Modal */}
        {settingsSection && (
          <Suspense fallback={null}>
            <LazySettingsModal
              section={settingsSection}
              settings={settings}
              persistedRef={persistedRef}
              warnings={warnings}
              onChangeSection={setSettingsSection}
              onSettingsChange={setSettings}
              onWarningsChange={setWarnings}
              onRecordingChange={setRecordingHotkey}
              onDirtyChange={(busy) => {
                settingsDirtyRef.current = busy;
              }}
              onClose={() => setSettingsSection(null)}
            />
          </Suspense>
        )}
      </div>
    </AssetDragProvider>
  );
};
