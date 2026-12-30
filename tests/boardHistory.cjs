const assert = require("node:assert/strict");
const esbuild = require("esbuild");
const code = esbuild.buildSync({
  entryPoints: ["src/windows/staged/boardStore.ts"],
  bundle: true, platform: "node", format: "cjs", write: false,
}).outputFiles[0].text;
const mod = { exports: {} };
new Function("module","exports","require",code)(mod,mod.exports,require);
const store = mod.exports.useBoardStore;
const state = store.getState;
const reset = () => store.setState(store.getInitialState(), true);
const card = (id,x=0) => ({id,x, y:0, width:80,height:60,displayW:80,displayH:60,zIndex:1,kind:"image"});
const board = (items,extra={}) => ({boardId:"b",items,groups:[],arrangeMode:"free",incognito:false,
  viewport:{panX:0,panY:0,zoom:1},...extra});
const ids = () => state().items.map(i=>i.id);
const before = board([card("a"),card("deleted")]);
const after = board([card("a",50),card("new")]);

// An arrival or a deletion must survive undo and redo of an older drag.
state().hydrate(before);
state().pushUndoSnapshot();
state().hydrate(after,true);
assert(state().undo());
assert.deepEqual(ids(),["a","new"]);
assert.equal(state().items[0].x,0);
state().hydrate(board([...state().items,card("batch")]));
assert(state().redo());
assert.deepEqual(ids(),["a","new","batch"]);
assert.equal(state().items[0].x,50);

// Replacing a cutout is reversible, and revisions do not become extra cards.
reset();
state().hydrate(board([card("original")]));
state().pushUndoSnapshot();
state().hydrate(board([card("cut")],{revisionOwners:{original:"cut"}}));
state().setSelectedIds(["cut"]);
assert(state().undo());
assert.deepEqual(ids(),["original"]);
assert.deepEqual(state().selectedIds,["original"]);
state().hydrate(board([card("original"),card("later")],{revisionOwners:{cut:"original"}}));
assert(state().redo());
assert.deepEqual(ids(),["cut","later"]);
assert.deepEqual(state().selectedIds,["cut"]);
state().hydrate(board([card("later")]));
assert(state().past.every(s=>s.items.every(i=>i.id==="later")));

// Idle restoration must work in either arrival order and never cross boards.
for(const first of [true,false]){
  reset();
  const restore=()=>state().restoreUndoState([before],[],"b");
  if(first)restore();
  state().hydrate(after);
  if(!first)restore();
  assert(state().undo());
  assert.deepEqual(ids(),["a","new"]);
  state().hydrate(board([card("c")],{boardId:"c"}));
  assert(!state().redo());
  assert(!state().undo());
}
for (const extra of [{incognito:true},{boardId:"c"}]){
  reset();
  state().restoreUndoState([before],[],"b");
  state().hydrate(board([card("a")],extra));
  assert(!state().undo());
  state().hydrate(after);
  assert(!state().undo());
}
console.log("Board history: membership, replacement, selection, idle restore and isolation OK");
reset();
const note={...card("note"),kind:"text",textContent:"before",textStyle:"note"};
state().hydrate(board([note]));
const apply=()=>state().applyTranslation({boardId:"b",incognito:false},note,"before","译文");
state().hydrate(board([{...note,textContent:"edited"}]));
assert.equal(apply(),"changed");
assert.equal(state().items[0].textContent,"edited");
assert(!state().undo());
state().hydrate(board([note],{boardId:"other"}));
assert.equal(apply(),"gone");
state().hydrate(board([note],{incognito:true}));
assert.equal(apply(),"gone");
state().hydrate(board([]));
assert.equal(apply(),"gone");
state().hydrate(board([{...note,x:87}]));
assert.equal(apply(),"saved");
assert.equal(state().items[0].x,87);
assert.equal(state().items[0].textContent,"译文");
assert(state().undo());
assert.equal(state().items[0].textContent,"before");
assert.equal(state().items[0].x,87);
console.log("Board translation: stale responses ignored and live layout retained");

