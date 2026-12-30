// Browser test with synthetic board items. No real clipboard, history or screenshot writes.
const fs = require("fs"),
  path = require("path"),
  assert = require("node:assert/strict");
const d = fs.mkdtempSync(path.join(require("os").tmpdir(), "ys-board-"));
const src = fs
  .readFileSync("src/windows/staged/StagedTrayApp.tsx", "utf8")
  .replace(/import .*?from ["']@tauri-apps.*$/gm, "")
  .replace(/import \{ useCaptureHotkeys \}.*$/gm, "");
const collageSrc = fs
  .readFileSync("src/windows/staged/CollageModal.tsx", "utf8")
  .replace(/import .*?from ["']@tauri-apps.*$/gm, "");

const colors = [
  ["#1e3a5f", "#38bdf8", "地图全景节点 A"],
  ["#26463a", "#34d399", "UI 设计参考 B"],
  ["#4a284e", "#c084fc", "架构脑图卡片 C"],
  ["#4d3826", "#fbbf24", "代码截图片段 D"],
];
const svgImages = colors.map(
  ([bg, accent, label], i) =>
    "data:image/svg+xml;base64," +
    Buffer.from(
      `<svg xmlns="http://www.w3.org/2000/svg" width="420" height="280"><defs><linearGradient id="g${i}" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="${bg}"/><stop offset="100%" stop-color="#0f172a"/></linearGradient></defs><rect width="420" height="280" rx="8" fill="url(#g${i})"/><rect x="20" y="20" width="380" height="36" rx="8" fill="rgba(255,255,255,0.08)"/><circle cx="38" cy="38" r="6" fill="${accent}"/><text x="54" y="43" fill="#f8fafc" font-family="Segoe UI, sans-serif" font-size="14" font-weight="600">${label}</text><rect x="20" y="74" width="180" height="184" rx="8" fill="rgba(255,255,255,0.06)"/><rect x="216" y="74" width="184" height="84" rx="8" fill="rgba(255,255,255,0.08)"/><rect x="216" y="174" width="184" height="84" rx="8" fill="rgba(56,189,248,0.14)"/></svg>`,
    ).toString("base64"),
);

const harness = `
import { createRoot } from "react-dom/client";

const useCaptureHotkeys = () => {};
const openDialog = async () => null;
const saveDialog = async () => null;
const getCurrentWebview = () => ({ onDragDropEvent: async () => () => {} });
const getCurrentWebviewWindow = () => ({
  isMaximized: async () => false,
  onResized: async () => () => {},
  minimize: async () => {},
  toggleMaximize: async () => {},
});
const calls = [];
const sampleBoard = {
  boardId: "export-test",
  version: 1,
  viewport: { panX: 40, panY: 40, zoom: 1 },
  arrangeMode: "auto",
  showGrid: true,
  alwaysOnTop: false,
  hideOnCapture: true,
  incognito: false,
  maxItems: 30,
  groups: [],
  items: [
    { id: "1", kind: "image", x: 0, y: 0, displayW: 360, displayH: 240, width: 2400, height: 1600, zIndex: 1, createdAt: 1735000001000, createdLabel: "10:20:01", pinnedPos: false, isCollage: false, groupId: null },
    { id: "2", kind: "gif", x: 384, y: 0, displayW: 320, displayH: 240, width: 640, height: 480, zIndex: 2, createdAt: 1735000005000, createdLabel: "10:20:05", pinnedPos: false, isCollage: false, groupId: null },
    { id: "3", kind: "text", x: 0, y: 264, displayW: 360, displayH: 180, width: 360, height: 180, zIndex: 3, createdAt: 1735000009000, createdLabel: "10:20:09", pinnedPos: false, isCollage: false, groupId: null, textStyle: "translate", sourceLabel: "翻译 · 内置引擎", textSecondary: "Infinite canvas with lossless LOD zoom.", textContent: "支持图片、GIF 动图、文字块与网页拖入的无界画板，缩放自动无闪烁切换清晰度。" },
    { id: "4", kind: "text", x: 384, y: 264, displayW: 240, displayH: 140, width: 240, height: 140, zIndex: 4, createdAt: 1735000014000, createdLabel: "10:20:14", pinnedPos: false, isCollage: false, groupId: null, textStyle: "color", sourceLabel: "色板取色", textContent: "#38BDF8", textSecondary: "rgb(56, 189, 248)\\nhsl(199, 93%, 60%)" },
  ],
};
let boardEventCb = null;
const listen = async (name, cb) => {
  if (name === "board-updated") boardEventCb = cb;
  return () => {};
};
async function invoke(cmd, args = {}) {
  calls.push({ cmd, args });
  if (cmd === "get_board_state") return JSON.parse(JSON.stringify(sampleBoard));
  if (cmd === "save_board_layout") return null;
  if (cmd === "save_board_items") return { saved: 3, indexed: 0, notIndexed: 1, failed: ["第 2 项 · 未找到动图"], viewError: "目录不可用", incognito: false };
  if (cmd === "compose_board_collage") return new Promise(resolve => { window.finishCollage = resolve; });
  if (cmd === "copy_board_item") return null;
  if (cmd === "remove_board_items") return sampleBoard;
  return null;
}
const tick = () => new Promise((r) => setTimeout(r, 70));
const findBtn = (label) => Array.from(document.querySelectorAll("button")).find((b) => b.textContent.trim().includes(label));
const clickBtn = (label) => {
  const b = findBtn(label);
  if (!b) throw new Error("missing btn: " + label + " | avail=" + Array.from(document.querySelectorAll("button")).map((x) => x.textContent.trim()).filter(Boolean).join(","));
  b.click();
};

(async () => {
  const mode = location.hash;
  if (mode === "#preview-light") document.documentElement.setAttribute("data-theme", "light");
  createRoot(document.querySelector("#root")).render(<StagedTrayApp />);
  await tick();
  await tick();

  if (mode === "#preview-dark" || mode === "#preview-light") {
    return;
  }
  if (mode === "#preview-multi") {
    const imgs = document.querySelectorAll("img");
    imgs[0].parentElement.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0, clientX: 200, clientY: 200 }));
    window.dispatchEvent(new PointerEvent("pointerup", { bubbles: true }));
    await tick();
    imgs[1].parentElement.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0, ctrlKey: true, clientX: 480, clientY: 200 }));
    window.dispatchEvent(new PointerEvent("pointerup", { bubbles: true }));
    await tick();
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "g", ctrlKey: true, bubbles: true }));
    await tick();
    return;
  }
  if (mode === "#preview-collage") {
    findBtn("拼图").click();
    await tick();
    findBtn("网格拼图").click();
    await tick();
    await tick();
    return;
  }

  // Functional assertions
  const hasHeader = !!document.querySelector("header") && document.body.textContent.includes("画板") && document.body.textContent.includes("4 张");
  const imgCount = document.querySelectorAll("img").length;
  const textCardCount = document.querySelectorAll('[data-board-kind="text"]').length;
  const emptyToolbarOk = !!findBtn("添加") && !!findBtn("自动排列") && !!findBtn("拼图") && !!findBtn("全部保存");

  // Single-select image #1
  const imgs = document.querySelectorAll("img");
  imgs[0].parentElement.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0, clientX: 200, clientY: 200 }));
  window.dispatchEvent(new PointerEvent("pointerup", { bubbles: true }));
  await tick();
  const singleToolbarOk = !!findBtn("识别文字") && !!findBtn("翻译") && !!findBtn("钉住") && !!findBtn("复制");

  // Ctrl+Click image #2 -> multi-select + Ctrl+G group + Ctrl+Z undo
  imgs[1].parentElement.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0, ctrlKey: true, clientX: 480, clientY: 200 }));
  window.dispatchEvent(new PointerEvent("pointerup", { bubbles: true }));
  await tick();
  const multiToolbarOk = document.body.textContent.includes("已选 2") && !!findBtn("排列") && !!findBtn("对齐") && !!findBtn("分组") && findBtn("排列").getBoundingClientRect().height <= 36;

  window.dispatchEvent(new KeyboardEvent("keydown", { key: "g", ctrlKey: true, bubbles: true }));
  await tick();
  const groupedOk = document.body.textContent.includes("分组 1") && !!findBtn("解组");

  window.dispatchEvent(new KeyboardEvent("keydown", { key: "z", ctrlKey: true, bubbles: true }));
  await tick();
  const undoneOk = !document.body.textContent.includes("分组 1");

  // Tab immersion mode -> Esc exits immersion -> Esc clears selection
  window.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", bubbles: true }));
  await tick();
  const immersionOn = !document.querySelector("header") && document.body.textContent.includes("Tab 恢复工具栏");
  window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  await tick();
  const immersionOff = !!document.querySelector("header");
  window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  await tick();
  const selectionCleared = !!findBtn("全部保存");

  // Open Collage modal & trigger compose_board_collage
  const opener = findBtn("拼图");
  opener.focus();
  clickBtn("拼图");
  await tick();
  findBtn("自由拼图").focus();
  clickBtn("自由拼图");
  await tick();
  if (document.activeElement?.getAttribute("aria-pressed") !== "true")
    throw Error("Expected focus on selected layout");
  const modalOpen = document.body.textContent.includes("拼图与导出") && !!document.querySelector("canvas");
  const copyCollage = findBtn("拼图并复制");
  opener.focus();
  if (document.activeElement === opener) throw Error("Focus escaped collage");
  copyCollage.click();
  copyCollage.click();
  window.dispatchEvent(new KeyboardEvent("keydown", { key:"Escape", bubbles:true }));
  await tick();
  const dialog = copyCollage.closest("dialog");
  if (!dialog?.matches(":modal") || dialog.dispatchEvent(new Event("cancel", {cancelable:true})))
    throw Error("Native cancel must be blocked during export");
  if (!document.body.textContent.includes("拼图与导出") ||
      calls.filter(c => c.cmd === "compose_board_collage").length !== 1)
    throw Error("Export must stay open and run only once");
  window.finishCollage("已复制拼图");
  await tick();
  await tick();
  if (document.activeElement !== opener) throw Error("Collage did not restore focus");
  const collageCall = calls.find((c) => c.cmd === "compose_board_collage");

  const saveTrigger = findBtn("全部保存");
  saveTrigger.click();
  await tick();
  findBtn("导出整块画布").focus();
  clickBtn("导出整块画布");
  await tick();
  document.querySelector("dialog:modal").dispatchEvent(new Event("cancel", {cancelable:true}));
  await tick();
  if (document.querySelector("dialog:modal") || document.activeElement !== saveTrigger)
    throw Error("Cancel should restore focus to Save");

  // Save & View
  clickBtn("全部保存");
  await tick();
  clickBtn("保存并查看");
  await tick();
  const saveViewCall = calls.find((c) => c.cmd === "save_board_items" && c.args.view === true);

  parent.document.title = JSON.stringify({
    hasHeader,
    imgCount,
    textCardCount,
    emptyToolbarOk,
    singleToolbarOk,
    multiToolbarOk,
    groupedOk,
    undoneOk,
    immersionOn,
    immersionOff,
    selectionCleared,
    modalOpen,
    collageMode: collageCall?.args?.req?.mode,
    collageOrigin: collageCall?.args?.req?.origin,
    saveView: !!saveViewCall,
    exportOrigin: saveViewCall?.args.origin,
    savedIds: saveViewCall?.args.ids.slice().sort(),
    partialFeedback: ["已保存 3 项", "第 2 项 · 未找到动图", "1 张图片未记入历史", "目录不可用"].every(msg => document.body.textContent.includes(msg)),
  });
})().catch((e) => (parent.document.title = "error " + e.message));
`;

try {
  const preview = process.argv.includes("--preview");
  // Inject CollageModal inline so esbuild compiles cleanly without Tauri imports
  const appWithInlineCollage = src
    .replace(/import \{ CollageModal, type CollageMode \} from "\.\/CollageModal";/, "")
    .replace(
      /function getBoardImageUrl\([\s\S]*?\n\}/,
      `const _TEST_IMGS = ${JSON.stringify(svgImages)};\nfunction getBoardImageUrl(id: string): string { return _TEST_IMGS[(Number(id) - 1) % _TEST_IMGS.length]; }`,
    );

  // Also strip CollageModal's React import because StagedTrayApp already imports React
  const collageInline = collageSrc.replace(
    /^import React, \{ .* \} from "react";$/m,
    "",
  );

  require("esbuild").buildSync({
    stdin: {
      contents: appWithInlineCollage + "\n" + collageInline + "\n" + harness,
      loader: "tsx",
      resolveDir: path.resolve("src/windows/staged"),
    },
    bundle: true,
    jsx: "automatic",
    alias: { "@": path.resolve("src") },
    outfile: path.join(d, "test.js"),
  });

  const styles = fs
    .readFileSync("dist/staged.html", "utf8")
    .match(/[a-zA-Z0-9_-]+\.css/g)
    .map((f) => fs.readFileSync("dist/assets/" + f, "utf8"))
    .join("\n");

  fs.writeFileSync(
    path.join(d, "index.html"),
    '<meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="img-src data:"><title>pending</title><style>' +
      styles +
      "body{margin:0;background:transparent!important}</style><div id=\"root\"></div><script src=\"test.js\"></script>",
  );

  const modes = preview
    ? [
        ["#preview-dark", "yeahshot-board-dark.png"],
        ["#preview-light", "yeahshot-board-light.png"],
        ["#preview-multi", "yeahshot-board-multi.png"],
        ["#preview-collage", "yeahshot-board-collage.png"],
      ]
    : [["", null]];

  for (const [hash, outName] of modes) {
    fs.writeFileSync(
      path.join(d, "host.html"),
      '<title>pending</title><body style="margin:0;background:#1e293b"><iframe width="960" height="640" style="border:0" src="index.html' +
        hash +
        '"></iframe>',
    );
    const outPath = outName
      ? path.join(require("os").tmpdir(), outName)
      : null;
    const run = require("child_process").spawnSync(
      process.env.CHROME_PATH ||
        "C:/Program Files/Google/Chrome/Application/chrome.exe",
      [
        "--headless",
        "--allow-file-access-from-files",
        "--disable-background-networking",
        "--no-first-run",
        "--disable-extensions",
        "--user-data-dir=" + path.join(d, "profile-" + (outName || "test")),
        "--window-size=960,640",
        "--hide-scrollbars",
        "--virtual-time-budget=2500",
        outPath ? "--screenshot=" + outPath : "--dump-dom",
        require("url").pathToFileURL(path.join(d, "host.html")).href,
      ],
      { windowsHide: true, encoding: "utf8", timeout: 30000 },
    );
    assert.equal(run.status, 0, run.stderr);
    if (outPath) {
      console.log("Saved preview:", outPath);
      continue;
    }
    const result = JSON.parse(run.stdout.match(/<title>([^<]+)<\/title>/)[1]);
    console.log("Board test:", result);
    assert.deepEqual(result, {
      hasHeader: true,
      imgCount: 2,
      textCardCount: 2,
      emptyToolbarOk: true,
      singleToolbarOk: true,
      multiToolbarOk: true,
      groupedOk: true,
      undoneOk: true,
      immersionOn: true,
      immersionOff: true,
      selectionCleared: true,
      modalOpen: true,
      collageMode: "free",
      collageOrigin: { boardId: "export-test", incognito: false },
      saveView: true,
      exportOrigin: { boardId: "export-test", incognito: false },
      savedIds: ["1", "2", "3", "4"],
      partialFeedback: true,
    });
  }
} finally {
  fs.rmSync(d, { recursive: true, force: true, maxRetries: 3 });
}
