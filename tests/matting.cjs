const fs=require("node:fs"),path=require("node:path"),assert=require("node:assert/strict")
const esbuild=require("esbuild")
const dir=fs.mkdtempSync(path.join(require("node:os").tmpdir(),"ys-matting-"))
try{
const {Pixels}=requireCompiled()
function requireCompiled(){
 const file=path.join(dir,"pixels.cjs")
 esbuild.buildSync({entryPoints:["src/windows/matting/pixels.ts"],outfile:file,format:"cjs"})
 return require(file)
}
const translucent=new Pixels(2,1,new Uint8ClampedArray([0,0,0,0,50,70,90,128]))
translucent.reset(new Uint8ClampedArray([70,70,70,255,50,70,90,128]))
assert.equal(translucent.output[3],0)
assert.equal(translucent.output[7],64)
translucent.dab(0,0,15,true);translucent.commit()
assert.equal(translucent.output[3],0)
assert.equal(translucent.output[7],128)
translucent.step(false);assert.equal(translucent.output[7],64)
const img=new Uint8ClampedArray(131*130*4).fill(255)
img[3]=0
const p=new Pixels(131,130,img)
const mask=img.slice()
mask.set([33,77,111,110],4)
p.reset(mask)
assert.deepEqual(p.output.slice(4,8),mask.slice(4,8))
const original=p.output.slice()
p.dab(63,65,77,false);p.commit()
const erased=p.output.slice()
assert.notDeepEqual(erased,original)
p.step(false);assert.deepEqual(p.output,original)
p.step(true);assert.deepEqual(p.output,erased)
p.dab(0,0,15,true);p.commit()
assert.equal(p.output[3],0)
assert.deepEqual(p.output.slice(4,8),img.slice(4,8))
p.step(false);assert.deepEqual(p.output.slice(4,8),erased.slice(4,8))
p.step(true)
for(let i=0;i<34;i++){p.dab(130,129,2,i%2===1);p.commit()}
assert.equal(p.undo.length,25)
p.step(false);p.dab(5,5,1,false);p.commit()
assert.equal(p.redo.length,0)
const fine = new Pixels(131,130,img)
fine.dab(0.5,0.5,0.1,false)
fine.commit()
assert.equal(fine.undo.length,0)
assert.equal(fine.takeDirty(),null)
fine.dab(130.95,129.9,1/16,false)
assert.deepEqual(fine.takeDirty(),[130,129,1,1])
assert.equal(fine.output.at(-1),0)
fine.commit()
fine.step(false)
assert.deepEqual(fine.takeDirty(),[128,128,3,2])
assert.deepEqual(fine.output,img)
fine.dab(63,63,5,false)
fine.cancel()
assert.deepEqual(fine.output,img)
assert.equal(fine.redo.length,1)
fine.step(true)
assert.equal(fine.output.at(-1),0)
// Reconstruct the displayed canvas using only the dirty rectangles, including
// cropped history tiles, off-canvas strokes and cancellation after a repaint.
const screen=img.slice()
const brush=new Pixels(131,130,img)
function repaint(){
  const d=brush.takeDirty()
  if(d){
    const [x,y,w,h]=d
    assert.ok(x>=0 && y>=0 && x+w<=131 && y+h<=130)
    for(let j=y;j<y+h;j++){
      const k=(j*131+x)*4
      screen.set(brush.output.subarray(k,k+w*4),k)
    }
  }
  assert.deepEqual(screen,brush.output)
}
for(let i=0;i<160;i++){
  for(let j=0;j<3;j++)brush.dab((i*17+j*3)%169-17.2,(i*23-j)%151-9.8,(i%31)+0.1,i%3===0)
  repaint()
  if(i%7===0)brush.cancel()
  else brush.commit()
  repaint()
  if(i%4===0){brush.step(false);repaint();brush.step(true);repaint()}
}
console.log("Mask history and dirty repaint OK")

const source=(fs.readFileSync("src/windows/matting/MattingEditor.tsx","utf8")+fs.readFileSync("src/windows/matting/main.tsx","utf8").replace(/^import .*MattingEditor.*$/m,"")).replace(/^import ["@].*$/gm,"").replace(/^import .*@tauri.*$/gm,"")
const harness=`
let captures=0
window.__TAURI_INTERNALS__={invoke:async(cmd,args)=>{
 if(cmd==="get_settings")return {hotkeys:{screenshotCapture:"Alt+F1"}}
 if(cmd==="capture_hotkey"&&args.mode==="screenshot")captures++
}}
const getCurrentWindow=()=>({})
const listen=async()=>()=>{}
let ranSmart=false, attempts=0, dragged=false, undone=false
const save=async()=>"C:/test.png"
const invoke=async(cmd,args,opts)=>{
 if(cmd==="matting_preview"&&args.smart&&attempts===2)throw "MODEL_INVALID"
 if(cmd==="matting_preview"&&args.retry)throw Error("retry unavailable")
 if(cmd==="matting_preview"&&!args.smart){
    if(args.points.length>=2) {dragged=true; await new Promise(resolve=>setTimeout(resolve,100))}
    if(dragged&&!args.points.length) undone=true
 }
 if(cmd==='install_matting' &&++attempts===1)throw Error('offline')
 if(cmd==="matting_preview"&&args.smart&&!args.illustration)ranSmart=true
 const bytes=new Uint8Array(320*180*4).fill(255)
 for(let i=0;i<320*180;i++){
    const x=i%320,y=Math.floor(i/320)
    if(Math.hypot(x-160,y-90)<63)bytes.set([252,112,46,255],i*4)
    else if(cmd==="matting_preview")bytes[i*4+3]=0
 }
 if(cmd==="matting_source"){
    const result=new Uint8Array(9+bytes.length)
    result.set([64,1,0,0,180,0,0,0,location.hash==="#dark"?2:0])
    result.set(bytes,9)
    return result.buffer
 }
 if(cmd==="matting_output"){
    if((location.hash==="#light"||undone)&&ranSmart&&opts.headers["x-action"]==="copy"&&args[3]===0&&args[(90*320+160)*4+3]===255)document.title="passed"
    return
 }
 return bytes.buffer
}
document.documentElement.dataset.theme=location.hash.slice(1)
setTimeout(()=>{
 const find=s=>Array.from(document.querySelectorAll("button")).find(b=>b.textContent===s)
 const stage=document.querySelector(".stage"),canvas=document.querySelector("canvas")
 const button=document.querySelector("header button")
 button.focus()
 for(const args of [{},{altKey:true},{altKey:true,repeat:true}])
    button.dispatchEvent(new KeyboardEvent("keydown",{key:"F1",bubbles:true,cancelable:true,...args}))
 if(captures!==1)throw Error("focused cutout shortcut "+captures)
 if(Math.abs(canvas.offsetWidth-Math.min(stage.clientWidth-36,(stage.clientHeight-44-document.querySelector(".cutDock").offsetHeight)*320/180,960))>2)throw Error("fit")
 if(document.querySelector("footer").scrollWidth>document.querySelector("footer").clientWidth||document.querySelector(".cutSub").scrollWidth>document.querySelector(".cutSub").clientWidth)throw Error("clipped")
 if(find("插画")||find("智能"))throw Error("unexpected category")
 if(location.hash==="#light"){
   setTimeout(()=>document.querySelector(".cutSub .primary").click(),120)
   setTimeout(()=>{if(!document.querySelector("output")?.textContent.includes("offline"))throw Error("missing retry");document.querySelector(".cutSub .primary").click()},245)
   setTimeout(()=>{
     if(!document.querySelector("output")?.textContent.includes("模型缺失或损坏")||!find("导入模型"))throw Error("missing model recovery")
     document.querySelector(".cutSub .primary").click()
   },425)
 }else {
   find("取色").click()
   setTimeout(()=>{
     stage.setPointerCapture=()=>{}
     const r=canvas.getBoundingClientRect()
     for(const [type,x] of [["pointerdown",10],["pointermove",50],["pointerup",80]])
       canvas.dispatchEvent(new PointerEvent(type,{clientX:r.left+x,clientY:r.top+10,bubbles:true}))
   },110)
   setTimeout(()=>document.querySelector('[title="撤回取色"]').click(),230)
   setTimeout(()=>find("自动抠图").click(),410)
 }
 setTimeout(()=>{
 find("修补").click()
 setTimeout(()=>{
    find("擦除").click()
    setTimeout(()=>{
      stage.setPointerCapture=()=>{}
      const r=canvas.getBoundingClientRect()
      const stroke=(type,x)=>canvas.dispatchEvent(new PointerEvent(type,{clientX:r.left+r.width*x/320,clientY:r.top+r.height/2,bubbles:true}))
      const key=(key,ctrlKey=true)=>window.dispatchEvent(new KeyboardEvent("keydown",{key,ctrlKey,bubbles:true}))
      const alpha=x=>canvas.getContext("2d").getImageData(x,90,1,1).data[3]
      stroke("pointerdown",160)
      if(alpha(160)!==0)throw Error("brush")
      key("Escape",false)
      if(alpha(160)!==255)throw Error("cancel brush")
      stroke("pointerdown",160)
      stroke("pointerup",195)
      if(alpha(195)!==0)throw Error("stroke endpoint")
      key("z")
      if(alpha(160)!==255||alpha(195)!==255)throw Error("brush undo")
      key("y")
      if(alpha(160)!==0)throw Error("brush redo")
      key("z")
      find("完成").click()
    setTimeout(()=>{
       document.querySelector('[title="深色"]').click()
       find("重新抠图").click()
       setTimeout(()=>{
         if(!document.querySelector("output")?.textContent.includes("retry unavailable"))throw Error("retry feedback")
         if(alpha(160)!==255||alpha(1)!==0)throw Error("lost previous result")
         find("复制").click()
       },130)
    },100)
    },60)
 },100)
},700)
},500)
`
esbuild.buildSync({stdin:{contents:harness+source,loader:"tsx",resolveDir:path.resolve("src/windows/matting")},bundle:true,jsx:"automatic",outfile:path.join(dir,"app.js")})
const css=fs.readFileSync("dist/matting.html","utf8").match(/[a-zA-Z0-9_-]+\.css/g).map(f=>fs.readFileSync("dist/assets/"+f,"utf8")).join("\n")
const html=path.join(dir,"test.html")
fs.writeFileSync(html,'<meta charset=utf-8><title>pending</title><style>'+css+'[data-theme=dark] .cut{width:460px;height:360px}[data-theme=light] .cut{width:640px;height:530px}'+'</style><div id="root"></div><script src="app.js"></script>')
for(const theme of ["dark","light"]){
 const shot=process.argv.includes("--preview")
 const r=require("node:child_process").spawnSync(process.env.CHROME_PATH||"C:/Program Files/Google/Chrome/Application/chrome.exe",["--headless","--disable-background-networking","--no-first-run","--user-data-dir="+path.join(dir,"profile-"+theme),"--window-size="+(theme==="light"?"640,530":"520,360"),"--virtual-time-budget=2500","--hide-scrollbars",shot?"--screenshot="+path.join(require("node:os").tmpdir(),"ys-mat-"+theme+".png"):"--dump-dom",require("node:url").pathToFileURL(html).href+"#"+theme],{encoding:"utf8",windowsHide:true,timeout:60000})
 assert.equal(r.status,0,r.stderr)
 if(!shot)assert.ok(r.stdout.includes("<title>passed</title>"),r.stdout.slice(-600))
 console.log(theme+" preview OK")
}
}finally{fs.rmSync(dir,{recursive:true,force:true,maxRetries:10})}
