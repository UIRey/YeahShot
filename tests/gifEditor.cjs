// Chromium component test with synthetic IPC and no actual clipboard or file writes.
const fs=require('node:fs'),path=require('node:path'),assert=require('node:assert/strict')
const d=fs.mkdtempSync(path.join(require('node:os').tmpdir(),'YeahShot-editor-'))
const src=fs.readFileSync('src/windows/gif/GifEditor.tsx','utf8').replace(/import .*?from ["']@tauri-apps.*$/gm,'')
const harness=`
import {createRoot} from 'react-dom/client'
const listen=async()=>()=>{}
let dialogs=0
const save=async()=>{dialogs++;return null}
const calls=[]
async function invoke(cmd,args){
 if(cmd==='finish_gif_session'){
  calls.push(args)
  if(calls.length===1)throw new Error("上限过小")
  return 1200
 }
}
const tick=()=>new Promise(resolve=>setTimeout(resolve,50))
const click=label=>[...document.querySelectorAll('button')].find(x=>x.textContent===label).click()
const set=(el,value)=>{Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(el,value);el.dispatchEvent(new Event('input',{bubbles:true}))}
const step=(el,key)=>el.dispatchEvent(new KeyboardEvent('keydown',{key,bubbles:true}))
;(async()=>{
 const status={previewVersion:87,stripCount:10,frameDelaysMs:Array(10).fill(50),finalBytes:6100300}
 createRoot(document.querySelector('main')).render(<GifEditor status={status} lock={()=>{}}/>)
 await tick()
 const [a,b]=document.querySelectorAll('[role=slider]')
 const speed=document.querySelector('[aria-haspopup=menu]'),limit=document.querySelector('input')
 const order=Array.from(document.querySelectorAll('.gifRow button'),b=>b.ariaLabel||b.textContent)
 const initial=limit.value
 speed.click();await tick();step(document.activeElement,'Escape');await tick()
 const closed=!document.querySelector('[role=menu]')
 set(limit,'51');await tick()
 const blocked=document.querySelector('[aria-label=另存为]').disabled
 set(limit,'10');await tick()
 step(a,'ArrowRight');await tick()
 step(b,'ArrowLeft');await tick()
 const range=[a.ariaValueNow,b.ariaValueNow]
 for(let i=0;i<12;i++){step(a,'ArrowRight');await tick()}
 const single=a.ariaValueNow===b.ariaValueNow
 click('还原');await tick()
 step(b,'ArrowLeft');await tick()
 speed.click();await tick();click('1.5×');await tick()
 document.querySelector('[aria-label=另存为]').click();await tick()
 click('复制');await tick()
 const warning=document.querySelector('[role=alert]').textContent
 set(document.querySelector('input'),'5.25');await tick();click('保存');await tick()
 const success=document.querySelector('[role=status]').textContent
 document.title=JSON.stringify({order,dialogs,initial,closed,blocked,range,single,warning,success,calls,strip:document.querySelectorAll('.gifStrip img').length})
})().catch(e=>document.title="error "+e.message)
`
try{
 require('esbuild').buildSync({stdin:{contents:src+harness,loader:'tsx',resolveDir:path.resolve('src/windows/gif')},jsx:'automatic',bundle:true,define:{'process.env.NODE_ENV':'"production"'},outfile:path.join(d,'test.js')})
 fs.writeFileSync(path.join(d,'index.html'),'<meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="img-src data:"><title>pending</title><link rel="stylesheet" href="test.css"><main></main><script src="test.js"></script>')
 const run=require('node:child_process').spawnSync(process.env.CHROME_PATH||'C:/Program Files/Google/Chrome/Application/chrome.exe',['--headless','--disable-background-networking','--no-first-run','--disable-extensions','--user-data-dir='+path.join(d,'profile'),'--virtual-time-budget=2500','--dump-dom',require('node:url').pathToFileURL(path.join(d,'index.html')).href],{windowsHide:true,encoding:'utf8',timeout:25000})
 assert.equal(run.status,0,run.stderr)
 const r=JSON.parse(run.stdout.match(/<title>([^<]+)<\/title>/)[1])
 console.log(r);assert.deepEqual(r.order,['重录','在画板查看','保存','另存为','复制']);assert.equal(r.dialogs,1);assert.equal(r.calls[1].customPath,null);assert.equal(r.initial,'10');assert.ok(r.closed && r.blocked);assert.equal(r.calls[0].options.targetMaxBytes,10485760)
 assert.deepEqual(r.range,['2','9']);assert.ok(r.single);assert.equal(r.strip,10)
 assert.ok(r.warning.includes('上限过小'));assert.ok(r.success.includes('已保存'))
 assert.deepEqual(r.calls.map(x=>x.action),['copy','save'])
 assert.deepEqual(r.calls[1].options,{version:87,startFrame:0,endFrame:8,speed:1.5,targetMaxBytes:5505024,sizePreset:'custom'})
}finally{fs.rmSync(d,{recursive:true,force:true,maxRetries:3})}
