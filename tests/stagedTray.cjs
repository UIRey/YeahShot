// Browser test with synthetic tray items. No real clipboard, history or screenshot writes.
const fs = require("fs"),
  path = require("path"),
  assert = require("node:assert/strict");
const d = fs.mkdtempSync(path.join(require("os").tmpdir(), "ys-tray-"));
const src = fs
  .readFileSync("src/windows/staged/StagedTrayApp.tsx", "utf8")
  .replace(/import .*?from ["']@tauri-apps.*$/gm, "");
const harness = `
import {createRoot} from "react-dom/client";

const calls=[]
const clips=Array.from({length:4},(_,i)=>({id:String(i),isCollage:i===0,depth:1,width:850,height:310,createdLabel:"10:20:15"}));
let update
const listen=async(n,cb)=>{update=cb;return ()=>{}}
async function invoke(cmd,args){
 if(cmd==='get_staged_clips')return clips
 if(cmd==='save_all_staged_clips'){calls.push(args.view);await tick();return {saved:4,indexed:4,failed:[],incognito:false}}
 if(cmd==='stitch_staged_clips'){calls.push(args.alignMax);return '拼图'}
}
const tick=()=>new Promise(r=>setTimeout(r,65));
const click=label=>Array.from(document.querySelectorAll('button')).find(b=>b.textContent===label).click();
(async()=>{
 createRoot(document.querySelector('main')).render(<StagedTrayApp/>);
 await tick();await tick()
 const footer=document.querySelector('footer'),list=footer.previousElementSibling
 const box=footer.getBoundingClientRect()
 const first=[...footer.querySelectorAll("button")].slice(0,3).map(b=>b.getBoundingClientRect().top)
 const fits=innerWidth===Number(window.name) && footer.scrollWidth<=footer.clientWidth && box.bottom<=innerHeight && first.every(v=>v===first[0])
 list.scrollTop=120
 const fixed=footer.getBoundingClientRect().top===box.top
 if(location.hash==="#preview"){list.scrollTop=0;return}
 click("等比齐边");await tick();click("横向拼图");await tick()
 click("全部保存");click("全部保存并查看");await tick();await tick()
 click("全部保存并查看");await tick();await tick()
 update({payload:[clips[0]]});await tick()
 parent.document.title=JSON.stringify({fits,fixed,calls,remaining:footer.querySelectorAll('button').length})
})().catch(e=>parent.document.title='error '+e.message)
`;
try {
  const preview = process.argv.includes("--preview");
  let app = src;
  if (preview) {
    const colors = ["#1e3a5f", "#2d4a3e", "#4a2d4e", "#4e3d2d"];
    const images = colors.map(
      (bg, i) =>
        "data:image/svg+xml;base64," +
        Buffer.from(
          `<svg xmlns="http://www.w3.org/2000/svg" width="320" height="120"><rect width="320" height="120" fill="${bg}"/><text x="16" y="68" fill="#fff" font-size="20">Clip ${i + 1}</text></svg>`,
        ).toString("base64"),
    );
    app = app.replace(
      "src={getStagedUrl(clip.id)}",
      "src={" + JSON.stringify(images) + "[Number(clip.id)%4]}",
    );
  }
  require("esbuild").buildSync({
    stdin: {
      contents: app + harness,
      loader: "tsx",
      resolveDir: path.resolve("src/windows/staged"),
    },
    bundle: true,
    jsx: "automatic",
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
      'body{background:#455269!important}</style><main></main><script src="test.js"></script>',
  );
  for (const width of preview ? [352] : [316, 352, 420]) {
    fs.writeFileSync(
      path.join(d, "host.html"),
      '<title>pending</title><body style="margin:0;background:#455269"><iframe name="' +
        width +
        '" width="' +
        width +
        '" height="496" style="border:0" src="index.html' +
        (preview ? "#preview" : "") +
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
        preview
          ? "--screenshot=" + path.join(require("os").tmpdir(), "yeahshot-staged-tray-preview.png")
          : "--dump-dom",
        require("url").pathToFileURL(path.join(d, "host.html")).href,
      ],
      { windowsHide: true, encoding: "utf8", timeout: 25000 },
    );
    assert.equal(run.status, 0, run.stderr);
    if (preview) continue;
    const result = JSON.parse(run.stdout.match(/<title>([^<]+)<\/title>/)[1]);
    console.log(width, result);
    assert.deepEqual(result, {
      fits: true,
      fixed: true,
      calls: [false, false, true],
      remaining: 2,
    });
  }
} finally {
  fs.rmSync(d, { recursive: true, force: true, maxRetries: 3 });
}
