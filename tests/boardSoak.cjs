// Run from the repository root after npm run build. Uses the real workspace,
// a temporary Chrome profile and local synthetic media. No desktop input.
const fs = require("node:fs");
const path = require("node:path");
const { spawn } = require("node:child_process");
const http = require("node:http");
const assert = require("node:assert/strict");
const {entryCode, d} = require("./unifiedWorkspace.cjs");
const seconds = Number(process.env.YS_BOARD_TRIAL_SECONDS || 720);
assert(Number.isFinite(seconds) && seconds >= 5 && seconds <= 3600);
const scenario = `
  const cards = [];
  const sources = {};
  for (let i=0; i<48; i++) {
    const id="ref-"+i;
    cards.push({id,kind:"image",width:1920,height:1080,displayW:460,displayH:259,
      x:i%8*500,y:Math.floor(i/8)*290,zIndex:i+1,depth:1,createdLabel:"test",pinnedPos:true});
    for(const [name,width] of [["low",480],["mid",1440],["full",1920]]) {
      const canvas=document.createElement("canvas");
      canvas.width=width; canvas.height=width*9/16;
      const ctx=canvas.getContext("2d");
      ctx.fillStyle="hsl("+(i*61%360)+",55%,42%)";ctx.fillRect(0,0,width,canvas.height);
      ctx.fillStyle="white";ctx.font="bold "+width/10+"px sans-serif";ctx.fillText(id,20,width/4);
      sources[id+"-"+name]=URL.createObjectURL(await new Promise(r=>canvas.toBlob(r)));
      canvas.width=canvas.height=1;
    }
  }
  window.syntheticMedia=sources;
  boardItems=cards;
  emit("board-state-updated",{...makeBoardDto(),items:cards});
  await tick(300);
  const stage=document.querySelector("[data-board-stage]");
  const start=performance.now();
  let count=0, max=0, last=-1, toggles=0;
  const tiers = new Set();
  while(performance.now()-start < ${seconds}*1000) {
    const phase=count%44;
    const action=phase<22 ? "放大" : "缩小";
    document.querySelector('button[title="'+action+'"]').click();
    await tick(165);
    const imgs=Array.from(stage.querySelectorAll("img"));
    for(const i of imgs) if(i.naturalWidth>0) tiers.add(i.dataset.lod);
    max=Math.max(imgs.length,max);
    if(count%44===0) {
      document.querySelector('[aria-label="穿透"]').click();
      await tick(100);
      if(!document.body.classList.contains("ys-trace"))throw Error("trace did not activate");
      emit("board-interactive",{});
      await tick(100);
      if(document.body.classList.contains("ys-trace"))throw Error("trace did not reset");
      toggles++;
    }
    count++;
    const sec=Math.floor((performance.now()-start)/1000);
    if (sec>=last+15) {
      await fetch("/sample",{method:"POST",body:JSON.stringify({sec,count,toggles,max,tiers:[...tiers],heap:performance.memory?.usedJSHeapSize,nodes:document.querySelectorAll("*").length})});
      last=sec;
      calls.length=0;
    }
  }
  parent.document.title=JSON.stringify({count,toggles,max,tiers:[...tiers]});
`;
const contents=entryCode.slice(0,entryCode.indexOf("// 1. Default open"))+scenario+
  "})().catch(e=>parent.document.title='error '+(e.stack||e.message)).finally(()=>fetch('/done',{method:'POST'}));";
async function run(){
  await require("esbuild").build({
    stdin:{contents,loader:"tsx",resolveDir:process.cwd()},bundle:true,jsx:"automatic",
    alias:{"@":path.resolve("src")},loader:{".png":"dataurl"},
    define:{"import.meta.url":JSON.stringify("file:///app/")},
    outfile:path.join(d,"test.js"),
    plugins:[{name:"synthetic-images",setup(b){
      b.onLoad({filter:/BoardItemCard\.tsx$/},args=>({loader:"tsx",contents:
        fs.readFileSync(args.path,"utf8").replace("const isWin =", "if(window.syntheticMedia)return window.syntheticMedia[id+'-'+lod]; const isWin =")}));
    }}]
  });
  const css=fs.readFileSync("dist/index.html","utf8").match(/[a-zA-Z0-9_-]+\.css/g).map(f=>fs.readFileSync("dist/assets/"+f,"utf8")).join("\n");
  let hold,finished=false;
  const server=http.createServer((req,res)=>{
    if(req.url==="/hold"){hold=res;if(finished) res.end();return;}
    if(req.url==="/done"){finished=true;hold?.end();res.end();return;}
    if(req.url==="/sample"){let value="";req.on("data",s=>{if(value.length<1024)value+=s});req.on("end",()=>{console.log(value);res.end()});return;}
    if(req.url==="/test.js"){res.setHeader("Content-Type","application/javascript");res.end(fs.readFileSync(path.join(d,"test.js")));return;}
    res.setHeader("Content-Type","text/html; charset=utf-8");
    if(req.url==="/")res.end('<title>pending</title><iframe width="1060" height="720" src="/app"></iframe><img src="/hold">');
    else if(req.url==="/app")res.end('<style>'+css+'</style><div id="root"></div><script src="/test.js"></script>');
    else res.end();
  });
  await new Promise(r=>server.listen(0,"127.0.0.1",r));
  try {
    const proc=spawn(process.env.CHROME_PATH||"C:/Program Files/Google/Chrome/Application/chrome.exe",[
      "--headless","--disable-background-networking","--no-first-run","--disable-extensions",
      "--enable-precise-memory-info","--user-data-dir="+path.join(d,"profile"),
      "--window-size=1100,760","--dump-dom","http://127.0.0.1:"+server.address().port+"/"
    ],{windowsHide:true,timeout:(seconds+50)*1000});
    console.log("trial pid",proc.pid);
    let output="";proc.stdout.on("data",s=>output+=s);proc.stderr.resume();
    const timeout=setTimeout(()=>hold?.end(),(seconds+35)*1000);
    const exit=await new Promise((resolve,reject)=>{proc.once("error",reject);proc.once("exit",resolve);});
    clearTimeout(timeout);
    assert.equal(exit,0);
    const raw=output.match(/<title>([\s\S]*?)<\/title>/)?.[1];
    console.log(raw);
    const result=JSON.parse(raw);
    assert(result.max>0 && result.toggles>0 && result.tiers.includes("full"));
  } finally { server.close(); server.closeAllConnections(); }
}
run().finally(()=>fs.rmSync(d,{force:true,recursive:true,maxRetries:5}));
