// Run from the repository root with node --test tests/fetchFrame.test.mjs
import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import vm from "node:vm";
import ts from "typescript";

const {outputText} = ts.transpileModule(
  readFileSync(new URL("../src/windows/overlay/fetchFrame.ts", import.meta.url), "utf8"),
  {compilerOptions: {target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.CommonJS}},
);

function setup(post = async () => true, supported = true) {
  let listener, fetches = 0, released = 0;
  const host = {
    addEventListener(kind, fn) {
      assert.equal(kind, "sharedbufferreceived");
      listener = fn;
    },
    releaseBuffer(buffer) {
      released++;
      // Simulate the mapping becoming unusable immediately.
      structuredClone(buffer, { transfer: [buffer] });
    },
  };
  const exports = {};
  const timers = new Set();
  vm.runInNewContext(outputText, {
    require(name) {
      assert.equal(name, "@tauri-apps/api/core");
      return {invoke: post};
    },
    exports, DOMException,
    window: {
      chrome: supported ? {webview: host} : undefined,
      setTimeout(fn) { timers.add(fn); return fn; },
      clearTimeout(fn) { timers.delete(fn); },
    },
    fetch(url, {signal}) {
      signal.throwIfAborted();
      assert.match(url, /^http:\/\/capture\.localhost\/frame\/\d+$/);
      fetches++;
      return { ok: true, arrayBuffer: () => Uint8Array.of(9,8,7,6).buffer };
    },
  });
  return {
    load(id, ctl = new AbortController()) {return exports.fetchFrame(id, 4, ctl.signal);},
    borrow(id, ctl) {return exports.fetchFrame(id, 4, ctl.signal, true);},
    mapped(id, lease) {
      const buffer = Uint8Array.of(id,2,3,4).buffer;
      listener({additionalData:{yeahshotFrame:String(id),lease}, getBuffer:()=>buffer});
      return buffer;
    },
    emit(id, bytes = [1,2,3,4], failCopy = false) {
      const buffer = new Uint8Array(bytes).buffer;
      let copies = 0;
      buffer.slice = (...args) => {
        copies++;
        if (failCopy) throw new RangeError("copy failed");
        return ArrayBuffer.prototype.slice.call(buffer,...args);
      };
      listener({additionalData: {yeahshotFrame: String(id)}, getBuffer: () => buffer});
      assert.equal(buffer.byteLength, 0);
      return copies;
    },
    timeout() {for (const fn of [...timers]) fn();},
    verify(http, freed) {
      assert.deepEqual([fetches,released,timers.size],[http,freed,0]);
    },
  };
}
test("out of order delivery, stale reply and duplicate event", async () => {
  const h=setup(), a=h.load(101), b=h.load(102);
  h.emit(100);
  h.emit(102,[8,1,2,3]);
  h.emit(102);
  h.emit(101);
  assert.deepEqual([...new Uint8Array(await b)],[8,1,2,3]);
  assert.deepEqual([...new Uint8Array(await a)],[1,2,3,4]);
  h.verify(0,4);
});
test("a duplicate request cannot orphan the first waiter", async () => {
  const h=setup(), a=h.load(4), b=h.load(4);
  h.emit(4);
  assert.equal((await a).byteLength,4);
  assert.equal((await b).byteLength,4);
  h.verify(1,1);
});
test("abort releases late mapping and skips HTTP", async () => {
  const h=setup(), ctl=new AbortController();
  const pending=h.load(1,ctl);
  ctl.abort();
  h.emit(1);
  await assert.rejects(pending,{name:"AbortError"});
  await assert.rejects(h.load(2,ctl),{name:"AbortError"});
  h.verify(0,1);
});
test("timeout or invalid length falls back once",async ()=>{
  const h=setup();
  const first=h.load(1);
  h.timeout();
  h.emit(1);
  const second=h.load(2);
  assert.equal(h.emit(2,[1]),0);
  for (const p of [first,second]) assert.deepEqual([...new Uint8Array(await p)],[9,8,7,6]);
  h.verify(2,2);
});
test("failed shared copy releases the mapping and falls back without a timeout",async ()=>{
  const h=setup(), pending=h.load(1);
  assert.equal(h.emit(1,[1,2,3,4],true),1);
  assert.deepEqual([...new Uint8Array(await pending)],[9,8,7,6]);
  h.verify(1,1);
});
test("unsupported browser, unavailable COM API and rejected command",async ()=>{
  for(const h of [setup(undefined,false),setup(async()=>false),setup(async()=>{throw Error("offline");})]){
    assert.equal((await h.load(3)).byteLength,4);
    h.verify(1,0);
  }
});


test("borrowed parent survives the child and releases exactly once", async () => {
  const h=setup(), parent=new AbortController(), child=new AbortController();
  const a=h.borrow(11,parent), p=h.mapped(11);
  assert.equal(await a,p);
  const b=h.borrow(12,child), c=h.mapped(12);
  assert.equal(await b,c);
  child.abort(); child.abort();
  assert.equal(c.byteLength,0);
  assert.equal(new Uint8Array(p)[0],11);
  h.verify(0,1);
  parent.abort();
  assert.equal(p.byteLength,0);
  h.verify(0,2);
});
test("cancel between shared delivery and await releases the borrowed frame", async () => {
  const h=setup(), ctl=new AbortController();
  const pending=h.borrow(8,ctl), buf=h.mapped(8);
  ctl.abort();
  await assert.rejects(pending,{name:"AbortError"});
  assert.equal(buf.byteLength,0);
  h.verify(0,1);
});

test("reusable mappings are acknowledged only once, after detachment", async () => {
  const tokens = [];
  const h = setup(async (command, args) => {
    if (command === "release_capture_mapping") tokens.push(args.token);
    return true;
  });
  const c = new AbortController();
  const frame = h.borrow(15, c);
  const pixels = h.mapped(15, "120");
  assert.equal(await frame, pixels);
  assert.deepEqual(tokens, []);
  h.mapped(16, "121");
  assert.deepEqual(tokens, ["121"]);
  assert.equal(pixels.byteLength, 4);
  c.abort();
  c.abort();
  assert.equal(pixels.byteLength, 0);
  assert.deepEqual(tokens, ["121","120"]);
  h.verify(0,2);
});
