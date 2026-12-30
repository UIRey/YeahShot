// Exercise the actual overlay with local IPC stubs. No user pixels or clipboard.
const fs = require("node:fs");
const path = require("node:path");
const assert = require("node:assert/strict");
const {spawnSync} = require("node:child_process");
const {pathToFileURL} = require("node:url");
const esbuild = require(require.resolve("esbuild",{paths:[process.cwd()]}));
const dir = path.resolve("src/windows/overlay");
const d = fs.mkdtempSync(path.join(require("node:os").tmpdir(),"PrismShot-lifecycle-"));
let src = fs.readFileSync(process.argv[2] || path.join(dir,"OverlayApp.tsx"),"utf8")
 .replace('import { fetchFrame } from "./fetchFrame";',`
   const fetchFrame=async(id,size)=>{
     if(id===18 || id===25) throw Error("synthetic frame unavailable");
     if(id===22) await new Promise(resolve=>deliverFrame=resolve);
     const data=new Uint8ClampedArray(size).fill(id);
     for(let i=3;i<size;i+=4)data[i]=255;
     return data.buffer;
   };`)
  .replace(/import\s*\{[^}]*\}\s*from\s*"@tauri-apps\/api\/core";/, `
    class Channel {}
    const requests=[];
    let canceled=0, completeSave, cancelId;
    const pops=[], paints=[], analyses=[];
    let deliverFrame,finishPop,saveId,attempts=0;
    async function invoke(cmd,args) {
      if(cmd==="inpaint_eraser_stroke"){
        const canvas=document.createElement("canvas")
        canvas.width=140;canvas.height=100
        const ctx=canvas.getContext("2d")
        const x=args.points[0][0]
        ctx.fillStyle=x<70?"#ff0000":"#00ff00"
        ctx.fillRect(x-5,45,10,10)
        return {x:0,y:0,width:140,height:100,pngDataUrl:canvas.toDataURL()}
      }
      if(cmd==="start_text_task"){
        analyses.push(args.sessionId);
        return new Promise((resolve,reject)=>requests.push({resolve,reject,args}));
      }
      if(cmd==="save_selection_image"){
        saveId=args.sessionId;
        if(saveId===26 && ++attempts===1)throw Error("synthetic write failure");
        if(saveId===26)return "saved";
        return new Promise(resolve=>completeSave=resolve);
      }
      if(cmd==="reveal_overlay") paints.push(args.sessionId);
      if(cmd==="pop_nested_capture"){
        pops.push(args?.sessionId);
        if(args?.sessionId===23)return new Promise(resolve=>finishPop=resolve);
        return args?.parentId===view.layerStackRef.current.at(-1)?.session.id;
      }
      if(cmd==="cancel_capture"){canceled++;cancelId=args?.sessionId;return true;}
      return null;
    }`)
 .replace('import { listen } from "@tauri-apps/api/event";','const callbacks={};const listen=async(name,fn)=>{callbacks[name]=fn;return ()=>{};};')
 .replace('  const isFramePainted =',`
    view={setInPlaceActive,setInPlaceBlocks,setInPlacePhase,annotationTool,annotationColor,watermarkOpen,watermarkConfig,sampling,selection,setSelection,setAnnotationTool,handleQuickSave,toast,session,shapes,redoStack,stagedClips,
      setStagedClips,setShapes,setRedoStack,showToast,handleCommitEraser,handleUndo,handleRedo,buildCompositePngIfNeeded,
      closeOverlay,runTranslation,runOcrOnly,rgbaRef,layerStackRef};
    const isFramePainted =`);
