// Stage 1 Unified Workspace E2E test (synthetic fixtures only; zero real disk/clipboard/history writes).
// Verifies:
// 1. Default open -> Infinite Board ("临时收集") with collapsed 44px icon rail
// 2. Sidebar expand/collapse preserves canvas center anchor (panX compensation)
// 3. Pointer-drag (>6px) history screenshot & clipboard image onto canvas -> lands at world coords, suppresses click-to-copy
// 4. Multi-select -> Collage modal -> Save & View
// 5. Viewport culling with 48 off-screen items (unmounts off-screen <img> elements)
// 6. On-demand lazy Settings modal & QuickTranslate modal + layered Esc + Tab immersion
const fs = require("node:fs"),
  path = require("node:path"),
  assert = require("node:assert/strict");
const d = fs.mkdtempSync(path.join(require("node:os").tmpdir(), "ys-unified-"));

const svgImg = (bg, label) =>
  "data:image/svg+xml;base64," +
  Buffer.from(
    `<svg xmlns="http://www.w3.org/2000/svg" width="320" height="200"><rect width="320" height="200" rx="8" fill="${bg}"/><text x="20" y="108" fill="#f8fafc" font-size="18" font-family="Segoe UI, sans-serif">${label}</text></svg>`,
  ).toString("base64");

const IMG_HIST = svgImg("#1e3a5f", "Yesterday Screenshot");
const IMG_CLIP = svgImg("#26463a", "Clipboard Image");

