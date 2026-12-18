// Synthetic status updates only. Never send any input to a real window.
const fs = require("node:fs"),
  path = require("node:path"),
  assert = require("node:assert/strict");
const dir = fs.mkdtempSync(
  path.join(require("node:os").tmpdir(), "ys-assist-"),
);
const src = fs
  .readFileSync("src/windows/stitch/Assist.tsx", "utf8")
  .replace(/import .*?from "@tauri-apps.*$/gm, "");
const harness = `
import {createRoot} from "react-dom/client"
const calls=[]
const listen=async()=>()=>{}
let st={mode:"pan2d",frameCount:1,previewVersion:1,canvasWidth:600,canvasHeight:480,vpNormW:1,vpNormH:1,vpNormX:0,vpNormY:0}
const invoke=async(cmd,args)=>{
 calls.push([cmd,args])
 return st.previewVersion
}
const root=createRoot(document.querySelector('main'))
const tick=(ms=80)=>new Promise(r=>setTimeout(r,ms))
const render=async patch=>{st={...st,...patch};root.render(<Assist key={st.mode} status={st} busy={false}/>);await tick()}
const click=label=>Array.from(document.querySelectorAll("button")).find(b=>b.textContent===label).click()
const key=k=>window.dispatchEvent(new KeyboardEvent("keydown",{key:k,bubbles:true}))
const check=(condition,msg)=>{if(!condition)throw Error(msg)}
;(async()=>{
 await render({})
 check(document.querySelectorAll("[aria-label^=向]").length===4,"directions")
 click("均衡");await tick()
 check(calls[0][1].hd && document.body.innerText.includes("高清优先"),"quality")
 key("ArrowLeft");await tick()
 check(calls[1][1].direction==="left","keyboard")
 await render({frameCount:2,previewVersion:2});await tick(600)
 check(calls.length===2,"single step")
 click("1:1");await tick()
 check(calls[2][0]==="stitch_detail" && calls[2][1].x===.5,"detail")
 key("Escape");await tick()
 await render({mode:"scroll1d"})
 click("自动滚动");await tick(500)
 check(calls.length===4 && calls[3][1].detents===1,"wait for confirmation")
 await render({frameCount:3,previewVersion:3,canvasHeight:560,vpNormH:480/560})
 await tick(450)
 check(calls.length===5 && calls[4][1].detents===3,"adaptive step")
 key("Escape");await tick()
 await render({frameCount:4,previewVersion:4,canvasHeight:640})
 await tick(500)
 check(calls.length===5 && document.body.innerText.includes("自动滚动"),"stop")
 click("自动滚动");await tick(2700)
 check(calls.length===6 && document.body.innerText.includes("无法继续"),"timeout")
 document.title="passed"
})().catch(e=>document.title=e.message)
`;
try {
  require("esbuild").buildSync({
    stdin: {
      contents: src + harness,
      loader: "tsx",
      resolveDir: path.resolve("src/windows/stitch"),
    },
    bundle: true,
    jsx: "automatic",
    outfile: path.join(dir, "app.js"),
  });
  fs.writeFileSync(
    path.join(dir, "index.html"),
    '<meta charset="utf-8"><title>pending</title><main></main><script src="app.js"></script>',
  );
  const run = require("node:child_process").spawnSync(
    process.env.CHROME_PATH ||
      "C:/Program Files/Google/Chrome/Application/chrome.exe",
    [
      "--headless",
      "--disable-background-networking",
      "--no-first-run",
      "--disable-extensions",
      "--user-data-dir=" + path.join(dir, "profile"),
      "--virtual-time-budget=8400",
      "--dump-dom",
      require("node:url").pathToFileURL(path.join(dir, "index.html")).href,
    ],
    { encoding: "utf8", windowsHide: true, timeout: 25000 },
  );
  assert.equal(run.status, 0, run.stderr);
  assert.equal(run.stdout.match(/<title>([^<]+)<\/title>/)[1], "passed");
  console.log("Stitch assistance checks passed");
} finally {
  fs.rmSync(dir, { recursive: true, force: true, maxRetries: 3 });
}
