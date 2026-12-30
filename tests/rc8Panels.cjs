// Chrome probes use fixture entries and in-memory IPC only.
const fs=require("node:fs"), path=require("node:path"), assert=require("node:assert/strict");
const {spawnSync}=require("node:child_process");
const {pathToFileURL}=require("node:url");
const dir=fs.mkdtempSync(path.join(require("node:os").tmpdir(),"ys-panels-"));
const strip=file=>fs.readFileSync(file,"utf8").replace(/^import .*from "@tauri-apps.*$/gm,"").replace(/^import .*FloatingGlass.*$/gm,"").replace(/^import "@\/styles.*$/gm,"");
const tray=strip("src/windows/tray/main.tsx").split('createRoot(document')[0].replace('import { useEffect, useState, useLayoutEffect, useRef } from "react";','import { useLayoutEffect } from "react";');
const panel=strip("src/components/clipboard/ClipboardPanel.tsx");
const probe=async()=>{
 const tick=()=>new Promise(r=>setTimeout(r,55));
 const root=createRoot(document.querySelector("#root"));
 const check=(ok,why)=>{if(!ok)throw Error(why)};
 const btn=text=>[...document.querySelectorAll("button")].find(b=>b.textContent===text);
 window.__TAURI_INTERNALS__={invoke:async(cmd,args)=>cmd==="get_settings"
   ? {hotkeys:{screenshotCapture:"F1"}} : invoke(cmd,args)};
 root.render(React.createElement(TrayMenuApp));
 await tick();await tick();
 const button=document.querySelector("main button");
 button.focus();
 button.dispatchEvent(new KeyboardEvent("keydown",{key:"F1",bubbles:true,cancelable:true}));
 check(calls.filter(c=>c.cmd==="capture_hotkey"&&c.mode==="screenshot").length===1,"tray capture");
 check(document.querySelectorAll("main .grid:first-of-type svg").length===6,"cards");
 for(const k of ["历史记录","工作台","剪贴板"])check(btn(k),k);
 const initial=document.querySelector("main").offsetHeight;check(!!document.querySelector("header img")&&initial<400,"compact");check(!btn("恢复交互"),"conditional");
 document.querySelector('[role=switch]').click();await tick();
 check(document.querySelector('[aria-checked=true]')&&btn("恢复交互")&&document.body.textContent.includes("停止 GIF"),"private");
 const main=document.querySelector("main");
 check(main.offsetHeight>=initial+70,"height "+initial+" "+main.offsetHeight);check(main.scrollHeight<=main.clientHeight&&main.scrollWidth<=main.clientWidth,"tray overflow");
 check(!calls.some(c=>c.action==="close"),"dismissed");
 check(btn("找回并暂停")&&btn("停止 GIF 录制"),"record actions");
 btn("找回并暂停").click();await tick();
 check(calls.some(c=>c.action==="gif-controls"),"restore recording");

 root.render(React.createElement(ClipboardPanel,{quick:true}));await tick();await tick();
 const input=document.querySelector("input");
 const key=async(key,shiftKey=false)=>{input.dispatchEvent(new KeyboardEvent("keydown",{key,shiftKey,bubbles:true}));await tick()};
 await key("ArrowDown");await key("Enter");
 check(calls.at(-1).id==="2"&&calls.at(-1).action==="paste","paste");
 await key("ArrowUp");await key("Enter",true);
 check(calls.at(-1).id==="1"&&calls.at(-1).action==="quickcopy","copy");
 await key("2");check(calls.at(-1).id==="2","number");
 btn("收藏").click();await tick();check(!document.body.textContent.includes("alpha")&&document.body.textContent.includes("beta"),"star");
 btn("全部").click();await tick();
 Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(input,"alpha");
 input.dispatchEvent(new Event("input",{bubbles:true}));await tick();
 check(!document.body.textContent.includes("beta")&&document.body.textContent.includes("alpha"),"search");
 const loads=()=>calls.filter(c=>c.cmd==="list_clipboard_entries").length;
 const before=loads();
 events["glass-reset"]();await tick();
 events["clipboard-entry-updated"]();await tick();
 check(before===loads()&&!document.body.textContent.includes("alpha"),"hidden list retained or reloaded");
 events["tray-menu-state"]();await tick();
 check(loads()===before+1&&document.body.textContent.includes("beta"),"reopen");
 document.title="pass";
};
const mock='import React from "react";const getCurrentWebviewWindow=()=>({label:"tray-menu"}),events={},listen=async(k,fn)=>{events[k]=fn;return ()=>{}},calls=[];async function invoke(cmd,args={}){calls.push({...args,cmd});if(cmd==="list_clipboard_entries")return [{text:"alpha",kind:"Text",id:"1"},{text:"beta",kind:"Text",id:"2",pinned:true}];const on=args.action==="private";return {keys:{screenshotCapture:"Alt+F1"},enabled:true,private:on,gif:on,pins:on}}';
try{
 const code=mock+'\n'+panel+'\n'+tray.replace('import.meta.url','location.href')+'\n('+probe.toString()+')().catch(e=>document.title=e.message)';
 require("esbuild").buildSync({stdin:{contents:code,resolveDir:process.cwd(),loader:"tsx"},bundle:true,define:{"process.env.NODE_ENV":'"production"'},outfile:path.join(dir,"test.js")});
 const html=path.join(dir,"index.html");
 const style=fs.readFileSync("dist/tray.html","utf8").match(/href="(\/assets\/index-[^"]+\.css)"/)[1];
 const css=fs.readFileSync('dist'+style,'utf8');
 fs.writeFileSync(html,'<!doctype html><title>pending</title><style>'+css+'#root>main.ys-hud-shell{width:296px}</style><div id="root"></div><script src="test.js"></script>');
 const r=spawnSync(process.env.CHROME_PATH||"C:/Program Files/Google/Chrome/Application/chrome.exe",["--headless","--disable-extensions","--user-data-dir="+path.join(dir,"profile"),"--virtual-time-budget=3200","--dump-dom",pathToFileURL(html).href],{encoding:"utf8",windowsHide:true,timeout:30000});
 assert.equal(r.status,0,r.stderr);
 assert.equal(r.stdout.match(/<title>(.*?)<\/title>/)?.[1],"pass",r.stdout.slice(0,300));
 console.log("Tray and quick paste passed");
}finally{fs.rmSync(dir,{recursive:true,force:true,maxRetries:4})}