src+=`
import {createRoot} from "react-dom/client";
import {flushSync} from "react-dom";
let view;
const tick=(ms=25)=>new Promise(resolve=>setTimeout(resolve,ms));
const root=createRoot(document.querySelector('main'));
const results={};
const area={x:10,y:5,width:120,height:70};
const open=async(id,nestDepth=1,width=640,height=360)=>{
  callbacks[nestDepth===1?'capture-ready':'nested-capture-ready']({payload:{
    id,nestDepth,width,height,cursorX:20,cursorY:20,glassTier:'L1',adaptiveGlass:false,
    colorFormat:'HEX',mode:'screenshot',detectedWindows:[],monitors:[]}});
  await tick();
  if(view.session?.id!==id || view.rgbaRef.current?.[0]!==id) throw Error('capture failed '+id);
};
(async()=>{
  localStorage.setItem("tool.4","watermark");
  flushSync(()=>root.render(<OverlayApp/>));await tick();
  await open(1);
  view.showToast({text:'old',hex:'#000000',textColor:'#fff'},120);
  await open(2);await tick(150);
  results.staleClose=canceled;
  await open(3);
  const old=view.runOcrOnly(area);
  await open(4);
  requests[0].resolve();await old;await tick();
  results.staleHandoff=view.session?.id;
  const first=view.runOcrOnly(area);
  await view.runOcrOnly(area);
  requests[1].reject(new Error("synthetic creation failure"));await first;await tick();
  results.retryable=view.session?.id===4&&!!view.toast;
  const retry=view.runOcrOnly(area);requests[2].resolve();await retry;await tick();
  results.released=view.session===null&&view.rgbaRef.current===null;
  await open(5);flushSync(()=>view.setSelection(area));
  await open(6,2);
  const child=view.runTranslation(area);
  results.child=[requests[3].args.parent,requests[3].args.translate];
  requests[3].resolve();await child;await tick();
  results.parent=view.session?.id===5&&view.rgbaRef.current?.[0]===5&&view.selection?.width===120;
  await open(7);
  callbacks['overlay-hidden']({payload:6});await tick();
  results.staleHide=view.session?.id===7;
  const late=view.runOcrOnly(area);
  await view.runTranslation(area);
  await tick();
  flushSync(()=>{
    view.setShapes([{id:1,tool:'rect',...area}]);view.setRedoStack([{id:2}]);
    view.setStagedClips([{id:'sample',depth:2,dataUrl:'data:image/png;base64,'+'A'.repeat(1048576)}]);
  });
  callbacks['overlay-hidden']({payload:7});await tick();
  requests[4].resolve();await late;await tick();
  results.hidden=[view.shapes.length,view.redoStack.length,view.stagedClips.length,view.layerStackRef.current.length,view.rgbaRef.current?.length||0];
  await open(8);
  flushSync(()=>view.setSelection(area));
  const saving=view.handleQuickSave();
  await open(9);
  flushSync(()=>view.setSelection(area));
  completeSave(null);await saving;await tick();
  results.staleSave=view.session?.id===9 && !!view.selection && view.rgbaRef.current?.[0]===9;
  const bg=document.querySelector('canvas[data-frame-id]');
  let resets=0;
  for(const key of ['width','height']){
    const desc=Object.getOwnPropertyDescriptor(HTMLCanvasElement.prototype,key);
    Object.defineProperty(bg,key,{get:desc.get,set(value){resets++;desc.set.call(this,value);}});
  }
  function checkFrame(id,w,h){
    if(bg.width!==w || bg.height!==h || view.session?.id!==id)throw Error('size/session '+id);
    const pixels=bg.getContext('2d').getImageData(0,0,w,h).data;
    if(!pixels.every((v,i)=>v===(i%4===3?255:id)))throw Error('bad pixels '+id);
  }
  await open(10,2);checkFrame(10,640,360);
  await view.closeOverlay();await tick();checkFrame(9,640,360);
  results.sameSizeResets=resets;
  await open(11,2,360,640);checkFrame(11,360,640);
  await open(12,3,361,640);checkFrame(12,361,640);
  await view.closeOverlay();await tick();checkFrame(11,360,640);
  await view.closeOverlay();await tick();checkFrame(9,640,360);
  results.totalResets=resets;
  callbacks['overlay-hidden']({payload:9});await tick();
  results.cleared=bg.width===1 && bg.height===1 && bg.getContext('2d').getImageData(0,0,1,1).data.every(v=>v===0);
  async function rightClick(target){
    for(const type of ['mousedown','mouseup','contextmenu']){
      target.dispatchEvent(new MouseEvent(type,{bubbles:true,cancelable:true,button:2,clientX:40,clientY:30}));
      await tick(8);
    }
  }
  await open(13);await open(14,2);await open(15,3);
  pops.length=0;
  await rightClick(bg);
  results.rightClick=[view.session?.id,pops.slice(),canceled];
  await open(16);
  flushSync(()=>{
    view.setSelection(area);view.setAnnotationTool('select');
    view.setShapes([{id:1,tool:'rect',strokeWidth:2,color:'#000000',x1:40,y1:30,x2:80,y2:55}]);
  });
  await rightClick(document.querySelector('canvas.h-full.w-full'));
  results.deleteOnly=[view.session?.id,view.shapes.length,view.redoStack.length];
  await open(17);
  flushSync(()=>view.setSelection(area));
  callbacks['nested-capture-ready']({payload:{...view.session,id:18,nestDepth:2}});
  await tick();
  results.failedFrame=[view.session?.id,view.rgbaRef.current?.[0],view.selection?.width,view.layerStackRef.current.length];
  await open(19);await open(20,2);
  pops.length=0;
  await Promise.all([view.closeOverlay(),view.closeOverlay()]);await tick();
  results.doubleClose=[view.session?.id,pops.slice()];
  await view.closeOverlay();await tick();
  results.cancelId=cancelId??null;
  results.saveId=saveId;
  await open(21);paints.length=0;
  callbacks['nested-capture-ready']({payload:{...view.session,id:22,nestDepth:2}});
  await tick();
  results.loading=[view.rgbaRef.current===null,paints.length];
  deliverFrame();await tick(60);
  results.ack=paints.slice();
  await open(23,3);
  const pop=view.closeOverlay();
  await open(24);
  finishPop?.(true);await pop;await tick();
  results.latePop=[view.session?.id,view.rgbaRef.current?.[0],view.layerStackRef.current.length];
  callbacks['capture-ready']({payload:{...view.session,id:25,nestDepth:1}});
  await tick();
  results.failedRoot=[cancelId,view.session===null,view.rgbaRef.current===null];
  await open(26);
  flushSync(()=>view.setSelection(area));
  await Promise.allSettled([view.handleQuickSave(),view.handleQuickSave()]);await tick();
  results.writeFailure=[attempts,view.selection?.width,view.rgbaRef.current?.[0],!!view.toast?.text.includes("保存失败")];
  await view.handleQuickSave();await tick();
  results.retry=[attempts,view.selection===null];
  results.sessions=analyses;
  await open(27);
  callbacks["early-selection"]({payload:[26,20,20,200,150]});await tick();
  if(view.selection)throw Error("stale native selection");
  callbacks["early-selection"]({payload:[27,64,36,320,180]});await tick();
  if(view.selection?.width!==innerWidth/2||view.selection?.height!==innerHeight/2)throw Error("early selection scale");
  flushSync(()=>view.setSelection(area));await tick()
  const tools=()=>document.querySelector('[data-ys-tools]')
  flushSync(()=>{
    view.setInPlaceActive(true);view.setInPlacePhase("done")
    view.setInPlaceBlocks([{id:1,x:0,y:0,width:80,height:20,bgColor:"#151515",fontSizePx:14,rawText:"Example"}])
  })
  for(const theme of ["light","dark"]){
    document.documentElement.dataset.theme=theme
    const copy=tools().querySelector('.ys-inplace-tools [data-ys-actions] button[title="复制译图"]')
    if(!copy || copy.disabled || getComputedStyle(copy).color!==(theme==="light"?"rgb(16, 27, 41)":"rgb(248, 250, 252)"))
      throw Error("translation toolbar contrast "+theme+" "+(copy&&getComputedStyle(copy).color))
  }
  delete document.documentElement.dataset.theme
  flushSync(()=>{view.setInPlaceActive(false);view.setInPlaceBlocks([]);view.setInPlacePhase("idle")})
  const labelled=label=>tools().querySelector('[aria-label="'+label+'"]')
  const press=async label=>{const el=labelled(label);if(!el)throw Error('missing '+label);el.click();await tick()}
  const counts=()=>['标注颜色','线宽','框外蒙版浓度','撤销标注'].map(k=>tools().querySelectorAll('[aria-label^="'+k+'"]').length)
  const noExtraDividers=()=>{
    for(const node of tools().querySelectorAll(".w-px")){
      const prev=node.previousElementSibling;
      if(!prev||!node.nextElementSibling||prev.classList.contains("w-px"))throw Error("orphan divider");
    }
  };
  const slots=tools().querySelectorAll('button').length
  const hover=async el=>{el.dispatchEvent(new MouseEvent('mouseover',{bubbles:true}));await tick(225)}
  const escapeMenu=async()=>{window.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape"}));await tick()}
  const mosaicButton=labelled('马赛克')
  if(labelled("嵌套截图"))throw Error("nested action visible")
  const anchor=mosaicButton.getBoundingClientRect().top
  await hover(mosaicButton)
  if(!labelled("消除笔")||mosaicButton.getAttribute("aria-pressed")!=="false"||anchor!==mosaicButton.getBoundingClientRect().top) throw Error("hover: "+[!!labelled("消除笔"),mosaicButton.getAttribute("aria-pressed"),anchor,mosaicButton.getBoundingClientRect().top,tools().innerText])
  if(labelled("消除笔").textContent.trim()!=="消除笔")throw Error("missing tool title")
  mosaicButton.querySelector("[data-dropdown]").click();await tick()
  await escapeMenu()
  if(labelled("消除笔"))throw Error("preview did not close")
  await hover(labelled("长图"))
  if(!tools().textContent.includes("全景截图"))throw Error("missing panorama preview")
  await escapeMenu()
  await press('马赛克')
  noExtraDividers();const mosaic=counts()
  await press('消除笔')
  const mark=labelled("水印")
  mark.setAttribute("data-test-hover","")
  mark.style.transition="none"
  for(const theme of ["light","dark"]){
    document.documentElement.dataset.theme=theme
    const s=getComputedStyle(mark)
    if(s.color!==(theme==="light"?"rgb(9, 28, 48)":"rgb(255, 255, 255)") ||
       s.backgroundColor!==(theme==="light"?"rgb(226, 243, 255)":"rgb(36, 73, 97)"))
      throw Error("watermark hover "+theme+" "+s.color+" "+s.backgroundColor)
  }
  mark.removeAttribute("data-test-hover")
  delete document.documentElement.dataset.theme
  noExtraDividers();const eraser=counts()
  await press('文字')
  const background=labelled('文字背景')
  if (!background?.querySelector("svg") || !background.className.includes("hover:bg-")) throw Error("missing background feedback")
  await press('文字背景')
  if (!labelled("圆角比例")) throw Error("missing radius")
  await press('文字背景');await press('贴纸')
  const emoji=counts()
  await press('矩形')
  const positions=()=>[...tools().querySelectorAll("button[title]")].filter(b=>['矩形','椭圆','放大镜','聚光灯'].includes(b.title)).map(b=>b.getBoundingClientRect().left).join(',')
  const fixed=positions()
  for(const k of ['椭圆','放大镜','椭圆']){
    await press(k)
    if(!fixed||positions()!==fixed)throw Error('toolbar moved '+k)
  }
  if(labelled('聚光灯')||!labelled("聚光"))throw Error('spotlight palette');
  if(!labelled("聚光").classList.contains("h-4") || !labelled("聚光").classList.contains("w-4"))throw Error("spotlight size")
  await press("聚光")
  if(!tools().querySelector('[title="聚光"][aria-pressed=true]')||counts()[1])throw Error('unexpected border')
  tools().querySelector('[aria-label^="标注颜色"]').click();await tick()
  if(counts()[1]!==3)throw Error('missing width')
  await press('矩形')
  const box={id:3,tool:'rect',strokeWidth:2,color:'#000000',x1:40,y1:30,x2:80,y2:55}
  flushSync(()=>view.setShapes([box]));await tick()
  const inside=counts()
  flushSync(()=>view.setShapes([{...box,x2:180}]));await tick()
  const outside=counts()
  await press('白边');await press('撤销标注')
  const undone=counts()
  await press('长图')
  const long=tools().textContent.includes('全景截图')&&tools().textContent.includes('滚动截图')
  const popup=tools().querySelector('.ys-sub-popup')
  for(const theme of ['dark','light']) {
    document.documentElement.dataset.theme=theme
    const body=popup.querySelector('.ys-sub-glass')
    if (!getComputedStyle(body).clipPath.startsWith('path(')||popup.querySelector('.rotate-45')) throw Error('disconnected tip '+theme)
    if (getComputedStyle(body).borderTopWidth!=='0px') throw Error('bubble seam')
  }
  delete document.documentElement.dataset.theme
  const leave=(from,to)=>from.dispatchEvent(new MouseEvent("mouseout",{bubbles:true,relatedTarget:to}))
  leave(labelled('长图'),popup);await tick(360)
  if(!tools().textContent.includes('全景截图'))throw Error('closed crossing gap')
  leave(popup,labelled('识别文字'));await tick(125)
  if(!tools().textContent.includes('全景截图'))throw Error('closed too early')
  await tick(250)
  if(tools().textContent.includes('全景截图'))throw Error('click menu stuck')
  await hover(labelled('长图'))
  leave(labelled('长图'),document.body);await tick(360)
  if(tools().textContent.includes('全景截图'))throw Error('hover menu stuck')
  await press('长图')
  window.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape'}));await tick()
  results.toolbar={slots,mosaic,eraser,emoji,inside:inside.slice(2),outside:outside.slice(2),undone:undone.slice(2),long,closed:!tools().textContent.includes('全景截图')}


  flushSync(()=>{view.setShapes([]);view.setRedoStack([]);view.setAnnotationTool('text')});await tick();
  const draw=(event,x,y,shiftKey=false)=>document.querySelector('canvas.h-full.w-full').dispatchEvent(new MouseEvent(event,{bubbles:true,cancelable:true,clientX:x,clientY:y,shiftKey}));
  if(draw("mousedown",30,30))throw Error("default focus not prevented");
  await tick(200);
  const field=document.querySelector('[data-annotation-input]');
  if(!field||field!==document.activeElement)throw Error("focus lost");
  Object.getOwnPropertyDescriptor(field.tagName==="TEXTAREA"?HTMLTextAreaElement.prototype:HTMLInputElement.prototype,"value").set.call(field,"示例");
  field.dispatchEvent(new Event("input",{bubbles:true}));await tick();
  field.dispatchEvent(new KeyboardEvent("keydown",{key:"Enter",bubbles:true,isComposing:true}));await tick();
  if(view.shapes.length)throw Error("IME submitted");

  Array.from(tools().querySelectorAll("button")).find(b=>b.textContent==="背景").click();await tick();
  noExtraDividers();
  if(labelled("字号2").parentElement.querySelectorAll(".w-px").length!==2)throw Error("text groups");
  const radius=labelled("圆角比例");
  if(!radius.dispatchEvent(new MouseEvent('mousedown',{bubbles:true,cancelable:true})))throw Error('slider blocked');
  radius.focus();await tick();
  if(!field.isConnected||field.value!=="示例")throw Error('slider discarded text');
  radius.dispatchEvent(new PointerEvent("pointerup",{bubbles:true}));await tick();
  if(field!==document.activeElement)throw Error('focus not restored');
  for(const ratio of [0,1]){
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(radius,String(ratio));
    radius.dispatchEvent(new Event("input",{bubbles:true}));await tick();
    if(Boolean(parseFloat(field.style.borderRadius))!==Boolean(ratio))throw Error("radius");
  }
  field.dispatchEvent(new KeyboardEvent("keydown",{key:"Enter",bubbles:true}));await tick();
  if(!view.shapes[0]?.textBgEnabled||view.shapes[0].text!=="示例")throw Error("text save");
  await press("拖移标注");
  draw("mousedown",35,35);draw("mouseup",35,35);await tick();
  const corners=document.querySelectorAll("i.pointer-events-auto.border-sky-500");
  if(corners.length!==4)throw Error("no corners");
  // A synthetic PointerEvent cannot activate the browser's native pointer capture.
  corners[3].hasPointerCapture=()=>true;
  corners[3].dispatchEvent(new PointerEvent("pointermove",{bubbles:true,clientX:160,clientY:90,pointerId:1}));await tick();
  if(!(view.shapes[0].fontSize>23&&view.shapes[0].fontSize<=120))throw Error("resize");
  await press('画笔');draw('mousedown',20,30,true);draw('mousemove',90,33,true);draw('mouseup',90,33,true);await tick();
  noExtraDividers();const pts=view.shapes.at(-1).points;
  if(pts.length!==2||pts[1].y!==30)throw Error('shift pen');
  tools().querySelector('[title="自定义颜色"]').click();await tick();
  const hex=labelled('HEX');
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(hex,"#abc");
  hex.dispatchEvent(new Event("input",{bubbles:true}));await tick();
  if(view.annotationColor!=="#aabbcc")throw Error('hex');
  tools().querySelector('[title="屏幕吸色"]').click();await tick();
  if(!view.sampling)throw Error("pipette mode");
  draw('mousedown',60,60);await tick();
  if(view.sampling||view.annotationColor!=="#1b1b1b")throw Error("sampling "+view.annotationColor);
  flushSync(()=>view.setSelection({...area,y:innerHeight-90}));await tick()
  await press('消除笔');await press('水印');
  const panel=tools().querySelector('[data-watermark-strip]').getBoundingClientRect()
  if(panel.height!==44||localStorage.getItem("tool.4")!=="eraser"||view.annotationTool!=="eraser")throw Error('watermark memory '+panel.height);
  if(tools().querySelectorAll('[aria-label="水印"]').length!==1)throw Error('duplicate watermark');
  const bars=[...tools().querySelectorAll('.glass-surface')].map(el=>el.getBoundingClientRect())
  if(bars.length!==3||bars.some(bar=>bar.bottom>innerHeight-90)||bars.some((bar,i)=>bars.slice(i+1).some(b=>b.top<bar.bottom&&b.bottom>bar.top)))throw Error('watermark overlaps toolbar')

  if(!view.watermarkOpen||!view.watermarkConfig.enabled)throw Error('watermark on');
  flushSync(()=>{view.setShapes([]);view.setSelection({x:12,y:20,width:130,height:innerHeight-40})});await tick()
  if([...tools().querySelectorAll('.glass-surface')].some(el=>el.getBoundingClientRect().left<142))throw Error("side docking");
  await press('消除笔');
  if(view.watermarkOpen||!view.watermarkConfig.enabled||view.annotationTool!=="eraser")throw Error("primary slot toggled watermark");
  labelled('水印').dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true}));await tick();
  window.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape'}));await tick();
  if(view.watermarkOpen||!view.watermarkConfig.enabled)throw Error('watermark esc');
  labelled('水印').dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true}));await tick();
  if(!view.watermarkOpen||view.annotationTool!=="eraser")throw Error("reopen");
  await press('水印');
  if(view.watermarkOpen||view.watermarkConfig.enabled)throw Error('watermark off');
  flushSync(()=>view.setSelection({x:10,y:10,width:350,height:250}));await tick();
  await press("矩形");await press("椭圆");await press("聚光");
  draw("mousedown",50,50,true);draw("mousemove",100,90,true);draw("mouseup",100,90,true);await tick();
  const circle=view.shapes.at(-1);
  if(!circle?.spotlight||circle.tool!=="ellipse"||Math.abs(circle.x2-circle.x1)!==Math.abs(circle.y2-circle.y1))throw Error("circle spotlight");
  await open(30,1,innerWidth,innerHeight)
  // Exercise the synchronous PNG fallback in Chrome virtual time.
  HTMLCanvasElement.prototype.toBlob=undefined
  HTMLImageElement.prototype.decode=function(){return this.complete?Promise.resolve():new Promise((ok,fail)=>{this.onload=ok;this.onerror=fail})}
  const strokes=[50,90].map(x=>({tool:"eraser",color:"#000000",strokeWidth:2,size:5,id:x,x1:x,x2:x,y1:50,y2:50,points:[{x,y:50}]}))
  flushSync(()=>{view.setSelection({x:0,y:0,width:150,height:120});view.setShapes(strokes);view.setRedoStack([])})
  if(await view.buildCompositePngIfNeeded()) throw Error("unfinished eraser exported")
  await tick(100)
  const pending=strokes.map(view.handleCommitEraser)
  flushSync(()=>view.handleUndo())
  await Promise.all(pending);await tick(200)
  const checkPatch=async both=>{
    const output=await view.buildCompositePngIfNeeded()
    if(!output?.pngBase64)throw Error("missing patch "+JSON.stringify([both,view.selection,view.shapes.map(s=>[s.id,!!s.inpaintPatch]),view.redoStack.length,view.toast,!!output]))
    const img=new Image()
    img.src=output.pngBase64
    await img.decode()
    const c=document.createElement('canvas'),ctx=c.getContext('2d')
    ctx.drawImage(img,0,0)
    if(ctx.getImageData(50,50,1,1).data[0]!==255||
       (ctx.getImageData(90,50,1,1).data[1]===255)!==both)throw Error("eraser output "+both)
  }
  if(document.title.startsWith("Uncaught"))throw Error(document.title)
  await checkPatch(false)
  flushSync(()=>view.handleRedo());await tick()
  await checkPatch(true)
  root.unmount();document.title=JSON.stringify(results);
})().catch(err=>document.title='error '+err.message);
`;
esbuild.buildSync({stdin:{contents:src,loader:'tsx',resolveDir:dir},bundle:true,define:{'process.env.NODE_ENV':'"production"'},outfile:path.join(d,'probe.js')});
const style=fs.readFileSync("dist/overlay.html","utf8").match(/href="(\/assets\/index-[^"]+\.css)"/)[1];
// Synthetic mouse events don't set CSS :hover in headless Chrome.
const css=fs.readFileSync('dist'+style,'utf8').replace(/(?<!\\):hover\b/g,":is(:hover,[data-test-hover])");
fs.writeFileSync(path.join(d,'probe.html'),'<html><head><style>'+css+'</style><title>pending</title></head><body><main></main><script>window.onerror=m=>document.title=m</script><script>'+fs.readFileSync(path.join(d,'probe.js'),'utf8')+'</script></body></html>');