const entryCode = `
import React from "react";
import { createRoot } from "react-dom/client";
import { SettingsApp } from "./src/windows/settings/SettingsApp";

const calls = [];
const events = {};
let nextTab = "board";
let boardItems = [];
let seq = 1;

function makeBoardDto() {
  return {
    version: 2,
    boardId: "default",
    boardName: "临时收集",
    viewport: { panX: 0, panY: 0, zoom: 1 },
    arrangeMode: "auto",
    showGrid: true,
    alwaysOnTop: false,
    hideOnCapture: true,
    incognito: false,
    maxItems: window.limitBoard || 50,
    groups: [],
    items: boardItems.map((i) => ({ ...i })),
  };
}

let cbId = 1;
const callbacks = new Map();

window.__TAURI_INTERNALS__ = {
  metadata: {
    currentWindow: { label: "settings" },
    currentWebview: { label: "settings", windowLabel: "settings" },
  },
  transformCallback(fn, once) {
    const id = cbId++;
    callbacks.set(id, { fn, once });
    return id;
  },
  unregisterCallback(id) {
    callbacks.delete(id);
  },
  async invoke(cmd, args = {},options = {}) {
    calls.push({ cmd, args });
    if (cmd==="board_reference") return "Ctrl+Alt+T";
    if (cmd==="take_board_focus" && args.ids.includes("view-after-export")) {
      if(!window.gotFocus){window.gotFocus=true;return "view-after-export"}
      if(args.ids.includes("inline-result") && !window.lateFocus){
        window.lateFocus=true
        await tick(340)
        return "view-after-export"
      }
      return null
    }
    if (cmd === "plugin:event|listen") {
      events[args.event] = args.handler;
      return args.handler;
    }
    if (cmd === "plugin:event|unlisten") return null;
    if (cmd === "take_tab") {
      const t = nextTab;
      nextTab = null;
      return t;
    }
    if (cmd === "take_idle_draft") return null;
    if (cmd === "take_workbench_trigger") return false;
    if (cmd === "get_settings") {
      return {
        appVersion: "2.11.9",
        isPortable: false,
        providerId: "builtin_free",
        vlmProviderId: "",
        vlmEnabled: false,
        targetLang: "auto",
        promptTemplateId: "general",
        customPrompt: "",
        aiPhraseAlign: false,
        apiBaseUrl: "",
        apiModel: "",
        hasApiKey: false,
        vlmBaseUrl: "",
        vlmModel: "",
        hasVlmApiKey: false,
        vlmMaxEdgePx: 1280,
        proxyUrl: "",
        autostart: false,
        incognitoMode: false,
        glassTier: "L1",
        adaptiveGlass: true,
        paperPins: false,
        clipboardHistoryEnabled: true,
        clipboardLimit: 200,
        clipboardMb: 200,
        historyMaxMb: 200,
        historyRetentionDays: 30,
        strictHotkeyHook: true,
        imageFormat: "png",
        imageQuality: 92,
        exportScaleMode: "physical",
        colorFormat: "HEX",
        ocrIdleUnloadSecs: 180,
        ocrTier: "fast",
        screenshotDir: "C:\\\\Temp",
        modelProfiles: [],
        activeProfileId: "",
        hotkeys: {
          translateCapture: "Alt+Q",
          screenshotCapture: "F1",
          nestedCapture: "Alt+F1",
          boardToggle: "Alt+B",
          colorPicker: "Alt+C",
          repeatTranslate: "Alt+R",
          clipboardTranslate: "Alt+V",
          clipboardHistory: "Alt+Shift+V",
        },
      };
    }
    if(cmd==="board_library"){
      const state=makeBoardDto()
      if(args.action==="rename")state.boardName=args.name
      return {state,cards:[{name:state.boardName,id:"default",covers:[],count:state.items.length},{name:"参考",id:"other",covers:[],count:0}]}
    }
    if(cmd==="matting_output"){
      if(!options.headers["x-session"]?.startsWith("edit-")||options.headers["x-action"]!=="insert")throw Error("bad editor output")
      const item={...boardItems[0],id:"inline-result"}
      boardItems.push(item)
      return item.id
    }
    if(cmd==="matting_batch_item"){
      const count=calls.filter(c=>c.cmd===cmd).length
      if(count===1)throw Error("sample failed")
      if(count===4){await tick(180); throw Error("cancelled")}
      const item={...boardItems[0],id:"batch-"+count}
      boardItems.push(item)
      return item.id
    }
    if(cmd==="matting_board_item")return "edit-"+calls.length
    if(cmd==="crop_board_image")return boardItems[0].id
    if(cmd==="matting_source")return new Uint8Array([1,0,0,0,1,0,0,0,1,255,0,0,255]).buffer
    if(cmd==="matting_preview")return new Uint8Array([255,0,0,255]).buffer
    if (cmd === "plugin:dialog|save") return null;
    if (cmd === "copy_history_thumbnail") throw new Error("原图不可用");
    if (cmd === "plugin:dialog|message") return window.confirmBoardClear ? "清空" : "取消";
    if (cmd === "clear_board") {
      if (args.boardId!=="default" || args.incognito!==false || args.ids.length!==boardItems.length)
        throw Error("invalid clear target")
      const incoming={...boardItems[0],id:"post-clear"}
      boardItems=[]
      const dto=makeBoardDto()
      emit("board-state-updated",dto)
      await tick(20)
      boardItems=[incoming]
      emit("board-state-updated",makeBoardDto())
      await tick(20)
      return dto
    }
    if (cmd === "get_board_state") return makeBoardDto();
    if (cmd === "save_board_layout") { if (window.failSave) throw Error("disk full"); return null; }
    if (cmd === "rename_board") return { ...makeBoardDto(), boardName: args.name };
    if (cmd === "add_history_item_to_board" || cmd === "add_clipboard_item_to_board") {
      const id = "bd-" + seq++;
      const x = typeof args.anchorX === "number" ? Math.round(args.anchorX - 160) : (boardItems.length * 360);
      const y = typeof args.anchorY === "number" ? Math.round(args.anchorY - 100) : 0;
      const isClipText = cmd === "add_clipboard_item_to_board" && args.id === "fedcba9876543210";
      const isHistGif = cmd === "add_history_item_to_board" && args.id === "h-gif-1";
      boardItems.push({
        id,
        kind: isClipText ? "text" : isHistGif ? "gif" : "image",
        width: isClipText ? 280 : 640,
        height: isClipText ? 120 : 400,
        x,
        y,
        displayW: isClipText ? 280 : 320,
        displayH: isClipText ? 120 : 200,
        zIndex: boardItems.length + 1,
        depth: 1,
        isCollage: !isClipText && !isHistGif,
        createdLabel: "15:00:00",
        pinnedPos: typeof args.anchorX === "number",
        groupId: null,
        textContent: isClipText ? "hello clipboard" : null,
        textStyle: isClipText ? "note" : null,
      });
      return makeBoardDto();
    }
    if(cmd==="add_media_bytes_to_board" && args.name==="lazy.png"){
      boardItems.push({...boardItems[0],id:"lazy"})
      return makeBoardDto()
    }
    if (cmd === "add_text_to_board") {
      const id = "bd-" + seq++;
      boardItems.push({
        id,
        kind: "text",
        width: 280,
        height: 120,
        x: Math.round((args.anchorX || 0) - 140),
        y: Math.round((args.anchorY || 0) - 60),
        displayW: 280,
        displayH: 120,
        zIndex: boardItems.length + 1,
        depth: 1,
        isCollage: false,
        createdLabel: "15:00:00",
        pinnedPos: true,
        groupId: null,
        textContent: args.text,
        textStyle: args.style || "note",
      });
      return makeBoardDto();
    }
    if (cmd === "add_url_to_board") {
      const id = "bd-" + seq++;
      boardItems.push({
        id,
        kind: "image",
        width: 800,
        height: 600,
        x: Math.round((args.anchorX || 0) - 160),
        y: Math.round((args.anchorY || 0) - 120),
        displayW: 320,
        displayH: 240,
        zIndex: boardItems.length + 1,
        depth: 1,
        isCollage: false,
        createdLabel: "15:00:00",
        pinnedPos: true,
        groupId: null,
      });
      return makeBoardDto();
    }
    if (cmd === "query_history") {
      if (window.large) {
        const first = args.after ? Number(args.after.slice(2)) + 1 : 0;
        return {items:Array.from({length:Math.min(500-first,args.limit)},(_,k)=>({
          id:"h-"+(first+k),kind:"translate",createdAt:Math.floor(Date.now()/1000),
          createdLabel:"test",sourceText:"text",translatedText:"ok",thumbFile:"",width:0,height:0
        })),stats:{totalCount:500,storageBytes:0}};
      }
      return {
        items: [
          {
            id: "h-yesterday-1",
            kind: "screenshot",
            createdAt: Math.floor(Date.now() / 1000) - 86400,
            createdLabel: "昨天 14:20",
            favorite: true,
            sourceText: "",
            translatedText: "",
            targetLang: "",
            engineLabel: "本地保存",
            width: 640,
            height: 400,
            savedPath: "C:\\\\Temp\\\\yesterday.png",
            thumbFile: "h-yesterday-1.jpg",
            colorHex: "",
            colorRgb: "",
            colorHsl: "",
            colorOklch: "",
            contrastWhite: "",
            contrastBlack: "",
          },
          {
            id: "h-gif-1",
            kind: "gif",
            createdAt: Math.floor(Date.now() / 1000) - 3600,
            createdLabel: "今天 14:20",
            favorite: false,
            sourceText: "",
            translatedText: "",
            targetLang: "",
            engineLabel: "GIF 录制",
            width: 480,
            height: 300,
            savedPath: "C:\\\\Temp\\\\demo.gif",
            thumbFile: "h-gif-1.jpg",
            colorHex: "",
            colorRgb: "",
            colorHsl: "",
            colorOklch: "",
            contrastWhite: "",
            contrastBlack: "",
          },
        ],
        stats: {
          totalCount: 2,
          translateCount: 0,
          screenshotCount: 1,
          gifCount: 1,
          colorCount: 0,
          favoriteCount: 1,
          storageBytes: 4096,
        },
      };
    }
    if (cmd === "panel_action" && args.action === "state") {
      return { private: false, enabled: true, keys: {} };
    }
    if (cmd === "list_clipboard_entries") {
      if (window.large) return Array.from({length:500},(_,i)=>({id:"c-"+i,kind:"Text",text:"sample "+i,pinned:false}));
      return [
        { id: "0123456789abcdef", kind: "Image", text: "图片 640x400", pinned: true },
        { id: "fedcba9876543210", kind: "Text", text: "hello clipboard", pinned: false },
      ];
    }
    if (cmd === "compose_board_collage") return "已复制横向拼图";
    if (cmd === "save_board_items") return { saved: 2, indexed: 2, failed: [], incognito: false };
    if (cmd === "get_hotkey_warnings" || cmd === "get_monitors_info") return [];
    return null;
  },
};

function emit(name, payload) {
  const h = events[name];
  if (h && callbacks.has(h)) {
    callbacks.get(h).fn({ event: name, payload });
  }
}

const tick = (ms = 90) => new Promise((r) => setTimeout(r, ms));
const findBtn = (txt) => [...document.querySelectorAll("button")].find((b) => b.textContent.trim().includes(txt));

(async () => {
  localStorage.clear();
  createRoot(document.getElementById("root")).render(<SettingsApp />);
  await tick(140);
  await tick(100);

  const banner = document.querySelector('[role="banner"]');
  const drag = banner.querySelector('[data-tauri-drag-region]');
  const controls = ["最小化","最大化","关闭"].map(label => banner.querySelector('button[aria-label="'+label+'"]'));
  const fits = [720,1060].every(width => {
    banner.style.width = width+"px";
    return drag.offsetWidth >= 48 && banner.scrollWidth <= width &&
      controls.every(b => b.offsetWidth >= 36 && b.getBoundingClientRect().right <= width);
  });
  banner.style.width = "";
  controls.forEach(b => b.click());
  const titleControls = fits && ["minimize","toggle_maximize","close"].every(action =>
    calls.some(c => c.cmd === "plugin:window|"+action && c.args.label === "settings"));

  document.documentElement.dataset.theme = "light";
  const boardTools = getComputedStyle(document.querySelector(".ys-board-tools"));
  if(!boardTools.backgroundImage.includes("linear-gradient") || boardTools.color!=="rgb(16, 27, 41)")
    throw Error("board toolbar light contrast");
  const tools = ["透明度","穿透","置顶"].map(label => banner.querySelector('button[aria-label="'+label+'"]'));
  const lightToolbar = getComputedStyle(banner).backgroundColor === "rgb(250, 251, 252)" &&
    tools.every(b => !b.textContent.trim() && b.querySelector("svg") && b.offsetWidth === 28) &&
    getComputedStyle(findBtn("快译").querySelector("svg")).color === getComputedStyle(findBtn("设置").querySelector("svg")).color;
  document.documentElement.dataset.theme = "dark";

  // 1. Default open shows unified board ("临时收集"), sidebar collapsed
  const defaultBoardHome =
    document.body.textContent.includes("临时收集") &&
    document.body.textContent.includes("拖入图片或粘贴") &&
    !document.querySelector("aside");

  // 2. Open History sidebar & verify pointer-drag (>6px) drops onto canvas without triggering copy_history_thumbnail
  document.querySelector('button[aria-label="历史"]').click();
  await tick(180);
  const historySidebarOpen = !!document.querySelector("aside") && document.body.textContent.includes("昨天");
  function verifyLightSurface(selector) {
    const node = document.querySelector(selector);
    if (!node) throw Error("Missing "+selector);
    node.getAnimations().forEach(anim => anim.finish());
    const css = getComputedStyle(node);
    const luminance = color => {
      const ctx = document.createElement("canvas").getContext("2d");
      ctx.fillStyle=color;
      ctx.fillRect(0,0,1,1);
      const rgb = Array.from(ctx.getImageData(0,0,1,1).data).slice(0,3).map(n => n/255)
        .map(n => n<=.04045 ? n/12.92 : ((n+.055)/1.055)**2.4);
      return .2126*rgb[0]+.7152*rgb[1]+.0722*rgb[2];
    };
    const bg = luminance(css.backgroundColor);
    if(bg<.75 || (bg+.05)/(luminance(css.color)+.05)<4.5)
      throw Error(selector+" "+css.color+" on "+css.backgroundColor);
  }
  const before = getComputedStyle(document.querySelector("aside")).backgroundColor;
  document.documentElement.dataset.theme = "light";
  verifyLightSurface("aside");
  verifyLightSurface(".ys-history-date");
  verifyLightSurface("aside article");
  document.documentElement.dataset.theme = "dark";
  if (getComputedStyle(document.querySelector("aside")).backgroundColor !== before) throw Error("dark sidebar");
  document.documentElement.dataset.theme = "light";
  // 2b. Also drag the GIF history item onto canvas!
  const gifCard = document.querySelector("aside button[title*='预览 GIF']").closest("article");
  const screenshotCard = document.querySelector("aside button[title*='点击复制原图']").closest("article");
  // Hold protocol errors so the two preview states can be tested deterministically.
  const holdImageError = e => {
    if (e.target instanceof HTMLImageElement) e.stopImmediatePropagation();
  };
  window.addEventListener("error", holdImageError, true);
  screenshotCard.querySelector("button[title*='拖入']").dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
  await tick(60);
  const saveOriginal = document.querySelector('button[title="另存为文件"]');
  const copyOriginal = document.querySelector('button[title="复制原图到剪贴板"]');
  saveOriginal.click();
  await tick(40);
  const cancelledSave = calls.some(c => c.cmd === "plugin:dialog|save") &&
    !calls.some(c => c.cmd === "save_history_original") && !saveOriginal.textContent.includes("已保存");
  copyOriginal.click();
  await tick(40);
  const copyFailure = document.body.textContent.includes("原图不可用") && !copyOriginal.textContent.includes("已复制");
  window.removeEventListener("error", holdImageError, true);
  document.querySelector('img[src*="history-original"]').dispatchEvent(new Event("error"));
  await tick(60);
  const missingOriginal = saveOriginal.disabled && copyOriginal.disabled &&
    !document.querySelector('img[src*="history-original"]');
  window.addEventListener("error", holdImageError, true);
  document.querySelector('[role="alert"] button').click();
  await tick(60);
  const originalRetried = !!document.querySelector('img[src*="history-original"]');
  document.querySelector('button[title="关闭 (Esc)"]').click();
  window.removeEventListener("error", holdImageError, true);
  await tick(50);
  const beforeDragCopies = calls.filter(c => c.cmd === "copy_history_thumbnail").length;
  const scRect = screenshotCard.getBoundingClientRect();
  screenshotCard.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0, clientX: scRect.left + 20, clientY: scRect.top + 20 }));
  window.dispatchEvent(new PointerEvent("pointermove", { bubbles: true, clientX: 640, clientY: 260 }));
  await tick(50);
  window.dispatchEvent(new PointerEvent("pointerup", { bubbles: true, clientX: 640, clientY: 260 }));
  screenshotCard.querySelector("button[title*='拖入']")?.click(); // simulate browser click after pointerup
  await tick(120);

  const gifRect = gifCard.getBoundingClientRect();
  gifCard.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0, clientX: gifRect.left + 20, clientY: gifRect.top + 20 }));
  window.dispatchEvent(new PointerEvent("pointermove", { bubbles: true, clientX: 720, clientY: 360 }));
  await tick(50);
  window.dispatchEvent(new PointerEvent("pointerup", { bubbles: true, clientX: 720, clientY: 360 }));
  await tick(120);

  const histDropCall = calls.find((c) => c.cmd === "add_history_item_to_board" && c.args.id === "h-yesterday-1");
  const gifDropOk = !!document.querySelector('[data-board-kind="gif"]');
  const noCopyOnDrag = calls.filter(c => c.cmd === "copy_history_thumbnail").length === beforeDragCopies;

  // 3. Switch to Clipboard sidebar & drag BOTH clipboard image AND clipboard text onto canvas!
  document.querySelector('aside button:first-child').click();
  await tick(150);
  verifyLightSurface("aside article");
  const clipCards = document.querySelectorAll("aside article");
  const clipCard = clipCards[0];
  if (!clipCard) throw new Error("missing clipboard card");
  const clipRect = clipCard.getBoundingClientRect();
  clipCard.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0, clientX: clipRect.left + 20, clientY: clipRect.top + 20 }));
  window.dispatchEvent(new PointerEvent("pointermove", { bubbles: true, clientX: 780, clientY: 320 }));
  await tick(50);
  window.dispatchEvent(new PointerEvent("pointerup", { bubbles: true, clientX: 780, clientY: 320 }));
  await tick(120);
  const clipTextCard = clipCards[1];
  const ctRect = clipTextCard.getBoundingClientRect();
  clipTextCard.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0, clientX: ctRect.left + 20, clientY: ctRect.top + 20 }));
  window.dispatchEvent(new PointerEvent("pointermove", { bubbles: true, clientX: 820, clientY: 420 }));
  await tick(50);
  window.dispatchEvent(new PointerEvent("pointerup", { bubbles: true, clientX: 820, clientY: 420 }));
  await tick(120);
  const clipDropCall = calls.find((c) => c.cmd === "add_clipboard_item_to_board" && c.args.id === "0123456789abcdef");
  const textDropOk = !!document.querySelector('[data-board-kind="text"]');

  // 3b. External HTML5 Drop from a webpage (image HTML + plain text) onto canvas stage
  const stageEl = document.querySelector('[data-board-world]').parentElement;
  const webImgDt = new DataTransfer();
  webImgDt.setData("text/html", '<img src="https://example.com/photo.webp" alt="Web Photo">');
  stageEl.dispatchEvent(new DragEvent("drop", { bubbles: true, cancelable: true, dataTransfer: webImgDt, clientX: 600, clientY: 300 }));
  await tick(120);
  const webImgDropOk = calls.some((c) => c.cmd === "add_url_to_board" && c.args.url === "https://example.com/photo.webp");

  const webTxtDt = new DataTransfer();
  webTxtDt.setData("text/plain", "Dragged snippet from webpage");
  stageEl.dispatchEvent(new DragEvent("drop", { bubbles: true, cancelable: true, dataTransfer: webTxtDt, clientX: 660, clientY: 340 }));
  await tick(120);
  const webTxtDropOk = calls.some((c) => c.cmd === "add_text_to_board" && c.args.text === "Dragged snippet from webpage");

  // 4. Favorites tab aggregates both History and Clipboard stars
  findBtn("收藏").click();
  await tick(150);
  verifyLightSurface(".ys-assets .ys-asset-card");
  const favoritesAggregated =
    document.querySelector("aside")?.textContent.includes("历史") &&
    document.querySelector("aside")?.textContent.includes("剪贴板");

  // Collapse sidebar back
  document.querySelector('button[title="收起素材侧栏"]').click();
  await tick(80);
  const sidebarCollapsed = !document.querySelector("aside");

  // 5. Open Collage & Save
  findBtn("拼图").click();
  await tick(60);
  findBtn("横向拼图").click();
  await tick(80);
  const collageOpened = document.body.textContent.includes("拼图与导出");
  findBtn("拼图并复制").click();
  await tick(100);
  const collageReq = calls.find(c => c.cmd === "compose_board_collage")?.args.req;
  const collageCalled = boardItems.some(it => it.isCollage) && boardItems.some(it => it.kind === "text") &&
    boardItems.every(it => collageReq?.itemIds.includes(it.id) &&
      (it.kind !== "text" || collageReq.textCards[it.id]?.startsWith("iVBOR")));

  emit("board-state-updated", { ...makeBoardDto(), saveFailed: true, loadFailed: true });
  await tick(60);
  if (!document.body.textContent.includes("已暂停自动保存") || document.body.textContent.includes("画板未保存"))
    throw Error("Unreadable board should not offer a destructive retry");
  emit("board-state-updated", makeBoardDto());
  await tick(60);
  if (document.body.textContent.includes("已暂停自动保存")) throw Error("Stale board warning");
  // 6. Viewport culling: push 48 spread-out items via board-state-updated and verify off-screen <img> are unloaded!
  const manyItems = [];
  for (let i = 0; i < 48; i++) {
    manyItems.push({
      id: "many-" + i,
      width: 1920,
      height: 1080,
      x: (i % 8) * 1200,
      y: Math.floor(i / 8) * 900,
      displayW: 360,
      displayH: 220,
      zIndex: i + 1,
      depth: 1,
      isCollage: false,
      createdLabel: "15:01:00",
      pinnedPos: true,
      groupId: null,
    });
  }
  emit("board-state-updated", { ...makeBoardDto(), viewport: { panX: 0, panY: 0, zoom: 1 }, items: manyItems });
  await tick(120);
  const renderedCanvasImgs = document.querySelectorAll("[data-board-world] img").length;
  const cullingWorked = renderedCanvasImgs > 0 && renderedCanvasImgs < 12;

  // Drag farther than the preload ring without releasing, then release between frames.
  const stage = document.querySelector("[data-board-world]").parentElement;
  const pan = (target, type, x) => target.dispatchEvent(new PointerEvent(type, {
    bubbles: true, button: 1, clientX: x, clientY: 180,
  }));
  // Chrome's virtual clock does not guarantee a compositor frame between synthetic events.
  const nativeRaf = window.requestAnimationFrame, nativeCancel = window.cancelAnimationFrame;
  window.requestAnimationFrame = cb => setTimeout(() => cb(performance.now()), 16);
  window.cancelAnimationFrame = clearTimeout;
  const panDistance = document.querySelector('[data-board-item="many-0"]').getBoundingClientRect().width * 2400 / 360;
  pan(stage, "pointerdown", 600);
  pan(window, "pointermove", 300);
  pan(window, "pointermove", 600-panDistance);
  await tick(100);
  const livePan = !!document.querySelector('[data-board-item="many-2"] img');
  pan(window, "pointermove", 300);
  pan(window, "pointerup", 600);
  await tick(100);
  window.requestAnimationFrame = nativeRaf; window.cancelAnimationFrame = nativeCancel;
  const finalPan = !!document.querySelector('[data-board-item="many-0"] img');

  window.failSave = true;
  await tick(360);
  const retry = document.querySelector('[role="alert"] button');
  window.failSave = false;
  retry?.click();
  await tick(60);
  const retryWorked = !!retry && !document.querySelector('[role="alert"]');
  // 6b. Automatic Zoom-In / Zoom-Out LOD verification on a 3200x1800 image centered in stage
  const lodItem = {
    id: "lod-4k",
    kind: "image",
    width: 3200,
    height: 1800,
    x: 350,
    y: 260,
    displayW: 360,
    displayH: 202,
    zIndex: 1,
    depth: 1,
    isCollage: false,
    createdLabel: "15:02:00",
    pinnedPos: true,
    groupId: null,
  };
  emit("board-state-updated", { ...makeBoardDto(), viewport: { panX: 400, panY: 270, zoom: 0.25 }, items: [lodItem] });
  await tick(120);
  const lodZoomOut1 = document.querySelector('[data-board-item="lod-4k"] img')?.getAttribute("data-lod");

  // Fit to center first, then zoom in via '+' -> must upgrade to full & render crisp screen-space width!
  document.querySelector('button[title="查看全部 (Ctrl+0)"]').click();
  await tick(100);
  const zoomInBtn = document.querySelector('button[title="放大"]');
  for (let k = 0; k < 8; k++) zoomInBtn.click();
  await tick(220);
  const lodEl = document.querySelector('[data-board-item="lod-4k"]');
  const lodZoomIn = lodEl?.querySelector("img")?.getAttribute("data-lod");
  const crispScreenWidth = (lodEl?.getBoundingClientRect().width || 0) > 1200;

  // Zoom back out -> must downgrade cleanly back to low!
  const zoomOutBtn = document.querySelector('button[title="缩小"]');
  for (let k = 0; k < 18; k++) zoomOutBtn.click();
  await tick(220);
  const lodZoomOut2 = document.querySelector('[data-board-item="lod-4k"] img')?.getAttribute("data-lod");

  // 7. Open lazy Settings modal & QuickTranslate modal, verify Esc closes one layer
  findBtn("设置").click();
  await tick(180);
  const settingsModalOpen = document.body.textContent.includes("关于与反馈") &&
    !!(findBtn("通用设置").compareDocumentPosition(findBtn("翻译与视觉")) & Node.DOCUMENT_POSITION_FOLLOWING);
  findBtn("通用设置").click();
  await tick(100);
  const about = [...document.querySelectorAll("summary")].find(el => el.textContent.includes("关于与反馈"));
  about.click();
  const contactsStart = calls.length;
  for (const button of about.parentElement.querySelectorAll('button[aria-label^="复制"]')) button.click();
  await tick(80);
  const feedbackCopied = calls.slice(contactsStart).filter(c => c.cmd === "copy_text").map(c => c.args.text);
  window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  await tick(100);
  const settingsClosedOnEsc = !document.querySelector(".ys-settings");

  findBtn("快译").click();
  await tick(180);
  verifyLightSurface(".ys-quick");
  document.documentElement.dataset.theme = "dark";
  const quickTranslateOpen = document.body.textContent.includes("粘贴文字、拖图翻译");
  window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  await tick(100);
  const quickTranslateClosed = !document.body.textContent.includes("粘贴文字、拖图翻译");

  findBtn("快译").click();
  await tick(120);
  nextTab = "canvas";
  emit("navigate-tab", null);
  await tick(120);
  const trayCanvas = !document.querySelector("aside") && !document.body.textContent.includes("粘贴文字、拖图翻译") && !!document.querySelector("[data-board-stage]");

  // 8. Tab immersion hides banner, Esc exits immersion
  window.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", bubbles: true }));
  await tick(80);
  const immersionOn = !document.querySelector('[role="banner"]');
  window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  await tick(80);
  const immersionOff = !!document.querySelector('[role="banner"]');

  // 9. Top-bar three-dots menu closes when clicking blank space outside (Figure 1 fix!)
  document.querySelector('button[title="画板选项"]').click();
  await tick(60);
  const topMenuOpened = !!document.querySelector('[role="menu"]') && document.body.textContent.includes("截图时自动隐藏");
  const stageArea = document.querySelector('[data-board-world="true"]').parentElement;
  stageArea.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0, clientX: 500, clientY: 360 }));
  window.dispatchEvent(new PointerEvent("pointerup", { bubbles: true }));
  await tick(60);
  const topMenuClosedOutside = !document.querySelector('[role="menu"]');

  // 10. Board switcher and rename
  document.querySelector('button[title="切换画板 (Ctrl+K)"]').click();
  await tick(60);
  for(let k=0;k<10&&!document.querySelector('.boardLibrary button[title="重命名"]');k++)await tick(60)
  const renameButton=document.querySelector('.boardLibrary button[title="重命名"]')
  if(!renameButton)throw Error("board library: "+document.querySelector('.boardLibrary')?.innerText)
  renameButton.click();
  await tick(60);
  const renameInput = document.querySelector('.boardLibrary form input');
  if (renameInput) {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(renameInput, "设计灵感");
    renameInput.dispatchEvent(new Event("input", { bubbles: true }));
    await tick(30);
    renameInput.form.requestSubmit();
  }
  await tick(80);
  const boardRenamed = calls.some((c) => c.cmd === "board_library" && c.args.action==="rename" && c.args.name === "设计灵感") && document.body.textContent.includes("设计灵感");

  window.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true}));await tick(60);
  // 11. Canvas right-click context menu closes cleanly on Esc AND on outside top-bar click (Bug 2)
  stageArea.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 500, clientY: 360 }));
  await tick(60);
  const ctxMenuOpened = document.body.textContent.includes("粘贴到此位置");
  window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  await tick(60);
  const ctxMenuClosedOnEsc = !document.body.textContent.includes("粘贴到此位置");

  stageArea.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 500, clientY: 360 }));
  await tick(60);
  document.querySelector('[role="banner"]').dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0, clientX: 200, clientY: 20 }));
  await tick(60);
  const ctxMenuClosedOutside = !document.body.textContent.includes("粘贴到此位置");

  // 12. Text card Esc cancel must NOT commit draft on unmount blur (B2)
  const textCard = {
    id: "txt-esc-1",
    kind: "text",
    width: 280,
    height: 120,
    x: 40,
    y: 40,
    displayW: 280,
    displayH: 120,
    zIndex: 1,
    depth: 1,
    isCollage: false,
    createdLabel: "15:10:00",
    pinnedPos: true,
    groupId: null,
    textContent: "原始文案",
    textStyle: "note",
  };
  emit("board-state-updated", { ...makeBoardDto(), viewport: { panX: 0, panY: 0, zoom: 1 }, items: [textCard] });
  await tick(80);
  const textNode = document.querySelector('[data-board-item="txt-esc-1"]');
  textNode.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
  await tick(80);
  const ta = textNode.querySelector("textarea");
  if (ta) {
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value").set.call(ta, "不应保存的草稿");
    ta.dispatchEvent(new Event("input", { bubbles: true }));
    await tick(30);
    ta.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  }
  await tick(80);
  const textEscCancelled = textNode.textContent.includes("原始文案") && !textNode.textContent.includes("不应保存的草稿");

  window.requestAnimationFrame = cb => setTimeout(() => cb(performance.now()), 16);
  window.cancelAnimationFrame = clearTimeout;
  const originalLeft = textNode.style.left;
  const imported = {...manyItems[0], kind:"image", id:"view-after-export", x:12000, y:14000, displayH:1400};
  emit("board-state-updated",{...makeBoardDto(),items:[textCard,imported]});
  await tick(180);
  const viewItem=document.querySelector('[data-board-item="view-after-export"]');
  const cutoutButtons = () => [...document.querySelectorAll('[data-board-popover] button')]
    .filter(b=>b.textContent.trim()==="抠图");
  const toolbarCutout=cutoutButtons()[0];
  if (!toolbarCutout) throw Error("Missing board cutout");
  toolbarCutout.click();
  await tick(50);
  for(let k=0;k<14&&!document.querySelector(".boardCutout .cut header");k++)await tick(60)
  const editor=document.querySelector("dialog.boardCutout[open] .cut")
  if(!editor||editor.querySelector('button[title="置顶"]'))throw Error("missing inline editor "+document.querySelector(".boardCutout")?.innerText)
  window.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true}))
  await tick(60)
  if(document.querySelector(".boardCutout")||!calls.some(c=>c.cmd==="matting_close"))throw Error("session cleanup")
  viewItem.dispatchEvent(new MouseEvent("contextmenu",{bubbles:true,cancelable:true,clientX:510,clientY:400}));
  await tick(50);
  const contextCutout=cutoutButtons().find(b=>b!==toolbarCutout);
  if (!contextCutout) throw Error("Missing menu cutout");
  contextCutout.click();
  await tick(50);
  window.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true}));await tick(60);
  const cutouts=calls.filter(c=>c.cmd==="matting_board_item");
  const boardCutout=cutouts.length===2 && cutouts.every(c=>c.args.id===imported.id) && cutoutButtons().length===1;
  const autoFocused=Math.abs(parseFloat(viewItem.style.top)-36)<2 && !!viewItem.querySelector("img");
  window.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true}));
  await tick(120);
  const restoredView=originalLeft===textNode.style.left;
  window.requestAnimationFrame = nativeRaf; window.cancelAnimationFrame = nativeCancel;
  document.querySelector('[aria-label="透明度"]').click();
  await tick(40);
  const slider = document.querySelector('[aria-label="调整透明度"]');
  slider.focus();
  const painted = [];
  for (const step of [65,99,100,75,100]) {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(slider,String(step));
    slider.dispatchEvent(new Event("input",{bubbles:true}));
    await tick(30);
    painted.push(+getComputedStyle(document.querySelector('.ys-workspace')).opacity);
  }
  const sliderOpen = slider.isConnected && slider.value==="100" &&
    painted.join(",")==="0.65,0.99,1,0.75,1";
  document.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape", bubbles:true}));
  await tick(30);
  const sliderClosed = !slider.isConnected;
  document.querySelector('[aria-label="穿透"]').click();
  await tick(100);
  const through=document.body.classList.contains("ys-trace") && calls.some(c=>c.cmd==="board_reference" && c.args.through && c.args.percent===100);
  const hint = document.querySelector("[data-trace-hint]");
  const fade = getComputedStyle(document.querySelector(".ys-workspace"),"::before");
  const gradual = fade.animationName === "ys-trace-fade" && !calls.some(c => c.cmd==="clip_reference") && hint?.querySelector("kbd")?.textContent==="Ctrl+Alt+T";
  await tick(3200);
  const hintStillVisible = hint?.isConnected && calls.some(c=>c.cmd==="clip_reference" && c.args.rects.some(r=>r.lod==="hint"));
  await tick(3000);
  const materialOnly=calls.filter(c=>c.cmd==="clip_reference").at(-1)?.args.rects.every(x=>x.id && x.bounds.length===4 && x.visible.length===4);
  const clipCount=()=>calls.filter(c=>c.cmd==="clip_reference" && c.args.rects.length>0).length;
  const initialClip=clipCount();
  window.dispatchEvent(new Event("resize"));
  await tick(200);
  const traceResized=materialOnly && initialClip>0 && clipCount()>initialClip;
  emit("board-interactive",100);
  await tick(100);
  const restoredBoard=through&&!document.body.classList.contains("ys-trace");
  document.querySelector('[aria-label="透明度"]').click();
  await tick(50);
  const range = document.querySelector('[aria-label="调整透明度"]');
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(range,"68");
  range.dispatchEvent(new Event("input",{bubbles:true}));
  await tick(50);
  document.querySelector('[aria-label="穿透"]').click();
  await tick(80);
  const material = document.querySelector("[data-board-item]");
  const world = material.closest("[data-board-world]");
  const materialAlpha = getComputedStyle(world).opacity==="0.68"
    && getComputedStyle(document.querySelector(".ys-workspace")).opacity==="1"
    && getComputedStyle(document.querySelector("[data-trace-hint]")).opacity==="1";
  const inherited = materialAlpha && calls.filter(c => c.cmd==="board_reference" && c.args.through).at(-1)?.args.percent===68;
  emit("board-interactive",68);
  await tick(60);
  document.querySelector('[aria-label="透明度"]').click();
  await tick(60);
  const retainedAlpha = inherited && getComputedStyle(world).opacity==="1" && getComputedStyle(document.querySelector(".ys-workspace")).opacity==="0.68" && document.querySelector('[aria-label="调整透明度"]').value==="68";
  document.querySelector('[aria-label="透明度"]').click();
  window.large = true;
  document.querySelector('button[aria-label="历史"]').click();
  await tick(220);
  const rows = () => document.querySelectorAll("aside [data-asset-row]");
  async function scrollEnd() {
    if (!rows().length) throw Error("missing virtual rows");
    let el = rows()[0].parentElement;
    while (el && getComputedStyle(el).overflowY !== "auto") el = el.parentElement;
    el.scrollTop = el.scrollHeight;
    el.dispatchEvent(new Event("scroll"));
    await tick(160);
  }
  await scrollEnd();
  const paged = calls.some(c => c.cmd === "query_history" && c.args.after === "h-99") && rows().length < 50;
  document.querySelector('aside button:first-child').click();
  await tick(180);
  await scrollEnd();
  const clipped = rows().length < 50 && !!document.querySelector('[data-asset-row="c-499"]');

  document.querySelector('button[title="整理画板"]').click()
  await tick(150)
  if(!document.querySelector(".boardLibrary.side .shelfOpen"))throw Error("organizer missing")
  const destination=document.querySelector('[data-board-target="other"]')
  destination.scrollIntoView({block:"nearest"})
  const bounds=destination.getBoundingClientRect()
  const coords={clientX:bounds.left+40,clientY:bounds.top+40,bubbles:true,ctrlKey:true,button:0}
  const dragCard=document.querySelector("[data-board-item]")
  dragCard.dispatchEvent(new PointerEvent("pointerdown",{...coords,clientX:500}))
  window.dispatchEvent(new PointerEvent("pointermove",coords))
  window.dispatchEvent(new PointerEvent("pointerup",coords))
  await tick(140)
  if(!calls.some(c=>c.cmd==="board_library"&&c.args.action==="copy"&&c.args.target==="other"&&c.args.ids.includes(dragCard.dataset.boardItem)))throw Error("ctrl drag transfer")

  document.querySelector('button[title="整理画板"]').click()
  await tick(80)
  window.dispatchEvent(new KeyboardEvent("keydown",{key:"k",ctrlKey:true,cancelable:true}))
  await tick(100)
  if(!document.querySelector(".shelfBackdrop .shelfOpen"))throw Error("switcher missing")
  window.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true}))
  await tick(80)
  boardItems=[imported]
  emit("board-state-updated",makeBoardDto())
  await tick(180)
  const card=document.querySelector('[data-board-item="view-after-export"]')
  card.dispatchEvent(new MouseEvent("contextmenu",{bubbles:true,cancelable:true,clientX:510,clientY:400}))
  await tick(80)
  const bar=document.querySelector(".ys-board-tools");
  const toolbarStage=bar.closest("[data-board-stage]");
  const priorStyle=toolbarStage.style.cssText;
  for (const width of [360,480,540,890]) {
    toolbarStage.style.cssText=priorStyle+";width:"+width+"px!important;max-width:"+width+"px!important";
    if(bar.offsetHeight>55 || bar.scrollWidth>bar.clientWidth+1)throw Error("toolbar overflow "+width+" "+bar.scrollWidth+"/"+bar.clientWidth);
  }
  toolbarStage.style.cssText=priorStyle;
  findBtn("裁剪").click();
  await tick(140);
  const photo=document.querySelector(".cropPhoto");
  photo.querySelector("img").src="${IMG_HIST}";
  await tick(160);
  photo.setPointerCapture=()=>{};
  const imageRect=photo.getBoundingClientRect();
  const draw=(type,x,y)=>photo.dispatchEvent(new PointerEvent(type,{bubbles:true,clientX:imageRect.x+x,clientY:imageRect.y+y}));
  draw("pointerdown",240,150);draw("pointermove",40,10);draw("pointerup",40,10);
  await tick(60);
  findBtn("应用裁剪").click();
  await tick(120);
  const crop=calls.find(c=>c.cmd==="crop_board_image")?.args;
  if(!crop?.replace||crop.bounds.join()!=="40,10,200,140"||document.querySelector(".boardCutout"))throw Error("crop "+JSON.stringify(crop));
  card.dispatchEvent(new MouseEvent("contextmenu",{bubbles:true,cancelable:true,clientX:510,clientY:400}))
  await tick(80)
  cutoutButtons().at(-1).click()
  await tick(300)
  const finish=document.querySelector('.cutFinish button[title="添加为新图"]')
  if(!finish||finish.disabled)throw Error("no finish: "+document.querySelector(".boardCutout")?.innerText)
  finish.click()
  await tick(130)
  if(document.querySelector(".boardCutout")||!document.querySelector('[data-board-item="inline-result"]')||!document.querySelector('[data-board-item="view-after-export"]'))throw Error("insert result "+document.querySelector(".boardCutout")?.innerText)
  const clickBatch = async (name) => {
    for(let retry=0; retry<20 && ![...document.querySelectorAll("button")].some(x=>x.textContent===name);retry++)await tick(25)
    const b = [...document.querySelectorAll("button")].find(x=>x.textContent===name)
    if(!b)throw Error("Missing "+name+" "+document.body.innerText.slice(-350).replaceAll(String.fromCharCode(10)," "))
    b.click()
  }
  window.limitBoard=3
  emit("board-state-updated",makeBoardDto())
  await tick(150)
  window.dispatchEvent(new KeyboardEvent("keydown",{key:"a",ctrlKey:true,bubbles:true}))
  await tick(100)
  await clickBatch("批量抠图")
  await tick(120)
  if(![...document.querySelectorAll(".boardCutout button")].find(x=>x.textContent==="开始抠图")?.disabled)throw Error("batch capacity")
  await clickBatch("取消")
  window.limitBoard=0
  emit("board-state-updated",makeBoardDto())
  await tick(180)
  for(const cancel of [false,true]){
    window.dispatchEvent(new KeyboardEvent("keydown",{key:"a",ctrlKey:true,bubbles:true}))
    await tick(100)
    await clickBatch("批量抠图")
    await tick(120)
    const batch=document.querySelector("dialog.batchDialog");
    if(batch.offsetWidth>600||batch.querySelectorAll(".batchTile img").length<2)throw Error("batch previews");
    await clickBatch("开始抠图")
    await tick(60)
    if(cancel)await clickBatch("停止")
    await tick(260)
    const report=document.querySelector(".boardCutout")?.innerText||""
    if(cancel ? !report.includes("已停止") : !report.includes("已添加 1 张")||!report.includes("sample failed"))throw Error("batch result "+report)
    if(cancel){
      if(!report.includes("剩余 2 张"))throw Error("incorrect pending count "+report)
      await clickBatch("继续处理")
      await tick(220)
      if(!document.querySelector(".boardCutout")?.innerText.includes("已添加 3 张"))throw Error("resume")
    }
    await clickBatch("返回画板")
    for(let k=0;k<20 && document.querySelector(".boardCutout");k++)await tick(25)
    await tick(80)
  }
  if(calls.filter(c=>c.cmd==="matting_batch_item").length!==6||boardItems.length!==6) throw Error("batch count")
  for (const yes of [false,true]){
    window.confirmBoardClear=yes
    document.querySelector('button[title="画板选项"]').click()
    await tick(80)
    await clickBatch("清空画板")
    await tick(160)
    if (yes && !document.querySelector('[data-board-item="post-clear"]'))throw Error("late clear erased new import")
    if (boardItems.length!==(yes?1:6) || calls.filter(c=>c.cmd==="clear_board").length!==Number(yes)) throw Error("clear confirmation "+yes)
  }
  const local = new DataTransfer()
  local.items.add(new File([new Uint8Array([1,2,3])],"lazy.png",{type:"image/png"}))
  local.items.add(new File([""],"empty.txt",{type:"text/plain"}))
  local.items.add(new File(["sample text"],"sample.txt",{type:"text/plain"}))
  stageEl.dispatchEvent(new DragEvent("drop",{bubbles:true,cancelable:true,dataTransfer:local,clientX:440,clientY:255}))
  for(let k=0;k<35 && !calls.some(c=>c.args?.text==="sample text");k++)await tick(30)
  const media=calls.find(c=>c.args?.name==="lazy.png")
  const note=calls.find(c=>c.args?.text==="sample text")
  if(!media || media.args.base64Data!=="AQID" || !note || note.args.anchorX-media.args.anchorX!==384)throw Error("local file import")
  await tick(80)
  if(!document.body.innerText.includes("跳过 1 项"))throw Error("missing partial import report")
  parent.document.title = JSON.stringify({
    retainedAlpha, sliderOpen, sliderClosed, gradual, hintStillVisible, paged, clipped, boardCutout, autoFocused, restoredView, restoredBoard, traceResized,
    lightToolbar, trayCanvas, titleControls,
    defaultBoardHome,
    historySidebarOpen,
    histDropOk: !!histDropCall && typeof histDropCall.args.anchorX === "number",
    gifDropOk,
    cancelledSave, copyFailure, missingOriginal, originalRetried, noCopyOnDrag,
    clipDropOk: !!clipDropCall && typeof clipDropCall.args.anchorX === "number",
    textDropOk,
    webImgDropOk,
    webTxtDropOk,
    favoritesAggregated,
    sidebarCollapsed,
    collageOpened,
    collageCalled,
    renderedCanvasImgs,
    retryWorked, cullingWorked, livePan, finalPan,
    lodZoomOut1,
    lodZoomIn,
    crispScreenWidth,
    lodZoomOut2,
    settingsModalOpen,
    feedbackCopied,
    settingsClosedOnEsc,
    quickTranslateOpen,
    quickTranslateClosed,
    immersionOn,
    immersionOff,
    topMenuOpened,
    topMenuClosedOutside,
    boardRenamed,
    ctxMenuOpened,
    ctxMenuClosedOnEsc,
    ctxMenuClosedOutside,
    textEscCancelled,
  });
})().catch((e) => (parent.document.title = "error " + (e.stack || e.message)));
`;

