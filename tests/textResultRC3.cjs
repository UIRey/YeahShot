// RC3 verification: same-tick Ctrl+C, toggleSplit/toggleCompare preservation, reload hydration,
// empty recheck clearing, confirm close vs queued discard_and_continue, and 409/410/679/680 breakpoints.
const fs = require("node:fs"),
  path = require("node:path"),
  assert = require("node:assert/strict");
const d = fs.mkdtempSync(path.join(require("node:os").tmpdir(), "YeahShot-rc3-"));
const src = fs
  .readFileSync("src/windows/textfloat/TextFloatApp.tsx", "utf8")
  .replace(/import .*?from ["']@tauri-apps.*$/gm, "")
  .replace("const win = getCurrentWebviewWindow();", `
const events = {}, channels = [], copies = [], calls = [], payloads = [], finishActions = [], editedBlocks = [];
const win = { onCloseRequested: async () => () => {}, setAlwaysOnTop: async () => {} };
const listen = async (name, cb) => { events[name] = cb; return () => {}; };
class Channel {}
const initialTask = {
  id: 100,
  width: 480,
  height: 160,
  translate: true,
  repeat: false,
  parent: null,
  parentHasWork: false,
  targetLang: "auto",
  prompt: "general",
  ai: false,
  align: false,
  committed: true,
  revision: 2,
  blocks: [{ id: 1, x: 10, y: 12, width: 200, height: 28, rawText: "hello  world" }],
  translations: { 1: "你好  世界" },
  done: true,
  visual: false,
};
async function invoke(cmd, a) {
  calls.push(cmd);
  if(cmd==="translate_text_snippet" && a.text==="Zorble") {
    await new Promise(resolve=>setTimeout(resolve,240));return "术语";
  }
  if(cmd==="lookup_bilingual_selection")return {contextualTranslation:"术语",literalTranslation:"例词",candidates:[],phonetic:"abc",posGloss:[]}
  if(cmd==="align_bilingual_phrases"){
    if(!a.pairs[0].src || !a.pairs[0].dst)throw Error("missing indices")
    return [{id:1,links:[[[0],[0]]],units:[]}]
  }
  if(cmd==="translate_text_snippet" && a.useLlm===false)return a.text==="世界"?"world":"hello";
  if (cmd === "pending_text") return initialTask;
  if (cmd === "ack_text") return true;
  if (cmd === "ocr_selection") return { blocks: [{ id: 1, x: 10, y: 12, width: 200, height: 28, rawText: "hello  world" }] };
  if (cmd === "translate_selection") { channels.push(a.onEvent); payloads.push(a); }
  if (cmd === "recheck_text") return { blocks: [] };
  if (cmd === "text_image") return new Uint8Array([137,80,78,71,13,10,26,10,0,0,0,13,73,72,68,82,0,0,0,1,0,0,0,1,8,6,0,0,0,31,21,196,137,0,0,0,13,73,68,65,84,120,156,99,248,15,4,0,9,251,3,253,167,154,129,212,0,0,0,0,73,69,78,68,174,66,96,130]).buffer;
  if (cmd === "copy_text") copies.push(a.text);
  if (cmd === "finish_text") finishActions.push(a);
  if (cmd === "update_text_blocks") editedBlocks.push(a);
  if (cmd === "spans") {
    return [...a.text.matchAll(/[^ ]+/g)].map((m) => ({
      text: m[0],
      utf16Start: m.index,
      utf16End: m.index + m[0].length,
    }));
  }
}
`);

const test = `
import { createRoot } from "react-dom/client";
const tick = () => new Promise((resolve) => setTimeout(resolve, 60));
const click = (name) => {
  const b = [...document.querySelectorAll("button")].find(
    (b) => b.textContent === name && !b.disabled
  );
  if (!b) throw Error("missing button: " + name);
  b.click();
};
;(async () => {
  localStorage.clear();
  createRoot(document.getElementById("root")).render(<TextFloatApp />);
  await tick(); await tick();

  // 1. Hydrated reload must NOT re-call ocr_selection or translate_selection!
  const hydratedText = document.querySelector(".translated")?.textContent;
  const callsAfterHydrate = calls.filter((c) => c === "ocr_selection" || c === "translate_selection").length;

  // 2. Retranslate after reload must use revision > 2 (i.e. 3)!
  click("重译"); await tick();
  const revAfterHydrate = payloads[0]?.revision;
  channels[0].onmessage({ type: "ocrCompleted", blocks: [{ id: 1, rawText: "hello  world" }], engineName: "test" });
  channels[0].onmessage({ type: "blockDelta", blockId: 1, delta: "你好  世界" });
  channels[0].onmessage({ type: "finished" });
  await tick();

  // 3. Same-tick Ctrl+C without mouseup must synchronously capture native selection!
  const node = document.querySelector(".translated").firstChild;
  const r = document.createRange();
  r.setStart(node, 0);
  r.setEnd(node, 2); // "你好"
  const sel = window.getSelection();
  sel.removeAllRanges();
  sel.addRange(r);
  document.body.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, code: "KeyC", ctrlKey: true }));
  await tick();
  const sameTickCopy = copies[copies.length - 1];

  // 4. toggleSplit (plain -> droplets) preserves selection; toggleSplit (droplets -> plain) preserves it!
  document.querySelector('[title="取消选择"]').click(); await tick();
  const r2 = document.createRange();
  r2.setStart(node, 4);
  r2.setEnd(node, 6); // "世界"
  sel.removeAllRanges();
  sel.addRange(r2);
  document.querySelector(".translated").dispatchEvent(new MouseEvent("mouseup", { bubbles: true }));
  await tick();
  // Switch to droplets via Ctrl+D -> should map "世界" token automatically
  document.body.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, code: "KeyD", ctrlKey: true }));
  await tick(); await tick();
  const keptInDroplets = document.querySelectorAll('.translated .rsWord[aria-pressed="true"]').length;
  // Switch back to plain text via Ctrl+D -> should preserve "世界" in footer selection
  document.body.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, code: "KeyD", ctrlKey: true }));
  await tick();
  const keptInPlain = [...document.querySelectorAll("footer button")].some((b) => b.textContent === "已选 2 字");

  // 5. toggleCompare while selecting translated side (stays visible!) must keep selection!
  document.querySelector('[title="对照"]').click();
  await tick();
  const keptAfterCompareOn = [...document.querySelectorAll("footer button")].some((b) => b.textContent === "已选 2 字");
  const isBothNow = !!document.querySelector(".both");

  document.body.dispatchEvent(new KeyboardEvent("keydown",{bubbles:true,code:"KeyD",ctrlKey:true}));
  await tick();await tick();await tick();await tick();
  if(document.querySelector(".original .rsWord.related")?.textContent!=="world")throw Error("missing reverse link");
  if((document.querySelector(".rsHead").offsetHeight===28)!==(innerWidth>=680))throw Error("bad column header");
  document.body.dispatchEvent(new KeyboardEvent("keydown",{bubbles:true,code:"KeyD",ctrlKey:true}));
  await tick();
  // 5b. Bidirectional screenshot <-> paragraph hotspot click pulses target article
  document.querySelector('[title="截图"]').click(); await tick(); await tick();
  const hotspotCount = document.querySelectorAll(".rsHotspot").length;
  document.querySelector(".rsHotspot")?.click(); await tick();
  const pulsedAfterHotspot = !!document.querySelector('article[data-para-id="1"].pulsed');
  document.querySelector('[title="截图"]').click(); await tick();

  // 5c. Inline OCR edit syncs edited text to backend via update_text_blocks
  document.querySelector('[title="更多"]').click(); await tick();
  click("编辑原文"); await tick();
  const ta = document.querySelector("textarea.rsEditArea");
  const nativeSetter = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value").set;
  nativeSetter.call(ta, "hello  edited");
  ta.dispatchEvent(new Event("input", { bubbles: true }));
  await tick();
  click("完成"); await tick();
  const syncedEditText = editedBlocks[0]?.blocks?.[0]?.rawText;

  // 6. Empty recheck clears stale blocks!
  document.querySelector('[title="更多"]').click(); await tick();
  click("重新识别"); await tick(); await tick();
  const panesAfterEmptyRecheck = document.querySelectorAll(".rsPane").length;
  const errorShown = !!document.querySelector(".rsError");

  // 7. Nested parentHasWork=false closes directly without confirm dialog; parentHasWork=true + queued uses discard_and_continue
  events["text-commit"]({ payload: { ...initialTask, id: 101, parent: 50, parentHasWork: false } });
  await tick();
  document.querySelector('[title="关闭"]').click(); await tick();
  const directCloseAction = finishActions[0]?.action;

  events["text-commit"]({ payload: { ...initialTask, id: 102, parent: 51, parentHasWork: true } });
  await tick();
  events["text-confirm"]({ payload: true }); await tick();
  click("放弃并继续"); await tick();
  const queuedAction = finishActions[1]?.action;

  const drag = document.querySelector(".drag").getBoundingClientRect().width;
  const overflow = [...document.querySelectorAll("header,footer")].some((x) => x.scrollWidth > x.clientWidth);

  events["text-commit"]({payload:{...initialTask,id:103,blocks:[{...initialTask.blocks[0],rawText:"Echo hello Echo"}],translations:{1:"echo 你好 echo"}}});
  await tick();await tick();
  if(!document.querySelector(".both")){document.querySelector('[title="对照"]').click();await tick()}
  if(!document.querySelector(".droplets")){document.body.dispatchEvent(new KeyboardEvent("keydown",{bubbles:true,code:"KeyD",ctrlKey:true}));await tick();await tick()}
  const echoes=document.querySelectorAll(".original .rsWord");
  echoes[2].click();await tick();
  const targets=document.querySelectorAll(".translated .rsWord");
  if(targets[0].classList.contains("related")||!targets[2].classList.contains("related"))throw Error("relative repeat");
  echoes[0].dispatchEvent(new MouseEvent("click",{bubbles:true,shiftKey:true}));await tick();
  if(!targets[0].classList.contains("related")||!targets[2].classList.contains("related"))throw Error("multi match");
  const samples = [
    ["Follow the coastal trail to the lighthouse.","沿着 海岸 小道 前往 灯塔。"],
    ["The best time for photography is sunset.","摄影 的 最佳 时间 是 日落。"],
    ["Walk back through the old town.","穿过 老城区 往回 走。"]
  ];
  events["text-commit"]({payload:{...initialTask,id:104,blocks:samples.map(([rawText],i)=>({...initialTask.blocks[0],id:i+1,rawText})),translations:{1:samples[0][1],2:samples[1][1],3:samples[2][1]}}});
  await tick();await tick();
  if(!document.querySelector(".both")){document.querySelector('[title="对照"]').click();await tick()}
  if(!document.querySelector(".droplets")){document.body.dispatchEvent(new KeyboardEvent("keydown",{bubbles:true,code:"KeyD",ctrlKey:true}));await tick();await tick()}
  const checkLink=async (from,to)=>{
    document.querySelector('[title="取消选择"]')?.click();await tick();
    for(const word of from.split("|")){
      const el=[...document.querySelectorAll(".rsWord")].find(w=>w.textContent===word);
      if(!el)throw Error("absent "+word)
      el.click();await tick()
    }
    const got=[...document.querySelectorAll(".rsWord.related")].map(w=>w.textContent).join("|")
    if(got!==to)throw Error(from+" expected "+to+" got "+got)
  }
  await checkLink("best","最佳");
  await checkLink("最佳|时间","best|time");
  await checkLink("coastal|trail","海岸|小道");
  await checkLink("海岸|小道","coastal|trail");
  await checkLink("灯塔。","lighthouse.");
  await checkLink("photography","摄影");
  await checkLink("老城区","old|town.");
  await checkLink("Walk|back","往回|走。");
  const custom={...initialTask,id:105,blocks:[{...initialTask.blocks[0],rawText:"Zorble time"}],translations:{1:"术语 时间"}};
  async function loadPair(payload){
    events["text-commit"]({payload});await tick();await tick();
    if(!document.querySelector(".both")){document.querySelector('[title="对照"]').click();await tick()}
    if(!document.querySelector(".droplets")){document.body.dispatchEvent(new KeyboardEvent("keydown",{bubbles:true,code:"KeyD",ctrlKey:true}));await tick();await tick()}
  }
  await loadPair(custom);
  const customWords=document.querySelectorAll(".original .rsWord");
  customWords[0].click();await tick();await tick();
  await checkLink("time","时间");
  await tick();await tick();await tick();
  if(document.querySelector(".related")?.textContent!=="时间")throw Error("stale translation overwrote selection")
  await checkLink("Zorble","术语");
  await loadPair({...custom,id:106,ai:true,align:true});
  if(calls.includes("align_bilingual_phrases"))throw Error("paid alignment in free mode")
  document.querySelector('[title="翻译选项"]').click();await tick();click("AI 精翻");await tick()
  const ch=channels.at(-1)
  ch.onmessage({type:"ocrCompleted",blocks:custom.blocks,engineName:"test"})
  ch.onmessage({type:"blockDelta",blockId:1,delta:"术语 时间"})
  ch.onmessage({type:"finished"})
  await tick();await tick();await tick();
  if(!calls.includes("align_bilingual_phrases"))throw Error("missing explicit AI alignment")

  await checkLink("Zorble","术语");
  await checkLink("术语","Zorble");
  if(calls.includes("lookup_bilingual_selection"))throw Error("implicit context upload")
  document.querySelector('.rsGlossBar button[title^="查语境"]').click();await tick()
  if(!calls.includes("lookup_bilingual_selection")||document.querySelector('.rsGlossBar strong').textContent!=="术语")throw Error('context lookup')
  await loadPair({...custom,id:107,blocks:[{...initialTask.blocks[0],rawText:"We look forward to it"}],translations:{1:"我们 期待 它"}})
  if(document.querySelector('.rsGlossBar'))throw Error('idle gloss')
  await checkLink("forward","期待")
  const bar=document.querySelector(".rsGlossBar")
  if(!bar || bar.scrollWidth>bar.clientWidth || bar.offsetHeight!==34)throw Error('gloss overflow')
  bar.querySelector('.rsExpand').click();await tick()
  if(document.querySelectorAll('.rsWord[aria-pressed=true]').length!==3)throw Error('expand')
  bar.querySelector('[title="复制对应译文"]').click();await tick()
  if(copies.at(-1)!=="期待")throw Error('gloss copy')
  document.querySelector('[title="取消选择"]').click();await tick()
  if(document.querySelector('.rsGlossBar'))throw Error('gloss not cleared')
  await loadPair({...custom,id:108,blocks:[{...initialTask.blocks[0],rawText:"Does it work"}],translations:{1:"它 有效 吗"}})
  await checkLink("Does","")
  if(!document.querySelector('.rsGlossBar')?.textContent.includes('助动词'))throw Error("omitted auxiliary")
  parent.document.title = JSON.stringify({
    width: innerWidth,
    hydratedText,
    callsAfterHydrate,
    revAfterHydrate,
    sameTickCopy,
    keptInDroplets,
    keptInPlain,
    keptAfterCompareOn,
    isBothNow,
    hotspotCount,
    pulsedAfterHotspot,
    syncedEditText,
    panesAfterEmptyRecheck,
    errorShown,
    directCloseAction,
    queuedAction,
    drag,
    overflow,
  });
})().catch((e) => (parent.document.title = "error " + e.message));
`;

try {
  require("esbuild").buildSync({
    stdin: { contents: src + test, loader: "tsx", resolveDir: path.resolve("src/windows/textfloat") },
    bundle: true,
    define: { "process.env.NODE_ENV": '"production"' },
    outfile: path.join(d, "test.js"),
  });
  fs.writeFileSync(
    path.join(d, "index.html"),
    '<meta charset="utf-8"><title>pending</title><link rel="stylesheet" href="test.css"><style>*{box-sizing:border-box}body{margin:0}.relative{position:relative}.grow{flex-grow:1}</style><div id="root"></div><script src="test.js"></script>'
  );
  for (const width of [360, 409, 410, 480, 679, 680, 760]) {
    fs.writeFileSync(
      path.join(d, "host.html"),
      '<title>pending</title><iframe style="border:0" width="' + width + '" height="320" src="index.html"></iframe>'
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
        "--window-size=" + width + ",400",
        "--virtual-time-budget=12000",
        "--dump-dom",
        require("node:url").pathToFileURL(path.join(d, "host.html")).href,
      ],
      { windowsHide: true, encoding: "utf8", timeout: 25000 }
    );
    assert.equal(run.status, 0, run.stderr);
    const report = JSON.parse(run.stdout.match(/<title>([^<]+)<\/title>/)[1]);
    console.log("RC3", width, report);
    assert.equal(report.hydratedText, "你好  世界");
    assert.equal(report.callsAfterHydrate, 0);
    assert.equal(report.revAfterHydrate, 3);
    assert.equal(report.sameTickCopy, "你好");
    assert.equal(report.keptInDroplets, 1);
    assert.equal(report.keptInPlain, true);
    assert.equal(report.keptAfterCompareOn, true);
    assert.equal(report.isBothNow, true);
    assert.equal(report.hotspotCount, 1);
    assert.equal(report.pulsedAfterHotspot, true);
    assert.equal(report.syncedEditText, "hello  edited");
    assert.equal(report.panesAfterEmptyRecheck, 0);
    assert.equal(report.errorShown, true);
    assert.equal(report.directCloseAction, "close");
    assert.equal(report.queuedAction, "discard_and_continue");
    assert.ok(report.drag >= 48 && !report.overflow);
  }
} finally {
  fs.rmSync(d, { recursive: true, force: true, maxRetries: 3 });
}
