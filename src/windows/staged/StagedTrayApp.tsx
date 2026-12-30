import React, { useCallback, useEffect, useImperativeHandle, useLayoutEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { ask, open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";
import {
  AlignCenterHorizontal,
  AlignCenterVertical,
  AlignEndHorizontal,
  AlignEndVertical,
  AlignStartHorizontal,
  AlignStartVertical,
  Camera,
  Check,
  ChevronDown,
  ClipboardPaste,
  Columns2,
  Copy,
  Crop,
  Download,
  ExternalLink,
  Eye,
  EyeOff,
  FolderDown,
  Grid2x2,
  Group,
  History,
  ImagePlus,
  Languages,
  LayoutGrid,
  Layers,
  Loader2,
  Maximize2,
  Minus,
  MoreHorizontal,
  Pencil,
  Pin,
  Plus,
  Rows2,
  ScanText,
  Scissors,
  Sparkles,
  Square,
  StickyNote,
  Trash2,
  Undo2,
  Ungroup,
  X,
} from "lucide-react";
import type { BoardItem, BoardStateDto, BoardViewport } from "@/lib/types";
import { useCaptureHotkeys } from "@/lib/useCaptureHotkeys";
import {
  computeFitViewport,
  computeSnap,
  getBoundingBox,
  type AlignKind,
  type ArrangeKind,
  type SnapGuide,
} from "./boardLayout";
import { captureDataTransferSync, resolveDropPayloads, fileToPayload } from "./boardDrop";
import {
  BoardItemCard,
  getBoardMediaUrl,
  type BoardLodTier,
  type ResizeCorner,
} from "./BoardItemCard";
import { useBoardStore } from "./boardStore";
import { CollageModal, type CollageMode } from "./CollageModal";

function getBoardImageUrl(id: string, lod: BoardLodTier = "full"): string {
  return getBoardMediaUrl(id, lod);
}

type OpenMenu =
  | null
  | "more"
  | "add"
  | "collage"
  | "save"
  | "arrange"
  | "align"
  | "singleMore";

function importMessage(dto:Pick<BoardStateDto,"importReport">, fallback:string) {
  const report=dto.importReport;
  if (!report) return fallback;
  return [`已添加 ${report.added} 项`, report.skipped && `跳过 ${report.skipped} 项`,
    report.truncated && "仅处理前 24 项"].filter(Boolean).join(" · ");
}

function boardScope() {
  const { generation, boardId, incognito } = useBoardStore.getState();
  return (dto?:BoardStateDto) => {
    const current = useBoardStore.getState();
    return current.generation === generation && current.incognito === incognito &&
      current.boardId === boardId && (!dto || ((dto.boardId ?? "default") === boardId && dto.incognito === incognito));
  };
}

const BoardCutout=React.lazy(()=>import("./BoardCutout"))
export interface BoardHandle {
  getStageRect: () => DOMRect | null;
  screenToWorld: (clientX: number, clientY: number) => { x: number; y: number } | null;
  getViewportCenterWorld: () => { x: number; y: number } | null;
  compensateSidebarDelta: (deltaPx: number) => void;
  persistNow: () => Promise<void>;
  isBusy: () => boolean;
  toggleAlwaysOnTop: () => Promise<void>;
  toggleHideOnCapture: () => Promise<void>;
  toggleGrid: () => void;
  clearBoard: () => Promise<void>;
  fitAll: () => void;
  undo: () => void;
  redo: () => void;
  addFiles: () => Promise<void>;
  flashMessage: (msg: string, ms?: number) => void;
}

export interface StagedTrayAppProps {
  embedded?: boolean;
  boardRef?: React.Ref<BoardHandle>;
  shortcutsDisabled?: boolean;
  dropHighlight?: boolean;
}

export const StagedTrayApp: React.FC<StagedTrayAppProps> = ({
  embedded = false,
  boardRef,
  shortcutsDisabled = false,
  dropHighlight = false,
}) => {
  useCaptureHotkeys(embedded);

  const items = useBoardStore((s) => s.items);
  const groups = useBoardStore((s) => s.groups);
  const viewport = useBoardStore((s) => s.viewport);
  const arrangeMode = useBoardStore((s) => s.arrangeMode);
  const showGrid = useBoardStore((s) => s.showGrid);
  const alwaysOnTop = useBoardStore((s) => s.alwaysOnTop);
  const hideOnCapture = useBoardStore((s) => s.hideOnCapture);
  const incognito = useBoardStore((s) => s.incognito);
  const maxItems = useBoardStore((s) => s.maxItems);
  const selectedIds = useBoardStore((s) => s.selectedIds);
  const immersion = useBoardStore((s) => s.immersion);
  const recentIds = useBoardStore((s) => s.recentIds);
  const focusedItemId = useBoardStore((s) => s.focusedItemId);
  const canUndo = useBoardStore((s) => s.past.length > 0);

  const stageRef = useRef<HTMLDivElement>(null);
  const worldRef = useRef<HTMLDivElement>(null);
  const zoomBadgeRef = useRef<HTMLButtonElement>(null);
  const vpRef = useRef<BoardViewport>(viewport);
  const committedVpRef = useRef<BoardViewport>(viewport);
  const wheelSettleTimerRef = useRef<number | null>(null);
  const hasFitOnceRef = useRef(false);
  const saveTimerRef = useRef<number | null>(null);
  const spaceDownRef = useRef(false);
  const activePointerOpRef = useRef(false);
  const panAhead = useRef({ x: 0, y: 0 });

  const [stageSize, setStageSize] = useState<{ w: number; h: number }>({ w: 960, h: 640 });
  const [docHidden, setDocHidden] = useState(
    typeof document !== "undefined" ? document.hidden : false,
  );
  const [spacePressed, setSpacePressed] = useState(false);
  const [hoveredId, setHoveredId] = useState<string | null>(null);
  const [editingTextId, setEditingTextId] = useState<string | null>(null);
  const [openMenu, setOpenMenu] = useState<OpenMenu>(null);
  const [contextMenu, setContextMenu] = useState<{
    x: number;
    y: number;
    worldX: number;
    worldY: number;
    itemId: string | null;
  } | null>(null);
  const [translatingTextId, setTranslatingTextId] = useState<string | null>(null);
  const [feedback, setFeedback] = useState<string | null>(null);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [busyBatch, setBusyBatch] = useState(false);
  const [isMaximized, setIsMaximized] = useState(false);
  const [dropActive, setDropActive] = useState(false);
  const [snapGuides, setSnapGuides] = useState<SnapGuide[]>([]);
  const [marquee, setMarquee] = useState<{
    x1: number;
    y1: number;
    x2: number;
    y2: number;
  } | null>(null);
  const collageBusy = useRef(false);
  const collageTrigger = useRef<HTMLButtonElement>(null);
  const saveTrigger = useRef<HTMLButtonElement>(null);
  // Even the largest tile fits within the 360 × 270 preview canvas.
  const previewCollageImage = useCallback((id: string) => getBoardImageUrl(id, "low"), []);
  const [collageModal, setCollageModal] = useState<{
    origin: { boardId: string; incognito: boolean };
    items: BoardItem[];
    mode: CollageMode;
  } | null>(null);

  const selectedSet = useMemo(() => new Set(selectedIds), [selectedIds]);
  const selectedItems = useMemo(
    () => items.filter((i) => selectedSet.has(i.id)),
    [items, selectedSet],
  );
  const singleSelected = selectedItems.length === 1 ? selectedItems[0] : null;
  const recentSet = useMemo(() => new Set(recentIds), [recentIds]);

  const flash = useCallback((msg: string, ms = 2200) => {
    setFeedback(msg);
    window.setTimeout(() => setFeedback((cur) => (cur === msg ? null : cur)), ms);
  }, []);

  // Hybrid GPU Gesture + Crisp Screen-Space Raster:
  // During active wheel-zoom or pan, apply an exact GPU delta transform relative to the last committed
  // screen-space layout (`committedVpRef`) at 60/120fps without triggering React re-renders.
  // On settle, commit `viewport` and reset transform to `none` synchronously in `useLayoutEffect`,
  // so Chromium rasterizes every <img>, GIF, and text card at 1:1 native physical resolution with ZERO blur!
  const applyDomViewport = useCallback((vp: BoardViewport) => {
    vpRef.current = vp;
    if (zoomBadgeRef.current) {
      zoomBadgeRef.current.textContent = `${Math.round(vp.zoom * 100)}%`;
    }
    const world = worldRef.current;
    if (!world) return;
    const base = committedVpRef.current;
    const ds = vp.zoom / Math.max(0.01, base.zoom);
    const tx = vp.panX - base.panX * ds;
    const ty = vp.panY - base.panY * ds;
    if (Math.abs(ds - 1) > 1e-4 || Math.abs(tx) > 0.25 || Math.abs(ty) > 0.25) {
      world.style.willChange = "transform";
      world.style.transform = `translate3d(${tx}px, ${ty}px, 0) scale(${ds})`;
    } else {
      world.style.transform = "";
      world.style.willChange = "auto";
    }
  }, []);

  useLayoutEffect(() => {
    committedVpRef.current = viewport;
    vpRef.current = viewport;
    if (worldRef.current) {
      worldRef.current.style.transform = "";
      worldRef.current.style.willChange = "auto";
    }
    if (zoomBadgeRef.current) {
      zoomBadgeRef.current.textContent = `${Math.round(viewport.zoom * 100)}%`;
    }
  }, [viewport]);

  const [loadFailed, setLoadFailed] = useState(false);
  const [saveFailed, setSaveFailed] = useState(false);
  const persistNow = useCallback(async () => {
    if (saveTimerRef.current !== null) {
      window.clearTimeout(saveTimerRef.current);
      saveTimerRef.current = null;
    }
    const s = useBoardStore.getState();
    try {
      await invoke("save_board_layout", {
        patch: {
          boardId:s.boardId, incognito: s.incognito,
          items: s.items,
          groups: s.groups,
          viewport: vpRef.current,
          arrangeMode: s.arrangeMode,
          showGrid: s.showGrid,
          alwaysOnTop: s.alwaysOnTop,
          hideOnCapture: s.hideOnCapture,
        },
      });
      setSaveFailed(false);
    } catch (error) {
      if (s.incognito === useBoardStore.getState().incognito && s.boardId===useBoardStore.getState().boardId) setSaveFailed(true);
      throw error;
    }
  }, []);

  const schedulePersist = useCallback(() => {
    if (saveTimerRef.current !== null) window.clearTimeout(saveTimerRef.current);
    saveTimerRef.current = window.setTimeout(() => {
      void persistNow().catch(() => {});
    }, 280);
  }, [persistNow]);

  const fitAll = useCallback(
    (targetItems?: BoardItem[], maxZoom = 1.35) => {
      const el = stageRef.current;
      const list = targetItems ?? useBoardStore.getState().items;
      if (!el) return;
      const vp = computeFitViewport(list, el.clientWidth, el.clientHeight, 76, maxZoom);
      applyDomViewport(vp);
      useBoardStore.getState().setViewport(vp);
      useBoardStore.getState().setFocusedReturn(null, null);
      schedulePersist();
    },
    [applyDomViewport, schedulePersist],
  );

  // Initial hydrate & live backend event subscription
  useEffect(() => {
    let alive = true;
    void invoke<BoardStateDto>("get_board_state")
      .then((dto) => {
        if (!alive || !dto || !Array.isArray(dto.items)) return;
        setLoadFailed(!!dto.loadFailed);
        setSaveFailed(!!dto.saveFailed);
        useBoardStore.getState().hydrate(dto, false);
        if (
          !hasFitOnceRef.current &&
          dto.items.length > 0 &&
          dto.viewport.panX === 0 &&
          dto.viewport.panY === 0 &&
          dto.viewport.zoom === 1
        ) {
          hasFitOnceRef.current = true;
          requestAnimationFrame(() => fitAll(dto.items));
        } else {
          hasFitOnceRef.current = true;
        }
      })
      .catch(() => {});

    const safeSub = <T,>(name: string, cb: (ev: { payload: T }) => void) => {
      try {
        return listen<T>(name, cb).catch(() => () => {});
      } catch {
        return Promise.resolve(() => {});
      }
    };

    const unlistenState = safeSub<BoardStateDto>("board-state-updated", (ev) => {
      if (!alive) return;
      const current = useBoardStore.getState();
      if (current.incognito !== ev.payload.incognito || current.boardId!==ev.payload.boardId) {
        if (saveTimerRef.current !== null) window.clearTimeout(saveTimerRef.current);
        if (wheelSettleTimerRef.current !== null) window.clearTimeout(wheelSettleTimerRef.current);
        setSaveFailed(false);
        setEditingTextId(null);
        setCollageModal(null);
      }
      setLoadFailed(!!ev.payload.loadFailed);
      setSaveFailed(!!ev.payload.saveFailed);
      const hadItems = current.items.length;
      useBoardStore.getState().hydrate(ev.payload, true);
      if (current.boardId===ev.payload.boardId && hadItems === 0 && ev.payload.items.length > 0) {
        requestAnimationFrame(() => fitAll(ev.payload.items));
      }
    });

    const unlistenSessionAdded = safeSub<number>("board-session-added", (ev) => {
      if (!alive) return;
      const n = Number(ev.payload) || 0;
      if (n > 0) flash(`已收集 +${n} 张新素材到画板`, 2600);
    });

    // Track stage dimensions for viewport culling (unloads off-screen <img> bitmaps)
    let ro: ResizeObserver | null = null;
    if (stageRef.current && typeof ResizeObserver !== "undefined") {
      const updateSize = () => {
        if (!stageRef.current) return;
        const w = stageRef.current.clientWidth;
        const h = stageRef.current.clientHeight;
        if (w > 0 && h > 0) setStageSize((p) => (p.w === w && p.h === h ? p : { w, h }));
      };
      updateSize();
      ro = new ResizeObserver(updateSize);
      ro.observe(stageRef.current);
    }

    const onVis = () => setDocHidden(document.hidden);
    document.addEventListener("visibilitychange", onVis);

    // Prevent WebView2 from ever navigating away if a file/URL is dropped outside the drop zone
    const preventNav = (e: DragEvent) => {
      if (!e.defaultPrevented) e.preventDefault();
    };
    window.addEventListener("dragover", preventNav);
    window.addEventListener("drop", preventNav);

    // Fallback Tauri native drag-and-drop listener (active only if dragDropEnabled were re-enabled)
    let unlistenDrop: Promise<() => void> = Promise.resolve(() => {});
    try {
      unlistenDrop = getCurrentWebview().onDragDropEvent((ev) => {
        if (!alive || document.querySelector(".boardCutout, dialog:modal")) return;
        if (ev.payload.type === "enter" || ev.payload.type === "over") {
          setDropActive(true);
        } else if (ev.payload.type === "leave") {
          setDropActive(false);
        } else if (ev.payload.type === "drop") {
          setDropActive(false);
          if (!ev.payload.paths.length) return;
          const el = stageRef.current;
          const vp = vpRef.current;
          const wx = el ? (el.clientWidth * 0.5 - vp.panX) / vp.zoom : 0;
          const wy = el ? (el.clientHeight * 0.5 - vp.panY) / vp.zoom : 0;
          const active = boardScope();
          void invoke<BoardStateDto>("add_external_images_to_board", {
            paths: ev.payload.paths,
            anchorX: wx,
            anchorY: wy,
          })
            .then((dto) => {
              if (!active(dto)) return;
              useBoardStore.getState().hydrate(dto, true);
              flash(importMessage(dto,"已添加素材到画板"));
            })
            .catch((e) => flash(String(e)));
        }
      });
    } catch {
      // Non-Tauri headless preview environment
    }

    return () => {
      alive = false;
      if (wheelSettleTimerRef.current !== null) {
        window.clearTimeout(wheelSettleTimerRef.current);
      }
      ro?.disconnect();
      document.removeEventListener("visibilitychange", onVis);
      window.removeEventListener("dragover", preventNav);
      window.removeEventListener("drop", preventNav);
      void unlistenState.then((f) => f());
      void unlistenSessionAdded.then((f) => f());
      void unlistenDrop.then((f) => f());
    };
  }, [fitAll, flash]);

  // Universal HTML5 Drag-and-Drop handler on the Infinite Canvas:
  // accepts local files & folders (Explorer), webpage images & GIFs (Chrome/Edge/Firefox),
  // webpage links, and dragged text from any application, dropping at exact cursor world coords!
  const handleStageDragOver = useCallback((e: React.DragEvent<HTMLDivElement>) => {
    e.preventDefault();
    e.stopPropagation();
    if (e.dataTransfer) {
      e.dataTransfer.dropEffect = "copy";
    }
    setDropActive(true);
  }, []);

  const handleStageDragLeave = useCallback((e: React.DragEvent<HTMLDivElement>) => {
    const next = e.relatedTarget as Node | null;
    if (next && stageRef.current?.contains(next)) return;
    setDropActive(false);
  }, []);

  const handleStageDrop = useCallback(
    async (e: React.DragEvent<HTMLDivElement>) => {
      e.preventDefault();
      e.stopPropagation();
      setDropActive(false);
      if (!e.dataTransfer) return;

      const active = boardScope();
      const captured = captureDataTransferSync(e.dataTransfer);
      const rect = stageRef.current?.getBoundingClientRect();
      const vp = vpRef.current;
      const z = vp.zoom > 0.01 ? vp.zoom : 1;
      const baseWx = rect ? (e.clientX - rect.left - vp.panX) / z : 0;
      const baseWy = rect ? (e.clientY - rect.top - vp.panY) / z : 0;

      const { payloads, folderName, truncated } = await resolveDropPayloads(captured);
      if (!active()) return;
      if (!payloads.length) {
        flash("未识别到可放入画板的图片、动图或文字");
        return;
      }

      if (payloads.some((p) => p.type === "url")) {
        flash("正在导入网页内容…", 4000);
      }

      const board = useBoardStore.getState();
      const room = Math.max(0,board.maxItems-board.items.length);
      if (payloads.length > room) {
        flash(`画板还可添加 ${room} 项，本次未导入`);
        return;
      }
      let added = 0;
      let lastErr: string | null = null;
      const cols = payloads.length > 3 ? Math.ceil(Math.sqrt(payloads.length)) : payloads.length;

      for (let idx = 0; idx < payloads.length; idx++) {
        if (!active()) return;
        const entry = payloads[idx];
        const ax = baseWx + (added % cols) * 384;
        const ay = baseWy + Math.floor(added / cols) * 384;
        try {
          const p = entry.type === "file" ? await fileToPayload(entry.file) : entry;
          if (!active()) return;
          if (!p) {
            lastErr = "文件为空、过大或无法读取";
            continue;
          }
          let dto: BoardStateDto;
          if (p.type === "media") {
            dto = await invoke<BoardStateDto>("add_media_bytes_to_board", {
              name: p.name ?? null,
              mime: p.mime ?? null,
              base64Data: p.base64,
              anchorX: ax,
              anchorY: ay,
            });
          } else if (p.type === "url") {
            dto = await invoke<BoardStateDto>("add_url_to_board", {
              url: p.url,
              referer: p.referer ?? null,
              altText: p.alt ?? null,
              anchorX: ax,
              anchorY: ay,
            });
          } else {
            dto = await invoke<BoardStateDto>("add_text_to_board", {
              text: p.text,
              secondary: null,
              style: null,
              sourceLabel: p.sourceLabel ?? null,
              anchorX: ax,
              anchorY: ay,
            });
          }
          if (!active(dto)) return;
          useBoardStore.getState().hydrate(dto, true);
          added++;
        } catch (err) {
          lastErr = String(err);
        }
      }

      if (!active()) return;
      if (added > 0) {
        if (lastErr || truncated) {
          flash(importMessage({importReport:{added,skipped:payloads.length-added,truncated:!!truncated}},""),3200);
        } else if (folderName) {
          flash(`已从文件夹「${folderName}」导入 ${added} 项素材`);
        } else if (added === 1) {
          const single = payloads[0];
          flash(
            single.type === "text"
              ? "已添加文字块到画板"
              : single.type === "url"
                ? "已从网页导入到画板"
                : "已添加到画板",
          );
        } else {
          flash(`已添加 ${added} 项素材到画板`);
        }
      } else if (lastErr) {
        flash(lastErr, 3200);
      }
    },
    [flash],
  );

  // Auto-clear drop-in glow tag after 900ms
  useEffect(() => {
    if (!recentIds.length) return;
    const ids = [...recentIds];
    const t = window.setTimeout(() => useBoardStore.getState().clearRecent(ids), 900);
    return () => window.clearTimeout(t);
  }, [recentIds]);

  // Actions
  const handleAddFiles = useCallback(async () => {
    setOpenMenu(null);
    const active = boardScope();
    const picked = await openDialog({
      multiple: true,
      filters: [
        {
          name: "图片、动图与文本",
          extensions: ["png", "jpg", "jpeg", "webp", "bmp", "gif", "txt", "md", "json"],
        },
      ],
    });
    if (!picked || !active()) return;
    const paths = Array.isArray(picked) ? picked : [picked];
    if (!paths.length) return;
    try {
      const dto = await invoke<BoardStateDto>("add_external_images_to_board", {
        paths,
        anchorX: null,
        anchorY: null,
      });
      if (!active(dto)) return;
      useBoardStore.getState().hydrate(dto, true);
      flash(importMessage(dto,"已添加素材"));
    } catch (err) {
      flash(String(err));
    }
  }, [flash]);

  const handleCreateTextBlock = useCallback(
    async (anchor?: { x: number; y: number }) => {
      setOpenMenu(null);
      setContextMenu(null);
      const el = stageRef.current;
      const vp = vpRef.current;
      const wx = anchor ? anchor.x : el ? (el.clientWidth * 0.5 - vp.panX) / vp.zoom : 0;
      const wy = anchor ? anchor.y : el ? (el.clientHeight * 0.5 - vp.panY) / vp.zoom : 0;
      try {
        const prevIds = new Set(useBoardStore.getState().items.map((i) => i.id));
        const dto = await invoke<BoardStateDto>("add_text_to_board", {
          text: "双击编辑文字内容…",
          secondary: null,
          style: "note",
          sourceLabel: "文字块",
          anchorX: wx,
          anchorY: wy,
        });
        useBoardStore.getState().hydrate(dto, true);
        const created = dto.items.find((i) => !prevIds.has(i.id));
        if (created) {
          useBoardStore.getState().setSelectedIds([created.id]);
          setEditingTextId(created.id);
        }
      } catch (err) {
        flash(String(err));
      }
    },
    [flash],
  );

  const handleTranslateTextCard = useCallback(
    async (item: BoardItem) => {
      const source = (
        item.textStyle === "translate" && item.textSecondary
          ? item.textSecondary
          : item.textContent || ""
      ).trim();
      if (!source || translatingTextId) return;
      const {boardId, incognito} = useBoardStore.getState();
      setContextMenu(null);
      setTranslatingTextId(item.id);
      try {
        const res = await invoke<{
          translatedText: string;
          engineLabel: string;
        }>("translate_plain_text", {
          text: source,
          targetLang: "auto",
          promptTemplateId: "general",
          useLlm: false,
        });
        const translated = (res?.translatedText || "").trim();
        if (!translated) {
          flash("未获取到译文");
          return;
        }
        const result = useBoardStore.getState().applyTranslation({boardId, incognito}, item, source, translated, res.engineLabel);
        if (result === "gone") return;
        if (result === "changed") {
          flash("文字已更改，请重新翻译");
          return;
        }
        schedulePersist();
        flash("已翻译");
      } catch (err) {
        const current = useBoardStore.getState();
        if (current.boardId === boardId && current.incognito === incognito) flash(String(err), 3200);
      } finally {
        setTranslatingTextId(null);
      }
    },
    [flash, schedulePersist, translatingTextId],
  );

  const handleCommitTextEdit = useCallback(
    (id: string, nextText: string) => {
      setEditingTextId(null);
      const cleaned = nextText.trim();
      const curItem = useBoardStore.getState().items.find((i) => i.id === id);
      if (!curItem || cleaned === (curItem.textContent ?? "")) return;
      if (!cleaned) return;
      useBoardStore.getState().pushUndoSnapshot();
      useBoardStore.getState().updateItemsLive(
        (list) => list.map((it) => (it.id === id ? { ...it, textContent: cleaned } : it)),
        false,
      );
      schedulePersist();
    },
    [schedulePersist],
  );

  const handlePasteClipboard = useCallback(
    async (anchor?: { x: number; y: number }) => {
      setOpenMenu(null);
      setContextMenu(null);
      try {
        const el = stageRef.current;
        const vp = vpRef.current;
        const wx = anchor ? anchor.x : el ? (el.clientWidth * 0.5 - vp.panX) / vp.zoom : null;
        const wy = anchor ? anchor.y : el ? (el.clientHeight * 0.5 - vp.panY) / vp.zoom : null;
        const active = boardScope();
        const dto = await invoke<BoardStateDto>("paste_clipboard_to_board", {
          anchorX: wx,
          anchorY: wy,
        });
        if (!active(dto)) return;
        useBoardStore.getState().hydrate(dto, true);
        flash(importMessage(dto,"已粘贴剪贴板内容到画板"));
      } catch (err) {
        flash(String(err));
      }
    },
    [flash],
  );

  const removing = useRef(false);
  const removeItems = useCallback(async (clear:boolean) => {
    if (removing.current) return;
    const {items, selectedIds, boardId, boardName, incognito} = useBoardStore.getState();
    const ids = clear ? items.map(i=>i.id) : selectedIds;
    if (!ids.length) return;
    const active = boardScope();
    removing.current = true;
    setOpenMenu(null);
    setContextMenu(null);
    try {
      if (clear && !await ask(`清空「${boardName}」中的 ${ids.length} 项素材？此操作无法撤销。`,
          {title:"清空画板",kind:"warning",okLabel:"清空",cancelLabel:"取消"})) return;
      if (!active()) return;
      await persistNow();
      if (!active()) return;
      const dto = await invoke<BoardStateDto>(clear ? "clear_board" : "remove_board_items", {boardId,incognito,ids});
      // The update event may already have arrived, followed by another import.
      // Never replay the older removal response over those newer cards.
      const current = useBoardStore.getState();
      if (current.boardId !== boardId || current.incognito !== incognito) return;
      const removed = new Set(ids);
      if (current.items.some(item=>removed.has(item.id))) {
        if (!active(dto)) return;
        current.hydrate(dto, false);
      }
      flash(clear ? "画板已清空" : `已移除 ${ids.length} 项素材`);
    } catch (error) {
      if (active()) flash(String(error));
    } finally {
      removing.current = false;
    }
  }, [flash,persistNow]);
  const handleRemoveSelected = useCallback(()=>removeItems(false),[removeItems]);

  const handleCopySingle = useCallback(
    async (id: string) => {
      try {
        const msg = await invoke<string>("copy_board_item", { id });
        setCopiedId(id);
        flash(msg);
        window.setTimeout(() => setCopiedId((p) => (p === id ? null : p)), 1200);
      } catch (err) {
        flash(String(err));
      }
    },
    [flash],
  );

  const handleSaveSingle = useCallback(
    async (id: string, saveAs: boolean) => {
      setOpenMenu(null);
      const active = boardScope();
      const { boardId, incognito, items } = useBoardStore.getState();
      const origin = { boardId, incognito };
      try {
        const item = items.find((i) => i.id === id);
        let customPath: string | null = null;
        if (saveAs) {
          const isGif = item?.kind === "gif";
          const isText = item?.kind === "text";
          const picked = await saveDialog({
            defaultPath: isText
              ? `YeahShot_Note_${Date.now()}.txt`
              : isGif
                ? `YeahShot_Board_${Date.now()}.gif`
                : `YeahShot_Board_${Date.now()}.png`,
            filters: isText
              ? [{ name: "文本文件", extensions: ["txt", "md"] }]
              : isGif
                ? [{ name: "GIF 动图", extensions: ["gif"] }]
                : [{ name: "PNG 图像", extensions: ["png"] }],
          });
          if (!picked || !active()) return;
          customPath = picked;
        }
        await invoke<string>("save_board_item", { id, customPath, origin });
        if (active()) flash(saveAs ? "已另存文件" : "已保存到默认目录");
      } catch (err) {
        if (active()) flash(String(err));
      }
    },
    [flash],
  );

  const handleSaveBatch = useCallback(
    async (ids: string[], view: boolean) => {
      setOpenMenu(null);
      if (busyBatch) return;
      setBusyBatch(true);
      const active = boardScope();
      const { boardId, incognito, items } = useBoardStore.getState();
      const origin = { boardId, incognito };
      try {
        const targets = ids.length ? ids : items.map((item) => item.id);
        if (!targets.length) return;
        const res = await invoke<{
          saved: number;
          failed: string[];
          notIndexed?: number;
          viewError?: string | null;
        }>("save_board_items", { ids: targets, view, origin });
        if (!active()) return;
        const messages = [`已保存 ${res.saved} 项`];
        if (res.failed.length) messages.push(`${res.failed.length} 项失败（${res.failed[0]}）`);
        if (res.notIndexed) messages.push(`其中 ${res.notIndexed} 张图片未记入历史`);
        if (res.viewError) messages.push(`无法打开文件夹（${res.viewError}）`);
        if (messages.length > 1) flash(messages.join("，"), 5500);
        else if (!view) flash(messages[0] + "到默认目录");
      } catch (err) {
        if (active()) flash(String(err));
      } finally {
        setBusyBatch(false);
      }
    },
    [busyBatch, flash],
  );

  const handlePinSingle = useCallback(
    async (id: string) => {
      try {
        await invoke("pin_board_item", { id });
        flash("已钉选到桌面");
      } catch (err) {
        flash(String(err));
      }
    },
    [flash],
  );

  const [cutout,setCutout]=useState<{ids:string[],boardId:string,privateMode:boolean,crop:boolean}|null>(null)
  const closeCutout=useCallback(()=>setCutout(null),[])
  const handleCutout = useCallback(async (id: string|string[], crop = false) => {
    setContextMenu(null);setOpenMenu(null)
    const state=useBoardStore.getState()
    try{
      await persistNow()
      setCutout({crop,ids:Array.isArray(id)?id:[id],boardId:state.boardId,privateMode:state.incognito})
    }catch(err){flash(String(err))}
  },[persistNow,flash])
  const applyCutout=async(id:string,replace:boolean,selection:string[]=[id])=>{
    const dto=await invoke<BoardStateDto>("get_board_state")
    const state=useBoardStore.getState()
    if(!cutout||dto.boardId!==cutout.boardId||dto.incognito!==cutout.privateMode)return
    if(state.boardId!==dto.boardId||state.incognito!==dto.incognito)return
    if(replace)state.pushUndoSnapshot()
    state.hydrate(dto,false)
    state.setSelectedIds(selection)
    state.setFocusedReturn(null,null)
    const item=dto.items.find(i=>i.id===id), stage=stageRef.current
    if(!stage||!item)return
    const vp={...vpRef.current}
    const reveal=(pos:number,size:number,limit:number,pan:number)=>{
      const a=pos*vp.zoom+pan,w=size*vp.zoom
      return a>=0&&a+w<=limit?pan:Math.round((limit-w)/2-pos*vp.zoom)
    }
    vp.panX=reveal(item.x,item.displayW,stage.clientWidth,vp.panX)
    vp.panY=reveal(item.y,item.displayH,stage.clientHeight-80,vp.panY)
    vpRef.current=vp;state.setViewport(vp);schedulePersist()
  }

  const handleOcrSingle = useCallback(
    async (id: string, translate: boolean) => {
      try {
        await invoke("ocr_board_item", { id, translate });
      } catch (err) {
        flash(String(err));
      }
    },
    [flash],
  );

  const handleHideBoard = useCallback(async () => {
    try { await persistNow(); } catch { return; }
    await invoke("hide_board");
  }, [persistNow]);

  const handleClearBoard = useCallback(()=>removeItems(true),[removeItems]);

  const handleToggleAlwaysOnTop = useCallback(async () => {
    const next = !useBoardStore.getState().alwaysOnTop;
    useBoardStore.getState().setAlwaysOnTop(next);
    await invoke("set_board_always_on_top", { onTop: next });
    flash(next ? "已置顶画板" : "已取消置顶");
  }, [flash]);

  const handleToggleHideOnCapture = useCallback(async () => {
    const next = !useBoardStore.getState().hideOnCapture;
    useBoardStore.getState().setHideOnCapture(next);
    await invoke("set_board_hide_on_capture", { hide: next });
    flash(next ? "截图时将自动隐藏画板" : "截图时保持显示画板");
  }, [flash]);

  const zoomAtPoint = useCallback(
    (factor: number, sx: number, sy: number, immediate = false) => {
      const cur = vpRef.current;
      const nextZoom = Math.max(0.1, Math.min(8.0, cur.zoom * factor));
      const ratio = nextZoom / cur.zoom;
      const nextVp: BoardViewport = {
        zoom: nextZoom,
        panX: sx - (sx - cur.panX) * ratio,
        panY: sy - (sy - cur.panY) * ratio,
      };
      applyDomViewport(nextVp);
      if (wheelSettleTimerRef.current !== null) {
        window.clearTimeout(wheelSettleTimerRef.current);
        wheelSettleTimerRef.current = null;
      }
      const commit = () => {
        wheelSettleTimerRef.current = null;
        useBoardStore.getState().setViewport(vpRef.current);
        useBoardStore.getState().setFocusedReturn(null, null);
        schedulePersist();
      };
      if (immediate) {
        commit();
      } else {
        // Settle after 85ms: bakes GPU delta into crisp 1:1 native raster boxes & updates 3-tier LOD!
        wheelSettleTimerRef.current = window.setTimeout(commit, 85);
      }
    },
    [applyDomViewport, schedulePersist],
  );

  const zoomCenter = useCallback(
    (factor: number) => {
      const el = stageRef.current;
      if (!el) return;
      zoomAtPoint(factor, el.clientWidth * 0.5, el.clientHeight * 0.5, true);
    },
    [zoomAtPoint],
  );

  const resetZoom100 = useCallback(() => {
    const el = stageRef.current;
    if (!el) return;
    if (wheelSettleTimerRef.current !== null) {
      window.clearTimeout(wheelSettleTimerRef.current);
      wheelSettleTimerRef.current = null;
    }
    const cur = vpRef.current;
    const cx = el.clientWidth * 0.5;
    const cy = el.clientHeight * 0.5;
    const wx = (cx - cur.panX) / cur.zoom;
    const wy = (cy - cur.panY) / cur.zoom;
    const nextVp: BoardViewport = { zoom: 1, panX: cx - wx, panY: cy - wy };
    applyDomViewport(nextVp);
    useBoardStore.getState().setViewport(nextVp);
    schedulePersist();
  }, [applyDomViewport, schedulePersist]);

  // Double-click item: text cards enter inline editing; images/GIFs focus zoom & toggle back!
  const handleDoubleClickItem = useCallback(
    (item: BoardItem) => {
      if (item.kind === "text") {
        useBoardStore.getState().setSelectedIds([item.id]);
        setEditingTextId(item.id);
        return;
      }
      const el = stageRef.current;
      if (!el) return;
      const s = useBoardStore.getState();
      if (s.focusedItemId === item.id && s.preFocusViewport) {
        const back = s.preFocusViewport;
        applyDomViewport(back);
        s.setViewport(back);
        s.setFocusedReturn(null, null);
        schedulePersist();
        return;
      }
      const saved = { ...vpRef.current };
      const targetVp = computeFitViewport([item], el.clientWidth, el.clientHeight, 64, 4.0);
      applyDomViewport(targetVp);
      s.setViewport(targetVp);
      s.setFocusedReturn(item.id, saved);
      s.setSelectedIds([item.id]);
      schedulePersist();
    },
    [applyDomViewport, schedulePersist],
  );

  useEffect(()=>{
    if (!items.length) return;
    const ids=items.map(item=>item.id);
    const active = boardScope();
    const selection = useBoardStore.getState().selectedIds;
    let cancelled = false;
    void invoke<string|null>("take_board_focus",{ids}).then(id=>{
      if(!id)return;
      requestAnimationFrame(()=>{
        const s=useBoardStore.getState(), el=stageRef.current;
        if (cancelled || !active() || s.selectedIds.length !== selection.length ||
            s.selectedIds.some((value, i)=>value!==selection[i])) return;
        const item=s.items.find(i=>i.id===id);
        if(!item||!el)return;
        const back=s.preFocusViewport??{...vpRef.current};
        const vp=computeFitViewport([item],el.clientWidth,el.clientHeight,36,4);
        if(item.displayH>item.displayW*2.5){
          vp.zoom=Math.min(4,Math.max(.1,(el.clientWidth-72)/item.displayW));
          vp.panX=(el.clientWidth-item.displayW*vp.zoom)/2-item.x*vp.zoom;
          vp.panY=36-item.y*vp.zoom;
        }
        applyDomViewport(vp);s.setViewport(vp);s.setFocusedReturn(id,back);s.setSelectedIds([id]);
      });
    }).catch(()=>{});
    return ()=>{ cancelled = true; };
  },[items.length,items.at(-1)?.id,applyDomViewport]);

  useImperativeHandle(
    boardRef,
    () => ({
      getStageRect: () => stageRef.current?.getBoundingClientRect() ?? null,
      screenToWorld: (clientX: number, clientY: number) => {
        const rect = stageRef.current?.getBoundingClientRect();
        if (!rect) return null;
        const vp = vpRef.current;
        const z = vp.zoom > 0.01 ? vp.zoom : 1;
        return {
          x: (clientX - rect.left - vp.panX) / z,
          y: (clientY - rect.top - vp.panY) / z,
        };
      },
      getViewportCenterWorld: () => {
        const el = stageRef.current;
        if (!el) return null;
        const vp = vpRef.current;
        const z = vp.zoom > 0.01 ? vp.zoom : 1;
        return {
          x: (el.clientWidth * 0.5 - vp.panX) / z,
          y: (el.clientHeight * 0.5 - vp.panY) / z,
        };
      },
      compensateSidebarDelta: (deltaPx: number) => {
        if (!deltaPx) return;
        const cur = vpRef.current;
        const nextVp: BoardViewport = {
          ...cur,
          panX: cur.panX - deltaPx * 0.5,
        };
        applyDomViewport(nextVp);
        useBoardStore.getState().setViewport(nextVp);
        schedulePersist();
      },
      persistNow,
      isBusy: () => busyBatch || Boolean(cutout) || Boolean(collageModal) || activePointerOpRef.current,
      toggleAlwaysOnTop: handleToggleAlwaysOnTop,
      toggleHideOnCapture: handleToggleHideOnCapture,
      toggleGrid: () => {
        useBoardStore.getState().setShowGrid(!useBoardStore.getState().showGrid);
        schedulePersist();
      },
      clearBoard: handleClearBoard,
      fitAll: () => fitAll(),
      undo: () => {
        if (useBoardStore.getState().undo()) {
          schedulePersist();
          flash("已撤销");
        }
      },
      redo: () => {
        if (useBoardStore.getState().redo()) {
          schedulePersist();
          flash("已重做");
        }
      },
      addFiles: handleAddFiles,
      flashMessage: flash,
    }),
    [
      applyDomViewport,
      busyBatch,
      cutout, collageModal,
      fitAll,
      flash,
      handleAddFiles,
      handleClearBoard,
      handleToggleAlwaysOnTop,
      handleToggleHideOnCapture,
      persistNow,
      schedulePersist,
    ],
  );

  // Dismiss any open board popover or context menu when clicking anywhere outside (including top bar & sidebar)
  useEffect(() => {
    if (!openMenu && !contextMenu) return;
    const onPointerDown = (e: PointerEvent) => {
      const el = e.target instanceof Element ? e.target : null;
      if (el?.closest("[data-board-popover='true']")) return;
      setOpenMenu(null);
      setContextMenu(null);
    };
    const onBlur = () => {
      setOpenMenu(null);
      setContextMenu(null);
    };
    window.addEventListener("pointerdown", onPointerDown, true);
    window.addEventListener("blur", onBlur);
    return () => {
      window.removeEventListener("pointerdown", onPointerDown, true);
      window.removeEventListener("blur", onBlur);
    };
  }, [openMenu, contextMenu]);

  // Global Keyboard Shortcuts
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (shortcutsDisabled || cutout) return;
      const target = e.target instanceof Element ? e.target : null;
      const inEditable = Boolean(
        target?.closest("input,textarea,select,[contenteditable='true']"),
      );
      if (collageModal) {
        if (e.key === "Escape" && !collageBusy.current) setCollageModal(null);
        return;
      }
      if (inEditable) return;
      if (e.code === "Space" && !e.repeat) {
        e.preventDefault();
        spaceDownRef.current = true;
        setSpacePressed(true);
        return;
      }
      if (e.key === "Tab") {
        // Only toggle immersion when focus is not navigating sidebar controls
        if (target?.closest("aside")) return;
        e.preventDefault();
        setOpenMenu(null);
        useBoardStore.getState().setImmersion(!useBoardStore.getState().immersion);
        return;
      }
      if (e.key === "Escape") {
        if (contextMenu) {
          setContextMenu(null);
        } else if (openMenu) {
          setOpenMenu(null);
        } else if (useBoardStore.getState().preFocusViewport) {
          const s=useBoardStore.getState(),back=s.preFocusViewport!;
          applyDomViewport(back);s.setViewport(back);s.setFocusedReturn(null,null);s.clearSelection();schedulePersist();
        } else if (useBoardStore.getState().immersion) {
          useBoardStore.getState().setImmersion(false);
        } else if (useBoardStore.getState().selectedIds.length > 0) {
          useBoardStore.getState().clearSelection();
        }
        return;
      }
      if (e.key === "Delete" || e.key === "Backspace") {
        if (useBoardStore.getState().selectedIds.length > 0) {
          e.preventDefault();
          void handleRemoveSelected();
        }
        return;
      }
      const mod = e.ctrlKey || e.metaKey;
      if (!mod) return;
      const k = e.key.toLowerCase();
      if (k === "0") {
        e.preventDefault();
        fitAll();
      } else if (k === "1") {
        e.preventDefault();
        resetZoom100();
      } else if (k === "a") {
        e.preventDefault();
        useBoardStore.getState().selectAll();
      } else if (k === "z" && !e.shiftKey) {
        e.preventDefault();
        if (useBoardStore.getState().undo()) {
          schedulePersist();
          flash("已撤销");
        }
      } else if (k === "y" || (k === "z" && e.shiftKey)) {
        e.preventDefault();
        if (useBoardStore.getState().redo()) {
          schedulePersist();
          flash("已重做");
        }
      } else if (k === "g") {
        e.preventDefault();
        const ok = e.shiftKey
          ? useBoardStore.getState().ungroupSelected()
          : useBoardStore.getState().groupSelected();
        if (ok) {
          schedulePersist();
          flash(e.shiftKey ? "已取消分组" : "已合并为分组");
        }
      } else if (k === "v") {
        e.preventDefault();
        void handlePasteClipboard();
      } else if (k === "c") {
        const state = useBoardStore.getState();
        const sel = state.selectedIds;
        if (sel.length === 1) {
          e.preventDefault();
          void handleCopySingle(sel[0]);
        } else if (sel.length > 1) {
          const selSet = new Set(sel);
          const textCards = state.items
            .filter((it) => selSet.has(it.id) && it.kind === "text" && it.textContent?.trim())
            .sort((a, b) => Math.round(a.y / 40) - Math.round(b.y / 40) || a.x - b.x);
          if (textCards.length > 0) {
            e.preventDefault();
            const merged = textCards.map((c) => c.textContent!.trim()).join("\n\n");
            void invoke("copy_text", { text: merged })
              .then(() => flash(`已合并复制 ${textCards.length} 个文字块`))
              .catch((err) => flash(String(err)));
          }
        }
      }
    };
    const onKeyUp = (e: KeyboardEvent) => {
      if (e.code === "Space") {
        spaceDownRef.current = false;
        setSpacePressed(false);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("keyup", onKeyUp);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("keyup", onKeyUp);
    };
  }, [
    shortcutsDisabled,
    cutout, collageModal,
    openMenu,
    contextMenu,
    fitAll,
    resetZoom100,
    handleRemoveSelected,
    handlePasteClipboard,
    handleCopySingle,
    schedulePersist,
    flash,
  ]);

  // Wheel Zoom centered at cursor
  const onStageWheel = useCallback(
    (e: React.WheelEvent<HTMLDivElement>) => {
      e.preventDefault();
      const el = stageRef.current;
      if (!el) return;
      const rect = el.getBoundingClientRect();
      const sx = e.clientX - rect.left;
      const sy = e.clientY - rect.top;
      const factor = e.deltaY < 0 ? 1.12 : 1 / 1.12;
      zoomAtPoint(factor, sx, sy);
    },
    [zoomAtPoint],
  );

  // Stage pointer down: middle-drag or space-drag pans canvas; blank left-drag starts marquee select
  const onStagePointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    setOpenMenu(null);
    setContextMenu(null);
    const el = stageRef.current;
    if (!el) return;
    const isPan = e.button === 1 || (e.button === 0 && spaceDownRef.current);
    if (isPan) {
      e.preventDefault();
      activePointerOpRef.current = true;
      const startX = e.clientX;
      const startY = e.clientY;
      const orig = { ...vpRef.current };
      let raf = 0;
      let latest = orig;
      const position = (ev: PointerEvent) => ({
        zoom: orig.zoom,
        panX: orig.panX + ev.clientX - startX,
        panY: orig.panY + ev.clientY - startY,
      });
      const onMove = (ev: PointerEvent) => {
        latest = position(ev);
        if (!raf) raf = requestAnimationFrame(() => {
          raf = 0;
          applyDomViewport(latest);
          // Refill the 360px preload ring before new cards reach the viewport.
          const base = committedVpRef.current;
          const dx = base.panX - latest.panX, dy = base.panY - latest.panY;
          if (Math.max(Math.abs(dx), Math.abs(dy)) >= 160) {
            const lead = Math.min(2, 560 / Math.max(Math.abs(dx), Math.abs(dy)));
            panAhead.current = {x: dx * lead, y: dy * lead};
            useBoardStore.getState().setViewport(latest);
          }
        });
      };
      const onUp = (ev: PointerEvent) => {
        activePointerOpRef.current = false;
        if (raf) cancelAnimationFrame(raf);
        window.removeEventListener("pointermove", onMove);
        window.removeEventListener("pointerup", onUp);
        window.removeEventListener("pointercancel", onUp);
        panAhead.current = {x: 0, y: 0};
        const end = ev.type === "pointercancel" ? latest : position(ev);
        applyDomViewport(end);
        useBoardStore.getState().setViewport(end);
        schedulePersist();
      };
      window.addEventListener("pointermove", onMove);
      window.addEventListener("pointerup", onUp);
      window.addEventListener("pointercancel", onUp);
      return;
    }

    if (e.button !== 0) return;
    // Blank canvas left-drag -> Marquee Selection
    const rect = el.getBoundingClientRect();
    const sx0 = e.clientX - rect.left;
    const sy0 = e.clientY - rect.top;
    const additive = e.ctrlKey || e.metaKey || e.shiftKey;
    const baseSelection = additive ? [...useBoardStore.getState().selectedIds] : [];
    if (!additive) {
      useBoardStore.getState().clearSelection();
    }

    let moved = false;
    let marqueeRaf = 0;
    let lastEv: PointerEvent | null = null;
    const applyMarquee = () => {
      marqueeRaf = 0;
      const ev = lastEv;
      if (!ev) return;
      const sx1 = ev.clientX - rect.left;
      const sy1 = ev.clientY - rect.top;
      if (!moved && Math.hypot(sx1 - sx0, sy1 - sy0) < 4) return;
      moved = true;
      setMarquee({ x1: sx0, y1: sy0, x2: sx1, y2: sy1 });

      const vp = vpRef.current;
      const wx0 = (Math.min(sx0, sx1) - vp.panX) / vp.zoom;
      const wy0 = (Math.min(sy0, sy1) - vp.panY) / vp.zoom;
      const wx1 = (Math.max(sx0, sx1) - vp.panX) / vp.zoom;
      const wy1 = (Math.max(sy0, sy1) - vp.panY) / vp.zoom;

      const hit = new Set<string>(baseSelection);
      for (const it of useBoardStore.getState().items) {
        const intersects =
          it.x < wx1 && it.x + it.displayW > wx0 && it.y < wy1 && it.y + it.displayH > wy0;
        if (intersects) hit.add(it.id);
      }
      useBoardStore.getState().setSelectedIds([...hit]);
    };
    const onMove = (ev: PointerEvent) => {
      lastEv = ev;
      if (!marqueeRaf) {
        marqueeRaf = requestAnimationFrame(applyMarquee);
      }
    };
    const onUp = () => {
      if (marqueeRaf) {
        cancelAnimationFrame(marqueeRaf);
        applyMarquee();
      }
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      setMarquee(null);
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  };

  // Dragging one or multiple selected items with rAF-coalesced magnetic snap alignment guides
  const onItemPointerDown = useCallback(
    (e: React.PointerEvent, item: BoardItem) => {
      if (spaceDownRef.current || e.button === 1) return; // Let stage handle pan!
      if (e.button !== 0) return;
      e.stopPropagation();
      setOpenMenu(null);
      setContextMenu(null);

      const store = useBoardStore.getState();
      const transfer=!!document.querySelector(".boardLibrary.side")
      const additive = e.ctrlKey || e.metaKey || e.shiftKey;
      if (additive && !(transfer&&e.ctrlKey)) {
        store.toggleSelect(item.id, true);
        return;
      }
      if (!store.selectedIds.includes(item.id)) {
        store.toggleSelect(item.id, additive);
      }

      const dragIds = new Set(useBoardStore.getState().selectedIds);
      if (!dragIds.has(item.id)) dragIds.add(item.id);
      const startItems = useBoardStore.getState().items;
      const movingItems = startItems.filter((i) => dragIds.has(i.id));
      const otherItems = startItems.filter((i) => !dragIds.has(i.id));
      const startBox = getBoundingBox(movingItems);
      if (!startBox) return;

      const startState=useBoardStore.getState()
      let over:HTMLElement|null=null
      const dropTarget=(ev:PointerEvent)=>transfer?document.elementFromPoint(ev.clientX,ev.clientY)?.closest<HTMLElement>("[data-board-target]")??null:null
      const origPositions = new Map(movingItems.map((i) => [i.id, { x: i.x, y: i.y }]));
      const startX = e.clientX;
      const startY = e.clientY;
      let pushedUndo = false;
      let dragRaf = 0;
      let latestEv: PointerEvent | null = null;
      activePointerOpRef.current = true;

      const applyDrag = () => {
        dragRaf = 0;
        const ev = latestEv;
        if (!ev) return;
        const vp = vpRef.current;
        const rawDx = (ev.clientX - startX) / vp.zoom;
        const rawDy = (ev.clientY - startY) / vp.zoom;
        if (!pushedUndo && Math.hypot(ev.clientX - startX, ev.clientY - startY) < 3) return;
        if (!pushedUndo) {
          useBoardStore.getState().pushUndoSnapshot();
          pushedUndo = true;
        }

        if(transfer){
          const hover=dropTarget(ev)
          if(hover!==over){over?.removeAttribute("data-over");over=hover;over?.setAttribute("data-over","")}
        }
        let dx = rawDx;
        let dy = rawDy;
        if (!ev.altKey && otherItems.length > 0) {
          const threshold = 7 / vp.zoom;
          const { snapDx, snapDy, guides } = computeSnap(
            { x: startBox.x + rawDx, y: startBox.y + rawDy, w: startBox.w, h: startBox.h },
            otherItems,
            threshold,
          );
          dx += snapDx;
          dy += snapDy;
          setSnapGuides(guides);
        } else {
          setSnapGuides([]);
        }

        useBoardStore.getState().updateItemsLive(
          (cur) =>
            cur.map((it) => {
              const orig = origPositions.get(it.id);
              if (!orig) return it;
              return {
                ...it,
                x: Math.round(orig.x + dx),
                y: Math.round(orig.y + dy),
                pinnedPos: true,
              };
            }),
          true,
        );
      };

      const onMove = (ev: PointerEvent) => {
        latestEv = ev;
        if (!dragRaf) {
          dragRaf = requestAnimationFrame(applyDrag);
        }
      };

      const onUp = (event:PointerEvent) => {
        if (dragRaf) {
          cancelAnimationFrame(dragRaf);
          applyDrag();
        }
        activePointerOpRef.current = false;
        window.removeEventListener("pointermove", onMove);
        window.removeEventListener("pointerup", onUp);
        setSnapGuides([]);
        over?.removeAttribute("data-over")
        const target=dropTarget(event)?.dataset.boardTarget
        if(!pushedUndo&&transfer&&e.ctrlKey&&store.selectedIds.includes(item.id))store.toggleSelect(item.id,true)
        if(transfer&&pushedUndo&&document.elementFromPoint(event.clientX,event.clientY)?.closest(".boardLibrary")){
          const now=useBoardStore.getState()
          if(now.incognito!==startState.incognito||now.boardId!==startState.boardId)return
          const originals=new Map(movingItems.map(i=>[i.id,i]))
          useBoardStore.setState({items:now.items.map(i=>originals.get(i.id)??i),arrangeMode:startState.arrangeMode,past:startState.past,future:startState.future})
          if(target)window.dispatchEvent(new CustomEvent("board-transfer",{detail:{target,ids:[...dragIds],copy:event.ctrlKey}}))
          return
        }
        if (pushedUndo) {
          schedulePersist();
        }
      };
      window.addEventListener("pointermove", onMove);
      window.addEventListener("pointerup", onUp);
    },
    [schedulePersist],
  );

  // Corner Resize Handle Drag (rAF-coalesced; free W×H for text cards, proportional for images/GIFs)
  const onResizePointerDown = useCallback(
    (e: React.PointerEvent, item: BoardItem, corner: ResizeCorner) => {
      e.stopPropagation();
      e.preventDefault();
      setOpenMenu(null);

      const startX = e.clientX;
      const startY = e.clientY;
      const orig = { x: item.x, y: item.y, w: item.displayW, h: item.displayH };
      const aspect = item.width / Math.max(1, item.height);
      let pushedUndo = false;
      let resizeRaf = 0;
      let latestEv: PointerEvent | null = null;
      activePointerOpRef.current = true;

      const applyResize = () => {
        resizeRaf = 0;
        const ev = latestEv;
        if (!ev) return;
        const vp = vpRef.current;
        const dx = (ev.clientX - startX) / vp.zoom;
        const dy = (ev.clientY - startY) / vp.zoom;
        if (!pushedUndo && Math.hypot(ev.clientX - startX, ev.clientY - startY) < 2) return;
        if (!pushedUndo) {
          useBoardStore.getState().pushUndoSnapshot();
          pushedUndo = true;
        }

        const dirX = corner === "ne" || corner === "se" ? 1 : -1;
        const dirY = corner === "sw" || corner === "se" ? 1 : -1;
        const candW = orig.w + dx * dirX;
        const candH = orig.h + dy * dirY;
        let nextW: number;
        let nextH: number;
        if (item.kind === "text") {
          // Text blocks resize width & height independently for comfortable reading/layout!
          nextW = Math.max(140, Math.min(1200, candW));
          nextH = Math.max(72, Math.min(1200, candH));
        } else {
          // Images & GIFs keep crisp proportional scaling
          const scaleW = candW / orig.w;
          const scaleH = candH / orig.h;
          const scale = Math.abs(scaleW - 1) > Math.abs(scaleH - 1) ? scaleW : scaleH;
          nextW = Math.max(48, Math.min(4800, orig.w * scale));
          nextH = nextW / aspect;
          if (ev.shiftKey && Math.abs(nextW - item.width) / Math.max(1, item.width) < 0.08) {
            nextW = item.width;
            nextH = item.height;
          }
        }
        const nextX = dirX < 0 ? orig.x + (orig.w - nextW) : orig.x;
        const nextY = dirY < 0 ? orig.y + (orig.h - nextH) : orig.y;

        useBoardStore.getState().updateItemsLive(
          (cur) =>
            cur.map((it) =>
              it.id === item.id
                ? {
                    ...it,
                    x: Math.round(nextX),
                    y: Math.round(nextY),
                    displayW: Math.round(nextW),
                    displayH: Math.round(nextH),
                    pinnedPos: true,
                  }
                : it,
            ),
          true,
        );
      };

      const onMove = (ev: PointerEvent) => {
        latestEv = ev;
        if (!resizeRaf) {
          resizeRaf = requestAnimationFrame(applyResize);
        }
      };

      const onUp = () => {
        if (resizeRaf) {
          cancelAnimationFrame(resizeRaf);
          applyResize();
        }
        activePointerOpRef.current = false;
        window.removeEventListener("pointermove", onMove);
        window.removeEventListener("pointerup", onUp);
        if (pushedUndo) schedulePersist();
      };
      window.addEventListener("pointermove", onMove);
      window.addEventListener("pointerup", onUp);
    },
    [schedulePersist],
  );

  // Stable callbacks so React.memo(BoardItemCard) skips untouched cards on hover/selection changes
  const handleItemPointerLeave = useCallback((id: string) => {
    setHoveredId((h) => (h === id ? null : h));
  }, []);

  const handleItemDoubleClick = useCallback(
    (e: React.MouseEvent, it: BoardItem) => {
      e.stopPropagation();
      handleDoubleClickItem(it);
    },
    [handleDoubleClickItem],
  );

  const handleCancelTextEdit = useCallback(() => {
    setEditingTextId(null);
  }, []);

  const handleStageContextMenu = useCallback((e: React.MouseEvent<HTMLDivElement>) => {
    e.preventDefault();
    setOpenMenu(null);
    const rect = stageRef.current?.getBoundingClientRect();
    if (!rect) return;
    const vp = vpRef.current;
    const x = Math.min(rect.width - 188, Math.max(8, e.clientX - rect.left));
    const y = Math.min(rect.height - 230, Math.max(8, e.clientY - rect.top));
    const worldX = (e.clientX - rect.left - vp.panX) / Math.max(0.01, vp.zoom);
    const worldY = (e.clientY - rect.top - vp.panY) / Math.max(0.01, vp.zoom);
    setContextMenu({ x, y, worldX, worldY, itemId: null });
  }, []);

  const handleItemContextMenu = useCallback((e: React.MouseEvent, item: BoardItem) => {
    e.preventDefault();
    e.stopPropagation();
    setOpenMenu(null);
    const store = useBoardStore.getState();
    if (!store.selectedIds.includes(item.id)) {
      store.toggleSelect(item.id, false);
    }
    const rect = stageRef.current?.getBoundingClientRect();
    if (!rect) return;
    const vp = vpRef.current;
    const x = Math.min(rect.width - 188, Math.max(8, e.clientX - rect.left));
    const y = Math.max(8, Math.min(rect.height - 324, e.clientY - rect.top));
    const worldX = (e.clientX - rect.left - vp.panX) / Math.max(0.01, vp.zoom);
    const worldY = (e.clientY - rect.top - vp.panY) / Math.max(0.01, vp.zoom);
    setContextMenu({ x, y, worldX, worldY, itemId: item.id });
  }, []);

  // Compute visible group bounding frames in world space
  const groupBoxes = useMemo(() => {
    const res: { id: string; name: string; x: number; y: number; w: number; h: number }[] = [];
    for (const g of groups) {
      const members = items.filter((i) => i.groupId === g.id);
      if (members.length < 2) continue;
      const b = getBoundingBox(members);
      if (b) res.push({ id: g.id, name: g.name, ...b });
    }
    return res;
  }, [groups, items]);

  const sortedItems = useMemo(
    () => [...items].sort((a, b) => a.zIndex - b.zIndex),
    [items],
  );

  const openCollage = (mode: CollageMode) => {
    // Return to the persistent trigger when the selected menu item unmounts.
    (openMenu === "save" ? saveTrigger : collageTrigger).current?.focus({ preventScroll: true });
    setOpenMenu(null);
    if (collageBusy.current) return;
    const list = selectedItems.length >= 2 ? selectedItems : items;
    if (mode !== "free" && list.length < 2) {
      flash("至少需要 2 项素材");
      return;
    }
    if (!list.length) {
      flash("画板暂无素材");
      return;
    }
    const { boardId, incognito } = useBoardStore.getState();
    setCollageModal({ items: list, mode, origin: { boardId, incognito } });
  };

  const toggleMaximize = async () => {
    const win = getCurrentWebviewWindow();
    const max = await win.isMaximized();
    if (max) {
      await win.unmaximize();
      setIsMaximized(false);
    } else {
      await win.maximize();
      setIsMaximized(true);
    }
  };

  const selectionHasGroup = selectedItems.some((i) => i.groupId);
  const zoomPct = Math.round(viewport.zoom * 100);

  // Viewport culling bounds in world space (+360px screen-space preload ring so panning stays smooth
  // while off-screen 4K images unmount their <img> bitmaps to save GPU/RAM).
  const cullBounds = useMemo(() => {
    const z = Math.max(0.1, viewport.zoom);
    const pad = 360 / z;
    const {x, y} = panAhead.current;
    return {
      minX: (Math.min(0,x) - viewport.panX) / z - pad,
      minY: (Math.min(0,y) - viewport.panY) / z - pad,
      maxX: (stageSize.w + Math.max(0,x) - viewport.panX) / z + pad,
      maxY: (stageSize.h + Math.max(0,y) - viewport.panY) / z + pad,
    };
  }, [viewport.panX, viewport.panY, viewport.zoom, stageSize.w, stageSize.h]);

  return (
    <div
      className={
        embedded
          ? "relative flex h-full w-full min-h-0 min-w-0 flex-1 flex-col overflow-hidden select-none text-slate-100"
          : "ys-hud-shell relative flex h-screen w-screen flex-col overflow-hidden select-none text-slate-100"
      }
      style={embedded ? undefined : { borderRadius: isMaximized ? 0 : 16 }}
    >
      {/* Top Minimal Window Bar (standalone legacy mode only; unified main window renders its own top bar) */}
      {!embedded && !immersion && (
        <header
          data-tauri-drag-region
          className="ys-hud-bar relative z-30 flex h-11 shrink-0 cursor-move items-center justify-between border-b px-3.5"
        >
          <div className="pointer-events-none flex items-center gap-2.5">
            <div className="flex h-6 w-6 items-center justify-center rounded-lg border border-sky-400/35 bg-sky-500/20 text-sky-300">
              <Layers className="h-3.5 w-3.5" strokeWidth={2} />
            </div>
            <span className="text-xs font-semibold text-white">画板</span>
            <span className="rounded-md bg-white/[0.08] px-1.5 py-0.5 font-mono text-[10.5px] text-slate-300">
              {items.length} 张
            </span>
            <span className="rounded-md border border-white/10 bg-white/[0.04] px-1.5 py-0.5 text-[10px] text-slate-400">
              {arrangeMode === "auto" ? "自动排列" : "自由排列"}
            </span>
            {incognito && (
              <span className="rounded-md bg-amber-500/20 px-1.5 py-0.5 text-[10px] text-amber-200">
                无痕
              </span>
            )}
          </div>

          <div className="flex items-center gap-1">
            {canUndo && (
              <button
                type="button"
                onClick={() => {
                  if (useBoardStore.getState().undo()) schedulePersist();
                }}
                className="flex h-7 w-7 items-center justify-center rounded-lg text-slate-300 transition hover:bg-white/10 hover:text-white"
                title="撤销 (Ctrl+Z)"
              >
                <Undo2 size={14} />
              </button>
            )}

            <button
              type="button"
              onClick={() => void handleToggleAlwaysOnTop()}
              className={`flex h-7 items-center gap-1 rounded-lg px-2 text-[11px] transition ${
                alwaysOnTop
                  ? "bg-sky-500/25 text-sky-200 ring-1 ring-sky-400/40"
                  : "text-slate-300 hover:bg-white/10"
              }`}
              title={alwaysOnTop ? "已置顶（点击取消）" : "置顶画板"}
            >
              <Pin size={12.5} />
              <span>置顶</span>
            </button>

            <div data-board-popover="true" className="relative">
              <button
                type="button"
                onClick={() => setOpenMenu((m) => (m === "more" ? null : "more"))}
                className="flex h-7 w-7 items-center justify-center rounded-lg text-slate-300 transition hover:bg-white/10 hover:text-white"
                title="更多选项"
              >
                <MoreHorizontal size={15} />
              </button>
              {openMenu === "more" && (
                <div className="absolute right-0 top-9 z-50 w-48 rounded-xl border border-white/20 bg-slate-950/95 p-1.5 text-xs shadow-2xl backdrop-blur-xl">
                  <button
                    type="button"
                    onClick={() => void handleToggleHideOnCapture()}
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
                      useBoardStore.getState().setShowGrid(!showGrid);
                      schedulePersist();
                      setOpenMenu(null);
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
                      setOpenMenu(null);
                    }}
                    className="flex w-full items-center justify-between rounded-lg px-2.5 py-2 text-left hover:bg-white/10"
                  >
                    <span>沉浸模式</span>
                    <span className="font-mono text-[10px] text-slate-400">Tab</span>
                  </button>
                  <div className="my-1 border-t border-white/10" />
                  <button
                    type="button"
                    disabled={!items.length}
                    onClick={() => void handleClearBoard()}
                    className="flex w-full items-center gap-2 rounded-lg px-2.5 py-2 text-left text-rose-300 hover:bg-rose-500/20 disabled:opacity-40"
                  >
                    <Trash2 size={13} />
                    <span>清空画板</span>
                  </button>
                </div>
              )}
            </div>

            <button
              type="button"
              onClick={() => void getCurrentWebviewWindow().minimize()}
              className="flex h-7 w-7 items-center justify-center rounded-lg text-slate-300 transition hover:bg-white/10 hover:text-white"
              title="最小化"
            >
              <Minus size={14} />
            </button>
            <button
              type="button"
              onClick={() => void toggleMaximize()}
              className="flex h-7 w-7 items-center justify-center rounded-lg text-slate-300 transition hover:bg-white/10 hover:text-white"
              title={isMaximized ? "还原窗口" : "最大化"}
            >
              <Square size={12} />
            </button>
            <button
              type="button"
              onClick={() => void handleHideBoard()}
              className="flex h-7 w-7 items-center justify-center rounded-lg text-slate-300 transition hover:bg-rose-500/25 hover:text-rose-200"
              title="关闭画板（保留画布现场）"
            >
              <X size={15} />
            </button>
          </div>
        </header>
      )}

      {/* Infinite Canvas Viewport */}
      <div
        data-board-stage=""
        ref={stageRef}
        onWheel={onStageWheel}
        onPointerDown={onStagePointerDown}
        onContextMenu={handleStageContextMenu}
        onDragEnter={handleStageDragOver}
        onDragOver={handleStageDragOver}
        onDragLeave={handleStageDragLeave}
        onDrop={(e) => void handleStageDrop(e)}
        onDoubleClick={(e) => {
          if (e.target === e.currentTarget) fitAll();
        }}
        className={`relative min-h-0 flex-1 overflow-hidden ${
          spacePressed ? "cursor-grab active:cursor-grabbing" : "cursor-default"
        }`}
        style={
          showGrid
            ? {
                backgroundImage:
                  "radial-gradient(rgba(148, 163, 184, 0.22) 1.2px, transparent 1.2px)",
                backgroundSize: `${Math.max(12, Math.round(28 * viewport.zoom))}px ${Math.max(12, Math.round(28 * viewport.zoom))}px`,
                backgroundPosition: `${viewport.panX}px ${viewport.panY}px`,
              }
            : undefined
        }
      >
        {/* Hybrid Crisp Screen-Space World Layer (GPU delta transform only during active pan/zoom) */}
        <div
          ref={worldRef}
          data-board-world="true"
          className="pointer-events-none absolute left-0 top-0 origin-top-left"
        >
          {/* Group Bounding Frames (screen-space crisp coordinates) */}
          {groupBoxes.map((gb) => (
            <div
              key={gb.id}
              className="pointer-events-none absolute rounded-xl border border-dashed border-sky-400/45 bg-sky-500/[0.04]"
              style={{
                left: gb.x * viewport.zoom + viewport.panX - 12,
                top: gb.y * viewport.zoom + viewport.panY - 12,
                width: gb.w * viewport.zoom + 24,
                height: gb.h * viewport.zoom + 24,
              }}
            >
              <span className="absolute -top-6 left-2 rounded-md bg-slate-950/85 px-1.5 py-0.5 text-[11px] font-medium text-sky-300">
                {gb.name}
              </span>
            </div>
          ))}

          {/* Board Items: Images (3-tier preloaded zero-flicker LOD), Animated GIFs, & Editable Text Cards */}
          {sortedItems.map((item) => {
            const isSelected = selectedSet.has(item.id);
            const inViewport =
              isSelected ||
              focusedItemId === item.id ||
              editingTextId === item.id ||
              (item.x + item.displayW >= cullBounds.minX &&
                item.x <= cullBounds.maxX &&
                item.y + item.displayH >= cullBounds.minY &&
                item.y <= cullBounds.maxY);

            return (
              <BoardItemCard
                key={item.id}
                item={item}
                panX={viewport.panX}
                panY={viewport.panY}
                zoom={viewport.zoom}
                dpr={typeof window !== "undefined" ? window.devicePixelRatio || 1 : 1}
                inViewport={inViewport}
                isSelected={isSelected}
                showHandles={isSelected && selectedItems.length === 1}
                isHovered={hoveredId === item.id}
                isRecent={recentSet.has(item.id)}
                isFocused={focusedItemId === item.id}
                isEditing={editingTextId === item.id}
                docHidden={docHidden}
                resolveUrl={getBoardImageUrl}
                onPointerDown={onItemPointerDown}
                onPointerEnter={setHoveredId}
                onPointerLeave={handleItemPointerLeave}
                onDoubleClick={handleItemDoubleClick}
                onContextMenu={handleItemContextMenu}
                onResizePointerDown={onResizePointerDown}
                onCommitTextEdit={handleCommitTextEdit}
                onCancelTextEdit={handleCancelTextEdit}
              />
            );
          })}
        </div>

        {/* Screen-space SVG Overlay: Snap Alignment Guides + Marquee Box */}
        {(snapGuides.length > 0 || marquee) && (
          <svg className="pointer-events-none absolute inset-0 z-20 h-full w-full">
            {snapGuides.map((g, idx) =>
              g.axis === "x" ? (
                <line
                  key={idx}
                  x1={g.pos * viewport.zoom + viewport.panX}
                  y1={g.start * viewport.zoom + viewport.panY}
                  x2={g.pos * viewport.zoom + viewport.panX}
                  y2={g.end * viewport.zoom + viewport.panY}
                  stroke="#38bdf8"
                  strokeWidth={1.25}
                  strokeDasharray="4 3"
                />
              ) : (
                <line
                  key={idx}
                  x1={g.start * viewport.zoom + viewport.panX}
                  y1={g.pos * viewport.zoom + viewport.panY}
                  x2={g.end * viewport.zoom + viewport.panX}
                  y2={g.pos * viewport.zoom + viewport.panY}
                  stroke="#38bdf8"
                  strokeWidth={1.25}
                  strokeDasharray="4 3"
                />
              ),
            )}
            {marquee && (
              <rect
                x={Math.min(marquee.x1, marquee.x2)}
                y={Math.min(marquee.y1, marquee.y2)}
                width={Math.abs(marquee.x2 - marquee.x1)}
                height={Math.abs(marquee.y2 - marquee.y1)}
                rx={4}
                fill="rgba(56, 189, 248, 0.14)"
                stroke="#38bdf8"
                strokeWidth={1.2}
              />
            )}
          </svg>
        )}

        {/* Empty State */}
        {items.length === 0 && (
          <div className="pointer-events-none absolute inset-0 flex flex-col items-center justify-center gap-3 text-center">
            <div className="flex h-12 w-12 items-center justify-center rounded-2xl border border-white/12 bg-white/[0.05] text-sky-300">
              <Layers size={22} strokeWidth={1.6} />
            </div>
            <div className="text-sm font-medium text-slate-200">拖入图片或粘贴</div>
            <div className="max-w-sm text-xs leading-relaxed text-slate-400">
              从本地文件夹、网页、历史或剪贴板直接拖入截图、GIF 动图与文字块，或按{" "}
              <kbd className="rounded bg-white/10 px-1.5 py-0.5 font-mono text-[11px] text-slate-200">
                Ctrl+V
              </kbd>{" "}
              粘贴
            </div>
            <div className="pointer-events-auto mt-1 flex items-center gap-2">
              <button
                type="button"
                onClick={() => void invoke("start_capture", { mode: "screenshot" }).catch(() => {})}
                className="glass-btn-sky flex h-8 items-center gap-1.5 rounded-xl px-3.5 text-xs font-medium"
              >
                <Camera size={14} />
                截图
              </button>
              <button
                type="button"
                onClick={() => void handleAddFiles()}
                className="glass-btn flex h-8 items-center gap-1.5 rounded-xl px-3.5 text-xs"
              >
                <ImagePlus size={14} />
                添加图片
              </button>
            </div>
            <div className="mt-2 flex flex-wrap items-center justify-center gap-2 text-[11px] text-slate-400">
              {(
                [
                  ["F1", "截图"],
                  ["Alt+Q", "截屏翻译"],
                  ["Alt+F1", "截截截图"],
                  ["Alt+B", "呼出画板"],
                ] as const
              ).map(([key, desc]) => (
                <span
                  key={key}
                  className="inline-flex items-center gap-1 rounded-lg border border-white/10 bg-white/[0.03] px-2 py-0.5"
                >
                  <kbd className="font-mono text-[10px] text-sky-300">{key}</kbd>
                  <span>{desc}</span>
                </span>
              ))}
            </div>
          </div>
        )}

        {/* Drag-over Drop Zone Hint (external OS file/folder/web drop OR same-window sidebar drag) */}
        {(dropActive || dropHighlight) && (
          <div className="pointer-events-none absolute inset-4 z-40 flex items-center justify-center rounded-2xl border-2 border-dashed border-sky-400 bg-sky-500/12 backdrop-blur-[2px]">
            <div className="rounded-xl bg-slate-950/85 px-5 py-2.5 text-xs font-semibold text-sky-200 shadow-xl">
              {dropHighlight
                ? "松手放置到此位置"
                : `松手添加到此位置（支持图片、GIF 动图、文件夹、网页图片与文字，最多 ${maxItems} 项）`}
            </div>
          </div>
        )}

        {/* Toast Feedback */}
        {loadFailed ? (
          <div role="alert" className="absolute top-3 left-1/2 z-50 w-max max-w-[90%] -translate-x-1/2 rounded-xl bg-slate-900 px-4 py-2 text-sm text-slate-100 shadow">
            原画板无法读取，已暂停自动保存。请先导出新增内容，再检查文件并重启。
          </div>
        ) : saveFailed && (
          <div role="alert" className="absolute top-3 left-1/2 z-50 -translate-x-1/2 rounded-xl bg-slate-900 px-4 py-2 text-sm text-slate-100 shadow">
            画板未保存
            <button className="ml-3 text-sky-300" onClick={() => void persistNow().catch(() => {})}>重试</button>
          </div>
        )}
        {feedback && (
          <div
            role="status"
            className="pointer-events-none absolute left-1/2 top-3 z-40 -translate-x-1/2 rounded-xl border border-sky-300/35 bg-slate-950/90 px-3.5 py-1.5 text-xs text-sky-100 shadow-lg backdrop-blur-md"
          >
            {feedback}
          </div>
        )}

        {/* Right-Click Context Menu (Blank Canvas or Card) */}
        {contextMenu && (() => {
          const targetItem = contextMenu.itemId
            ? items.find((i) => i.id === contextMenu.itemId) ?? null
            : null;
          return (
            <div
              data-board-popover="true"
              onPointerDown={(e) => e.stopPropagation()}
              onContextMenu={(e) => e.preventDefault()}
              style={{ left: contextMenu.x, top: contextMenu.y }}
              className="absolute z-50 max-h-[calc(100%-16px)] w-44 overflow-y-auto rounded-xl border border-white/20 bg-slate-950/95 p-1.5 text-xs text-slate-100 shadow-2xl backdrop-blur-xl"
            >
              {!targetItem ? (
                <>
                  <button
                    type="button"
                    onClick={() =>
                      void handlePasteClipboard({
                        x: contextMenu.worldX,
                        y: contextMenu.worldY,
                      })
                    }
                    className="flex w-full items-center justify-between rounded-lg px-2.5 py-1.5 text-left hover:bg-white/10"
                  >
                    <span className="flex items-center gap-2">
                      <ClipboardPaste size={13} className="text-sky-300" />
                      粘贴到此位置
                    </span>
                    <span className="font-mono text-[10px] text-slate-400">Ctrl+V</span>
                  </button>
                  <button
                    type="button"
                    onClick={() =>
                      void handleCreateTextBlock({
                        x: contextMenu.worldX,
                        y: contextMenu.worldY,
                      })
                    }
                    className="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left hover:bg-white/10"
                  >
                    <StickyNote size={13} className="text-sky-300" />
                    <span>新建文字块</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => {
                      setContextMenu(null);
                      void handleAddFiles();
                    }}
                    className="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left hover:bg-white/10"
                  >
                    <ImagePlus size={13} className="text-sky-300" />
                    <span>添加本地图片…</span>
                  </button>
                  {items.length > 0 && (
                    <>
                      <div className="my-1 border-t border-white/10" />
                      <button
                        type="button"
                        onClick={() => {
                          setContextMenu(null);
                          useBoardStore.getState().runAutoArrangeAll();
                          requestAnimationFrame(() => fitAll());
                          flash("已重新自动排列");
                        }}
                        className="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left hover:bg-white/10"
                      >
                        <LayoutGrid size={13} />
                        <span>自动排列</span>
                      </button>
                      <button
                        type="button"
                        onClick={() => {
                          setContextMenu(null);
                          fitAll();
                        }}
                        className="flex w-full items-center justify-between rounded-lg px-2.5 py-1.5 text-left hover:bg-white/10"
                      >
                        <span className="flex items-center gap-2">
                          <Maximize2 size={13} />
                          查看全部
                        </span>
                        <span className="font-mono text-[10px] text-slate-400">Ctrl+0</span>
                      </button>
                    </>
                  )}
                </>
              ) : (
                <>
                  <button
                    type="button"
                    onClick={() => {
                      setContextMenu(null);
                      void handleCopySingle(targetItem.id);
                    }}
                    className="flex w-full items-center justify-between rounded-lg px-2.5 py-1.5 text-left hover:bg-white/10"
                  >
                    <span className="flex items-center gap-2">
                      <Copy size={13} className="text-sky-300" />
                      复制
                    </span>
                    <span className="font-mono text-[10px] text-slate-400">Ctrl+C</span>
                  </button>
                  {targetItem.kind === "text" ? (
                    <>
                      <button
                        type="button"
                        onClick={() => {
                          setContextMenu(null);
                          setEditingTextId(targetItem.id);
                        }}
                        className="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left hover:bg-white/10"
                      >
                        <Pencil size={13} className="text-sky-300" />
                        <span>编辑文字</span>
                      </button>
                      <button
                        type="button"
                        disabled={Boolean(translatingTextId)}
                        onClick={() => void handleTranslateTextCard(targetItem)}
                        className="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left hover:bg-white/10 disabled:opacity-50"
                      >
                        <Languages size={13} className="text-sky-300" />
                        <span>就地翻译</span>
                      </button>
                    </>
                  ) : (
                    <>
                      <button
                        type="button"
                        onClick={() => {
                          setContextMenu(null);
                          void handleOcrSingle(targetItem.id, false);
                        }}
                        className="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left hover:bg-white/10"
                      >
                        <ScanText size={13} className="text-sky-300" />
                        <span>识别文字</span>
                      </button>
                      <button
                        type="button"
                        onClick={() => {
                          setContextMenu(null);
                          void handleOcrSingle(targetItem.id, true);
                        }}
                        className="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left hover:bg-white/10"
                      >
                        <Languages size={13} className="text-sky-300" />
                        <span>翻译图片</span>
                      </button>
                      {targetItem.kind === "image" && (!selectedIds.includes(targetItem.id) || selectedItems.length === 1) && (
                        <button type="button" onClick={() => void handleCutout(targetItem.id, true)}
                          className="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left hover:bg-white/10">
                          <Crop size={14} className="text-sky-300" />
                          <span>裁剪</span>
                        </button>
                      )}
                      {targetItem.kind === "image" && (
                        <button type="button" onClick={() => void handleCutout(selectedItems.length > 1 && selectedIds.includes(targetItem.id) ? selectedItems.filter(i=>i.kind==="image").map(i=>i.id) : targetItem.id)}
                          className="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left hover:bg-white/10">
                          <Scissors size={13} className="text-sky-300" />
                          <span>{selectedItems.filter(i=>i.kind==="image").length>1 && selectedIds.includes(targetItem.id) ? "批量抠图" : "抠图"}</span>
                        </button>
                      )}
                      <button
                        type="button"
                        onClick={() => {
                          setContextMenu(null);
                          void handlePinSingle(targetItem.id);
                        }}
                        className="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left hover:bg-white/10"
                      >
                        <Pin size={13} />
                        <span>钉到桌面</span>
                      </button>
                    </>
                  )}
                  <div className="my-1 border-t border-white/10" />
                  <button
                    type="button"
                    onClick={() => {
                      setContextMenu(null);
                      useBoardStore.getState().bringToFront(selectedIds.length ? selectedIds : [targetItem.id]);
                      schedulePersist();
                    }}
                    className="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left hover:bg-white/10"
                  >
                    <span>置于顶层</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => {
                      setContextMenu(null);
                      useBoardStore.getState().sendToBack(selectedIds.length ? selectedIds : [targetItem.id]);
                      schedulePersist();
                    }}
                    className="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left hover:bg-white/10"
                  >
                    <span>置于底层</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => {
                      setContextMenu(null);
                      void handleSaveSingle(targetItem.id, false);
                    }}
                    className="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left hover:bg-white/10"
                  >
                    <Download size={13} />
                    <span>保存</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => {
                      setContextMenu(null);
                      void handleSaveSingle(targetItem.id, true);
                    }}
                    className="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left hover:bg-white/10"
                  >
                    <FolderDown size={13} />
                    <span>另存为…</span>
                  </button>
                  <div className="my-1 border-t border-white/10" />
                  <button
                    type="button"
                    onClick={() => {
                      setContextMenu(null);
                      void handleRemoveSelected();
                    }}
                    className="flex w-full items-center justify-between rounded-lg px-2.5 py-1.5 text-left text-rose-300 hover:bg-rose-500/20"
                  >
                    <span className="flex items-center gap-2">
                      <Trash2 size={13} />
                      从画板移除
                    </span>
                    <span className="font-mono text-[10px] opacity-75">Del</span>
                  </button>
                </>
              )}
            </div>
          );
        })()}

        {/* Floating Context-Adaptive Liquid Glass Bottom Toolbar */}
        {!immersion && (
          <div
            data-board-popover="true"
            onPointerDown={(e) => e.stopPropagation()}
            ref={bar => {
              if (!bar) return;
              for (const button of bar.querySelectorAll<HTMLButtonElement>(":scope > button, :scope > div > button")) {
                const label = button.textContent?.trim();
                if (label && (!button.title || button.dataset.autoTitle)) {
                  button.title = label;
                  button.dataset.autoTitle = "true";
                }
              }
            }}
            className="ys-board-tools absolute bottom-11 left-1/2 z-30 flex w-max flex-nowrap justify-center max-w-[calc(100%-24px)] -translate-x-1/2 items-center gap-1 whitespace-nowrap rounded-2xl border border-white/20 bg-slate-950/88 px-2 py-1.5 text-xs shadow-2xl backdrop-blur-xl [&>button]:shrink-0"
          >
            {/* CASE 1: No Selection */}
            {selectedItems.length === 0 && (
              <>
                <div className="relative">
                  <button
                    type="button"
                    onClick={() => setOpenMenu((m) => (m === "add" ? null : "add"))}
                    className="flex h-8 items-center gap-1 rounded-xl px-2.5 text-slate-100 transition hover:bg-white/12"
                  >
                    <Plus size={14} />
                    <span>添加</span>
                  </button>
                  {openMenu === "add" && (
                    <div className="absolute bottom-10 left-0 z-50 w-44 rounded-xl border border-white/20 bg-slate-950/95 p-1.5 shadow-2xl">
                      <button
                        type="button"
                        onClick={() => void handleAddFiles()}
                        className="flex w-full items-center gap-2 rounded-lg px-2.5 py-2 text-left hover:bg-white/10"
                      >
                        <ImagePlus size={13} className="text-sky-300" />
                        <span>本地图片 / 动图…</span>
                      </button>
                      <button
                        type="button"
                        onClick={() => void handleCreateTextBlock()}
                        className="flex w-full items-center gap-2 rounded-lg px-2.5 py-2 text-left hover:bg-white/10"
                      >
                        <StickyNote size={13} className="text-sky-300" />
                        <span>新建文字块</span>
                      </button>
                      <button
                        type="button"
                        onClick={() => void handlePasteClipboard()}
                        className="flex w-full items-center gap-2 rounded-lg px-2.5 py-2 text-left hover:bg-white/10"
                      >
                        <ClipboardPaste size={13} className="text-sky-300" />
                        <span>粘贴剪贴板</span>
                      </button>
                    </div>
                  )}
                </div>

                <span className="mx-0.5 h-4 w-px bg-white/15" />

                <button
                  type="button"
                  disabled={!items.length}
                  onClick={() => {
                    useBoardStore.getState().runAutoArrangeAll();
                    requestAnimationFrame(() => fitAll());
                    flash("已重新自动排列");
                  }}
                  className="flex h-8 items-center gap-1.5 rounded-xl px-2.5 text-slate-100 transition hover:bg-white/12 disabled:opacity-40"
                >
                  <LayoutGrid size={14} />
                  <span>自动排列</span>
                </button>

                <div className="relative">
                  <button
                    type="button"
                    disabled={!items.length}
                    ref={collageTrigger}
                    onClick={() => setOpenMenu((m) => (m === "collage" ? null : "collage"))}
                    className="flex h-8 items-center gap-1 rounded-xl px-2.5 text-slate-100 transition hover:bg-white/12 disabled:opacity-40"
                  >
                    <Columns2 size={14} />
                    <span>拼图</span>
                    <ChevronDown size={12} className="opacity-70" />
                  </button>
                  {openMenu === "collage" && (
                    <div className="absolute bottom-10 left-0 z-50 w-36 rounded-xl border border-white/20 bg-slate-950/95 p-1.5 shadow-2xl">
                      {(
                        [
                          ["horizontal", "横向拼图", Columns2],
                          ["vertical", "纵向拼图", Rows2],
                          ["grid", "网格拼图", Grid2x2],
                          ["free", "自由拼图", Sparkles],
                        ] as const
                      ).map(([mode, label, Icon]) => (
                        <button
                          key={mode}
                          type="button"
                          onClick={() => openCollage(mode)}
                          className="flex w-full items-center gap-2 rounded-lg px-2.5 py-2 text-left hover:bg-white/10"
                        >
                          <Icon size={13} className="text-sky-300" />
                          <span>{label}</span>
                        </button>
                      ))}
                    </div>
                  )}
                </div>

                <span className="mx-0.5 h-4 w-px bg-white/15" />

                <div className="relative">
                  <button
                    type="button"
                    disabled={!items.length || busyBatch}
                    ref={saveTrigger}
                    onClick={() => setOpenMenu((m) => (m === "save" ? null : "save"))}
                    className="glass-btn-sky flex h-8 items-center gap-1 rounded-xl px-3 font-medium disabled:opacity-40"
                  >
                    {busyBatch ? <Loader2 size={13} className="animate-spin" /> : <Download size={13} />}
                    <span>全部保存</span>
                    <ChevronDown size={12} className="opacity-80" />
                  </button>
                  {openMenu === "save" && (
                    <div className="absolute bottom-10 right-0 z-50 w-40 rounded-xl border border-white/20 bg-slate-950/95 p-1.5 shadow-2xl">
                      <button
                        type="button"
                        onClick={() => void handleSaveBatch([], false)}
                        className="flex w-full items-center gap-2 rounded-lg px-2.5 py-2 text-left hover:bg-white/10"
                      >
                        <Download size={13} className="text-sky-300" />
                        <span>全部保存</span>
                      </button>
                      <button
                        type="button"
                        onClick={() => void handleSaveBatch([], true)}
                        className="flex w-full items-center gap-2 rounded-lg px-2.5 py-2 text-left hover:bg-white/10"
                      >
                        <History size={13} className="text-sky-300" />
                        <span>保存并查看</span>
                      </button>
                      <div className="my-1 border-t border-white/10" />
                      <button
                        type="button"
                        onClick={() => openCollage("free")}
                        className="flex w-full items-center gap-2 rounded-lg px-2.5 py-2 text-left hover:bg-white/10"
                      >
                        <Sparkles size={13} className="text-sky-300" />
                        <span>导出整块画布…</span>
                      </button>
                    </div>
                  )}
                </div>
              </>
            )}

            {/* CASE 2: Single Item Selected (adapts cleanly for Text Block vs Image/GIF) */}
            {singleSelected && singleSelected.kind === "text" && (
              <>
                <button
                  type="button"
                  onClick={() => setEditingTextId(singleSelected.id)}
                  className="flex h-8 items-center gap-1.5 rounded-xl px-2.5 text-slate-100 transition hover:bg-sky-500/20"
                >
                  <Pencil size={13.5} className="text-sky-300" />
                  <span>编辑</span>
                </button>
                {singleSelected.textStyle !== "color" && singleSelected.textStyle !== "link" && (
                  <button
                    type="button"
                    disabled={translatingTextId === singleSelected.id}
                    onClick={() => void handleTranslateTextCard(singleSelected)}
                    className="flex h-8 items-center gap-1.5 rounded-xl px-2.5 text-slate-100 transition hover:bg-sky-500/20 disabled:opacity-50"
                  >
                    {translatingTextId === singleSelected.id ? (
                      <Loader2 size={13.5} className="animate-spin text-sky-300" />
                    ) : (
                      <Languages size={13.5} className="text-sky-300" />
                    )}
                    <span>{translatingTextId === singleSelected.id ? "翻译中…" : "翻译"}</span>
                  </button>
                )}
                {singleSelected.textStyle === "link" && singleSelected.textContent && (
                  <button
                    type="button"
                    onClick={() =>
                      void invoke("open_external_url", {
                        url: singleSelected.textContent!.trim(),
                      }).catch(() => {})
                    }
                    className="flex h-8 items-center gap-1 rounded-xl px-2.5 text-slate-100 transition hover:bg-white/12"
                  >
                    <ExternalLink size={13.5} className="text-sky-300" />
                    <span>打开链接</span>
                  </button>
                )}

                <span className="mx-0.5 h-4 w-px bg-white/15" />

                <button
                  type="button"
                  onClick={() => void handleCopySingle(singleSelected.id)}
                  className="glass-btn-sky flex h-8 items-center gap-1 rounded-xl px-3 font-medium"
                >
                  {copiedId === singleSelected.id ? <Check size={13.5} /> : <Copy size={13.5} />}
                  <span>{copiedId === singleSelected.id ? "已复制" : "复制"}</span>
                </button>
                <button
                  type="button"
                  onClick={() => void handleSaveSingle(singleSelected.id, false)}
                  className="flex h-8 items-center gap-1 rounded-xl px-2.5 text-slate-100 transition hover:bg-white/12"
                >
                  <Download size={13.5} />
                  <span>保存</span>
                </button>
                <button
                  type="button"
                  onClick={() => void handleRemoveSelected()}
                  className="flex h-8 w-8 items-center justify-center rounded-xl text-rose-300 transition hover:bg-rose-500/20"
                  title="从画板移除 (Delete)"
                >
                  <Trash2 size={14} />
                </button>
              </>
            )}

            {singleSelected && singleSelected.kind !== "text" && (
              <>
                <button
                  type="button"
                  onClick={() => void handleOcrSingle(singleSelected.id, false)}
                  className="flex h-8 items-center gap-1.5 rounded-xl px-2.5 text-slate-100 transition hover:bg-sky-500/20"
                >
                  <ScanText size={14} className="text-sky-300" />
                  <span>识别文字</span>
                </button>
                <button
                  type="button"
                  onClick={() => void handleOcrSingle(singleSelected.id, true)}
                  className="flex h-8 items-center gap-1.5 rounded-xl px-2.5 text-slate-100 transition hover:bg-sky-500/20"
                >
                  <Languages size={14} className="text-sky-300" />
                  <span>翻译</span>
                </button>
                {singleSelected.kind === "image" && (
                  <button type="button" onClick={() => void handleCutout(singleSelected.id, true)}
                    className="flex h-8 items-center gap-1.5 rounded-xl px-2.5 text-slate-100 transition hover:bg-sky-500/20">
                    <Crop size={14} className="text-sky-300" />
                    <span>裁剪</span>
                  </button>
                )}
                {singleSelected.kind === "image" && (
                  <button type="button" onClick={() => void handleCutout(singleSelected.id)}
                    className="flex h-8 items-center gap-1.5 rounded-xl px-2.5 text-slate-100 transition hover:bg-sky-500/20">
                    <Scissors size={14} className="text-sky-300" />
                    <span>抠图</span>
                  </button>
                )}

                <span className="mx-0.5 h-4 w-px bg-white/15" />

                <button
                  type="button"
                  onClick={() => void handlePinSingle(singleSelected.id)}
                  className="flex h-8 items-center gap-1 rounded-xl px-2.5 text-slate-100 transition hover:bg-white/12"
                >
                  <Pin size={13.5} />
                  <span>钉住</span>
                </button>
                <button
                  type="button"
                  onClick={() => void handleCopySingle(singleSelected.id)}
                  className="glass-btn-sky flex h-8 items-center gap-1 rounded-xl px-3 font-medium"
                >
                  {copiedId === singleSelected.id ? <Check size={13.5} /> : <Copy size={13.5} />}
                  <span>{copiedId === singleSelected.id ? "已复制" : "复制"}</span>
                </button>
                <button
                  type="button"
                  onClick={() => void handleSaveSingle(singleSelected.id, false)}
                  className="flex h-8 items-center gap-1 rounded-xl px-2.5 text-slate-100 transition hover:bg-white/12"
                >
                  <Download size={13.5} />
                  <span>保存</span>
                </button>

                <div className="relative">
                  <button
                    type="button"
                    onClick={() =>
                      setOpenMenu((m) => (m === "singleMore" ? null : "singleMore"))
                    }
                    className="flex h-8 w-8 items-center justify-center rounded-xl text-slate-200 transition hover:bg-white/12"
                  >
                    <MoreHorizontal size={15} />
                  </button>
                  {openMenu === "singleMore" && (
                    <div className="absolute bottom-10 right-0 z-50 w-40 rounded-xl border border-white/20 bg-slate-950/95 p-1.5 shadow-2xl">
                      <button
                        type="button"
                        onClick={() => void handleSaveSingle(singleSelected.id, true)}
                        className="flex w-full items-center gap-2 rounded-lg px-2.5 py-2 text-left hover:bg-white/10"
                      >
                        <FolderDown size={13} />
                        <span>另存为…</span>
                      </button>
                      <button
                        type="button"
                        onClick={() => {
                          useBoardStore.getState().resetOriginalSize(singleSelected.id);
                          schedulePersist();
                          setOpenMenu(null);
                        }}
                        className="flex w-full items-center gap-2 rounded-lg px-2.5 py-2 text-left hover:bg-white/10"
                      >
                        <Maximize2 size={13} />
                        <span>1:1 原图尺寸</span>
                      </button>
                      <button
                        type="button"
                        onClick={() => {
                          useBoardStore.getState().bringToFront([singleSelected.id]);
                          schedulePersist();
                          setOpenMenu(null);
                        }}
                        className="flex w-full items-center gap-2 rounded-lg px-2.5 py-2 text-left hover:bg-white/10"
                      >
                        <span>置于顶层</span>
                      </button>
                      <button
                        type="button"
                        onClick={() => {
                          useBoardStore.getState().sendToBack([singleSelected.id]);
                          schedulePersist();
                          setOpenMenu(null);
                        }}
                        className="flex w-full items-center gap-2 rounded-lg px-2.5 py-2 text-left hover:bg-white/10"
                      >
                        <span>置于底层</span>
                      </button>
                      <div className="my-1 border-t border-white/10" />
                      <button
                        type="button"
                        onClick={() => void handleRemoveSelected()}
                        className="flex w-full items-center gap-2 rounded-lg px-2.5 py-2 text-left text-rose-300 hover:bg-rose-500/20"
                      >
                        <Trash2 size={13} />
                        <span>从画板移除</span>
                      </button>
                    </div>
                  )}
                </div>
              </>
            )}

            {/* CASE 3: Multiple Images Selected */}
            {selectedItems.length >= 2 && (
              <>
                <span className="px-2 font-mono text-[11px] text-sky-300">
                  已选 {selectedItems.length}
                </span>
                {selectedItems.some(i=>i.kind==="image")&&<button className="flex h-8 items-center gap-1 rounded-xl px-2 hover:bg-white/10" onClick={()=>void handleCutout(selectedItems.filter(i=>i.kind==="image").map(i=>i.id))}><Scissors size={14}/>{selectedItems.filter(i=>i.kind==="image").length>1?"批量抠图":"抠图"}</button>}

                <div className="relative">
                  <button
                    type="button"
                    onClick={() => setOpenMenu((m) => (m === "arrange" ? null : "arrange"))}
                    className="flex h-8 items-center gap-1 rounded-xl px-2.5 text-slate-100 transition hover:bg-white/12"
                  >
                    <LayoutGrid size={13.5} />
                    <span>排列</span>
                    <ChevronDown size={12} className="opacity-70" />
                  </button>
                  {openMenu === "arrange" && (
                    <div className="absolute bottom-10 left-0 z-50 w-32 rounded-xl border border-white/20 bg-slate-950/95 p-1.5 shadow-2xl">
                      {(
                        [
                          ["compact", "紧凑铺排"],
                          ["horizontal", "等高横排"],
                          ["vertical", "等宽竖排"],
                          ["grid", "整齐网格"],
                        ] as [ArrangeKind, string][]
                      ).map(([k, label]) => (
                        <button
                          key={k}
                          type="button"
                          onClick={() => {
                            useBoardStore.getState().runArrangeSelected(k);
                            schedulePersist();
                            setOpenMenu(null);
                          }}
                          className="flex w-full rounded-lg px-2.5 py-1.5 text-left hover:bg-white/10"
                        >
                          {label}
                        </button>
                      ))}
                    </div>
                  )}
                </div>

                <div className="relative">
                  <button
                    type="button"
                    onClick={() => setOpenMenu((m) => (m === "align" ? null : "align"))}
                    className="flex h-8 items-center gap-1 rounded-xl px-2.5 text-slate-100 transition hover:bg-white/12"
                  >
                    <AlignStartHorizontal size={13.5} />
                    <span>对齐</span>
                    <ChevronDown size={12} className="opacity-70" />
                  </button>
                  {openMenu === "align" && (
                    <div className="absolute bottom-10 left-0 z-50 w-36 rounded-xl border border-white/20 bg-slate-950/95 p-1.5 shadow-2xl">
                      {(
                        [
                          ["left", "左对齐", AlignStartVertical],
                          ["centerX", "水平居中", AlignCenterVertical],
                          ["right", "右对齐", AlignEndVertical],
                          ["top", "顶对齐", AlignStartHorizontal],
                          ["centerY", "垂直居中", AlignCenterHorizontal],
                          ["bottom", "底对齐", AlignEndHorizontal],
                        ] as [AlignKind, string, React.FC<{ size?: number; className?: string }>][]
                      ).map(([k, label, Icon]) => (
                        <button
                          key={k}
                          type="button"
                          onClick={() => {
                            useBoardStore.getState().runAlignSelected(k);
                            schedulePersist();
                            setOpenMenu(null);
                          }}
                          className="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left hover:bg-white/10"
                        >
                          <Icon size={13} className="text-sky-300" />
                          <span>{label}</span>
                        </button>
                      ))}
                    </div>
                  )}
                </div>

                <button
                  type="button"
                  onClick={() => {
                    const ok = selectionHasGroup
                      ? useBoardStore.getState().ungroupSelected()
                      : useBoardStore.getState().groupSelected();
                    if (ok) {
                      schedulePersist();
                      flash(selectionHasGroup ? "已取消分组" : "已合并为分组");
                    }
                  }}
                  className="flex h-8 items-center gap-1 rounded-xl px-2.5 text-slate-100 transition hover:bg-white/12"
                >
                  {selectionHasGroup ? <Ungroup size={13.5} /> : <Group size={13.5} />}
                  <span>{selectionHasGroup ? "解组" : "分组"}</span>
                </button>

                <span className="mx-0.5 h-4 w-px bg-white/15" />

                <div className="relative">
                  <button
                    type="button"
                    ref={collageTrigger}
                    onClick={() => setOpenMenu((m) => (m === "collage" ? null : "collage"))}
                    className="flex h-8 items-center gap-1 rounded-xl px-2.5 text-slate-100 transition hover:bg-white/12"
                  >
                    <Columns2 size={13.5} />
                    <span>拼图</span>
                    <ChevronDown size={12} className="opacity-70" />
                  </button>
                  {openMenu === "collage" && (
                    <div className="absolute bottom-10 left-0 z-50 w-36 rounded-xl border border-white/20 bg-slate-950/95 p-1.5 shadow-2xl">
                      {(
                        [
                          ["horizontal", "横向拼图", Columns2],
                          ["vertical", "纵向拼图", Rows2],
                          ["grid", "网格拼图", Grid2x2],
                          ["free", "自由拼图", Sparkles],
                        ] as const
                      ).map(([mode, label, Icon]) => (
                        <button
                          key={mode}
                          type="button"
                          onClick={() => openCollage(mode)}
                          className="flex w-full items-center gap-2 rounded-lg px-2.5 py-2 text-left hover:bg-white/10"
                        >
                          <Icon size={13} className="text-sky-300" />
                          <span>{label}</span>
                        </button>
                      ))}
                    </div>
                  )}
                </div>

                <div className="relative">
                  <button
                    type="button"
                    disabled={busyBatch}
                    onClick={() => setOpenMenu((m) => (m === "save" ? null : "save"))}
                    className="glass-btn-sky flex h-8 items-center gap-1 rounded-xl px-3 font-medium"
                  >
                    <Download size={13} />
                    <span>保存</span>
                    <ChevronDown size={12} className="opacity-80" />
                  </button>
                  {openMenu === "save" && (
                    <div className="absolute bottom-10 right-0 z-50 w-36 rounded-xl border border-white/20 bg-slate-950/95 p-1.5 shadow-2xl">
                      <button
                        type="button"
                        onClick={() => void handleSaveBatch(selectedIds, false)}
                        className="flex w-full items-center gap-2 rounded-lg px-2.5 py-2 text-left hover:bg-white/10"
                      >
                        <Download size={13} className="text-sky-300" />
                        <span>保存选中</span>
                      </button>
                      <button
                        type="button"
                        onClick={() => void handleSaveBatch(selectedIds, true)}
                        className="flex w-full items-center gap-2 rounded-lg px-2.5 py-2 text-left hover:bg-white/10"
                      >
                        <History size={13} className="text-sky-300" />
                        <span>保存并查看</span>
                      </button>
                    </div>
                  )}
                </div>

                <button
                  type="button"
                  onClick={() => void handleRemoveSelected()}
                  className="flex h-8 w-8 items-center justify-center rounded-xl text-rose-300 transition hover:bg-rose-500/20"
                  title="移除选中 (Delete)"
                >
                  <Trash2 size={14} />
                </button>
              </>
            )}
          </div>
        )}

        {/* Bottom-Left Zoom Controls & Bottom-Right Immersion Toggle */}
        {!immersion ? (
          <>
            <div
              onPointerDown={(e) => e.stopPropagation()}
              className="absolute bottom-2.5 left-3 z-20 flex items-center gap-0.5 rounded-xl border border-white/12 bg-slate-950/65 px-1.5 py-1 text-[11px] text-slate-200 backdrop-blur-md"
            >
              <button
                type="button"
                onClick={() => zoomCenter(1 / 1.2)}
                className="flex h-6 w-6 items-center justify-center rounded-lg hover:bg-white/10"
                title="缩小"
              >
                <Minus size={12} />
              </button>
              <button
                ref={zoomBadgeRef}
                type="button"
                onClick={resetZoom100}
                className="min-w-[44px] rounded-lg px-1 py-0.5 text-center font-mono hover:bg-white/10"
                title="原始比例 (Ctrl+1)"
              >
                {zoomPct}%
              </button>
              <button
                type="button"
                onClick={() => zoomCenter(1.2)}
                className="flex h-6 w-6 items-center justify-center rounded-lg hover:bg-white/10"
                title="放大"
              >
                <Plus size={12} />
              </button>
              <button
                type="button"
                onClick={() => fitAll()}
                className="flex h-6 w-6 items-center justify-center rounded-lg hover:bg-white/10"
                title="查看全部 (Ctrl+0)"
              >
                <Maximize2 size={11.5} />
              </button>
            </div>

            <button
              type="button"
              onPointerDown={(e) => e.stopPropagation()}
              onClick={() => useBoardStore.getState().setImmersion(true)}
              className="absolute bottom-2.5 right-3 z-20 flex h-8 items-center gap-1 rounded-xl border border-white/12 bg-slate-950/65 px-2.5 text-[11px] text-slate-300 backdrop-blur-md transition hover:bg-white/12 hover:text-white"
              title="沉浸模式（按 Tab 切换）"
            >
              <EyeOff size={12.5} />
              <span>沉浸</span>
            </button>
          </>
        ) : (
          <button
            type="button"
            onPointerDown={(e) => e.stopPropagation()}
            onClick={() => useBoardStore.getState().setImmersion(false)}
            className="absolute bottom-3 right-3 z-30 flex h-8 items-center gap-1.5 rounded-xl border border-white/15 bg-slate-950/55 px-2.5 text-[11px] text-slate-300 opacity-35 backdrop-blur-md transition hover:opacity-100 hover:text-white"
            title="退出沉浸模式 (Tab / Esc)"
          >
            <Eye size={13} />
            <span>Tab 恢复工具栏</span>
          </button>
        )}
      </div>

      {cutout&&<React.Suspense fallback={null}><BoardCutout {...cutout} close={closeCutout} done={applyCutout}/></React.Suspense>}
      {collageModal && (
        <CollageModal
          items={collageModal.items}
          initialMode={collageModal.mode}
          origin={collageModal.origin}
          exportLock={collageBusy}
          getPreviewUrl={previewCollageImage}
          onClose={() => setCollageModal(null)}
          onDone={(msg) => flash(msg)}
        />
      )}
    </div>
  );
};
