// Synthetic RGBA round-trip through the actual export and WebView pin.
const fs = require("node:fs"),
  path = require("node:path"),
  assert = require("node:assert/strict");
const dir = fs.mkdtempSync(path.join(require("node:os").tmpdir(), "ys-round-"));
const source = fs
  .readFileSync("src/windows/pin/PinApp.tsx", "utf8")
  .replace(/^import .*?from "@tauri-apps.*$/gm, "")
  .replace("  useCaptureHotkeys();", "");
const harness = String.raw`
import {createRoot} from 'react-dom/client'
import {compositeExportWithBackdrop} from '@/components/capture/AnnotationLayer'
const meta={id:'demo',kind:'image',width:560,height:300,tack:'#ef4566',cornerRadius:28,frost:Array.from({length:48*32*4},(_,n)=>n%4===3?255:36+((n>>2)%48)*2)}
const invoke=async()=>meta
let yOffset=100, onMoved=()=>{}
const currentMonitor=async()=>({workArea:{position:{x:0,y:0},size:{width:1920,height:1080}}})
const subscribe=async()=>()=>{}
window.onunhandledrejection=e=>document.title="failure "+e.reason
let pinSize,dragCount=0
class PhysicalSize { constructor(width,height){this.width=width;this.height=height} }
class PhysicalPosition { constructor(x,y){this.x=x;this.y=y} }
const getCurrentWebviewWindow=()=>({setSize:async s=>{pinSize=s},setPosition:async()=>{},startDragging:async()=>{dragCount++},onMoved:async cb=>{onMoved=cb;return ()=>{}},onResized:subscribe,outerPosition:async()=>({x:100,y:yOffset})})
const fetch=async()=>{
 const w=meta.width,h=meta.height
 const c=document.createElement('canvas')
 c.width=w;c.height=h
 const ctx=c.getContext('2d')
 ctx.fillStyle='#1b1c1e';ctx.fillRect(0,0,w,h)
 const rect={x:0,y:0,width:w,height:h}
 const wm={enabled:true,mode:'tile',text:'仅用于业务办理 · 他用无效 · 2026-12-18',opacity:.35,density:4,fontSize:14,angle:-30,colorMode:'light'}
 const img=new Image()
 img.src=compositeExportWithBackdrop(ctx.getImageData(0,0,w,h).data,w,h,w,h,rect,rect,false,false,.6,[],wm,meta.cornerRadius)
 await img.decode()
 ctx.clearRect(0,0,w,h);ctx.drawImage(img,0,0)
 return {ok:true,arrayBuffer:async()=>ctx.getImageData(0,0,w,h).data.buffer}
}
if(location.hash==="#light")document.documentElement.dataset.theme="light";
createRoot(document.querySelector('#root')).render(<PinApp/>)
const wait=ms=>new Promise(resolve=>setTimeout(resolve,ms))
setTimeout(()=>void (async()=>{
 for(let i=0;i<80&&!document.querySelector("canvas");i++)await wait(25)
 const c=document.querySelector("canvas")
 if(!c)throw Error("missing canvas")
 c.dispatchEvent(new MouseEvent("mouseover",{bubbles:true}))
 await wait(300)
 const box=c.getBoundingClientRect(),style=getComputedStyle(c.parentElement)
 const ctx=c.getContext('2d')
 const initialRadius=style.borderRadius
 const alpha=(x,y)=>ctx.getImageData(x,y,1,1).data[3]
 document.title=JSON.stringify([innerWidth,innerHeight,box.toJSON(),style.borderRadius,alpha(0,0),alpha(280,150)])
 const buttons=['关闭贴图','开启鼠标穿透'].map(title=>document.querySelector('[title^="'+title+'"]'))
 if(location.hash==="#light" && getComputedStyle(buttons[0]).color!=="rgb(16, 27, 41)")throw Error("pin toolbar contrast")
 const reachable=()=>buttons.every(b=>{
   const a=b.getBoundingClientRect()
   return b.contains(document.elementFromPoint(a.x+a.width/2,a.y+a.height/2))
 })
 if(!reachable()||buttons[0].getBoundingClientRect().bottom>box.top-40)throw Error("dock blocked")
 if(location.hash!=="#preview"){
   yOffset=-60;onMoved()
   await new Promise(r=>setTimeout(r,120))
   if(!reachable()||buttons[0].getBoundingClientRect().top<box.bottom+10)throw Error("lower dock blocked")
 }
 const edge=document.querySelector(".ys-mat clipPath rect")
 if(+edge.getAttribute("rx")!==33.5)throw Error("frame radius "+edge.getAttribute("rx")+" image "+initialRadius+" dpr "+devicePixelRatio)
 if(!document.querySelector(".ys-mat image"))throw Error("missing glass texture")
 if(location.hash!=="#preview"){
   document.elementFromPoint(box.left+140,box.top-10).dispatchEvent(new MouseEvent("mousedown",{bubbles:true,button:0}))
   if(dragCount!==1)throw Error("header drag")
   const target=document.elementFromPoint(box.right+3,box.top+100)
   if(target.dataset.edge!=="e")throw Error("outer edge unreachable")
   target.setPointerCapture=()=>{}
   target.hasPointerCapture=()=>true
   const move=(name,x,altKey=false)=>target.dispatchEvent(new PointerEvent(name,{bubbles:true,button:0,screenX:x,screenY:100,altKey}))
   move("pointerdown",200)
   move("pointermove",144)
   await new Promise(r=>setTimeout(r,100))
   if(pinSize.width!==552||pinSize.height!==390)throw Error("ratio "+JSON.stringify(pinSize))
   move("pointermove",144,true)
   await new Promise(r=>setTimeout(r,100))
   if(pinSize.width!==552||pinSize.height!==420)throw Error("alt resize")
 }
 if(box.width===560 && box.height===300 && box.left===24 && box.top===74 &&
 initialRadius==='28px' && getComputedStyle(document.querySelector('.ys-mat')).filter!=='none' && document.querySelector('.ys-tack').getBoundingClientRect().bottom<=box.top && alpha(0,0)===0 && alpha(280,150)===255) document.title="passed"
})().catch(err=>document.title=String(err)),500)
`;
try {
  require("esbuild").buildSync({
    stdin: {
      contents: source + harness,
      loader: "tsx",
      resolveDir: path.resolve("src/windows/pin"),
    },
    bundle: true,
    jsx: "automatic",
    outfile: path.join(dir, "app.js"),
  });
  const css = fs
    .readFileSync("dist/pin.html", "utf8")
    .match(/[a-zA-Z0-9_-]+\.css/g)
    .map((f) => fs.readFileSync("dist/assets/" + f, "utf8"))
    .join("\n");
  fs.writeFileSync(
    path.join(dir, "pin.html"),
    "<meta charset=utf-8><title>pending</title><style>" +
      css +
      'body{background:#d9dadd;overflow:hidden}</style><div id="root"></div><script src="app.js"></script>',
  );
  const preview = process.argv.includes("--preview");
  const result = require("node:child_process").spawnSync(
    process.env.CHROME_PATH ||
      "C:/Program Files/Google/Chrome/Application/chrome.exe",
    [
      "--headless",
      "--disable-background-networking",
      "--no-first-run",
      "--user-data-dir=" + path.join(dir, "profile"),
      "--window-size=624,515",
      "--hide-scrollbars",
      "--virtual-time-budget=7500",
      preview
        ? "--screenshot=" + path.resolve("release/YeahShot-pin-preview.png")
        : "--dump-dom",
      require("node:url").pathToFileURL(path.join(dir, "pin.html")).href+(preview?"#preview":process.argv.includes("--light")?"#light":""),
    ],
    { encoding: "utf8", windowsHide: true, timeout: 20000 },
  );
  assert.equal(result.status, 0, result.stderr);
  if (!preview)
    assert.equal(result.stdout.match(/<title>(.*?)<\/title>/)[1], "passed");
  console.log("Pin preview OK");
} finally {
  fs.rmSync(dir, { recursive: true, force: true, maxRetries: 3 });
}
