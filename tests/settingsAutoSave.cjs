// Synthetic settings only. No native settings or credentials are read or written.
const fs = require("fs"),
  path = require("path"),
  assert = require("node:assert/strict");
const d = fs.mkdtempSync(path.join(require("os").tmpdir(), "ys-settings-"));
const logo = fs.readFileSync("src-tauri/icons/128x128.png").toString("base64");
const logoLight = fs.readFileSync("src-tauri/icons/128x128-light.png").toString("base64");
const src = fs
  .readFileSync("src/windows/settings/SettingsApp.tsx", "utf8")
  .replace(/import .*?from ["']@tauri-apps.*$/gm, "")
  .replace(
    /new URL\(".*?128x128\.png".*?\)\.href/,
    JSON.stringify("data:image/png;base64," + logo),
  )
  .replace(
    /new URL\(".*?128x128-light\.png".*?\)\.href/,
    JSON.stringify("data:image/png;base64," + logoLight),
  )
  .replace(/import .*?WorkbenchPanel.*$/m, "const WorkbenchPanel=()=>null");
const harness = `
import {createRoot} from 'react-dom/client'
let tab='model',events={},writes=[],fail=false
const listen=async(key,handler)=>{events[key]=handler;return ()=>{}}
const getCurrentWindow=()=>({isMaximized:async()=>false,onResized:async()=>()=>{}})
const wait=ms=>new Promise(r=>setTimeout(r,ms))
let saved={providerId:'builtin_free',vlmProviderId:'',hotkeys:{},targetLang:'auto',modelProfiles:[],proxyUrl:'',promptTemplateId:'general',ocrTier:'fast'}
async function invoke(cmd,a){
 if(cmd==="take_tab"){const t=tab;tab=null;return t}
 if(cmd==="get_settings")return saved
 if(cmd==="save_settings"){
   writes.push(a.payload)
   await wait(120)
   if(fail) throw Error('synthetic failure')
   saved={...saved,...a.payload}
   return [saved,[]]
 }
 if(cmd==="get_hotkey_warnings"||cmd==="get_monitors_info")return []
 return null
}
window.__TAURI_INTERNALS__={invoke}
let exception='';window.onerror=m=>exception=m
const tick=()=>new Promise(r=>setTimeout(r,80))
;(async()=>{
 createRoot(document.querySelector('main')).render(<SettingsApp/>)
 await tick();await tick()
 document.documentElement.dataset.theme=window.name==='900'?'dark':'light'
 const groups=[...document.querySelectorAll('fieldset details')]
 const select=document.querySelector('fieldset select')
 if(!select)throw Error(exception+' '+document.body.innerText.slice(0,100))
 const compact=groups.length===6 && groups.every(g=>!g.open) && !document.querySelector('header') && !writes.length
 const change=lang=>{select.value=lang;select.dispatchEvent(new Event('change',{bubbles:true}))}
 change('zh');change('ja');await wait(230);change('ko');await wait(550)
 const latest=saved.targetLang==='ko' && writes.length===2 && select.value==='ko'
 groups[0].querySelector('summary').click()
 groups[0].querySelector('input').click()
 await tick()
 const key=groups[0].querySelector('input[type=password]')
 key.focus()
 Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(key,'sample')
 key.dispatchEvent(new Event('input',{bubbles:true}))
 await wait(400)
 const deferred=writes.length===2
 key.blur();await wait(400)
 const committed=writes.at(-1).apiKeyPlain==='sample' && key.value===''
 fail=true;change('en');await wait(450)
 const retry=document.querySelector('[role=alert] button')
 fail=false;retry.click();await wait(450)
 const recovered=saved.targetLang==='en' && !document.querySelector('[role=alert]')
 groups.forEach(g=>g.open=true)
 const main=document.querySelector('.ys-settings main')
 const fits=main.scrollWidth<=main.clientWidth
 tab='general';await events['navigate-tab']();await tick()
 document.querySelector('main > div:not([hidden]) summary').click();await tick()
 const strict=document.querySelector('.ys-settings main input[type=checkbox]')
 strict.click();await wait(400)
 const general=saved.strictHotkeyHook===true && !document.querySelector('header') && !!document.querySelector('.ys-theme')
 parent.document.title=JSON.stringify({compact,latest,deferred,committed,recovered,fits,general})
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
  for (const width of [900, 740]) {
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
        "--virtual-time-budget=5000",
        "--dump-dom",
        require("url").pathToFileURL(path.join(d, "host.html")).href,
      ],
      { windowsHide: true, encoding: "utf8", timeout: 25000 },
    );
    assert.equal(run.status, 0, run.stderr);

    const result = JSON.parse(run.stdout.match(/<title>([^<]+)<\/title>/)[1]);
    console.log(width, result);
    assert.deepEqual(result, {
      compact: true,
      latest: true,
      deferred: true,
      committed: true,
      recovered: true,
      fits: true,
      general: true,
    });
  }
} finally {
  fs.rmSync(d, { recursive: true, force: true, maxRetries: 3 });
}
