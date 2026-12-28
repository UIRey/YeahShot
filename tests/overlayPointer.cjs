// Run from the repository root with node tests/overlayPointer.cjs. Set CHROME_PATH if needed.
// Instrument only this test bundle. Tauri calls stay local and no clipboard is touched.
const fs=require('fs'),path=require('path'),esbuild=require(require.resolve('esbuild',{paths:[process.cwd()]}));
const assert = require('node:assert/strict');
const {spawnSync} = require('node:child_process');
const {pathToFileURL} = require('node:url');
const dir = path.resolve('src/windows/overlay');
const d = fs.mkdtempSync(path.join(require('node:os').tmpdir(),'PrismShot-pointer-'));

let src=fs.readFileSync(process.argv[2] || path.join(dir,'OverlayApp.tsx'),'utf8')
.replace('import { fetchFrame } from "./fetchFrame";',`const fetchFrame=async()=>{const data=new Uint8ClampedArray(1000*600*4);for(let j=0;j<data.length;j+=4){data[j]=j/4%1000>=500?255:0;data[j+3]=255;}for(let y=400;y<460;y++)for(let x=300;x<360;x++)data[4*(1000*y+x)+1]=195;return data.buffer;};`)
.replace('import { Channel, invoke } from "@tauri-apps/api/core";',`class Channel{};let copied='';const scanStates=[];const invoke=async(cmd,arg)=>{if(cmd==='set_region_scan_paused')scanStates.push(arg.paused);if(cmd==='copy_text')copied=arg.text;return null;};`)
.replace('import { listen } from "@tauri-apps/api/event";',`const callbacks={};const listen=async (name,fn)=>{callbacks[name]=fn;return ()=>{};};`)
.replace('export const OverlayApp: React.FC = () => {','export const OverlayApp: React.FC = () => { renders++;')
.replace('  const isFramePainted =','  view={hoveredWindow,cycleSnap,radiusPx,regionsAt,selection,mode,isDragging,cursorCss,cursorMonitorRect,showMagnifier,toast,session,setSelection,setMode,setNestDepth,setStagedClips,setToast}; const isFramePainted =');
src+=`
import {createRoot} from 'react-dom/client';
import {drawWatermarkOnCanvas} from '@/lib/watermark';
import {flushSync} from 'react-dom';
let renders=0, view;
const result={};
const tick=()=>new Promise(r=>setTimeout(r,30));
const move=(x,y,buttons=0)=>window.dispatchEvent(new MouseEvent('mousemove',{clientX:x,clientY:y,buttons}));
const frames=new window.Map();let seq=0;
window.requestAnimationFrame=fn=>{frames.set(++seq,fn);return seq};
window.cancelAnimationFrame=id=>frames.delete(id);
function flush(){const active=[...frames.values()];frames.clear();flushSync(()=>active.forEach(fn=>fn(performance.now())))}
const root=createRoot(document.querySelector('main'));
flushSync(()=>root.render(<OverlayApp/>));
(async()=>{
await tick();
const payload={id:1,width:1000,height:600,cursorX:20,cursorY:20,nestDepth:1,glassTier:'L1',adaptiveGlass:false,colorFormat:'HEX',mode:'screenshot',detectedWindows:[{x:300,y:400,width:60,height:82,source:'uia',kind:'card'},{x:40,y:40,width:120,height:110,source:'visual',kind:'card'},{x:180,y:40,width:120,height:110,source:'visual',kind:'card'},{x:60,y:50,width:90,height:60,source:'uia',kind:'card'}],monitors:[{x:0,y:0,width:500,height:600,isPrimary:true},{x:500,y:0,width:500,height:600}]};
callbacks['capture-ready']({payload});await tick();flush();await tick();
if(!view.session)throw Error('missing frame '+Object.keys(callbacks));
result.icon=view.regionsAt(330,456).map(c=>c.height);result.card=view.regionsAt(70,60).map(c=>c.width);const W=innerWidth,H=innerHeight;
// The same 60px icon inside an image tile must remain reachable after the tile.
const grid={x:226,y:315,width:244,height:266,kind:'card',source:'grid',zOrder:0};
const updateRegions=regions=>flushSync(()=>callbacks['capture-regions-updated']({payload:{sessionId:1,regions}}));
updateRegions([...payload.detectedWindows,grid]);
result.grid=view.regionsAt(330,456).map(c=>c.height);
move(330*W/1000,440*H/600);flush();await tick();
if(view.hoveredWindow?.height!==266)throw Error('grid not preferred');
flushSync(()=>view.cycleSnap(1,true));
if(view.hoveredWindow?.height!==60)throw Error('inner icon not reachable');
updateRegions([...payload.detectedWindows,grid,{x:320,y:430,width:20,height:25,source:'uia',kind:'panel'}]);
await tick();
if(view.hoveredWindow?.height!==60)throw Error('late UIA changed manual choice');
updateRegions([...payload.detectedWindows,{...grid,zOrder:3}]);
result.covered=view.regionsAt(330,456).map(c=>c.height);
updateRegions(payload.detectedWindows);
const box={x:60,y:50,width:230,height:130};
flushSync(()=>view.setSelection(box));flush();await tick();
const base=renders, start=seq;
for(let i=0;i<120;i++){for(let k=0;k<8;k++)move(i%2?W*.25:W*.75,120+k);flush();}
result.renders=renders-base;result.raf=seq-start;
move(W*.75,130);
window.dispatchEvent(new KeyboardEvent('keydown',{key:'c',code:'KeyC',bubbles:true}));
await tick();flush();await tick();result.color=copied;result.toastRight=!!view.toast&&view.cursorMonitorRect.x===W/2;
flushSync(()=>{view.setToast(null);view.setNestDepth(2)});
move(W*.25,100);flush();result.nestedLeft=view.cursorMonitorRect.x===0;
move(W*.75,100);flush();result.nestedRight=view.cursorMonitorRect.x===W/2;
flushSync(()=>{view.setNestDepth(1);view.setSelection(null);view.setMode('color_picker')});
move(W*.25,77);flush();result.picker=view.showMagnifier&&view.cursorCss.y===77;
// Stage 4: 60 high-frequency mousemoves in color_picker mode must cause 0 root React renders while updating live cursor!
const pickerRendersBefore=renders;
for(let y=78;y<138;y++){move(W*.25+(y%12),y);flush();}
if(renders-pickerRendersBefore!==0||view.cursorCss.y!==137)throw Error('magnifier caused root renders '+(renders-pickerRendersBefore));
flushSync(()=>view.setMode('screenshot'));
// Stage 4 & 5: Hover inside 120x110 visual card (40..160, 40..150): 30 moves inside card -> 0 root renders; 4px outside edge -> 6px hysteresis keeps card!
move(80*W/1000,80*H/600);flush();
if(view.hoveredWindow?.width!==120)throw Error('expected 120 card');
const aimRendersBefore=renders;
for(let k=0;k<30;k++){move((82+k)*W/1000,(80+(k%10))*H/600);flush();}
if(renders-aimRendersBefore!==0)throw Error('aiming inside same card caused root renders '+(renders-aimRendersBefore));
move(163*W/1000,90*H/600);flush();
if(view.hoveredWindow?.width!==120)throw Error('6px border hysteresis lost card');
// Stage 5 Selection Lock: mousedown locks snap target even if background capture-regions-updated arrives mid-click!
document.querySelector('main>div').dispatchEvent(new MouseEvent('mousedown',{bubbles:true,clientX:100*W/1000,clientY:90*H/600,buttons:1}));
updateRegions([{x:70,y:70,width:50,height:40,source:'uia',kind:'panel'}]);
window.dispatchEvent(new MouseEvent('mouseup',{clientX:100*W/1000,clientY:90*H/600}));await tick();
if(Math.round(view.selection?.width*1000/W)!==120)throw Error('mousedown selection lock broken');
flushSync(()=>{view.setSelection(null);updateRegions(payload.detectedWindows);});
document.querySelector('main>div').dispatchEvent(new MouseEvent('mousedown',{bubbles:true,clientX:20,clientY:20,buttons:1}));
move(320,190,1);flush();window.dispatchEvent(new MouseEvent('mouseup',{clientX:320,clientY:190}));await tick();
if(scanStates.slice(-3).join()!=='true,false,true') throw Error('scan pause/resume: '+scanStates);
result.drag=view.selection?.width===300&&view.selection?.height===170;
const input=document.querySelector('[aria-label="截图圆角"]')
const grip=document.querySelector('[aria-label="拖动调整圆角"]')
if(!input||!grip)throw Error("radius controls")
const enterRadius=async n=>{
 Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(input,n)
 input.dispatchEvent(new Event("input",{bubbles:true}));await tick()
}
const grips=document.querySelectorAll('[data-corner]')
if(grips.length!==4)throw Error('expected four grips')
for(const btn of grips){
 const corner=btn.dataset.corner
 btn.setPointerCapture=()=>{};btn.hasPointerCapture=()=>true
 const moveGrip=(type,x,y)=>btn.dispatchEvent(new PointerEvent(type,{pointerId:3,clientX:x,clientY:y,bubbles:true}))
 moveGrip('pointerdown',100,100)
 moveGrip('pointermove',corner.endsWith('r')?90:110,corner.startsWith('b')?90:110)
 await tick()
 if(view.radiusPx<=0)throw Error('inward drag '+corner)
 moveGrip('pointermove',100,100)
 await tick()
 if(view.radiusPx!==0)throw Error('outward drag '+corner)
 moveGrip('lostpointercapture',100,100)
}
await enterRadius(28)
const handle=document.querySelector('[data-resize="ne"]')
if(!handle||parseFloat(handle.style.right)<=-5||handle.style.right!==handle.style.top)throw Error('handle off arc')
if(view.radiusPx!==28)throw Error("radius input "+view.radiusPx)
await enterRadius(9999)
if(view.radiusPx!==Number(input.max))throw Error("radius bound")
grip.dispatchEvent(new MouseEvent("dblclick",{bubbles:true}));await tick()
if(view.radiusPx!==0)throw Error("radius reset")
root.unmount();
const rgba=new Uint8ClampedArray(400*200*4).fill(255);
for(let y=0;y<200;y++)for(let x=160;x<400;x++)rgba.fill(0,(y*400+x)*4+1,(y*400+x)*4+3);
const selection={x:0,y:0,width:160,height:200};
const shape={id:1,tool:'loupe',x1:130,y1:60,x2:190,y2:120,loupeZoom:2,calloutX:300,calloutY:100,color:'#0088ff',strokeWidth:2};
const wm={enabled:true,mode:'tile',text:'仅用于业务办理 · 他用无效 · 2026-12-18',opacity:.5,density:5,fontSize:16,angle:-30,colorMode:'light'}
for(const angle of [-45,-30,0,27,45])for(const density of [1,3,5]){
 const ctx=document.createElement('canvas').getContext('2d'),marks=[]
 ctx.fillText=(label,x,y)=>{
   const t=ctx.getTransform().translate(x,y)
   const rad=angle*Math.PI/180,dx=t.e-600,dy=t.f-400
   const u=dx*Math.cos(rad)+dy*Math.sin(rad),v=-dx*Math.sin(rad)+dy*Math.cos(rad)
   const width=ctx.measureText(label).width
   if(marks.some(([a,b])=>Math.abs(a-u)<width+5&&Math.abs(b-v)<22))throw Error('watermark collision')
   marks.push([u,v])
 }
 drawWatermarkOnCanvas(ctx,0,0,1200,800,{...wm,angle,density})
 if(marks.length<2)throw Error("empty grid")
}
const rounded=new Image()
rounded.src=compositeExportWithBackdrop(rgba,400,200,400,200,selection,selection,false,false,.6,[],wm,48)
await rounded.decode()
const roundCtx=document.createElement('canvas').getContext('2d')
roundCtx.canvas.width=160;roundCtx.canvas.height=200;roundCtx.drawImage(rounded,0,0)
const alphaAt=(x,y)=>roundCtx.getImageData(x,y,1,1).data[3]
if(alphaAt(0,0)||alphaAt(159,199)||alphaAt(0,100)!==255||alphaAt(80,125)!==255)throw Error("alpha mask")
const sample=async shapes=>{
 const img=new Image(); img.src=compositeExportWithBackdrop(rgba,400,200,400,200,selection,{x:0,y:0,width:400,height:200},true,false,0.6,shapes);
 await img.decode();const c=document.createElement('canvas');c.width=400;c.height=200;
 const ctx=c.getContext('2d');ctx.drawImage(img,0,0);return (x,y)=>ctx.getImageData(x,y,1,1).data[0]
}
const [loupe,spot,mixed]=await Promise.all([
 sample([shape]),
 sample([{...shape,tool:'spotlight',x1:20,x2:100},{...shape,tool:'spotlight',x1:70,x2:140}]),
 sample([{...shape,tool:'ellipse',spotlight:true,x1:10,x2:100,y1:20,y2:110},{...shape,tool:'rect',spotlight:true,x1:70,x2:140}])
]);
result.masked=loupe(270,85)>240&&loupe(330,85)<60;
result.spotlight=spot(10,15)<150&&spot(45,90)>240&&spot(85,90)>240&&spot(120,90)>240;
if(mixed(12,22)>150||mixed(50,70)<240||mixed(80,70)<240||mixed(120,90)<240)throw Error('mixed spotlights');
document.title=JSON.stringify(result);
})().catch(e=>document.title='error '+e.message);
`;
esbuild.buildSync({stdin:{contents:src,loader:'tsx',resolveDir:dir},bundle:true,define:{'process.env.NODE_ENV':'"production"'},outfile:path.join(d,'probe.js')});
fs.writeFileSync(path.join(d,'probe.html'),'<html><head><title>pending</title></head><body><main></main><script>window.onerror=m=>document.title=m</script><script>'+fs.readFileSync(path.join(d,'probe.js'),'utf8')+'</script></body></html>');


const chrome = process.env.CHROME_PATH || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const run = spawnSync(chrome, [
  '--headless', '--disable-background-networking', '--no-first-run', '--disable-extensions',
  '--user-data-dir='+path.join(d,'chrome'), '--window-size=1000,700',
  '--virtual-time-budget=5000', '--dump-dom', pathToFileURL(path.join(d,'probe.html')).href
], {windowsHide:true, encoding:'utf8', maxBuffer:16*1024*1024, timeout:30000});
try {
  if(run.error) throw run.error;
  assert.equal(run.status,0,run.stderr);
  const report = JSON.parse(run.stdout.match(/<title>([^<]+)<\/title>/)[1]);
  console.log(JSON.stringify(report));
  assert.deepEqual(report, {
    renders:0, raf:0, color:'#FF0000', toastRight:true, nestedLeft:true,
    nestedRight:true, picker:true, drag:true,icon:[60,82],grid:[266,60,82],covered:[60,82],card:[120,90],masked:true,spotlight:true
  });
} finally {
  fs.rmSync(d,{recursive:true,force:true,maxRetries:4,retryDelay:200});
}

