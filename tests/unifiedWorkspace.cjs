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
    maxItems: 50,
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
  async invoke(cmd, args = {}) {
    calls.push({ cmd, args });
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
        isCollage: false,
        createdLabel: "15:00:00",
        pinnedPos: typeof args.anchorX === "number",
        groupId: null,
        textContent: isClipText ? "hello clipboard" : null,
        textStyle: isClipText ? "note" : null,
      });
      return makeBoardDto();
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

  // 1. Default open shows unified board ("临时收集"), sidebar collapsed
  const defaultBoardHome =
    document.body.textContent.includes("临时收集") &&
    document.body.textContent.includes("拖入图片或粘贴") &&
    !document.querySelector("aside");

  // 2. Open History sidebar & verify pointer-drag (>6px) drops onto canvas without triggering copy_history_thumbnail
  document.querySelector('button[aria-label="历史"]').click();
  await tick(180);
  const historySidebarOpen = !!document.querySelector("aside") && document.body.textContent.includes("昨天");
  // 2b. Also drag the GIF history item onto canvas!
  const histCards = document.querySelectorAll("aside article");
  const gifCard = histCards[0]; // today's GIF appears above yesterday's screenshot
  const screenshotCard = histCards[1];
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
  const noCopyOnDrag = !calls.some((c) => c.cmd === "copy_history_thumbnail");

  // 3. Switch to Clipboard sidebar & drag BOTH clipboard image AND clipboard text onto canvas!
  document.querySelector('aside button:first-child').click();
  await tick(150);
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
  const collageCalled = calls.some((c) => c.cmd === "compose_board_collage");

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
  const settingsModalOpen = document.body.textContent.includes("默认目标语言");
  window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  await tick(100);
  const settingsClosedOnEsc = !document.body.textContent.includes("默认目标语言");

  findBtn("快译").click();
  await tick(180);
  const quickTranslateOpen = document.body.textContent.includes("粘贴文字、拖图翻译");
  window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  await tick(100);
  const quickTranslateClosed = !document.body.textContent.includes("粘贴文字、拖图翻译");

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

  // 10. Board inline click-to-rename persists via rename_board (B6)
  document.querySelector('button[title="点击重命名画板"]').click();
  await tick(60);
  const renameInput = document.querySelector('[role="banner"] input[type="text"]');
  if (renameInput) {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(renameInput, "设计灵感");
    renameInput.dispatchEvent(new Event("input", { bubbles: true }));
    await tick(30);
    renameInput.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
  }
  await tick(80);
  const boardRenamed = calls.some((c) => c.cmd === "rename_board" && c.args.name === "设计灵感") && document.body.textContent.includes("设计灵感");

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

  parent.document.title = JSON.stringify({
    defaultBoardHome,
    historySidebarOpen,
    histDropOk: !!histDropCall && typeof histDropCall.args.anchorX === "number",
    gifDropOk,
    noCopyOnDrag,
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

try {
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
      styles +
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
      "--virtual-time-budget=8000",
      "--dump-dom",
      require("node:url").pathToFileURL(path.join(d, "host.html")).href,
    ],
    { windowsHide: true, encoding: "utf8", timeout: 30000 },
  );
  assert.equal(run.status, 0, run.stderr);
  const raw = run.stdout.match(/<title>([\s\S]*?)<\/title>/)[1];
  const result = JSON.parse(raw);
  console.log("Unified workspace E2E:", result);
  assert.equal(result.defaultBoardHome, true);
  assert.equal(result.historySidebarOpen, true);
  assert.equal(result.histDropOk, true);
  assert.equal(result.gifDropOk, true);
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
} finally {
  fs.rmSync(d, { recursive: true, force: true, maxRetries: 3 });
}
