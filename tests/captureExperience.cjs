// Run after npm run build. Exercise component layouts at their actual logical sizes.
const fs=require("node:fs"),path=require("node:path"),assert=require("node:assert/strict");
const tmp=fs.mkdtempSync(path.join(require("node:os").tmpdir(),"ys-huds-"));
const css=Array.from(fs.readFileSync("dist/gif_hud.html","utf8").matchAll(/href="(.*?\.css)"/g),m=>fs.readFileSync("dist"+m[1],"utf8")).join("\n");
const harness=`
import {createRoot} from "react-dom/client";
import {StitchHudApp} from "./src/windows/stitch/StitchHudApp";
import {GifHudApp} from "./src/windows/gif/GifHudApp";
import {BoardItemCard} from "./src/windows/staged/BoardItemCard";
const root=createRoot(document.getElementById("root"));
const wait=()=>new Promise(r=>setTimeout(r,130));
const expect=(ok,name)=>{if(!ok)throw Error(name)};
const el=(sel)=>document.querySelector(sel);
const click=label=>Array.from(document.querySelectorAll("button")).find(b=>b.textContent.trim().includes(label)).click();
const status={mode:"pan2d",frameCount:2,previewVersion:1,canvasWidth:410,canvasHeight:1200,vpNormX:0,vpNormY:.3,vpNormW:1,vpNormH:.2,cropNormX:.1,cropNormY:.1,cropNormW:.8,cropNormH:.7,cropWidth:328,cropHeight:840};
const events={},calls=[];
globalThis.mock={events,calls,invoke:async(cmd,args)=>{
 calls.push([cmd,args]);
 if(cmd==="get_stitch_status")return status;
 if(cmd==="get_settings")return {hotkeys:{gifStop:"F9"}};
 if(cmd==="get_gif_status")return {phase:location.hash==="#ready"?"ready":"recording",elapsedMs:5400,showCursor:true,width:1920,height:1080,fps:15,scalePreset:"original"};
 if(cmd==="finish_stitch"&&args.action==="copy")throw Error("正在使用剪贴板");
}};
(async()=>{
 const mode=location.hash.slice(1);
 if(mode==="pan"){
  root.render(<StitchHudApp/>);await wait();
  document.documentElement.dataset.theme="light";
  const selected = el('button[aria-pressed="true"]');
  expect(getComputedStyle(selected).color==="rgb(5, 83, 124)","low contrast quality button");
  expect(el("fieldset").scrollWidth<=360,"actions overflow");
  expect(el("img").width<110,"tall preview stretched");
  expect(!document.body.innerText.includes("补拍"),"expert control");
  const bounds=()=>el("[data-output-bounds]").style.width;
  const transform=()=>el("[data-viewfinder]").style.transform;
  expect(bounds()==="80%"&&document.body.innerText.includes("328 × 840"),"output bounds");
  events["stitch-motion"]({payload:[1,0,60]});await wait();
  expect(transform().includes("25%"),"live drag");
  status.previewVersion=2;
  events["stitch-update"]({payload:{...status}});
  events["stitch-motion"]({payload:[1,0,120]});await wait();
  expect(!transform(),"late drag");
  el('button[title="另存为"]').click();await wait();
  el('input[type=checkbox]').click();await wait();
  expect(bounds()==="100%"&&document.body.innerText.includes("410 × 1200"),"full outline");
  el('input[type=checkbox]').click();await wait();
  el('button[title="另存为"]').click();await wait();
  click("快速");await wait();
  expect(calls.some(([c,a])=>c==="stitch_quality"&&!a.hd),"quality");
  click("复制");await wait();
  expect(document.body.innerText.includes("剪贴板"),"retry");
  expect(calls.some(([c,a])=>c==="finish_stitch"&&a.hd===false),"fast export");
  click("高清");await wait();
  click("在画板查看");await wait();
  expect(calls.some(([c,a])=>c==="finish_stitch"&&a.action==="board"&&a.hd===true),"board retry");
 }else if(mode==="ready"){
  root.render(<GifHudApp/>);await wait();
  const start=Array.from(document.querySelectorAll("button")).find(b=>b.textContent.includes("开始录制"));
  document.documentElement.dataset.theme="light";
  expect(getComputedStyle(el('button[aria-pressed="true"]')).color==="rgb(5, 83, 124)","low contrast GIF preset");
  expect(start.getBoundingClientRect().bottom<=innerHeight,"record hidden "+start.getBoundingClientRect().bottom);
  expect(start.textContent.includes("F9"),"stop hint");
  start.click();await wait();
  expect(calls.some(([c])=>c==="begin_gif_recording"),"start");
 }else if(mode==="gif"){
  root.render(<GifHudApp/>);await wait();
  events["gif-controls"]({payload:["F9","F8"]});await wait();
  expect(el(".gif-record-strip").scrollWidth<=270,"strip overflow");
  expect(document.body.innerText.includes("F9"),"stop key");
  el('button[title*="暂停"]').click();
  expect(calls.some(([c])=>c==="toggle_gif_pause"),"pause");
  events["gif-update"]({payload:{phase:"paused",elapsedMs:5400}});await wait();
  expect(el('button[title*="继续"]'),"resume");
  events["gif-update"]({payload:{phase:"paused",error:"选区内",elapsedMs:5400}});await wait();
  expect(el(".gif-record-strip").scrollWidth<=270,"blocked strip overflow");
  click("收至托盘继续");expect(calls.some(([c])=>c==="gif_continue_in_tray"),"tray fallback");
  events["gif-update"]({payload:{phase:"paused",captureFailed:true,error:"无法获取画面"}});await wait();
  expect(!document.body.innerText.includes("托盘")&&document.body.innerText.includes("重试"),"failed acquisition");
  click("停止");expect(calls.some(([c])=>c==="stop_gif_recording"),"stop");
 }else{
  const item={id:"sample",kind:"text",x:0,y:0,displayW:210,displayH:150,textContent:"文字排版固定，放大和缩小时不应该重新换行。".repeat(3)};
  let base="";
  for(const zoom of [1,.15,3.5]){
   root.render(<BoardItemCard item={item} inViewport={true} zoom={zoom} panX={0} panY={0}/>);await wait();
   const text=el("[data-board-item] .whitespace-pre-wrap");
   const layout=[text.offsetWidth,text.offsetHeight,text.scrollHeight].join();
   base=base||layout;expect(base===layout,"text reflow "+layout);
   expect(Math.abs(text.getBoundingClientRect().width-text.offsetWidth*zoom)<2,"scale");
  }
 }
 parent.postMessage("passed","*");
})().catch(e=>parent.postMessage(String(e),"*"));
`;
(async()=>{
await require("esbuild").build({stdin:{contents:harness,loader:"tsx",resolveDir:process.cwd()},bundle:true,jsx:"automatic",outfile:path.join(tmp,"app.js"),plugins:[{
 name:"mock",setup(build){
  build.onResolve({filter:/^(@tauri-apps|@\/lib\/useCaptureHotkeys)/},()=>({path:"stub",namespace:"mock"}));
  build.onLoad({filter:/.*/,namespace:"mock"},()=>({contents:'export const save=async()=>null,useCaptureHotkeys=()=>{},invoke=(...a)=>globalThis.mock.invoke(...a),listen=async(k,f)=>{globalThis.mock.events[k]=f;return ()=>{}};'}));
 }}]});
for(const [mode,width,height] of [["pan",360,416],["ready",304,352],["gif",270,50],["board",640,480]]){
 fs.writeFileSync(path.join(tmp,"app.html"),'<meta charset="utf-8"><style>'+css+'</style><div id="root"></div><script src="app.js"></script>');
 fs.writeFileSync(path.join(tmp,"index.html"),'<body style="margin:0"><iframe style="border:0" width="'+width+'" height="'+height+'" src="app.html#'+mode+'"></iframe><script>window.onmessage=e=>document.title=e.data</script>');
 const run=require("node:child_process").spawnSync(process.env.CHROME_PATH||"C:/Program Files/Google/Chrome/Application/chrome.exe",["--headless","--no-first-run","--disable-background-networking","--disable-extensions","--user-data-dir="+path.join(tmp,"profile"),"--virtual-time-budget=3500","--dump-dom",require("node:url").pathToFileURL(path.join(tmp,"index.html")).href],{windowsHide:true,encoding:"utf8",timeout:30000});
 assert.equal(run.status,0,run.stderr);
 assert.equal(run.stdout.match(/<title>([^<]*)<\/title>/)?.[1],"passed",mode);
 console.log(mode,"passed");
}
})().finally(()=>fs.rmSync(tmp,{recursive:true,force:true,maxRetries:5}));
