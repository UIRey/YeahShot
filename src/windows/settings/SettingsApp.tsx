import "@/lib/appearance";
import { getCurrentWindow } from "@tauri-apps/api/window";
import React, { Suspense, lazy, startTransition, useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  ChevronDown, LayoutGrid, Blend, Copy, Minus, MousePointer2, Square, X,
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

const BoardLibrary=lazy(()=>import("../staged/BoardLibrary").then(m=>({default:m.BoardLibrary})))
const LazyAssetSidebar = lazy(() => import("@/components/workspace/AssetSidebar"));
const LazySettingsModal = lazy(() => import("@/components/settings/SettingsModal"));
const LazyQuickTranslateModal = lazy(() => import("@/components/workspace/QuickTranslateModal"));

type NavigationTarget =
  | "canvas"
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
    boardId?:string;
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

function WindowControls() {
  const [maximized, setMaximized] = useState(false);
  useEffect(() => {
    const win = getCurrentWindow();
    let active = true;
    const sync = () => void win.isMaximized().then(v => {
      if (active) setMaximized(v);
    }).catch(() => {});
    sync();
    const unlisten = win.onResized(sync);
    return () => {
      active = false;
      void unlisten.then(stop => stop()).catch(() => {});
    };
  }, []);

  const button = "grid h-full w-9 place-items-center transition-colors md:w-10";
  const sizeLabel = maximized ? "还原" : "最大化";
  return (
    <div className="flex h-full shrink-0 items-center text-slate-200">
      <span className="mx-1 h-4 w-px bg-current opacity-20" />
      <button title="最小化" aria-label="最小化" className={button+" hover:bg-white/10"}
        onClick={() => void getCurrentWindow().minimize()}><Minus size={14}/></button>
      <button title={sizeLabel} aria-label={sizeLabel} className={button+" hover:bg-white/10"}
        onClick={() => void getCurrentWindow().toggleMaximize()}>
        {maximized ? <Copy size={13}/> : <Square size={12}/>}
      </button>
      <button title="关闭" aria-label="关闭" className={button+" hover:bg-[#c42b1c] hover:text-white"}
        onClick={() => void getCurrentWindow().close()}><X size={15}/></button>
    </div>
  );
}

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
  const [trace,setTrace]=useState(false);
  const [alpha,setAlpha]=useState(100);
  const [alphaOpen,setAlphaOpen]=useState(false);
  const [traceHint,setTraceHint]=useState<string | null>(null);
  const alphaControls = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!alphaOpen) return;
    const outside = (e: Event) => {
      if (!alphaControls.current?.contains(e.target as Node)) setAlphaOpen(false);
    };
    const escape = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.stopPropagation();
      setAlphaOpen(false);
      alphaControls.current?.querySelector("button")?.focus();
    };
    document.addEventListener("pointerdown", outside, true);
    document.addEventListener("focusin", outside);
    document.addEventListener("keydown", escape, true);
    return () => {
      document.removeEventListener("pointerdown", outside, true);
      document.removeEventListener("focusin", outside);
      document.removeEventListener("keydown", escape, true);
    };
  }, [alphaOpen]);
  const immersion = useBoardStore((s) => s.immersion);
  useEffect(()=>{
    const reset=(percent=100)=>{setTrace(false);setAlpha(percent);setAlphaOpen(false);setTraceHint(null);};
    const sub=listen<number>("board-interactive",({payload})=>reset(payload));
    const hide=listen("settings-hidden",()=>{reset();void invoke("board_reference",{percent:100,through:false})});
    return ()=>{for(const p of [sub,hide]) void p.then(f=>f())};
  },[]);
  useEffect(()=>{
    document.body.classList.toggle("ys-trace",trace);
    if (!trace) return;
    let resizeTimer = 0;
    let active = true;
    let includeHint = true;
    // Keep the native window intact until the backdrop has faded out.
    let ready = false;
    const updateClip = () => {
      const stage = document.querySelector("[data-board-stage]")?.getBoundingClientRect();
      if (!ready || !active || !stage) return;
      const physical = (n:number) => Math.round(n * window.devicePixelRatio);
      const rects = Array.from(document.querySelectorAll<HTMLElement>("[data-board-item]"), el => {
        const r = el.getBoundingClientRect();
        return {
          id: el.dataset.boardItem,
          lod: el.querySelector<HTMLImageElement>("img")?.dataset.lod ?? "full",
          radius: physical(el.dataset.boardKind === "text" ? 12 : 4),
          bounds: [r.left,r.top,r.right,r.bottom].map(physical),
          visible: [Math.max(r.left,stage.left), Math.max(r.top,stage.top),
            Math.min(r.right,stage.right), Math.min(r.bottom,stage.bottom)].map(physical),
        };
      }).filter(({visible:[l,t,r,b]}) => r > l && b > t);
      const cancel = (message:string) => {
        if (!active || !document.body.classList.contains("ys-trace")) return;
        void invoke("board_reference",{percent:100,through:false});
        boardRef.current?.flashMessage(message);
      };
      if (!rects.length) {
        cancel("请先将素材移到画板可见区域");
        return;
      }
      const hint = includeHint && document.querySelector("[data-trace-hint]")?.getBoundingClientRect();
      if (hint) {
        const bounds = [hint.left,hint.top,hint.right,hint.bottom].map(physical);
        rects.push({id:"",lod:"hint",radius:physical(12),bounds,visible:bounds});
      }
      void invoke("clip_reference",{rects}).catch(err=>cancel(String(err)));
    };
    const onResize = () => {
      clearTimeout(resizeTimer);
      resizeTimer = window.setTimeout(updateClip, 100);
    };
    const observer = new MutationObserver(onResize);
    const world = document.querySelector("[data-board-world]");
    if (world) observer.observe(world,{subtree:true,childList:true,attributes:true,attributeFilter:["data-lod","style"]});
    window.addEventListener("resize", onResize);
    const initialClip = window.setTimeout(() => {
      ready = true;
      updateClip();
    }, window.matchMedia("(prefers-reduced-motion: reduce)").matches ? 0 : 280);
    const timer = window.setTimeout(() => {
      includeHint = false;
      setTraceHint(null);
      updateClip();
    }, 6000);
    return () => {
      active = false;
      clearTimeout(initialClip);
      clearTimeout(timer);
      clearTimeout(resizeTimer);
      observer.disconnect();
      window.removeEventListener("resize", onResize);
      document.body.classList.remove("ys-trace");
    };
  },[trace]);
  const reference=async(value:number,through=false)=>{
    const percent=Math.max(15,Math.min(100,Math.round(value)));
    setAlpha(percent);
    if (!through) return;
    try{
      const key=await invoke<string>("board_reference",{percent,through});
      if(through){
        setAlphaOpen(false);setTrace(true);
        setTraceHint(key || "");
      }
    }catch(err){setAlpha(alpha);boardRef.current?.flashMessage(String(err))}
  };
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
            .restoreUndoState(saved.boardUndo.past, saved.boardUndo.future, saved.boardUndo.boardId ?? "default");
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
      if (target === "canvas" || target === "board") {
        if (target === "canvas") {
          setAlphaOpen(false);
          setSidebarOpenAnchored(false);
          useBoardStore.getState().setImmersion(false);
        }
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
      if (settingsDirtyRef.current || recordingHotkey || document.querySelector(".boardLibrary form,.boardLibrary[aria-busy=true],.boardCutout")) return;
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
                boardId: boardState.boardId, past: boardState.past.slice(-20),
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
        return true;
      } catch (err) {
        boardRef.current?.flashMessage(String(err), 3200);
        return false;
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
      return addAssetToBoard("history", id, null);
    },
    [addAssetToBoard],
  );

  const handleClickAddClipboard = useCallback(
    (id: string) => {
      void addAssetToBoard("clipboard", id, null);
    },
    [addAssetToBoard],
  );

  const [library,setLibrary]=useState<"side"|"popup"|null>(null)
  const privateBoard=useBoardStore(s=>s.incognito)
  const closeLibrary=useCallback(()=>setLibrary(null),[])
  useEffect(()=>{if(privateBoard||settingsSection||quickTranslateOpen||immersion)setLibrary(null)},[privateBoard,settingsSection,quickTranslateOpen,immersion])
  useEffect(()=>{
    const key=(e:KeyboardEvent)=>{
      if(!e.ctrlKey||e.defaultPrevented||e.key.toLowerCase()!=="k"||e.repeat||privateBoard||settingsSection||quickTranslateOpen||recordingHotkey||boardRef.current?.isBusy())return
      if((e.target as HTMLElement)?.closest?.("input,textarea,[contenteditable=true]"))return
      e.preventDefault();e.stopImmediatePropagation()
      setLibrary(v=>v==="popup"?null:"popup")
    }
    window.addEventListener("keydown",key,true)
    return ()=>window.removeEventListener("keydown",key,true)
  },[privateBoard,settingsSection,quickTranslateOpen,recordingHotkey])
  const handleRailClick = (tab: SidebarTab) => {
    closeLibrary()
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
        <div data-tauri-drag-region className="absolute inset-x-0 top-0 flex h-11 justify-end"><WindowControls /></div>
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

  const modalActive = Boolean(settingsSection) || quickTranslateOpen || library==="popup";

  return (
    <AssetDragProvider
      getDropRect={() => boardRef.current?.getStageRect() ?? null}
      onDropOnCanvas={handleDropAssetOnCanvas}
    >
      <div style={{ "--board-opacity": alpha / 100 } as React.CSSProperties} className="ys-workspace prism-shell-bg relative flex h-screen w-screen flex-col overflow-hidden select-none text-slate-100">
        {traceHint !== null && (
          <div data-trace-hint="" role="status" className="pointer-events-none absolute left-1/2 top-5 z-50 flex -translate-x-1/2 items-center gap-3 whitespace-nowrap rounded-xl border border-white/40 bg-black px-5 py-3 text-sm text-white">
            <MousePointer2 size={20} />
            <div>
              <div className="font-semibold">鼠标穿透已开启</div>
              <div className="mt-1 text-xs">右键托盘图标，选择「恢复画板交互」</div>
            </div>
            {traceHint && <div className="ml-2 flex items-center gap-2">
              <kbd className="rounded-md bg-white px-2 py-1 font-semibold text-black">{traceHint}</kbd>
              恢复
            </div>}
          </div>
        )}
        {!privateBoard&&library==="popup"&&<Suspense fallback={null}><BoardLibrary board={boardRef} side={false} close={closeLibrary}/></Suspense>}
        {/* Unified Top Bar (hidden in Tab immersion mode) */}
        {!immersion && (
          <div
            role="banner"
            data-tauri-drag-region
            className="relative z-30 flex h-11 shrink-0 items-center justify-between border-b border-white/10 bg-slate-900/90 pl-3 backdrop-blur-xl"
          >
            {/* Left: Brand + Current Board Info */}
            <div className="flex min-w-0 items-center gap-2.5 whitespace-nowrap">
              <img
                src={new URL("../../../src-tauri/icons/128x128.png", import.meta.url).href}
                alt=""
                className="ys-logo-dark pointer-events-none size-6 shrink-0"
              />
              <img
                src={new URL("../../../src-tauri/icons/128x128-light.png", import.meta.url).href}
                alt=""
                className="ys-logo-light pointer-events-none size-6 shrink-0"
              />
              <span className="hidden text-xs font-semibold tracking-tight text-slate-100 lg:inline">YeahShot</span>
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
                    if(!privateBoard){setLibrary("popup");return}
                    boardNameSkipBlurRef.current = false;
                    setBoardNameDraft(boardName || "临时收集");
                    setRenamingBoard(true);
                  }}
                  title={privateBoard?"点击重命名画板":"切换画板 (Ctrl+K)"}
                  className="group flex min-w-0 items-center gap-1.5 rounded-lg border border-white/10 bg-white/[0.05] px-2 py-1 text-[11.5px] font-medium text-slate-100 transition hover:border-sky-400/40 hover:bg-white/[0.09]"
                >
                  <span className="max-w-[160px] truncate">{boardName || "临时收集"}</span>
                  {privateBoard?<Pencil size={12}/>:<ChevronDown size={13}/>}
                </button>
              )}
              <span className="rounded-md bg-white/[0.07] px-1.5 py-0.5 font-mono text-[10.5px] text-slate-300">
                {boardItemCount} 张
              </span>
              <span className="hidden rounded-md border border-white/10 bg-white/[0.03] px-1.5 py-0.5 text-[10px] text-slate-400 lg:inline-block">
                {arrangeMode === "auto" ? "自动排列" : "自由排列"}
              </span>
              {settings.incognitoMode && (
                <span className="rounded-md bg-amber-500/20 px-1.5 py-0.5 text-[10px] text-amber-200">
                  无痕
                </span>
              )}
            </div>

            <div data-tauri-drag-region className="h-full min-w-12 flex-1" />
            {/* Right: Board quick controls + Quick Translate + Settings */}
            <div className="flex shrink-0 items-center gap-1">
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

              <div className="relative" ref={alphaControls}>
                <button title="透明度" aria-label="透明度" aria-expanded={alphaOpen}
                  className="grid h-7 w-7 place-items-center rounded-lg hover:bg-white/10"
                  onClick={()=>setAlphaOpen(!alphaOpen)} onDoubleClick={()=>void reference(100)}>
                  <Blend size={15}/>
                </button>
                {alphaOpen && <div className="absolute right-0 top-9 z-50 flex w-56 items-center gap-2 rounded-xl border border-white/15 bg-slate-800 p-3 text-xs text-slate-100 shadow-lg"
                  onWheel={e=>void reference(alpha+(e.deltaY<0?1:-1))}>
                  <input type="range" className="min-w-0 flex-1 accent-sky-500" min="15" max="100" aria-label="调整透明度" value={alpha} onChange={e=>void reference(+e.target.value)}/>
                  <input key={alpha} className="w-11 bg-transparent text-right" aria-label="透明度数值" type="number" min="15" max="100" defaultValue={alpha}
                    onKeyDown={e=>{if(e.key==="Enter")e.currentTarget.blur()}}
                    onBlur={e=>{if (e.target.value && +e.target.value !== alpha) void reference(+e.target.value); else e.target.value=String(alpha)}}/>%
                </div>}
              </div>
              <button disabled={!boardItemCount} type="button" title="穿透" aria-label="穿透" className="grid h-7 w-7 place-items-center rounded-lg hover:bg-white/10"
                onClick={()=>void reference(alpha,true)}><MousePointer2 size={15}/></button>
              <button
                type="button"
                onClick={() => void boardRef.current?.toggleAlwaysOnTop()}
                className={`grid h-7 w-7 place-items-center rounded-lg transition ${
                  alwaysOnTop
                    ? "bg-sky-500/25 text-sky-200 ring-1 ring-sky-400/40"
                    : "text-slate-300 hover:bg-white/10 hover:text-white"
                }`}
                aria-pressed={alwaysOnTop} aria-label="置顶" title={alwaysOnTop ? "取消置顶" : "置顶"}
              >
                <Pin size={15} />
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
                <Languages size={13.5} className="text-slate-300" />
                <span>快译</span>
              </button>

              <button
                type="button"
                onClick={() => {
                  startTransition(() => {
                    setQuickTranslateOpen(false);
                    setSettingsSection((cur) => (cur ? null : "general"));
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
            <WindowControls />
          </div>
        )}

        {/* Main Split Body: Slim Icon Rail + Collapsible Asset Sidebar + Infinite Canvas */}
        <div className="relative flex min-h-0 flex-1 overflow-hidden">
          {/* Left Icon Rail (always compact 44px; hidden in Tab immersion mode) */}
          {!immersion && (
            <nav
              aria-label="素材侧栏切换"
              className="z-30 flex w-11 shrink-0 flex-col items-center gap-1.5 border-r border-white/10 bg-slate-900/95 py-2.5"
            >
              {!privateBoard&&<button title="整理画板" aria-label="整理画板" aria-pressed={library==="side"} className="grid h-9 w-9 place-items-center rounded-xl text-slate-300 hover:bg-white/10 aria-pressed:bg-sky-500/20 aria-pressed:text-sky-200" onClick={()=>{setSidebarOpenAnchored(false);setLibrary(v=>v==="side"?null:"side")}}><LayoutGrid size={16}/></button>}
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
          {!immersion&&!privateBoard&&library==="side"&&<Suspense fallback={null}><BoardLibrary board={boardRef} side close={closeLibrary}/></Suspense>}
          {!immersion && library!=="side" && sidebarOpen && (
            <Suspense
              fallback={
                <aside
                  style={{ width: sidebarWidth }}
                  className="flex h-full shrink-0 items-center justify-center border-r border-white/10 bg-slate-900/90 text-xs text-slate-400"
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
