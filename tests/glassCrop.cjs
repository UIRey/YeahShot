const fs=require("fs"),path=require("path"),assert=require("node:assert/strict");
const tmp=fs.mkdtempSync(path.join(require("os").tmpdir(),"ys-glass-"));
const probe=async()=>{
 const frames=[],sizes=[];
 const proto=WebGL2RenderingContext.prototype;
 const draw=proto.drawArrays,upload=proto.texImage2D;
 proto.texImage2D=function(...args){
   sizes.push(args[3]*args[4]*4);
   return upload.apply(this,args)
 };
 proto.drawArrays=function(...args){
   draw.apply(this,args);
   const w=this.drawingBufferWidth,h=this.drawingBufferHeight;
   const bytes=new Uint8Array(w*h*4);
   this.readPixels(0,0,w,h,this.RGBA,this.UNSIGNED_BYTE,bytes);
   if(this.getError()!==this.NO_ERROR)document.title="GL error";
   frames.push(bytes);
 };
 const root=createRoot(document.getElementById("root"));
 const data=new Uint8ClampedArray(3840*1080*4);
 for(let i=0;i<data.length;i+=4){data[i]=i/4%256;data[i+1]=i%232;data[i+2]=(i/15360|0)%256;data[i+3]=255}
 let max=0;
 for(const [x,y] of [[362.5,126],[0,0],[1256,488]]){
   const props={rect:{x,y,width:664,height:52},bgWidth:3840,bgHeight:1080,bgRgba:data,viewportWidth:1920,viewportHeight:540,tier:"L2"};
   root.render([false,true].map(cropTexture=>React.createElement(LiquidGlassSurface,{...props,key:String(cropTexture),cropTexture})));
   await new Promise(r=>setTimeout(r,160));
   if(frames.length!==2)throw Error("draw count "+frames.length);
   const [a,b]=frames.splice(0);
   if(!a.some(Boolean))throw Error("empty render");
   for(let i=0;i<a.length;i++)max=Math.max(max,Math.abs(a[i]-b[i]));
 }
 let pending=null;
 window.requestAnimationFrame=fn=>{pending=fn;return 1};
 window.cancelAnimationFrame=()=>{pending=null};
 const monitor=()=>{useAdaptiveGlassTier("L1",true,true);return null};
 root.render(React.createElement(monitor));
 await new Promise(r=>setTimeout(r,75));
 if(!pending)throw Error("monitor missing");
 const wake=pending;pending=null;wake(performance.now()+1700);
 if(pending)throw Error("idle frame loop");
 window.dispatchEvent(new PointerEvent("pointermove"));
 if(!pending)throw Error("monitor did not resume");
 root.unmount();
 if(pending)throw Error("monitor leaked");
 if(document.title!=="GL error")document.title=JSON.stringify({max,sizes,idle:true})
};
try{
 const code='import React from "react";import {createRoot} from "react-dom/client";import {useAdaptiveGlassTier} from "./src/lib/fpsMonitor";import {LiquidGlassSurface} from "./src/components/glass/LiquidGlassSurface";('+probe.toString()+')().catch(e=>document.title=e.message)';
 require("esbuild").buildSync({stdin:{contents:code,resolveDir:process.cwd(),loader:"tsx"},bundle:true,define:{"process.env.NODE_ENV":'"production"'},outfile:path.join(tmp,"test.js")});
 const html=path.join(tmp,"index.html");fs.writeFileSync(html,'<title>pending</title><div id="root"></div><script src="test.js"></script>');
 const r=require("child_process").spawnSync(process.env.CHROME_PATH||"C:/Program Files/Google/Chrome/Application/chrome.exe",["--headless","--disable-background-networking","--use-angle=swiftshader","--user-data-dir="+path.join(tmp,"profile"),"--virtual-time-budget=5000","--dump-dom",require("url").pathToFileURL(html).href],{windowsHide:true,encoding:"utf8",timeout:30000});
 assert.equal(r.status,0,r.stderr);
 const msg=r.stdout.match(/<title>(.*?)<\/title>/)[1];console.log(msg);
 const {max,sizes}=JSON.parse(msg);
 assert.ok(max<=1);assert.equal(sizes[0],3840*1080*4);assert.ok(sizes.slice(1).every(n=>n<950000))
}finally{fs.rmSync(tmp,{recursive:true,force:true,maxRetries:4})}
