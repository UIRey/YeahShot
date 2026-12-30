// Browser test with synthetic tray items. No real clipboard, history or screenshot writes.
const fs = require("fs"),
  path = require("path"),
  assert = require("node:assert/strict");
const d = fs.mkdtempSync(path.join(require("os").tmpdir(), "ys-tray-"));
const src = fs
  .readFileSync("src/windows/settings/SettingsApp.tsx", "utf8")
  .replace(/import .*?from ["']@tauri-apps.*$/gm, "")
  .replace(/import .*?WorkbenchPanel.*$/m, "const WorkbenchPanel=()=>null");
const harness = `
import {createRoot} from 'react-dom/client'
const getCurrentWindow=()=>({isMaximized:async()=>false,onResized:async()=>()=>{}})
let tab='history',events={},queries=[]
const listen=async(key,handler)=>{events[key]=handler;return ()=>{}}
async function invoke(cmd,a){
 if(cmd==="take_tab"){const t=tab;tab=null;return t}
 if(cmd==="get_settings")return {providerId:'builtin_free',vlmProviderId:'',hotkeys:{}}
 if(cmd==="query_history"){queries.push(a);return {items:[],stats:null}}
 if(cmd==="get_hotkey_warnings"||cmd==="get_monitors_info")return []
 return null
}
window.__TAURI_INTERNALS__={invoke,metadata:{currentWindow:{label:"settings"},currentWebview:{label:"settings",windowLabel:"settings"}},transformCallback:()=>0}
let exception='';window.onerror=m=>exception=m
const tick=()=>new Promise(r=>setTimeout(r,80))
;(async()=>{
 createRoot(document.querySelector('main')).render(<SettingsApp/>)
 for(let i=0;i<10&&!queries.length;i++)await tick()
 const cold=queries.length===1
 const input=document.querySelector("input"); if(!input)throw Error(exception+" queries "+queries.length+" "+document.body.innerText.slice(0,100))
 Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(input,'old')
 input.dispatchEvent(new Event("input",{bubbles:true}))
 await tick()
 const filtered=queries.at(-1).search==='old'
 tab="history";await events["navigate-tab"]();await tick()
 parent.document.title=JSON.stringify({cold,filtered,reset:queries.at(-1).search===""})
})().catch(e=>parent.document.title='error '+e.message)
`;
try {
  const app = src;
  require("esbuild").buildSync({
    stdin: {
      contents: app + harness,
      loader: "tsx",
      resolveDir: path.resolve("src/windows/settings"),
    },
    bundle: true,
    define: { "import.meta.url": JSON.stringify("file:///app/") },
    jsx: "automatic",
    outfile: path.join(d, "test.js"),
  });
  const styles = fs
    .readFileSync("dist/index.html", "utf8")
    .match(/[a-zA-Z0-9_-]+\.css/g)
    .map((f) => fs.readFileSync("dist/assets/" + f, "utf8"))
    .join("\n");
  fs.writeFileSync(
    path.join(d, "index.html"),
    '<meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="img-src data:"><title>pending</title><style>' +
      styles +
      'body{background:#455269!important}</style><main></main><script src="test.js"></script>',
  );
  for (const width of [900]) {
    fs.writeFileSync(
      path.join(d, "host.html"),
      '<title>pending</title><body style="margin:0;background:#455269"><iframe name="' +
        width +
        '" width="' +
        width +
        '" height="496" style="border:0" src="index.html' +
        '"></iframe>',
    );
    const run = require("child_process").spawnSync(
      process.env.CHROME_PATH ||
        "C:/Program Files/Google/Chrome/Application/chrome.exe",
      [
        "--headless",
        "--allow-file-access-from-files",
        "--disable-background-networking",
        "--no-first-run",
        "--disable-extensions",
        "--user-data-dir=" + path.join(d, "profile"),
        "--window-size=" + width + ",496",
        "--hide-scrollbars",
        "--virtual-time-budget=2000",
        "--dump-dom",
        require("url").pathToFileURL(path.join(d, "host.html")).href,
      ],
      { windowsHide: true, encoding: "utf8", timeout: 25000 },
    );
    assert.equal(run.status, 0, run.stderr);

    const result = JSON.parse(run.stdout.match(/<title>([^<]+)<\/title>/)[1]);
    console.log(width, result);
    assert.deepEqual(result, { cold: true, filtered: true, reset: true });
  }
} finally {
  fs.rmSync(d, { recursive: true, force: true, maxRetries: 3 });
}