if(require.main !== module) { module.exports={entryCode,d}; } else try {
  require("esbuild").buildSync({
    stdin: { contents: entryCode, loader: "tsx", resolveDir: process.cwd() },
    bundle: true,
    jsx: "automatic",
    alias: { "@": path.resolve("src") },
    loader: { ".png": "dataurl" },
    define: { "import.meta.url": JSON.stringify("file:///app/") },
    outfile: path.join(d, "test.js"),
    nodePaths: [path.resolve("node_modules")],
  });

  const styles = fs
    .readFileSync("dist/index.html", "utf8")
    .match(/[a-zA-Z0-9_-]+\.css/g)
    .map((f) => fs.readFileSync("dist/assets/" + f, "utf8"))
    .join("\n");

  fs.writeFileSync(
    path.join(d, "index.html"),
    '<meta charset="utf-8"><title>pending</title><style>' +
      styles + fs.readFileSync(path.join(d,"test.css"),"utf8") +
      "body{margin:0;background:#1a1b1e}</style><div id=\"root\"></div><script src=\"test.js\"></script>",
  );
  fs.writeFileSync(
    path.join(d, "host.html"),
    '<title>pending</title><body style="margin:0"><iframe width="1060" height="720" style="border:0" src="index.html"></iframe>',
  );

  const run = require("node:child_process").spawnSync(
    process.env.CHROME_PATH || "C:/Program Files/Google/Chrome/Application/chrome.exe",
    [
      "--headless",
      "--allow-file-access-from-files",
      "--disable-background-networking",
      "--no-first-run",
      "--disable-extensions",
      "--user-data-dir=" + path.join(d, "profile"),
      "--window-size=1060,720",
      "--hide-scrollbars",
      "--virtual-time-budget=22000",
      "--dump-dom",
      require("node:url").pathToFileURL(path.join(d, "host.html")).href,
    ],
    { windowsHide: true, encoding: "utf8", timeout: 30000 },
  );
  assert.equal(run.status, 0, run.stderr);
  const raw = run.stdout.match(/<title>([\s\S]*?)<\/title>/)[1];
  if(raw.startsWith("error"))console.error(raw);
  const result = JSON.parse(raw);
  console.log("Unified workspace E2E:", result);
  assert.equal(result.lightToolbar,true);
  assert.equal(result.trayCanvas,true);
  assert.equal(result.titleControls, true);
  assert.equal(result.defaultBoardHome, true);
  assert.equal(result.historySidebarOpen, true);
  assert.equal(result.histDropOk, true);
  assert.equal(result.gifDropOk, true);
  assert.equal(result.cancelledSave, true);
  assert.equal(result.copyFailure, true);
  assert.equal(result.missingOriginal, true);
  assert.equal(result.originalRetried, true);
  assert.equal(result.noCopyOnDrag, true);
  assert.equal(result.clipDropOk, true);
  assert.equal(result.textDropOk, true);
  assert.equal(result.webImgDropOk, true);
  assert.equal(result.webTxtDropOk, true);
  assert.equal(result.favoritesAggregated, true);
  assert.equal(result.sidebarCollapsed, true);
  assert.equal(result.collageOpened, true);
  assert.equal(result.collageCalled, true);
  assert.equal(result.cullingWorked, true);
  assert.equal(result.retryWorked, true);
  assert.equal(result.livePan, true);
  assert.equal(result.finalPan, true);
  assert.equal(result.lodZoomOut1, "low");
  assert.equal(result.lodZoomIn, "full");
  assert.equal(result.crispScreenWidth, true);
  assert.equal(result.lodZoomOut2, "low");
  assert.equal(result.settingsModalOpen, true);
  assert.deepEqual(result.feedbackCopied, ["nexrey777@gmail.com", "1108882660"]);
  assert.equal(result.settingsClosedOnEsc, true);
  assert.equal(result.quickTranslateOpen, true);
  assert.equal(result.quickTranslateClosed, true);
  assert.equal(result.immersionOn, true);
  assert.equal(result.immersionOff, true);
  assert.equal(result.topMenuOpened, true);
  assert.equal(result.topMenuClosedOutside, true);
  assert.equal(result.boardRenamed, true);
  assert.equal(result.ctxMenuOpened, true);
  assert.equal(result.ctxMenuClosedOnEsc, true);
  assert.equal(result.ctxMenuClosedOutside, true);
  assert.equal(result.textEscCancelled, true);
  assert.equal(result.paged, true);
  assert.equal(result.clipped, true);
  assert.equal(result.boardCutout,true);
  assert.equal(result.autoFocused,true);
  assert.equal(result.restoredView,true);
  assert.equal(result.restoredBoard,true);
  assert.equal(result.traceResized,true);
  for (const key of ["retainedAlpha","sliderOpen","sliderClosed","gradual","hintStillVisible"]) assert.equal(result[key],true,key);
} finally {
  fs.rmSync(d, { recursive: true, force: true, maxRetries: 3 });
}
