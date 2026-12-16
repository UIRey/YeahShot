// Headless Chrome pixel-level verification for translatedImage():
// 1) Long overflowing translation inside block 1 NEVER bleeds into gap or block 2.
// 2) Edge block past right/bottom canvas bounds clamps cleanly without throwing.
// 3) Output PNG dimensions match source image 1:1 and repeat render is deterministic.
const fs = require("node:fs"),
  path = require("node:path"),
  assert = require("node:assert/strict");
const d = fs.mkdtempSync(path.join(require("node:os").tmpdir(), "YeahShot-trimg-"));

const entry = `
import { translatedImage } from "./translatedImage";

const W = 260, H = 100;
const srcCanvas = document.createElement("canvas");
srcCanvas.width = W; srcCanvas.height = H;
const sctx = srcCanvas.getContext("2d");
// Bright green sentinel background (#00FF00) so any stray bleed outside block boxes is immediately detected!
sctx.fillStyle = "#00FF00";
sctx.fillRect(0, 0, W, H);

const img = new Image();
img.onload = () => {
  const blocks = [
    {
      id: 1, x: 10, y: 10, width: 120, height: 22,
      fontSizePx: 14, fontWeight: 400, avgLineHeightPx: 16, lineCount: 1,
      rawText: "短标题", bgColor: "#111827", textColor: "#FFFFFF", isComplexBg: false,
    },
    {
      id: 2, x: 10, y: 46, width: 120, height: 22,
      fontSizePx: 14, fontWeight: 400, avgLineHeightPx: 16, lineCount: 1,
      rawText: "第二段", bgColor: "#1E3A8A", textColor: "#FFFFFF", isComplexBg: false,
    },
    {
      id: 3, x: 220, y: 84, width: 80, height: 32,
      fontSizePx: 14, fontWeight: 400, avgLineHeightPx: 16, lineCount: 1,
      rawText: "边缘", bgColor: "#111827", textColor: "#FFFFFF", isComplexBg: false,
    },
  ];
  const translations = {
    1: "This is an extraordinarily long English translation designed to overflow a tiny 120x22 box many times over and test strict clipping and adaptive font sizing.",
    2: "Second block intact",
    3: "Edge clipped safely",
  };
  const out1 = translatedImage(img, blocks, translations);
  const out2 = translatedImage(img, blocks, translations);
  const check = new Image();
  check.onload = () => {
    const c = document.createElement("canvas");
    c.width = check.naturalWidth; c.height = check.naturalHeight;
    const ctx = c.getContext("2d");
    ctx.drawImage(check, 0, 0);
    // Check gap row y=39 (between block 1 bottom=34 and block 2 top=44) across x=10..130: MUST stay pure #00FF00!
    const gap = ctx.getImageData(10, 39, 120, 1).data;
    let bleedPixels = 0;
    for (let i = 0; i < gap.length; i += 4) {
      if (gap[i] !== 0 || gap[i + 1] !== 255 || gap[i + 2] !== 0) bleedPixels++;
    }
    // Check block 1 actually painted dark bg + some white text inside box
    const b1 = ctx.getImageData(12, 12, 110, 18).data;
    let lightPixels = 0;
    for (let i = 0; i < b1.length; i += 4) {
      if (b1[i] > 180 && b1[i + 1] > 180 && b1[i + 2] > 180) lightPixels++;
    }
    document.title = JSON.stringify({
      width: check.naturalWidth,
      height: check.naturalHeight,
      deterministic: out1 === out2,
      bleedPixels,
      lightPixels,
    });
  };
  check.src = out1;
};
img.src = srcCanvas.toDataURL("image/png");
`;

try {
  require("esbuild").buildSync({
    stdin: { contents: entry, loader: "ts", resolveDir: path.resolve("src/lib") },
    bundle: true,
    outfile: path.join(d, "test.js"),
  });
  fs.writeFileSync(
    path.join(d, "index.html"),
    '<meta charset="utf-8"><title>pending</title><script src="test.js"></script>'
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
      "--virtual-time-budget=2000",
      "--dump-dom",
      require("node:url").pathToFileURL(path.join(d, "index.html")).href,
    ],
    { windowsHide: true, encoding: "utf8", timeout: 20000 }
  );
  assert.equal(run.status, 0, run.stderr);
  const report = JSON.parse(run.stdout.match(/<title>([^<]+)<\/title>/)[1]);
  console.log("translatedImage pixel check:", report);
  assert.equal(report.width, 260);
  assert.equal(report.height, 100);
  assert.equal(report.deterministic, true);
  assert.equal(report.bleedPixels, 0, "Overflow text bled outside block clip box!");
  assert.ok(report.lightPixels > 20, "Translated text did not render inside block 1!");
} finally {
  fs.rmSync(d, { recursive: true, force: true, maxRetries: 3 });
}
