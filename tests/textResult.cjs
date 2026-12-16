// Real React result window, synthetic IPC only. No screenshots, network or clipboard writes.
const fs=require('node:fs'),path=require('node:path'),assert=require('node:assert/strict')
const d=fs.mkdtempSync(path.join(require('node:os').tmpdir(),'YeahShot-result-'))
const src=fs.readFileSync('src/windows/textfloat/TextFloatApp.tsx','utf8')
.replace(/import .*?from ["']@tauri-apps.*$/gm,'')
.replace('const win = getCurrentWebviewWindow()', 'const win=getCurrentWebviewWindow()')
.replace('const win=getCurrentWebviewWindow()',`
const events={},channels=[],copies=[],calls=[],payloads=[]
const win={onCloseRequested:async()=>()=>{},setAlwaysOnTop:async()=>{}}
const listen=async(name,cb)=>{events[name]=cb;return ()=>{}}
class Channel{}
const task={id:1,width:480,height:120,translate:false,targetLang:'auto',prompt:'general'}
const blocks=[{id:1,rawText:'hello  world'}]
async function invoke(cmd,a){
 calls.push(cmd)
 if(cmd==='pending_text')return task
 if(cmd==='ack_text')setTimeout(()=>events['text-commit']({payload:task}),0)
 if(cmd==='ocr_selection')return {blocks}
 if(cmd==='translate_selection'){channels.push(a.onEvent);payloads.push(a)}
 if(cmd==='recheck_text')return {blocks:[{id:1,rawText:'fresh OCR'}]}
 if(cmd==='copy_text')copies.push(a.text)
 if(cmd==='spans')return [...a.text.matchAll(/[^ ]+/g)].map(m=>({text:m[0],utf16Start:m.index,utf16End:m.index+m[0].length}))
}`)
const test=`
import {createRoot} from 'react-dom/client'
const tick=()=>new Promise(resolve=>setTimeout(resolve,50))
const click=(name)=>{const b=[...document.querySelectorAll('button')].find(b=>b.textContent===name&&!b.disabled);if(!b)throw Error('missing '+name);b.click()}
const emit=(i,type,more={})=>channels[i].onmessage({type,...more})
;(async()=>{
 createRoot(document.getElementById('root')).render(<TextFloatApp/>)
 await tick();await tick()
 click('复制');await tick()
 click('翻译');await tick()
 emit(0,'ocrCompleted',{blocks,engineName:'test'})
 emit(0,'blockDelta',{blockId:1,delta:'你好'})
 emit(0,'finished');await tick()
 const both=!!document.querySelector('.both')
 click('重译');await tick()
 emit(0,'blockDelta',{blockId:1,delta:'stale'})
 emit(1,'ocrCompleted',{blocks,engineName:'test'})
 emit(1,'blockDelta',{blockId:1,delta:'新结果'})
 emit(1,'finished');await tick()
 const translation=document.querySelector('.translated').textContent
 click('分词');await tick();await tick()
 const tokens=document.querySelectorAll('.original .rsWord')
 tokens[0].click();await tick();tokens[1].click();await tick()
 document.body.dispatchEvent(new KeyboardEvent('keydown',{bubbles:true,code:'KeyC',ctrlKey:true}))
 await tick()
 if(tokens[0].dataset.join!=='r'||tokens[1].dataset.join!=='l')throw Error('adjacent words did not merge')
 const runWidth=parseFloat(tokens[0].style.getPropertyValue('--run-width'))
 if(Math.abs(runWidth-(tokens[1].getBoundingClientRect().right-tokens[0].getBoundingClientRect().left))>.01 ||
   !Number.isFinite(runWidth)||getComputedStyle(tokens[1],'::before').content!=='none')throw Error('expected one surface')
 const pane=tokens[0].parentElement
 pane.style.width='72px';window.dispatchEvent(new Event('resize'));await tick()
 if(tokens[0].style.getPropertyValue('--run-width')||tokens[0].dataset.join||tokens[1].dataset.join)throw Error('joined across a line break')
 pane.style.width='';window.dispatchEvent(new Event('resize'));await tick()
 tokens[1].click();await tick()
 if(tokens[0].dataset.join||tokens[1].dataset.join)throw Error('stale join')
 tokens[1].click();await tick()
 const drag=document.querySelector('.drag').getBoundingClientRect().width
 const overflow=[...document.querySelectorAll('header,footer')].some(x=>x.scrollWidth>x.clientWidth)
 const before=document.querySelector('.rsBody').clientHeight
 click('已选 2 词');await tick()
 const preview=document.querySelector('.rsPopover')?.textContent
 const stable=before===document.querySelector('.rsBody').clientHeight
 const mouse=(target,type,detail,x)=>target.dispatchEvent(new MouseEvent(type,{bubbles:true,detail,clientX:x,clientY:80,buttons:type==='mouseup'?0:1}))
 document.querySelector('[title="取消选择"]').click();await tick()
 mouse(tokens[0],'mousedown',1,28);mouse(tokens[0],'mouseup',1,28);await tick()
 mouse(tokens[0],'mousedown',2,28);await tick()
 mouse(tokens[1],'mousemove',2,88);mouse(tokens[1],'mouseover',2,88);mouse(tokens[1],'mouseup',2,88);await tick()
 if(pane.querySelectorAll('[aria-pressed=true]').length!==2||pane.children.length!==2)throw Error('drag accidentally split word')
 document.querySelector('[title="取消选择"]').click();await tick()
 for(const detail of [1,2]){mouse(tokens[0],'mousedown',detail,28);await tick();mouse(tokens[0],'mouseup',detail,28);await tick()}
 if(pane.children.length!==6)throw Error('double-click failed')
 pane.children[0].click();await tick()
 pane.children[4].dispatchEvent(new MouseEvent('click',{bubbles:true,shiftKey:true}));await tick()
 if(!document.querySelector('footer').textContent.includes('已选 5 字'))throw Error('wrong character count')
 events['text-commit']({payload:{...task,id:2,translate:true}})
 await tick()
 emit(2,'ocrCompleted',{blocks,engineName:'test'})
 emit(2,'blockDelta',{blockId:1,delta:'only translation'})
 await tick()
 const guarded=document.querySelector('footer .main').disabled
 emit(2,'finished');await tick()
 const single=!document.querySelector('.both')&&!document.querySelector('.original')
 const selection=window.getSelection()
 const r=document.createRange();const node=document.querySelector('.translated').firstChild
 r.setStart(node,0);r.setEnd(node,4);selection.removeAllRanges();selection.addRange(r)
 document.querySelector('.translated').dispatchEvent(new MouseEvent('mouseup',{bubbles:true}))
 await tick();click('复制');await tick()
 events['text-commit']({payload:{...task,id:3,translate:true}})
 await tick()
 const two=[...blocks,{id:2,rawText:'try this'}]
 emit(3,'ocrCompleted',{blocks:two,engineName:'test'})
 emit(3,'blockDelta',{blockId:1,delta:'保留'})
 emit(3,'blockDone',{blockId:1})
 emit(3,'blockDelta',{blockId:2,delta:'废弃'})
 emit(3,'error',{message:'offline'})
 await tick()
 click('重试失败段');await tick()
 emit(4,'ocrCompleted',{blocks:two,engineName:'test'})
 emit(4,'blockDelta',{blockId:2,delta:'重试成功'})
 emit(4,'finished');await tick()
 const fixed=Array.from(document.querySelectorAll('.translated')).map(n=>n.textContent).join('|')
 document.querySelector('[title="更多"]').click();await tick();click('重新识别');await tick()
 const fresh=document.querySelector('.original').textContent
 parent.document.title=JSON.stringify({fixed,fresh,retry:payloads[4].completed,preview,stable,single,guarded,width:innerWidth,both,translation,copies,drag,overflow,ocr:calls.filter(x=>x==='ocr_selection').length})
})().catch(e=>parent.document.title='error '+e.message)
`
try{
 require('esbuild').buildSync({stdin:{contents:src+test,loader:'tsx',resolveDir:path.resolve('src/windows/textfloat')},bundle:true,define:{'process.env.NODE_ENV':'"production"'},outfile:path.join(d,'test.js')})
 fs.writeFileSync(path.join(d,'index.html'),'<meta charset="utf-8"><title>pending</title><link rel="stylesheet" href="test.css"><style>*{box-sizing:border-box}body{margin:0}.relative{position:relative}.grow{flex-grow:1}</style><div id="root"></div><script src="test.js"></script>')
 for(const width of [360,480,760]){
 fs.writeFileSync(path.join(d,'host.html'),'<title>pending</title><iframe style="border:0" width="'+width+'" height="320" src="index.html"></iframe>')
 const run=require('node:child_process').spawnSync(process.env.CHROME_PATH||'C:/Program Files/Google/Chrome/Application/chrome.exe',['--headless','--allow-file-access-from-files','--disable-background-networking','--no-first-run','--disable-extensions','--user-data-dir='+path.join(d,'profile'),'--window-size='+width+',400','--virtual-time-budget=2400','--dump-dom',require('node:url').pathToFileURL(path.join(d,'host.html')).href],{windowsHide:true,encoding:'utf8',timeout:25000})
 assert.equal(run.status,0,run.stderr)
 const report=JSON.parse(run.stdout.match(/<title>([^<]+)<\/title>/)[1])
 console.log(width,report)
 assert.equal(report.fixed,'保留|重试成功');assert.equal(report.fresh,'fresh OCR');assert.deepEqual(report.retry,{'1':'保留'});assert.equal(report.width,width);assert.equal(report.ocr,1);assert.equal(report.translation,'新结果');assert.equal(report.both,true)
 assert.equal(report.preview,'hello  world');assert.ok(report.stable&&report.single&&report.guarded);assert.deepEqual(report.copies,['hello  world','hello  world','only']);assert.ok(report.drag>=64&&!report.overflow)
 }
}finally{fs.rmSync(d,{recursive:true,force:true,maxRetries:3})}