// Layer commands preserve overlap, collection order and undo even at i32 limits.
reset();
state().hydrate(board([
  { ...card("top"), zIndex: 2147483647 },
  { ...card("bottom"), zIndex: -2147483648 },
  { ...card("mid"), zIndex: 3 },
  { ...card("other"), zIndex: 4 },
]), false);
const layers = () => [...state().items].sort((a,b) => a.zIndex-b.zIndex).map(i => i.id);
state().sendToBack(["top","mid"]);
assert.deepEqual(layers(), ["mid","top","bottom","other"]);
assert.deepEqual(ids(), ["top","bottom","mid","other"]);
assert.deepEqual(state().items.map(i=>i.zIndex).sort(), [1,2,3,4]);
state().sendToBack(["mid","top"]);
state().bringToFront(["removed"]);
assert.equal(state().past.length, 1);
state().undo();
assert.deepEqual(layers(), ["bottom","mid","other","top"]);
state().redo();
assert.deepEqual(layers(), ["mid","top","bottom","other"]);
state().bringToFront(["top","mid"]);
assert.deepEqual(layers(), ["bottom","other","mid","top"]);
console.log("Board layers: stable multi-selection, compact ranks and undo OK");

const layoutModule = { exports: {} };
new Function("module", "exports", esbuild.buildSync({
  entryPoints:["src/windows/staged/freeCollage.ts"], bundle:true, platform:"node", format:"cjs", write:false,
}).outputFiles[0].text)(layoutModule, layoutModule.exports);
const {freeCollage} = layoutModule.exports;
const tile = (x, width) => ({...card(String(x), x), width, height:100, displayW:200, displayH:100});
const dense = freeCollage([tile(0,200), tile(220,400)], 10);
assert.deepEqual([dense.width,dense.height,dense.slots[1].x], [860,220,450]);
const distant = freeCollage([-50000,50000].map(x => ({
  ...tile(x,1), height:1, displayW:1, displayH:1,
})),2);
assert.deepEqual([distant.width,distant.height,distant.slots[1].x,distant.reduced],[8192,5,8189,true]);
const square = freeCollage([{...tile(0,9000),height:9000,displayH:200}],64);
assert.ok(square.width * square.height <= 48000000 && square.width === 6928);
console.log("Free collage: density, pixel budget, distant tiles and padding OK");

const {regularCollage} = layoutModule.exports;
const tiles = Array.from({length:150}, (_,i) => ({...card(String(i)),width:100,height:100}));
const strip = regularCollage(tiles,"horizontal",true,0,0);
assert.deepEqual([strip.width,strip.height,strip.reduced],[8100,54,true]);
const tall = regularCollage(tiles,"vertical",true,0,0);
assert.deepEqual([tall.width,tall.height],[54,8100]);
const mixed = [{...card("one"),width:101,height:55},{...card("two"),width:36,height:90}];
assert.deepEqual(regularCollage(mixed,"horizontal",false,3,5).slots.map(s=>[s.x,s.y,s.w,s.h]),
  [[5,22,101,55],[109,5,36,90]]);
for (const mode of ["grid","horizontal","vertical"]) {
  for(const align of [true,false]) {
    const many=tiles.map((item,i)=>({...item,width:1+(i*1537)%8096,height:1+(i*379)%4800}));
    const plan=regularCollage(many,mode,align,1,64);
    assert.ok(plan.width<=8192 && plan.height<=8192 && plan.width*plan.height<=48000000);
    assert.equal(plan.slots.length,many.length);
    for(const s of plan.slots) assert.ok(s.w>0 && s.h>0 && s.x>=0 && s.y>=0 &&
      s.x+s.w<=plan.width && s.y+s.h<=plan.height);
  }
}
assert.equal(regularCollage([{width:100000,height:1},{width:1,height:100000}],"horizontal",true,0,0),null);
console.log("Regular collage: actual preview sizes, final extents and extreme ratios OK");
