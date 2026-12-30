// Optional Chrome preview benchmark. Point YS_COLLAGE_FIXTURES at prebuilt
// 0-480.png ... 149-480.png and 0-1440.png ... 149-1440.png thumbnails.
const fs = require("node:fs");
const path = require("node:path");
const http = require("node:http");
const {spawn} = require("node:child_process");
const assert = require("node:assert/strict");
const root = process.env.YS_COLLAGE_FIXTURES;
assert(root && fs.existsSync(path.join(root,"149-480.png")));
const dir = fs.mkdtempSync(path.join(require("node:os").tmpdir(),"ys-collage-"));
const source = fs.readFileSync("src/windows/staged/StagedTrayApp.tsx","utf8");
const tier = source.match(/previewCollageImage = .*?getBoardImageUrl\(id, "(low|mid)"\)/)[1];
const retry = process.argv.includes("--retry");
// Set YS_COLLAGE_CSS to the built index stylesheet to exercise compact layout.
const css = process.env.YS_COLLAGE_CSS ? fs.readFileSync(process.env.YS_COLLAGE_CSS,"utf8") : "";
const hits = new Map();
const code = require("esbuild").buildSync({
  stdin: {resolveDir:process.cwd(),loader:"tsx",contents:
    `import React from "react";
    import {createRoot} from "react-dom/client";
    import {CollageModal} from "./src/windows/staged/CollageModal";
    const items = Array.from({length:150},(_,i)=>({id:String(i),kind:"image",width:1920,height:1080,
      displayW:460,displayH:259,x:0,y:0,zIndex:i}));
    const start=performance.now(), drawn=new Set();
    if (${retry}) {
      const timer=setInterval(()=>{
        const button=document.querySelector('[role="status"] button');
        if(button && button.parentElement.textContent.includes("3 项")){
          clearInterval(timer);
          button.click();
        }
      },30);
    }
    const draw=CanvasRenderingContext2D.prototype.drawImage;
    CanvasRenderingContext2D.prototype.drawImage=function(img,...args){
      const value=draw.call(this,img,...args);
      if(img instanceof HTMLImageElement && drawn.size<150){
        drawn.add(img.src);
        if(drawn.size===150){
          this.getImageData(0,0,360,270);
          const result={count:drawn.size,ms:Math.round(performance.now()-start)};
          setTimeout(async ()=>{
            try {
              const copy=[...document.querySelectorAll("button")].find(b=>b.textContent.includes("拼图并复制"));
              const tick=()=>new Promise(resolve=>setTimeout(resolve,30));
              let fail;
              window.__TAURI_INTERNALS__={invoke:()=>new Promise((_,reject)=>{fail=reject})};
              copy.click();
              await tick();
              result.locked=copy.disabled && !document.querySelector("input:enabled");
              fail("export failed ".repeat(80));
              await tick();
              result.recovered=!copy.disabled && !!document.querySelector("input:enabled") &&
                !!document.querySelector('[role="alert"]');
              const rect=copy.getBoundingClientRect();
              result.visible=rect.top>=0 && rect.bottom<=innerHeight && rect.right<=innerWidth;
            } finally {
              document.title=JSON.stringify(result);
              fetch("/done");
            }
          },0);
        }
      }
      return value;
    };
    createRoot(document.getElementById("root")).render(<CollageModal items={items}
      initialMode="grid" exportLock={{current:false}} getPreviewUrl={id=>"/photo/"+id} />);`
  },bundle:true,write:false,minify:true,define:{"process.env.NODE_ENV":'"production"'}
}).outputFiles[0].contents;
let hold, done=false, peak=0, active=0, bytes=0;
const server=http.createServer((req,res)=>{
  if(req.url==="/hold"){hold=res;if(done)res.end();return;}
  if(req.url==="/done"){done=true;hold?.end();res.end();return;}
  if(req.url==="/app.js"){res.setHeader("Content-Type","text/javascript");res.end(code);return;}
  const match=req.url.match(/^\/photo\/(\d+)$/);
  if(match){
    const count=(hits.get(match[1])||0)+1;
    hits.set(match[1],count);
    if(retry && Number(match[1])<3 && count===1){
      res.writeHead(404,{"Cache-Control":"no-store"});res.end();return;
    }
    const file=path.join(root,match[1]+"-"+(tier==="mid"?1440:480)+".png");
    peak=Math.max(peak,++active);
    res.once("close",()=>active--);
    bytes+=fs.statSync(file).size;
    res.setHeader("Content-Type","image/png");
    // Keep all three lanes occupied when the user clicks Retry.
    if(retry && Number(match[1])>=3 && Number(match[1])<6)
      setTimeout(()=>fs.createReadStream(file).pipe(res),250);
    else fs.createReadStream(file).pipe(res);
    return;
  }
  res.setHeader("Content-Type","text/html; charset=utf-8");
  res.end('<title>pending</title><style>'+css+'</style><div id="root"></div><script src="/app.js"></script><img src="/hold">');
});
server.listen(0,"127.0.0.1",()=>{
  const browser=spawn(process.env.CHROME_PATH||"C:/Program Files/Google/Chrome/Application/chrome.exe",
    ["--headless","--window-size=600,480","--no-first-run","--disable-extensions","--disable-background-networking",
     "--user-data-dir="+dir,"--dump-dom","http://127.0.0.1:"+server.address().port+"/"],
    {windowsHide:true,timeout:60000});
  let out="";
  browser.stdout.on("data",s=>out+=s);
  browser.stderr.resume();
  browser.on("close",status=>{
    server.close();server.closeAllConnections();
    fs.rmSync(dir,{recursive:true,force:true,maxRetries:5});
    assert.equal(status,0);
    const result=JSON.parse(out.match(/<title>(.*?)<\/title>/)[1]);
    console.log({...result,tier,peak,MiB:(bytes/1048576).toFixed(1)});
    assert.equal(result.count,150);
    assert(result.locked && result.recovered);
    if(css) assert(result.visible);
    assert.equal(tier,"low");
    assert(peak<=3);
    for(let i=0;i<150;i++) assert.equal(hits.get(String(i)),retry && i<3 ? 2 : 1);
  });
});