const chrome = process.env.CHROME_PATH || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const run = spawnSync(chrome, [
  '--headless', '--disable-background-networking', '--no-first-run', '--disable-extensions',
  '--user-data-dir='+path.join(d,'chrome'), '--window-size=1000,700',
  '--virtual-time-budget=16000', '--dump-dom', pathToFileURL(path.join(d,'probe.html')).href
], {windowsHide:true, encoding:'utf8', maxBuffer:16*1024*1024, timeout:30000});
try {
  if(run.error) throw run.error;
  assert.equal(run.status,0,run.stderr);
  const report = JSON.parse(run.stdout.match(/<title>([^<]+)<\/title>/)[1]);
  console.log(JSON.stringify(report));
  assert.deepEqual(report, {
    sameSizeResets:0,totalResets:6,cleared:true,
    rightClick:[14,[15],0],deleteOnly:[16,0,1],failedFrame:[17,17,120,0],doubleClose:[19,[20]],cancelId:19,
    saveId:8,loading:[true,0],ack:[22],latePop:[24,24,0],failedRoot:[25,true,true],
    writeFailure:[1,120,26,true],retry:[2,true],
    sessions:[3,4,4,6,7],
    toolbar:{slots:15,mosaic:[0,3,0,0],eraser:[0,0,0,0],emoji:[0,0,0,0],inside:[0,1],outside:[1,1],undone:[0,1],long:true,closed:true},
    staleClose:0,staleHandoff:4,retryable:true,released:true,child:[5,true],parent:true,
    staleSave:true,staleHide:true,hidden:[0,0,0,0,0]
  });
} finally {
  fs.rmSync(d,{recursive:true,force:true,maxRetries:4,retryDelay:200});
}


