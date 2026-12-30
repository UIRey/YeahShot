// Render the actual settings UI with synthetic entries. No access to the OS clipboard.
const fs = require("node:fs"),
  path = require("node:path"),
  os = require("node:os"),
  assert = require("node:assert/strict");
const dir = fs.mkdtempSync(path.join(os.tmpdir(), "ys-skin-"));
const write = (name, body) => fs.writeFileSync(path.join(dir, name), body);
const mock = String.raw`
export const emit=async()=>{},listen=async()=>()=>{},open=async()=>null,save=open,ask=async()=>false
const rows=[
 ["Text","截取屏幕上的任意区域，拖动四角的圆点即可调整圆角。"],
 ["Link","https://example.com/guide"],
 ["Code","const card = {\n  title: 'YeahShot',\n  radius: 24,\n  opacity: 0.95\n}"],
 ["Color","#30B69C"],
 ["Image","图片"],
 ["Text","沿着海边的小路走到灯塔。"],
 ["Link","https://example.org"],
 ["Text","The best time for photography is sunset."],
]
export const invoke=async(cmd,args)=>{
 if(cmd==='start_capture'||cmd==='capture_hotkey')window.routes.push([cmd,args.mode])
 if(cmd==='capture_hotkey')window.captureCount=(window.captureCount||0)+1
 if(cmd==='get_settings')return {activeProfileId:"",targetLang:"auto",promptTemplateId:"general",customPrompt:"",vlmMaxEdgePx:1280,historyMaxMb:200,historyRetentionDays:30,imageFormat:"png",imageQuality:92,ocrTier:"fast",ocrIdleUnloadSecs:180,modelProfiles:[],providerId:'builtin_free',vlmProviderId:'',hotkeys:{screenshotCapture:'F1',nestedCapture:'Alt+F1',repeatTranslate:''},glassTier:'L1',screenshotDir:'',paperPins:true,apiBaseUrl:'',apiModel:'',vlmModel:'',vlmBaseUrl:'',proxyUrl:''}
 if(cmd==='get_hotkey_warnings'||cmd==='get_monitors_info')return []
 if(cmd==='take_tab')return null
 if(cmd==='get_board_state')return {items:[],groups:[],viewport:{panX:0,panY:0,zoom:1},incognito:false}
 if(cmd==='panel_action')return {enabled:true}
 if(cmd==='list_clipboard_entries')return rows.map(([kind,text],i)=>({kind,text,id:i+"",pinned:i===0}))
 if(cmd==='clipboard_action')window.lastAction=args.action
 if(cmd==='sync_appearance')window.lastLight=args.light
 return null
}
`;
const harness = String.raw`
import {SettingsApp} from "./SettingsApp"
import {GifHudApp} from "@/windows/gif/GifHudApp"
import {StitchHudApp} from "@/windows/stitch/StitchHudApp"
import {createRoot} from "react-dom/client"
import {ClipboardPanel as FullClipboard} from "@/components/clipboard/ClipboardPanel"
import {chooseAppearance} from "@/lib/appearance"
const wait=()=>new Promise(r=>setTimeout(r,160))
const check=(cond,msg)=>{if(!cond)throw Error(msg)}
const click=label=>{const btn=[...document.querySelectorAll("button")].find(b=>b.textContent.trim()===label);check(btn,"missing "+label+" "+(window.problem||document.body.innerText.slice(-120)));btn.click()}
;(async()=>{
 window.addEventListener("error",e=>window.problem=e.message);window.routes=[]
 window.__TAURI_INTERNALS__={invoke:async()=>null,metadata:{currentWindow:{label:"settings"},currentWebview:{label:"settings",windowLabel:"settings"}},transformCallback:()=>0};
 const root=createRoot(document.querySelector('#root'));root.render(<SettingsApp/>)
 await wait();await wait()
 click("截图");await wait();check(JSON.stringify(window.routes.pop())==='["start_capture","screenshot"]',"board capture");
 click("设置");await wait();await wait();await wait();click("通用设置");await wait()
 const buttons=[...document.querySelectorAll('button')]
 const unset=buttons.find(b=>b.textContent.trim()==='未设置')
 check(unset && unset.offsetHeight===buttons.find(b=>b.textContent.trim()==='F1').offsetHeight,'empty shortcut sizing')
 const input=document.createElement('textarea');document.body.append(input);input.focus()
 const key=(k,altKey=false)=>input.dispatchEvent(new KeyboardEvent('keydown',{key:k,altKey,bubbles:true,cancelable:true}))
 key('F1');key('F1',true);key('a')
 check(window.captureCount===1,'focused settings shortcut')
 check(JSON.stringify(window.routes)==='[["capture_hotkey","screenshot"]]','shortcut must keep settings')
 input.remove()
 unset.click();await wait()
 window.dispatchEvent(new KeyboardEvent('keydown',{key:'F1'}))
 check(window.captureCount===1,'recording must not capture')
 unset.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true}));await wait()
 // The unified workspace replaced the old workbench launcher.
 for(const mode of ["浅色","深色","自动"]){
   click(mode);await wait()
   const isLight=document.documentElement.dataset.theme==='light'
   check(window.lastLight===isLight,'caption theme')
   check(getComputedStyle(document.querySelector('.ys-logo-light')).display===(isLight?'block':'none'),'light logo visibility')
   check(getComputedStyle(document.querySelector('.ys-logo-dark')).display===(isLight?'none':'block'),'dark logo visibility')
   check(localStorage.getItem('yeahshot.appearance')===({"浅色":"light","深色":"dark","自动":"auto"})[mode],'theme saved')
   check(document.documentElement.dataset.theme===(mode==="浅色"||mode==="自动"&&matchMedia("(prefers-color-scheme: light)").matches?"light":"dark"),mode)
 }
 chooseAppearance(location.hash==="#dark"?"dark":"light")
 root.render(<main className="ys-settings h-screen flex flex-col p-5"><FullClipboard canRelease={{current:false}}/></main>);await wait();await wait();await Promise.all([...document.images].map(img=>img.decode().catch(()=>{})));await wait()
 const cards=[...document.querySelectorAll(".clip-card")]
 check(cards.length===8,"missing cards "+cards.length)
 const boxes=cards.map(n=>n.getBoundingClientRect())
 check(boxes[1].left>boxes[0].left,"single column")
 for(let i=0;i<boxes.length;i++)for(let j=i+1;j<boxes.length;j++){
   const a=boxes[i],b=boxes[j]
   check(a.right<=b.left||b.right<=a.left||a.bottom<=b.top||b.bottom<=a.top,"overlap "+i+" "+j+" "+JSON.stringify([a,b]))
 }
 const first=cards[0]
 first.querySelector('.clip-body').focus()
 await wait()
 check(getComputedStyle(first.querySelector('.clip-actions')).pointerEvents==='auto','keyboard actions')
 first.querySelector('[data-action=copy]').click();await wait()
 check(window.lastAction==='copy',"copy")
 click("链接");await wait()
 check(document.querySelectorAll(".clip-card").length===2,"filter")
 click('全部');await wait()
 document.querySelector('.clip-card [data-action=copy]').focus()
 await wait()
 if(!location.search.includes('preview')) {
  for(const Hud of [GifHudApp,StitchHudApp]){
    root.render(<><Hud/><button id="target">focus</button></>);await wait()
    const shell=document.querySelector(".ys-hud-shell")
    const light=getComputedStyle(shell).backgroundColor
    check(getComputedStyle(shell).backgroundImage.includes("linear-gradient"),"HUD surface "+Hud.name)
    const close=shell.querySelector("button .lucide-x")
    check(close && getComputedStyle(close).color==="rgb(223, 7, 57)","close contrast "+Hud.name)
    chooseAppearance("dark")
    check(getComputedStyle(shell).backgroundColor!==light,"HUD dark switch "+Hud.name)
    chooseAppearance("light")
    check(getComputedStyle(shell).backgroundColor===light,"HUD light restore "+Hud.name)
    const b=document.getElementById("target");b.focus()
    window.captureCount=0
    for(const args of [{},{altKey:true},{repeat:true}])b.dispatchEvent(new KeyboardEvent('keydown',{key:'F1',bubbles:true,cancelable:true,...args}))
    check(window.captureCount===1,'HUD shortcut '+Hud.name)
  }
 }
 document.title='passed'
})().catch(e=>document.title='error '+e.message)
`;
try {
  write("mock.js", mock);
  const src = fs
    .readFileSync("src/windows/settings/SettingsApp.tsx", "utf8")
    .replace(
      /new URL\([^)]*128x128\.png[^)]*\)\.href/,
      JSON.stringify(
        "data:image/png;base64," +
          fs.readFileSync("src-tauri/icons/128x128.png").toString("base64"),
      ),
    )
    .replace(
      /new URL\([^)]*128x128-light\.png[^)]*\)\.href/,
      JSON.stringify(
        "data:image/png;base64," +
          fs.readFileSync("src-tauri/icons/128x128-light.png").toString("base64"),
      ),
    );
  const demo = "data:image/svg+xml;base64,"+Buffer.from('<svg width="500" height="175" viewBox="0 0 500 175" xmlns="http://www.w3.org/2000/svg"><rect width="500" height="175" fill="#143f54"/><circle cx="380" cy="60" r="33" fill="#ffc38a"/><path d="M0 132L145 42L377 175H0" fill="#328582"/><path d="M90 175L298 75L500 165V175Z" fill="#6fd7bc"/><path d="M245 175L500 112V175Z" fill="#237768"/></svg>').toString('base64')
  const panel=fs.readFileSync("src/components/clipboard/ClipboardPanel.tsx","utf8").replaceAll('"http://capture.localhost/clipboard-thumb/" + e.id',JSON.stringify(demo))
  write("panel.tsx",panel)
  const config = {
    nodePaths:[path.resolve("node_modules")],
    stdin: {
      contents:
        src +
        "\n" +
        harness.replace('import {SettingsApp} from "./SettingsApp"', ""),
      loader: "tsx",
      resolveDir: path.resolve("src/windows/settings"),
    },
    alias: {"@":path.resolve("src"),"@/components/clipboard/ClipboardPanel":path.join(dir,"panel.tsx"),...Object.fromEntries(
      ["api/core", "api/event", "plugin-dialog"].map((n) => [
        "@tauri-apps/" + n,
        path.join(dir, "mock.js"),
      ]),
    )},
    bundle: true,
    jsx: "automatic",
    outfile: path.join(dir, "test.js"),
  };
  require("esbuild").buildSync(config);
  const css = fs
    .readFileSync("dist/index.html", "utf8")
    .match(/[a-zA-Z0-9_-]+\.css/g)
    .map((f) => fs.readFileSync("dist/assets/" + f, "utf8"))
    .join("\n");
  write(
    "index.html",
    "<meta charset=utf-8><title>pending</title><style>" +
      css +
      "</style><div id=root></div><script>window.__TAURI_INTERNALS__={};window.onerror=m=>document.title=m</script><script src=test.js></script>",
  );
  const preview = process.argv.includes("--preview");
  for (const variant of preview ? ["light", "dark"] : ["light"]) {
    const run = require("child_process").spawnSync(
      process.env.CHROME_PATH ||
        "C:/Program Files/Google/Chrome/Application/chrome.exe",
      [
        "--headless",
        "--disable-background-networking",
        "--no-first-run",
        "--user-data-dir=" + path.join(dir, "profile"),
        "--window-size=960,730",
        "--hide-scrollbars",
        "--virtual-time-budget=8500",
        preview
          ? "--screenshot=" +
            path.resolve("release/YeahShot-" + variant + ".png")
          : "--dump-dom",
        require("url").pathToFileURL(path.join(dir, "index.html")).href +
          (preview?"?preview":"") + "#" +
          variant,
      ],
      { windowsHide: true, encoding: "utf8", timeout: 25000 },
    );
    assert.equal(run.status, 0, run.stderr);
    if (!preview)
      assert.equal(run.stdout.match(/<title>([^<]+)<\/title>/)[1], "passed");
  }
  console.log("Appearance and clipboard passed");
} finally {
  fs.rmSync(dir, { recursive: true, force: true, maxRetries: 3 });
}
