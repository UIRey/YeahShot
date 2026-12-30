import { create } from "zustand";
import type { BoardGroup, BoardItem, BoardStateDto, BoardViewport } from "@/lib/types";
import {
  alignTargetItems,
  arrangeTargetItems,
  autoPackItems,
  type AlignKind,
  type ArrangeKind,
} from "./boardLayout";

export interface BoardHistorySnapshot {
  items: BoardItem[];
  groups: BoardGroup[];
  arrangeMode: "auto" | "free";
}

type Snapshot = BoardHistorySnapshot;

const MAX_UNDO = 40;

interface BoardStoreState {
  boardId: string;
  hydrated: boolean;
  generation:number;
  revisionOwners: Record<string,string>;
  pendingHistory?: {boardId:string; past:Snapshot[]; future:Snapshot[]};
  boardName: string;
  items: BoardItem[];
  groups: BoardGroup[];
  viewport: BoardViewport;
  arrangeMode: "auto" | "free";
  showGrid: boolean;
  alwaysOnTop: boolean;
  hideOnCapture: boolean;
  incognito: boolean;
  maxItems: number;

  selectedIds: string[];
  immersion: boolean;
  recentIds: string[];
  focusedItemId: string | null;
  preFocusViewport: BoardViewport | null;

  past: Snapshot[];
  future: Snapshot[];

  hydrate: (dto: BoardStateDto, highlightNew?: boolean) => void;
  setBoardName: (name: string) => void;
  setViewport: (vp: BoardViewport) => void;
  setSelectedIds: (ids: string[]) => void;
  toggleSelect: (id: string, additive: boolean) => void;
  selectAll: () => void;
  clearSelection: () => void;
  setImmersion: (on: boolean) => void;
  setShowGrid: (on: boolean) => void;
  setAlwaysOnTop: (on: boolean) => void;
  setHideOnCapture: (on: boolean) => void;
  setFocusedReturn: (itemId: string | null, savedVp: BoardViewport | null) => void;
  clearRecent: (ids: string[]) => void;

  applyTranslation: (origin: {boardId:string; incognito:boolean}, item:BoardItem, source:string, translation:string, engine?:string) => "saved" | "changed" | "gone";
  pushUndoSnapshot: () => void;
  updateItemsLive: (updater: (items: BoardItem[]) => BoardItem[], enterFree?: boolean) => void;
  bringToFront: (ids: string[]) => void;
  sendToBack: (ids: string[]) => void;
  resetOriginalSize: (id: string) => void;
  runAutoArrangeAll: () => void;
  runArrangeSelected: (kind: ArrangeKind) => void;
  runAlignSelected: (kind: AlignKind) => void;
  groupSelected: () => boolean;
  ungroupSelected: () => boolean;
  undo: () => boolean;
  redo: () => boolean;
  restoreUndoState: (past: Snapshot[], future: Snapshot[], boardId?: string) => void;
}

function cloneSnap(s: { items: BoardItem[]; groups: BoardGroup[]; arrangeMode: "auto" | "free" }): Snapshot {
  return {
    items: s.items.map((i) => ({ ...i })),
    groups: s.groups.map((g) => ({ ...g })),
    arrangeMode: s.arrangeMode,
  };
}

// History describes layout, not ownership. Only the backend can add/remove
// assets. An older version of a replaced card occupies the same logical slot.
function reconcile(stack: Snapshot[], live: Snapshot, owners: Record<string,string>) {
  if (!live.items.length || !stack.length) return [];
  const valid = new Set(live.items.map(i=>i.id));
  return stack.map(snap=>{
    const covered = new Set<string>();
    const items = snap.items.filter(item=>{
      const id = owners[item.id] ?? item.id;
      if (!valid.has(id) || covered.has(id)) return false;
      covered.add(id);
      return true;
    });
    for (const item of live.items) if (!covered.has(item.id)) items.push({...item});
    const used = new Set(items.map(i=>i.groupId).filter(Boolean));
    const groups = [...snap.groups,...live.groups].filter(group=>used.delete(group.id));
    return {...snap,items,groups};
  });
}

function restoreSelection(s: BoardStoreState, snapshot: Snapshot) {
  const owner = (id:string) => s.revisionOwners[id] ?? id;
  const targets = new Map(snapshot.items.map(item=>[owner(item.id),item.id]));
  return s.selectedIds.flatMap(id=>targets.get(owner(id)) ?? []);
}

// Preserve the visible order inside both groups. Keep array order intact
// because the board also uses it for collection and export order.
function moveLayers(state: BoardStoreState, ids: string[], front: boolean) {
  if (!ids.length) return;
  const selected = new Set(ids);
  const current = [...state.items].sort((a, b) => a.zIndex - b.zIndex);
  const moving = current.filter(item => selected.has(item.id));
  const fixed = current.filter(item => !selected.has(item.id));
  const next = front ? [...fixed, ...moving] : [...moving, ...fixed];
  if (next.every((item, i) => current[i] === item)) return;

  const ranks = new Map(next.map((item, i) => [item.id, i + 1]));
  state.pushUndoSnapshot();
  state.updateItemsLive(items => items.map(item => {
    const zIndex = ranks.get(item.id) ?? item.zIndex;
    return zIndex === item.zIndex ? item : { ...item, zIndex };
  }));
}

export const useBoardStore = create<BoardStoreState>((set, get) => ({
  boardId: "default",
  hydrated: false,
  generation:0,
  revisionOwners: {},
  boardName: "临时收集",
  items: [],
  groups: [],
  viewport: { panX: 0, panY: 0, zoom: 1 },
  arrangeMode: "auto",
  showGrid: true,
  alwaysOnTop: false,
  hideOnCapture: true,
  incognito: false,
  maxItems: 150,

  selectedIds: [],
  immersion: false,
  recentIds: [],
  focusedItemId: null,
  preFocusViewport: null,

  past: [],
  future: [],

  hydrate: (dto, highlightNew = false) => {
    const state = get();
    const boardId = dto.boardId || "default";
    const switched = state.incognito !== dto.incognito || state.boardId !== boardId;
    const revisionOwners = dto.revisionOwners ?? {};
    const pending = state.pendingHistory;
    const history = !dto.incognito && pending?.boardId === boardId ? pending : switched ? {past:[],future:[]} : state;
    if (switched) highlightNew = false;
    const prevIds = new Set(get().items.map((i) => i.id));
    const newlyAdded = highlightNew
      ? dto.items.filter((i) => !prevIds.has(i.id)).map((i) => i.id)
      : [];
    const valid = new Set(dto.items.map((i) => i.id));
    const changed = !!pending || switched || valid.size !== prevIds.size || dto.items.some(i=>!prevIds.has(i.id));
    const focused = !switched && !!state.focusedItemId && valid.has(state.focusedItemId);
    set((s) => ({
      generation: s.generation + Number(switched || (s.items.length>0 && dto.items.length===0)),
      boardId, hydrated:true, pendingHistory:undefined, revisionOwners,
      past: changed ? reconcile(history.past,dto,revisionOwners) : history.past,
      future: changed ? reconcile(history.future,dto,revisionOwners) : history.future,
      boardName: dto.boardName || s.boardName || "临时收集",
      items: dto.items,
      groups: dto.groups,
      // Keep user's current live viewport if already hydrated and just receiving new items
      viewport: s.items.length > 0 && dto.items.length > 0 && highlightNew ? s.viewport : dto.viewport,
      arrangeMode: dto.arrangeMode === "free" ? "free" : "auto",
      showGrid: dto.showGrid,
      alwaysOnTop: dto.alwaysOnTop,
      hideOnCapture: dto.hideOnCapture,
      incognito: dto.incognito,
      maxItems: dto.maxItems || 150,
      selectedIds: switched ? [] : s.selectedIds.filter((id) => valid.has(id)),
      ...(!focused ? {focusedItemId:null, preFocusViewport:null} : {}),
      recentIds: switched ? [] : [...s.recentIds.filter(id=>valid.has(id)), ...newlyAdded],
    }));
  },

  setBoardName: (boardName) => set({ boardName: boardName.trim() || "临时收集" }),

  setViewport: (viewport) => set({ viewport }),

  setSelectedIds: (selectedIds) => set({ selectedIds }),

  toggleSelect: (id, additive) => {
    const { items, selectedIds } = get();
    const target = items.find((i) => i.id === id);
    if (!target) return;
    // Selecting an item in a group selects the entire group unless already inside single override
    const groupMembers = target.groupId
      ? items.filter((i) => i.groupId === target.groupId).map((i) => i.id)
      : [id];

    if (!additive) {
      set({ selectedIds: groupMembers });
      return;
    }
    const cur = new Set(selectedIds);
    const allSelected = groupMembers.every((m) => cur.has(m));
    if (allSelected) {
      for (const m of groupMembers) cur.delete(m);
    } else {
      for (const m of groupMembers) cur.add(m);
    }
    set({ selectedIds: [...cur] });
  },

  selectAll: () => set((s) => ({ selectedIds: s.items.map((i) => i.id) })),

  clearSelection: () => set({ selectedIds: [] }),

  setImmersion: (immersion) => set({ immersion }),
  setShowGrid: (showGrid) => set({ showGrid }),
  setAlwaysOnTop: (alwaysOnTop) => set({ alwaysOnTop }),
  setHideOnCapture: (hideOnCapture) => set({ hideOnCapture }),
  setFocusedReturn: (focusedItemId, preFocusViewport) => set({ focusedItemId, preFocusViewport }),

  clearRecent: (ids) =>
    set((s) => {
      const rem = new Set(ids);
      return { recentIds: s.recentIds.filter((id) => !rem.has(id)) };
    }),

  applyTranslation: (origin, item, source, translation, engine) => {
    const s = get();
    if (s.boardId !== origin.boardId || s.incognito !== origin.incognito) return "gone";
    const live = s.items.find(i=>i.id===item.id);
    if (!live || live.kind !== "text") return "gone";
    if (live.textContent !== item.textContent || live.textSecondary !== item.textSecondary ||
        live.textStyle !== item.textStyle) return "changed";
    // Keep layout edits made while the translation request was in flight.
    const updated: BoardItem = {
      ...live, textStyle:"translate", textSecondary:source, textContent:translation,
      sourceLabel:engine ? "翻译 · "+engine : "双语", displayH:Math.max(live.displayH,160),
    };
    set({
      items: s.items.map(i=>i===live ? updated : i),
      past: [...s.past.slice(-(MAX_UNDO-1)),cloneSnap(s)],
      future: [],
    });
    return "saved";
  },

  pushUndoSnapshot: () => {
    const s = get();
    const snap = cloneSnap(s);
    const past = [...s.past.slice(-(MAX_UNDO - 1)), snap];
    set({ past, future: [] });
  },

  updateItemsLive: (updater, enterFree = false) =>
    set((s) => ({
      items: updater(s.items),
      arrangeMode: enterFree ? "free" : s.arrangeMode,
    })),

  bringToFront: (ids) => moveLayers(get(), ids, true),
  sendToBack: (ids) => moveLayers(get(), ids, false),

  resetOriginalSize: (id) => {
    get().pushUndoSnapshot();
    set((s) => ({
      arrangeMode: "free",
      items: s.items.map((i) =>
        i.id === id ? { ...i, displayW: i.width, displayH: i.height, pinnedPos: true } : i,
      ),
    }));
  },

  runAutoArrangeAll: () => {
    const s = get();
    if (!s.items.length) return;
    s.pushUndoSnapshot();
    set({
      arrangeMode: "auto",
      items: autoPackItems(s.items, false),
    });
  },

  runArrangeSelected: (kind) => {
    const s = get();
    const ids = new Set(s.selectedIds.length >= 2 ? s.selectedIds : s.items.map((i) => i.id));
    if (ids.size < 2) return;
    s.pushUndoSnapshot();
    set({
      arrangeMode: "free",
      items: arrangeTargetItems(s.items, ids, kind),
    });
  },

  runAlignSelected: (kind) => {
    const s = get();
    if (s.selectedIds.length < 2) return;
    s.pushUndoSnapshot();
    set({
      arrangeMode: "free",
      items: alignTargetItems(s.items, new Set(s.selectedIds), kind),
    });
  },

  groupSelected: () => {
    const s = get();
    if (s.selectedIds.length < 2) return false;
    s.pushUndoSnapshot();
    const sel = new Set(s.selectedIds);
    const gid = `grp-${Date.now().toString(36)}`;
    const nextGroup: BoardGroup = { id: gid, name: `分组 ${s.groups.length + 1}` };
    const nextItems = s.items.map((i) => (sel.has(i.id) ? { ...i, groupId: gid } : i));
    const used = new Set(nextItems.map((i) => i.groupId).filter(Boolean));
    set({
      items: nextItems,
      groups: [...s.groups.filter((g) => used.has(g.id)), nextGroup],
    });
    return true;
  },

  ungroupSelected: () => {
    const s = get();
    const sel = new Set(s.selectedIds);
    const hasGroup = s.items.some((i) => sel.has(i.id) && i.groupId);
    if (!hasGroup) return false;
    s.pushUndoSnapshot();
    const nextItems = s.items.map((i) => (sel.has(i.id) ? { ...i, groupId: null } : i));
    const used = new Set(nextItems.map((i) => i.groupId).filter(Boolean));
    set({
      items: nextItems,
      groups: s.groups.filter((g) => used.has(g.id)),
    });
    return true;
  },

  undo: () => {
    const s = get();
    if (!s.past.length) return false;
    const prev = s.past[s.past.length - 1];
    const current = cloneSnap(s);
    set({
      items: prev.items,
      selectedIds: restoreSelection(s, prev),
      focusedItemId: null, preFocusViewport: null,
      groups: prev.groups,
      arrangeMode: prev.arrangeMode,
      past: s.past.slice(0, -1),
      future: [current, ...s.future.slice(0, MAX_UNDO - 1)],
    });
    return true;
  },

  redo: () => {
    const s = get();
    if (!s.future.length) return false;
    const next = s.future[0];
    const current = cloneSnap(s);
    set({
      items: next.items,
      selectedIds: restoreSelection(s, next),
      focusedItemId: null, preFocusViewport: null,
      groups: next.groups,
      arrangeMode: next.arrangeMode,
      past: [...s.past.slice(-(MAX_UNDO - 1)), current],
      future: s.future.slice(1),
    });
    return true;
  },

  restoreUndoState: (past, future, boardId) => {
    const state = get();
    const history = {
      past: Array.isArray(past) ? past.slice(-MAX_UNDO) : [],
      future: Array.isArray(future) ? future.slice(0, MAX_UNDO) : [],
    };
    if (boardId && !state.hydrated) {
      set({pendingHistory:{boardId,...history}});
      return;
    }
    if (boardId && (boardId !== state.boardId || state.incognito || state.past.length || state.future.length)) return;
    set({
      past: reconcile(history.past, state, state.revisionOwners),
      future: reconcile(history.future, state, state.revisionOwners),
    });
  },
}));
