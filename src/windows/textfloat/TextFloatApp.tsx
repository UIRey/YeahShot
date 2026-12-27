import { GlossBar, type Gloss } from "./GlossBar";
import { localLinks, senses } from "../../lib/phraseLinks";
import React, { useEffect, useMemo, useRef, useState } from "react";
import { Channel, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { save } from "@tauri-apps/plugin-dialog";
import {
  Pin,
  Ellipsis,
  X,
  Image as Photo,
  Columns2,
  Copy,
  ChevronDown,
  Scissors,
  Check,
  LoaderCircle,
} from "lucide-react";
import type {
  AlignedPairDto,
  OcrSelectionResultDto,
  ParagraphBlock,
  TranslateEvent,
} from "@/lib/types";
import { PROMPT_TEMPLATES } from "@/lib/providers";
import { translatedImage } from "@/lib/translatedImage";
import { useCaptureHotkeys } from "@/lib/useCaptureHotkeys";
import {
  words,
  rangeSelection,
  selectedString,
  graphemeCount,
  rangesFromWords,
  wordsForRanges,
  reconcileSelected,
  type BlockRange,
  type Granularity,
  type Side,
  type Word,
  type Span,
} from "@/lib/selectionCopy";
import { Menu, ConfirmDialog } from "./Menu";
import { ScreenshotPreview } from "./ScreenshotPreview";
import {
  langs,
  pref,
  remember,
  empty,
  emptySnap,
  type Task,
  type Phase,
  type Strategy,
  type ConfirmMode,
  type SelSnapshot,
  type Choice,
  type View,
} from "./types";
import "./result.css";

const win = getCurrentWebviewWindow();

export function TextFloatApp() {
  const [task, setTask] = useState<Task>(),
    [notice, setNotice] = useState(""),
    [confirmMode, setConfirmMode] = useState<ConfirmMode>("none");
  useCaptureHotkeys(confirmMode !== "none");
  const current = useRef<Task | undefined>(undefined);
  const view = useRef({ lang: "", compare: false, split: false });
  const recoveryTimer = useRef<number | undefined>(undefined);

  function commit(t: Task) {
    if (recoveryTimer.current !== undefined) {
      window.clearTimeout(recoveryTimer.current);
      recoveryTimer.current = undefined;
    }
    current.current = t;
    setTask(t);
    setConfirmMode("none");
    setNotice("");
  }

  async function close(action = "close") {
    const t = current.current;
    if (!t) return;
    const needsConfirm = !!t.parent && t.parentHasWork !== false;
    if (needsConfirm && action === "close") {
      setConfirmMode("close");
      return;
    }
    try {
      await invoke("finish_text", { id: t.id, action });
      setConfirmMode("none");
    } catch (e) {
      setNotice(String(e));
    }
  }

  useEffect(() => {
    let live = true;
    const prepare = (t: Task) => {
      if (!live) return;
      void invoke<boolean>("ack_text", { id: t.id }).then((already) => {
        if (!live) return;
        if (already && current.current?.id !== t.id) {
          commit(t);
          return;
        }
        // Fallback recovery if text-commit is dropped/delayed after ack.
        if (recoveryTimer.current !== undefined) {
          window.clearTimeout(recoveryTimer.current);
        }
        recoveryTimer.current = window.setTimeout(() => {
          if (!live || current.current?.id === t.id) return;
          void invoke<Task | null>("pending_text").then((latest) => {
            if (
              live &&
              latest &&
              latest.id === t.id &&
              latest.committed &&
              current.current?.id !== t.id
            ) {
              commit(latest);
            }
          });
        }, 350);
      });
    };
    const listeners = [
      listen<Task>("text-prepare", (e) => prepare(e.payload)),
      listen<Task>("text-commit", (e) => {
        if (live) commit(e.payload);
      }),
      listen<string>("text-notice", (e) => setNotice(e.payload)),
      listen<boolean | undefined>("text-confirm", (e) =>
        setConfirmMode(e.payload ? "queued" : "close"),
      ),
      win.onCloseRequested((e) => {
        if (live) {
          e.preventDefault();
          void close();
        }
      }),
    ];
    void Promise.all(listeners).then(async () => {
      if (!live) return;
      const t = await invoke<Task | null>("pending_text");
      if (t && live && current.current?.id !== t.id) {
        if (t.committed) commit(t);
        else prepare(t);
      }
    });
    return () => {
      live = false;
      if (recoveryTimer.current !== undefined) {
        window.clearTimeout(recoveryTimer.current);
      }
      listeners.forEach((p) => void p.then((f) => f()));
    };
  }, []);

  useEffect(() => {
    if (!notice) return;
    const timer = setTimeout(() => setNotice(""), 3200);
    return () => clearTimeout(timer);
  }, [notice]);

  const confirmOpen = confirmMode !== "none";
  return (
    <main className="rs prism-shell-bg" data-tier={task?.glassTier ?? "L2"}>
      {task ? (
        <Result
          key={task.id}
          task={task}
          view={view}
          close={close}
          warn={setNotice}
          blocked={confirmOpen}
        />
      ) : (
        <div className="rsEmpty">识别中…</div>
      )}
      {notice && (
        <div className="rsNotice" role="status">
          {notice}
        </div>
      )}
      <ConfirmDialog mode={confirmMode} onAction={(act) => void close(act)} />
    </main>
  );
}

function Result({
  task: t,
  view,
  close,
  warn,
  blocked,
}: {
  task: Task;
  view: React.MutableRefObject<View>;
  close: (action?: string) => void;
  warn: (s: string) => void;
  blocked: boolean;
}) {
  const hydratedDone = Boolean(t.done && t.blocks && t.blocks.length > 0);
  const hydratedOcr = Boolean(!t.translate && t.blocks && t.blocks.length > 0);

  const [phase, phaseTo] = useState<Phase>(
      hydratedDone ? "done" : hydratedOcr ? "original" : "ocr",
    ),
    [error, fail] = useState(""),
    [blocks, put] = useState<ParagraphBlock[]>(t.blocks ?? []),
    [tr, update] = useState<Record<number, string>>(t.translations ?? {});
  const [lang, language] = useState(
      t.repeat && view.current.lang ? view.current.lang : t.targetLang,
    ),
    [strategy, choose] = useState<Strategy>(t.visual ? "vlm" : "normal"),
    [scene, template] = useState(t.prompt);
  const [compare, dual] = useState(
      t.repeat && view.current.lang !== ""
        ? view.current.compare
        : pref("compare") === "true",
    ),
    [split, segment] = useState(t.repeat && view.current.split);
  const [top, pin] = useState(pref("top") !== "false"),
    [menu, open] = useState(""),
    [card, result] = useState(""),
    [copied, success] = useState(false);
  const [visual, vision] = useState(Boolean(t.visual)),
    [keepSource, hold] = useState(false),
    [picture, show] = useState(false),
    [paint, overlay] = useState(false),
    [src, image] = useState(""),
    [rendered, render] = useState("");
  const [selected, select] = useState(empty),
    [side, activate] = useState<Side>("original"),
    [native, highlight] = useState(""),
    [invalid, invalidate] = useState(false);
  const [spans, setSpans] = useState<Record<string, Span[]>>({}),
    [expanded, expand] = useState(empty);
  const [alignment, align] = useState<AlignedPairDto[]>([]);
  const [zoom, magnify] = useState(false);
  const [granularity, setGranularity] = useState<Granularity>("smart");
  const [editing, setEditing] = useState(false);
  const [drafts, setDrafts] = useState<Record<number, string>>({});
  const [hoveredBlock, setHoveredBlock] = useState<number | null>(null);
  const [pulsedBlock, setPulsedBlock] = useState<number | null>(null);
  const pulseTimer = useRef<number | undefined>(undefined);
  const copiedTimer = useRef<number | undefined>(undefined);
  const menuTrigger = useRef<HTMLElement | null>(null);
  const completed = useRef<Record<number, string>>(
    hydratedDone && t.translations ? { ...t.translations } : {},
  );
  const [narrow, setNarrow] = useState(innerWidth < 410);
  useEffect(() => {
    const onResize = () => setNarrow(innerWidth < 410);
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);
  const [lastMode, setLastMode] = useState(t.translate);
  const undo = useRef<
    { side: Side; expanded: Set<string>; selection: Set<string> }[]
  >([]);
  const [point, locate] = useState({ left: 0, top: 0 });
  const rev = useRef(t.revision ?? 0),
    request = useRef(0),
    body = useRef<HTMLDivElement>(null),
    img = useRef<HTMLImageElement>(null),
    active = useRef(false);
  const selSnap = useRef<SelSnapshot>(emptySnap());
  const pendingRangeMap = useRef<{ side: Side; ranges: BlockRange[] } | null>(
    null,
  );
  const drag = useRef<{ side: Side; base: Set<string>; start: number } | null>(
      null,
    ),
    anchor = useRef(-1);
  const pointerPos = useRef<{ x: number; y: number } | null>(null);
  const edgeRaf = useRef<number | null>(null);
  const lastTap = useRef<{
    double?: boolean;
    time: number;
    x: number;
    y: number;
    word: Word;
    selected: Set<string>;
  } | null>(null);

  const translated =
    phase === "translating" ||
    phase === "done" ||
    (phase === "error" && lastMode && Object.keys(tr).length > 0) ||
    (phase === "ocr" && t.translate);
  const done = phase === "done",
    both = translated && compare && !visual && !keepSource;
  const original = blocks.map((b) => b.rawText).join("\n"),
    translation = blocks.map((b) => tr[b.id] ?? "").join("\n");
  const full = done ? translation : original;
  const bilingual = blocks.map((b) => b.rawText + "\n" + tr[b.id]).join("\n\n");
  const rows = useMemo(
    () =>
      blocks.map((b) => ({
        id: b.id,
        original: visual ? "" : b.rawText,
        translated: tr[b.id] || "",
      })),
    [blocks, tr, visual],
  );
  const displaySpans = (raw: string) => {
    const source = Object.hasOwn(spans, raw) ? spans[raw] : [];
    if (granularity !== "smart") return source;
    const result: Span[] = [];
    for (const token of source) {
      const previous = result.at(-1);
      if (previous && previous.utf16End === token.utf16Start && /^[。！？.!?，,、；;：:]+$/u.test(token.text)) {
        result[result.length-1] = { ...previous, text: previous.text + token.text, utf16End: token.utf16End };
      } else result.push(token);
    }
    return result;
  };
  const all = useMemo(() => {
    const list = (s: Side) =>
      rows.flatMap((b) =>
        words(
          b[s],
          b.id,
          displaySpans(b[s]),
          new Set(
            [...expanded]
              .filter((k) => k.startsWith(s + ":"))
              .map((k) => k.slice(s.length + 1)),
          ),
          granularity,
        ),
      );
    return { original: list("original"), translated: list("translated") };
  }, [rows, spans, expanded, granularity]);

  // Reconcile droplet selection when streaming updates mutate tokens or when mapping plain-text ranges into droplets.
  useEffect(() => {
    if (!split) return;
    const pending = pendingRangeMap.current;
    if (pending && all[pending.side].length > 0) {
      const mapped = wordsForRanges(all[pending.side], pending.ranges);
      pendingRangeMap.current = null;
      activate(pending.side);
      select(mapped);
      return;
    }
    if (selected.size > 0) {
      const cleaned = reconcileSelected(all[side], selected);
      if (cleaned !== selected) {
        select(cleaned);
      }
    }
  }, [split, all, side, selected]);

  // Preserve each token's hit area. Only fuse neighbours on the same visual line.
  React.useLayoutEffect(() => {
    const root = body.current;
    if (!root || !split) return;
    const update = () => {
      const joins = new Map<HTMLElement, string>();
      const widths = new Map<HTMLElement, number>();
      let head: HTMLElement | undefined;
      let left = 0;
      let prev: HTMLElement | undefined;
      let box: DOMRect | undefined;
      for (const word of root.querySelectorAll<HTMLElement>('.rsWord[aria-pressed="true"]')) {
        const rect = word.getBoundingClientRect();
        if (prev && box && prev.nextElementSibling === word &&
            Math.abs(box.top - rect.top) < 1 && Math.abs(box.bottom - rect.bottom) < 1 &&
            Math.abs(rect.left - box.right - 4) < 1) {
          joins.set(prev, (joins.get(prev) ?? "") + "r");
          joins.set(word, "l");
          if (head) widths.set(head, rect.right - left);
        } else {
          head = word;
          left = rect.left;
        }
        prev = word;
        box = rect;
      }
      // One surface per run, anchored on the first word. Measure before writing
      // so neither wrapping nor the individual word hit boxes change.
      for (const word of root.querySelectorAll<HTMLElement>("[data-join]")) {
        if (!joins.has(word)) delete word.dataset.join;
        if (!widths.has(word)) word.style.removeProperty("--run-width");
      }
      for (const [word, join] of joins) {
        if (word.dataset.join !== join) word.dataset.join = join;
        const width = widths.get(word);
        if (width) {
          const previous = parseFloat(word.style.getPropertyValue("--run-width")) || 0;
          if (width !== previous) {
            word.style.setProperty("--run-duration", width > previous ? "105ms" : "0ms");
            word.style.setProperty("--run-width", width + "px");
          }
        }
      }
    };
    update();
    if (selected.size < 2) return;
    const observer = new ResizeObserver(update);
    observer.observe(root);
    root.querySelectorAll(".rsPane:has([aria-pressed=true])").forEach(pane=>observer.observe(pane));
    window.addEventListener("resize", update);
    return () => { observer.disconnect(); window.removeEventListener("resize", update); };
  }, [split, selected, side, both, all, editing, picture]);

  const selectionLabel = useMemo(() => {
    if (!split || !selected.size) return "";
    if (granularity === "char") return selected.size + " 字";
    const parts = [...expanded].filter(k => k.startsWith(side + ":"))
      .map(k => k.slice(side.length + 1).split("-").map(Number));
    let chars = 0, units = 0;
    for (const w of all[side]) {
      if (!selected.has(w.key)) continue;
      if (parts.some(([id, start, end]) => id === w.block && start <= w.utf16Start && end >= w.utf16End)) chars++;
      else if (!/^\p{P}+$/u.test(w.text)) units++;
    }
    if (!units) return (chars || selected.size) + " 字";
    return units + (granularity === "line" ? " 行" : " 词") + (chars ? " · " + chars + " 字" : "");
  }, [split, selected, expanded, side, all, granularity]);
  const picked = split
    ? selected.size &&
      selected.size === all[side].length &&
      all[side].every((w) => selected.has(w.key))
      ? side === "original"
        ? original
        : translation
      : selectedString(all[side], selected)
    : native;

  const local = useMemo(() => both && done && split
    ? localLinks(all.original, all.translated) : new Map<Word, Set<Word>>(),
    [all, both, done, split]);
  const alignmentFor=useRef<typeof rows | null>(null);
  const alignmentPending=useRef<{rows:typeof rows;promise:Promise<AlignedPairDto[]>}|null>(null);
  const [querying,setQuerying]=useState("");
  const glossCache=useRef(new Map<string,Gloss>());
  const cache = useRef(new Map<string, string>());
  const inFlight = useRef(new Map<string, Promise<string>>());
  const [, refreshLinks] = useState(0);
  const related = new Set<string>(),
    missing = new Map<string, string>();
  const other = side === "original" ? "translated" : "original";
  const norm = (v: string) =>
    v.toLowerCase().replace(/^[\p{P}\s]+|[\p{P}\s]+$/gu, "");
  // Translate contiguous selections together while preserving gaps and paragraph boundaries.
  const groups: typeof all.original = [];
  if (both && split && done && selected.size)
    for (const token of all[side]) {
      if (!selected.has(token.key)) continue;
      const row = rows.find((r) => r.id === token.block);
      if (!row) continue;
      const last = groups.at(-1);
      if (
        last?.block === token.block &&
        !row[side].slice(last.utf16End, token.utf16Start).trim()
      ) {
        groups[groups.length - 1] = {
          ...last,
          utf16End: token.utf16End,
          text: row[side].slice(last.utf16Start, token.utf16End),
        };
      } else groups.push(token);
    }
  const chosenWords=groups.length ? all[side].filter(w=>selected.has(w.key)) : [];
  const single=groups.length===1 ? groups[0] : undefined;
  const queryKey=single?JSON.stringify([t.id,rev.current,lang,side,single.block,single.utf16Start,single.utf16End,single.text]):"";
  const gloss=glossCache.current.get(queryKey);
  const omitted=single && /^(does|did|the|an|a)$/i.test(norm(single.text));
  const freeResults:string[]=[];
  const destination=side==="original"?translation:original;
  const targetLang=!single?"auto":side==="original"&&lang!=="auto"?lang:
    /\p{Script=Hiragana}|\p{Script=Katakana}/u.test(destination)?"ja":/\p{Script=Hangul}/u.test(destination)?"ko":
    /\p{Script=Han}/u.test(destination)?"zh":"en";
  async function lookup(){
    if(!single || querying===queryKey || gloss?.contextualTranslation || gloss?.literalTranslation)return;
    const version=rev.current;
    setQuerying(queryKey);
    try{
      const result=await invoke<Gloss>("lookup_bilingual_selection",{request:{
        sentence:single.raw, selected:single.text,utf16Start:single.utf16Start,utf16End:single.utf16End,targetLang
      }});
      if(version!==rev.current||!result)return;
      if(glossCache.current.size>=64)glossCache.current.delete(glossCache.current.keys().next().value!);
      glossCache.current.set(queryKey,result);
    }catch{/* Keep local links if the online service is unavailable. */}
    finally{setQuerying(current=>current===queryKey?"":current);refreshLinks(v=>v+1)}
  }
  for (const w of groups) {
    if (!selected.has(w.key) || !norm(w.text)) continue;
    const row = rows.find((r) => r.id === w.block)!;
    const target = row[other].toLowerCase(),
      tokens = all[other].filter((v) => v.block === w.block);
    if (w.utf16Start === 0 && w.utf16End === row[side].length) {
      tokens.forEach(token => related.add(token.key));
      continue;
    }
    const pos = (w.utf16Start + w.utf16End) / 2 / row[side].length;
    const match = (value: string, loose = false, center = pos) => {
      const q = norm(value);
      if (!q || (!loose && /^(a|an|the|of|to|in|is|are)$/.test(q))) return false;
      let best: typeof tokens = [],
        distance = Infinity;
      for (let i = target.indexOf(q); i >= 0; i = target.indexOf(q, i + 1)) {
        const hits = tokens.filter(
          (v) => v.utf16Start < i + q.length && v.utf16End > i,
        );
        if (
          !hits.length ||
          (!loose && hits.length === 1 && norm(hits[0].text) !== q)
        )
          continue;
        if (/[a-z0-9]/.test(q[0]) && /[a-z0-9]/.test(target[i - 1] ?? ""))
          continue;
        if (/[a-z0-9]/.test(q.at(-1)!) && /[a-z0-9]/.test(target[i + q.length] ?? "")) continue;
        const d = Math.abs((i + q.length / 2) / target.length - center);
        if (d < distance) {
          distance = d;
          best = hits;
        }
      }
      best.forEach((v) => related.add(v.key));
      return !!best.length;
    };
    if(gloss?.contextualTranslation){match(gloss.contextualTranslation);continue}
    const pair=alignmentFor.current===rows && granularity==="smart" && !expanded.size?alignment.find(p=>p.id===w.block):undefined;
    const units = pair?.units ?? [];
    const parts = all[side].filter(
      (v) => v.block === w.block && v.utf16Start >= w.utf16Start && v.utf16End <= w.utf16End,
    );
    // Each occurrence has its own anchor even when the entire sentence is selected.
    const matched = parts.map((part) => {
      const center = (part.utf16Start + part.utf16End) / 2 / row[side].length;
      let indexed=false;
      for(const [a,b] of pair?.links??[]){
        const [from,to]=side==="original"?[a,b]:[b,a];
        if(!from.includes(part.index))continue;
        for(const index of to)if(tokens[index]){related.add(tokens[index].key);indexed=true}
      }
      if(indexed)return true;
      for (const u of units) {
        const from = norm(side === "original" ? u.orig : u.trans);
        const sentence = row[side].toLowerCase();
        if (!from) continue;
        for (let i = sentence.indexOf(from); i >= 0; i = sentence.indexOf(from,i+1)) {
          if (/[a-z0-9]/.test(from[0]) && /[a-z0-9]/.test(sentence[i-1] ?? "")) continue;
          if (/[a-z0-9]/.test(from.at(-1)!) && /[a-z0-9]/.test(sentence[i+from.length] ?? "")) continue;
          if (i < part.utf16End && i + from.length > part.utf16Start &&
              match(side === "original" ? u.trans : u.orig, true, center)) return true;
        }
      }
      const hits = local.get(part);
      if (hits?.size) {
        hits.forEach(token => related.add(token.key));
        return true;
      }
      return match(part.text,false,center);
    });
    if (matched.every(Boolean) || (parts.length > 1 && match(w.text))) continue;
    if(omitted&&!gloss)continue;
    if(gloss && [gloss.literalTranslation,...gloss.candidates].some(term=>match(term)))continue;
    const key = JSON.stringify([
      t.id,
      rev.current,
      lang,
      w.block,
      side,
      w.key,
      w.text,
      row[other],
    ]);
    const value = cache.current.get(key);
    if(value)freeResults.push(value);
    if (value === undefined && !gloss && w.text.length<=300 && groups.length<=8) missing.set(key, w.text);
    else if (value && !match(value))
      for (const part of norm(value).split(/[\s-]+/)) {
        if (match(part)) continue;
        if (/^[a-z]{4,}$/.test(part))
          match(part.replace(/(es|s|ed|ing)$/, ""), true);
        else
          for (const v of tokens)
            if (v.text.length >= 2 && part.includes(v.text)) match(v.text);
      }
  }
  useEffect(() => {
    if (!missing.size) return;
    const version = rev.current;
    let live = true;
    const remember=(key:string,value:string)=>{
      if(version!==rev.current)return;
      if(cache.current.size>=128)cache.current.delete(cache.current.keys().next().value!);
      cache.current.set(key,value);
    };
    const timer = setTimeout(async () => {
      const queue = [...missing].values();
      await Promise.all(
        Array.from({ length: Math.min(3, missing.size) }, async () => {
          for (const [key, text] of queue) {
            if (!live) return;
            try {
              let pending = inFlight.current.get(key);
              if (!pending) {
                const destination = side === "original" ? translation : original;
                const auto = /[\u3040-\u30ff]/u.test(destination) ? "ja" :
                  /[\uac00-\ud7af]/u.test(destination) ? "ko" :
                  /\p{Script=Han}/u.test(destination) ? "zh" :
                  /\p{Script=Han}/u.test(text) && /[a-z]/i.test(destination) ? "en" : "auto";
                pending = invoke<string>("translate_text_snippet", {
                  text,
                  targetLang: side === "original" && lang !== "auto" ? lang : auto,
                  useLlm: false,
                }).finally(() => inFlight.current.delete(key));
                inFlight.current.set(key, pending);
              }
              const value = await pending;
              remember(key,value||"");
            } catch {
              remember(key,"");
            }
          }
        }),
      );
      if (live) refreshLinks((v) => v + 1);
    }, 80);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [JSON.stringify([...missing])]);

  useEffect(() => {
    if (!done || !both || strategy!=="llm" || !t.align || !t.ai || !split || granularity!=="smart" || expanded.size || alignmentFor.current===rows || rows.some(r=>!spans[r.original]||!spans[r.translated]))
      return;
    let live = true;
    const pairs=rows.map(row=>({...row,
      src:all.original.filter(w=>w.block===row.id).map(w=>w.text),
      dst:all.translated.filter(w=>w.block===row.id).map(w=>w.text),
    })).filter(p=>p.src.length&&p.dst.length);
    if(!pairs.length)return;
    if(alignmentPending.current?.rows!==rows){
      alignmentPending.current={rows,promise:invoke<AlignedPairDto[]>("align_bilingual_phrases",{pairs})};
    }
    void alignmentPending.current.promise
      .then((r) => {
        if (live && Array.isArray(r)) {alignmentFor.current=rows;align(r);}
      })
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [done, both, split, rows, t.align, t.ai, all, strategy, granularity, expanded, spans]);

  const counterpart=related.size?selectedString(all[other],related):"";
  const phrase=new Set<string>();
  if(chosenWords.length===1 && /^[a-z]/i.test(chosenWords[0].text)){
    for(const target of local.get(chosenWords[0])??[])
      for(const part of local.get(target)??[])phrase.add(part.key);
  }
  const meaning=gloss?.contextualTranslation||counterpart||gloss?.literalTranslation||freeResults.join(" ");
  const detail=gloss?[gloss.phonetic,...gloss.posGloss].filter(Boolean).join(" · ")||(!meaning?"未查到译义":""):
    omitted&&!meaning?(/^(does|did)$/i.test(norm(picked))?"助动词（可能省译）":"冠词（通常省译）"):
    !meaning&&single?senses(single.text).slice(0,3).join("、"):"";
  const has = !!picked || invalid || !!selected.size;
  const selectable = !!blocks.length && !visual;
  const inflight = phase === "ocr" || phase === "translating";
  view.current = { lang, compare, split };

  function stopEdgeScroll() {
    if (edgeRaf.current !== null) {
      cancelAnimationFrame(edgeRaf.current);
      edgeRaf.current = null;
    }
    pointerPos.current = null;
  }

  function clear() {
    lastTap.current = null;
    select(empty());
    highlight("");
    invalidate(false);
    selSnap.current = emptySnap(side);
    pendingRangeMap.current = null;
    open("");
    drag.current = null;
    stopEdgeScroll();
    anchor.current = -1;
    window.getSelection()?.removeAllRanges();
  }

  function closeMenuRestoreFocus() {
    open("");
    const el = menuTrigger.current;
    menuTrigger.current = null;
    el?.focus();
  }

  function toggle(which: string, trigger?: HTMLElement | null) {
    if (menu === which) {
      closeMenuRestoreFocus();
    } else {
      menuTrigger.current =
        trigger ?? (document.activeElement as HTMLElement | null);
      open(which);
    }
  }

  function beginEdit() {
    if (visual || !blocks.length || inflight) return;
    clear();
    segment(false);
    setDrafts(Object.fromEntries(blocks.map((b) => [b.id, b.rawText])));
    setEditing(true);
  }

  async function commitEdit(retranslateAfter: boolean) {
    const nextBlocks = blocks.map((b) => ({
      ...b,
      rawText: drafts[b.id] ?? b.rawText,
    }));
    setEditing(false);
    put(nextBlocks);
    setSpans({});
    completed.current = {};
    try {
      await invoke("update_text_blocks", { id: t.id, blocks: nextBlocks });
    } catch (e) {
      errorOf(e);
    }
    if (retranslateAfter) {
      run(true);
    }
  }

  function toggleCompare() {
    if (!translated || visual) return;
    const nextCompare = !compare;
    const nextBoth = translated && nextCompare && !visual;
    const sideStillVisible =
      nextBoth || (side === "translated" ? translated : !translated);
    if (!sideStillVisible) {
      clear();
    } else {
      open("");
    }
    hold(false);
    remember("compare", nextCompare);
    dual(nextCompare);
  }

  function toggleSplit() {
    const nextSplit = !split;
    open("");
    if (nextSplit) {
      // Plain text -> droplets: preserve current selection ranges across toggle.
      const snap =
        selSnap.current.status === "valid"
          ? selSnap.current
          : captureSelection();
      if (snap.status === "valid" && snap.ranges.length > 0) {
        if (all[snap.side].length > 0) {
          activate(snap.side);
          select(wordsForRanges(all[snap.side], snap.ranges));
        } else {
          pendingRangeMap.current = { side: snap.side, ranges: snap.ranges };
        }
      } else {
        select(empty());
        pendingRangeMap.current = null;
      }
      highlight("");
      invalidate(false);
      window.getSelection()?.removeAllRanges();
    } else {
      // Droplets -> plain text: preserve selected text string so user can copy seamlessly.
      if (selected.size > 0 && picked) {
        const ranges = rangesFromWords(all[side], selected);
        selSnap.current = { status: "valid", side, text: picked, ranges };
        highlight(picked);
        invalidate(false);
      } else {
        selSnap.current = emptySnap(side);
        highlight("");
        invalidate(false);
      }
      select(empty());
      pendingRangeMap.current = null;
      drag.current = null;
      stopEdgeScroll();
    }
    segment(nextSplit);
  }

  function errorOf(e: unknown) {
    if (active.current) warn(String(e));
  }

  async function toggleTop() {
    try {
      await win.setAlwaysOnTop(!top);
      remember("top", !top);
      pin(!top);
    } catch (e) {
      errorOf(e);
    }
  }

  function run(
    translate: boolean,
    target = lang,
    mode = strategy,
    prompt = scene,
    retry = false,
    recheck = false,
  ) {
    setLastMode(translate);
    const version = ++rev.current;
    clear();
    expand(empty());
    undo.current = [];
    cache.current.clear();
    glossCache.current.clear();
    alignmentFor.current=null;
    alignmentPending.current=null;
    align([]);
    hold(false);
    result("");
    request.current++;
    fail("");
    overlay(false);
    render("");

    if (!retry || !translate || mode === "vlm") completed.current = {};
    if (recheck) {
      completed.current = {};
      put([]);
    }
    update({ ...completed.current });
    vision(false);
    phaseTo(translate && !recheck && blocks.length ? "translating" : "ocr");
    language(target);
    choose(mode);
    template(prompt);
    if (translate && phase === "original") dual(true);
    let isVision = false;
    const bad = (e: unknown, clearBlocks = false) => {
      if (rev.current === version) {
        if (clearBlocks) {
          put([]);
          completed.current = {};
          update({});
        } else if (translate && !isVision) {
          update({ ...completed.current });
        }
        phaseTo("error");
        fail(String(e));
        if (isVision || mode === "vlm") {
          update({});
          vision(false);
          if (!clearBlocks) put(blocks);
        }
      }
    };
    if (!translate) {
      void invoke<OcrSelectionResultDto>(
        recheck ? "recheck_text" : "ocr_selection",
        recheck
          ? { id: t.id, revision: version }
          : {
              sessionId: t.id,
              revision: version,
              x: 0,
              y: 0,
              width: t.width,
              height: t.height,
            },
      )
        .then((r) => {
          if (rev.current !== version) return;
          if (!r.blocks.length) bad("未识别到文字", true);
          else {
            put(r.blocks);
            phaseTo("original");
          }
        })
        .catch((e) => bad(e, recheck));
      return;
    }
    const channel = new Channel<TranslateEvent>();
    const text: Record<number, string> = { ...completed.current };
    let ids: number[] = [];
    channel.onmessage = (e) => {
      if (version !== rev.current) return;
      switch (e.type) {
        case "ocrCompleted":
          put(e.blocks);
          ids = e.blocks.map((b) => b.id);
          isVision = e.engineName === "VLM-Vision";
          vision(isVision);
          phaseTo("translating");
          break;
        case "blockDelta":
          text[e.blockId] = (text[e.blockId] || "") + e.delta;
          update({ ...text });
          break;
        case "blockDone":
          if (text[e.blockId]?.trim())
            completed.current[e.blockId] = text[e.blockId];
          break;
        case "error":
          bad(e.message);
          break;
        case "finished":
          if (!ids.length || ids.some((id) => !text[id]?.trim()))
            bad("部分内容未翻译，请重试");
          else phaseTo("done");
      }
    };
    void invoke("translate_selection", {
      sessionId: t.id,
      revision: version,
      completed: retry ? { ...completed.current } : null,
      targetLang: target,
      useVlm: mode === "vlm",
      useLlm: mode === "llm",
      promptTemplateId: prompt,
      onEvent: channel,
    }).catch(bad);
  }

  useEffect(() => {
    active.current = true;
    // Skip re-running OCR/translation when hydrated from a completed backend snapshot (e.g. WebView reload).
    const timer =
      hydratedDone || hydratedOcr
        ? undefined
        : setTimeout(() => run(t.translate), 0);
    void win.setAlwaysOnTop(top).catch(errorOf);
    return () => {
      if (timer !== undefined) clearTimeout(timer);
      if (pulseTimer.current !== undefined)
        window.clearTimeout(pulseTimer.current);
      if (copiedTimer.current !== undefined)
        window.clearTimeout(copiedTimer.current);
      active.current = false;
      stopEdgeScroll();
      rev.current++;
      request.current++;
    };
  }, []);

  useEffect(() => {
    if (!split) return;
    let live = true;
    const missing = Array.from(
      new Set(rows.flatMap((b) => [b.original, b.translated])),
    ).filter((x) => x && !Object.hasOwn(spans, x));
    if (!missing.length) return;
    const timer = setTimeout(
      () => {
        void Promise.all(
          missing.map(
            async (text) =>
              [text, await invoke<Span[]>("spans", { text })] as const,
          ),
        )
          .then((entries) => {
            if (live && entries.length)
              setSpans((prev) => ({ ...prev, ...Object.fromEntries(entries) }));
          })
          .catch(errorOf);
      },
      inflight ? 100 : 0,
    );
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [rows, split, inflight]);

  useEffect(() => {
    if (!picture) return;
    let live = true,
      url = "";
    void invoke<ArrayBuffer>("text_image", { id: t.id })
      .then((bytes) => {
        if (!live) return;
        url = URL.createObjectURL(new Blob([bytes], { type: "image/png" }));
        image(url);
      })
      .catch(errorOf);
    return () => {
      live = false;
      URL.revokeObjectURL(url);
      image("");
    };
  }, [picture]);

  async function exportImage(action: string) {
    const el = img.current;
    if (!el || !el.complete || el.naturalWidth === 0) {
      warn("图片正在加载，请稍候");
      return;
    }
    let pngBase64 = "";
    if (paint) {
      pngBase64 = rendered || translatedImage(el, blocks, tr);
    } else {
      const canvas = document.createElement("canvas");
      canvas.width = el.naturalWidth || t.width;
      canvas.height = el.naturalHeight || t.height;
      canvas.getContext("2d")!.drawImage(el, 0, 0);
      pngBase64 = canvas.toDataURL("image/png");
    }
    if (!pngBase64) {
      warn("图片生成失败，请重试");
      return;
    }
    const sessionId = t.id,
      version = rev.current;
    try {
      if (action === "save") {
        const path = await save({
          defaultPath: "YeahShot.png",
          filters: [{ name: "PNG", extensions: ["png"] }],
        });
        if (!path || !active.current || version !== rev.current) return;
        await invoke("save_annotated_png", {
          sessionId,
          pngBase64,
          customPath: path,
        });
      } else if (action === "pin")
        await invoke("create_pin_window", {
          kind: "image",
          sessionId,
          x: 0,
          y: 0,
          width: t.width,
          height: t.height,
          annotatedPngBase64: pngBase64,
        });
      else await invoke("copy_staged_png", { pngBase64 });
      warn(
        action === "copy" ? "已复制" : action === "save" ? "已保存" : "已贴图",
      );
    } catch (e) {
      errorOf(e);
    }
  }

  async function copy(value?: string) {
    const explicit = value !== undefined;
    let target = value;
    if (!explicit) {
      if (split) {
        if (invalid) return;
        target = selected.size > 0 ? picked : full;
      } else {
        const snap =
          selSnap.current.status !== "none" ? selSnap.current : emptySnap(side);
        if (snap.status === "invalid" || invalid) return;
        target = snap.status === "valid" ? snap.text : full;
      }
    }
    if (!target) return;
    if (!explicit && !has && (inflight || (lastMode && phase === "error"))) {
      return;
    }
    try {
      await invoke("copy_text", { text: target });
      success(true);
      if (copiedTimer.current !== undefined)
        window.clearTimeout(copiedTimer.current);
      copiedTimer.current = window.setTimeout(() => success(false), 1100);
    } catch (e) {
      errorOf(e);
    }
  }

  async function act(action: string, q?: string) {
    const target =
      q !== undefined
        ? q
        : split
          ? picked
          : selSnap.current.status === "valid"
            ? selSnap.current.text
            : picked;
    if (!target || invalid || (!split && selSnap.current.status === "invalid"))
      return;
    const n = ++request.current;
    if (target.length > (action === "搜索" ? 1500 : 12000)) {
      warn("内容过长，请缩小选择范围");
      return;
    }
    try {
      if (action === "搜索") {
        await invoke("open_search_popup", {
          url: "https://cn.bing.com/search?q=" + encodeURIComponent(target),
          title: "搜索",
        });
        return;
      }
      result("处理中…");
      const res =
        action === "解释"
          ? await invoke<string>("explain_text_snippet", {
              snippet: target,
              context: full,
            })
          : await invoke<string>("translate_text_snippet", {
              text: target,
              targetLang: "auto",
              useLlm: false,
            });
      if (n === request.current) result(res);
    } catch (e) {
      if (n === request.current) result(String(e));
    }
  }

  function captureSelection(): SelSnapshot {
    if (split) {
      return selected.size > 0
        ? {
            status: "valid",
            side,
            text: picked,
            ranges: rangesFromWords(all[side], selected),
          }
        : emptySnap(side);
    }
    const s = window.getSelection();
    if (
      !s?.rangeCount ||
      s.isCollapsed ||
      !body.current?.contains(s.anchorNode)
    ) {
      return selSnap.current;
    }
    const range = s.getRangeAt(0);
    const nodes = Array.from(
      body.current.querySelectorAll<HTMLElement>("[data-side]"),
    ).filter((el) => range.intersectsNode(el));
    if (!nodes.length) return selSnap.current;
    const a = nodes[0].dataset.side as Side;
    if (nodes.some((n) => n.dataset.side !== a)) {
      const badSnap: SelSnapshot = {
        status: "invalid",
        side: a,
        text: "",
        ranges: [],
      };
      selSnap.current = badSnap;
      invalidate(true);
      highlight("");
      warn("请在同一侧选择文字");
      return badSnap;
    }
    const ranges: BlockRange[] = [];
    const parts: string[] = [];
    for (const el of nodes) {
      const r = document.createRange();
      r.selectNodeContents(el);
      if (el.contains(range.startContainer))
        r.setStart(range.startContainer, range.startOffset);
      if (el.contains(range.endContainer))
        r.setEnd(range.endContainer, range.endOffset);
      const textPart = r.toString();
      parts.push(textPart);
      const blockId = Number(el.dataset.block || 0);
      if (blockId > 0 && textPart.length > 0) {
        const prefix = document.createRange();
        prefix.selectNodeContents(el);
        prefix.setEnd(r.startContainer, r.startOffset);
        const start = prefix.toString().length;
        ranges.push({ block: blockId, start, end: start + textPart.length });
      }
    }
    const value = parts.join("\n");
    if (!value) return selSnap.current;
    const snap: SelSnapshot = { status: "valid", side: a, text: value, ranges };
    selSnap.current = snap;
    invalidate(false);
    activate(a);
    highlight(value);
    if (a === "original" && phase === "translating" && !compare) hold(true);
    return snap;
  }

  function explode(w: Word, a: Side, base = selected) {
    undo.current.push({ side: a, expanded, selection: base });
    const pos = a + ":" + w.key;
    const next = new Set(expanded);
    next.add(pos);
    const updated = words(
      w.raw,
      w.block,
      displaySpans(w.raw),
      new Set(
        [...next]
          .filter((k) => k.startsWith(a + ":"))
          .map((k) => k.slice(a.length + 1)),
      ),
    );
    const replacement = new Set(base);
    if (replacement.delete(w.key))
      updated
        .filter((v) => v.utf16Start >= w.utf16Start && v.utf16End <= w.utf16End)
        .forEach((v) => replacement.add(v.key));
    expand(next);
    select(replacement);
    anchor.current = -1;
    drag.current = null;
    stopEdgeScroll();
  }

  function startWord(w: Word, a: Side, shift = false, initial = selected) {
    let base = side === a ? initial : empty();
    const list = all[a],
      i = list.indexOf(w);
    const start =
      shift && side === a && anchor.current >= 0 && anchor.current < list.length
        ? anchor.current
        : i;
    activate(a);
    invalidate(false);
    anchor.current = start;
    if (a === "original" && phase === "translating" && !compare) hold(true);
    if (shift) {
      base = new Set(base);
      base.delete(list[start].key);
    }
    drag.current = { side: a, start, base };
    select(
      rangeSelection(
        list.map((v) => v.key),
        start,
        i,
        base,
      ),
    );
  }

  function startEdgeScrollIfNeeded() {
    if (edgeRaf.current !== null) return;
    const step = () => {
      const d = drag.current;
      const p = pointerPos.current;
      const el = body.current;
      if (!d || !p || !el) {
        edgeRaf.current = null;
        return;
      }
      const r = el.getBoundingClientRect();
      const zone = 28;
      let delta = 0;
      if (p.y > r.bottom - zone) {
        delta = Math.min(
          18,
          Math.max(4, Math.round((p.y - (r.bottom - zone)) * 0.5)),
        );
      } else if (p.y < r.top + zone) {
        delta = -Math.min(
          18,
          Math.max(4, Math.round((r.top + zone - p.y) * 0.5)),
        );
      }
      if (delta !== 0) {
        const before = el.scrollTop;
        el.scrollTop += delta;
        if (el.scrollTop !== before) {
          const hit = document.elementFromPoint(
            Math.min(r.right - 8, Math.max(r.left + 8, p.x)),
            Math.min(r.bottom - 6, Math.max(r.top + 6, p.y)),
          );
          const btn = hit?.closest<HTMLButtonElement>("button.rsWord");
          const key = btn?.dataset.word;
          if (key) {
            const list = all[d.side];
            const idx = list.findIndex((w) => w.key === key);
            if (idx >= 0) {
              select(
                rangeSelection(
                  list.map((v) => v.key),
                  d.start,
                  idx,
                  d.base,
                ),
              );
            }
          }
        }
        edgeRaf.current = requestAnimationFrame(step);
      } else {
        edgeRaf.current = null;
      }
    };
    edgeRaf.current = requestAnimationFrame(step);
  }

  function pane(id: number, a: Side, value: string) {
    const chosen = side === a;
    const tokens = all[a].filter((w) => w.block === id);
    return (
      <div
        key={a}
        className={"rsPane " + a}
        data-side={a}
        data-block={id}
      >
        {!split || !tokens.length
          ? value || "…"
          : tokens.map((w) => (
              <button
                key={w.key}
                tabIndex={w === all[a][0] ? 0 : -1}
                data-word={w.key}
                data-block={id}
                className={
                  "rsWord" +
                  (!chosen && related.has(w.key) ? " related" : "") +
                  (/^[\p{P}]$/u.test(w.text) ? " punct" : "")
                }
                aria-pressed={chosen && selected.has(w.key)}
                onKeyDown={(e) => {
                  if (
                    e.key === "ArrowRight" ||
                    e.key === "ArrowLeft" ||
                    e.key === "Home" ||
                    e.key === "End"
                  ) {
                    const nodes = Array.from(
                      body.current!.querySelectorAll<HTMLButtonElement>(
                        '[data-side="' + a + '"] button',
                      ),
                    );
                    const curIdx = nodes.indexOf(e.currentTarget);
                    const targetIdx =
                      e.key === "Home"
                        ? 0
                        : e.key === "End"
                          ? nodes.length - 1
                          : curIdx + (e.key === "ArrowRight" ? 1 : -1);
                    const targetNode = nodes[targetIdx];
                    if (targetNode) {
                      targetNode.focus();
                      if (e.shiftKey) {
                        const list = all[a];
                        const wTarget = list.find(
                          (item) => item.key === targetNode.dataset.word,
                        );
                        if (wTarget) {
                          startWord(wTarget, a, true);
                          drag.current = null;
                        }
                      }
                    }
                    e.preventDefault();
                  }
                }}
                onMouseDown={(e) => {
                  if (e.button !== 0) return;
                  e.preventDefault();
                  const prev = lastTap.current;
                  if (
                    prev && e.detail === 2 && !e.shiftKey &&
                    chosen &&
                    prev.word.key === w.key &&
                    performance.now() - prev.time < 350
                  ) {
                    // Commit a double click only on release. The second press
                    // may instead be the beginning of a continuous drag.
                    lastTap.current = { ...prev, double: true, x: e.clientX, y: e.clientY };
                    pointerPos.current = { x: e.clientX, y: e.clientY };
                    startWord(w, a, false, prev.selected);
                    return;
                  }
                  lastTap.current = {
                    word: w,
                    time: performance.now(),
                    x: e.clientX, y: e.clientY,
                    selected: chosen ? selected : empty(),
                  };
                  pointerPos.current = { x: e.clientX, y: e.clientY };
                  startWord(w, a, e.shiftKey);
                }}
                onMouseEnter={() => {
                  const d = drag.current;
                  if (d?.side === a) {
                    if (lastTap.current?.word.key !== w.key) lastTap.current = null;
                    select(
                      rangeSelection(
                        all[a].map((v) => v.key),
                        d.start,
                        all[a].indexOf(w),
                        d.base,
                      ),
                    );
                  }
                }}
                onClick={(e) => {
                  if (e.detail === 0) {
                    startWord(w, a, e.shiftKey);
                    drag.current = null;
                    stopEdgeScroll();
                  }
                }}
                onContextMenu={() => {
                  if (!chosen || !selected.has(w.key)) {
                    activate(a);
                    select(new Set([w.key]));
                  }
                }}
              >
                {w.text}
              </button>
            ))}
      </div>
    );
  }

  useEffect(() => {
    const onWinMouseMove = (e: MouseEvent) => {
      if (!drag.current) return;
      const tap = lastTap.current;
      if (tap && Math.hypot(e.clientX - tap.x, e.clientY - tap.y) > 5) lastTap.current = null;
      pointerPos.current = { x: e.clientX, y: e.clientY };
      startEdgeScrollIfNeeded();
    };
    const stop = (e: MouseEvent) => {
      if (drag.current) {
        const tap = lastTap.current;
        if (tap?.double) {
          lastTap.current = null;
          if (Math.hypot(e.clientX - tap.x, e.clientY - tap.y) <= 5) {
            explode(tap.word, drag.current.side, tap.selected);
            return;
          }
        }
        drag.current = null;
        stopEdgeScroll();
      } else if (!split) {
        captureSelection();
      }
    };
    const onBlur = () => {
      lastTap.current = null;
      drag.current = null;
      stopEdgeScroll();
    };
    function key(e: KeyboardEvent) {
      if (
        e.isComposing ||
        blocked ||
        (e.target as HTMLElement)?.closest(
          "input,textarea,select,[contenteditable=true]",
        )
      )
        return;
      if (
        e.ctrlKey &&
        e.code === "KeyC" &&
        window
          .getSelection()
          ?.anchorNode?.parentElement?.closest(".rsCard,.rsPopover")
      )
        return;
      if (e.ctrlKey && e.code === "KeyZ" && split && undo.current.length) {
        const q = undo.current.pop()!;
        expand(q.expanded);
        activate(q.side);
        select(q.selection);
      } else if (e.key === "Escape") {
        if (menu) closeMenuRestoreFocus();
        else if (editing) setEditing(false);
        else if (card) {
          request.current++;
          result("");
        } else if (has) clear();
        else if (picture) show(false);
        else void close();
      } else if (e.ctrlKey && e.code === "KeyC") {
        const snap = captureSelection();
        if (snap.status === "invalid") {
          e.preventDefault();
          return;
        }
        if (snap.status === "valid") {
          void copy(snap.text);
        } else if (!invalid && !inflight && !(lastMode && phase === "error")) {
          void copy(full);
        }
      } else if (e.ctrlKey && e.code === "KeyD") toggleSplit();
      else if (e.ctrlKey && e.shiftKey && e.code === "KeyB") toggleCompare();
      else if (e.ctrlKey && e.shiftKey && e.code === "KeyI") show(!picture);
      else if (e.ctrlKey && e.code === "KeyA") {
        const a = both ? side : done && !keepSource ? "translated" : "original";
        activate(a);
        if (split) {
          select(new Set(all[a].map((w) => w.key)));
        } else {
          const allText = a === "original" ? original : translation;
          const fullRanges = rows
            .filter((r) => r[a].length > 0)
            .map((r) => ({ block: r.id, start: 0, end: r[a].length }));
          selSnap.current = allText
            ? { status: "valid", side: a, text: allText, ranges: fullRanges }
            : emptySnap(a);
          highlight(allText);
          if (!both && body.current) {
            const r = document.createRange();
            r.selectNodeContents(body.current);
            const s = window.getSelection();
            s?.removeAllRanges();
            s?.addRange(r);
          }
        }
      } else return;
      e.preventDefault();
    }
    window.addEventListener("mousemove", onWinMouseMove);
    window.addEventListener("mouseup", stop);
    window.addEventListener("blur", onBlur);
    window.addEventListener("keydown", key);
    return () => {
      window.removeEventListener("mousemove", onWinMouseMove);
      window.removeEventListener("mouseup", stop);
      window.removeEventListener("blur", onBlur);
      window.removeEventListener("keydown", key);
    };
  });

  async function sendToBoard(overrideText?: string) {
    const primary = (
      overrideText ?? (done && translation.trim() ? translation : original)
    ).trim();
    if (!primary) return;
    const isBilingual = !overrideText && done && translation.trim() && original.trim();
    try {
      await invoke("add_text_to_board", {
        text: primary,
        secondary: isBilingual ? original.trim() : null,
        style: isBilingual ? "translate" : "note",
        sourceLabel: isBilingual ? "大爆炸双语" : "文字提取",
        anchorX: null,
        anchorY: null,
      });
      warn("已加入画板");
    } catch (e) {
      errorOf(e);
    }
  }

  const more: Choice[] = [
    ...(narrow ? [["置顶" + (top ? " ✓" : ""), toggleTop] as Choice] : []),
    ["加入画板", () => void sendToBoard(), !full || inflight],
    ...(["搜索", "解释"] as const).flatMap((action) =>
      both
        ? ([
            [action + "原文", () => act(action, original)],
            [action + "译文", () => act(action, translation), !done],
          ] as Choice[])
        : ([
            [action + "全文", () => act(action, full), !full || inflight],
          ] as Choice[]),
    ),
    ["复制原文", () => copy(original), !selectable],
    ["复制译文", () => copy(translation), !done],
    ["复制双语", () => copy(bilingual), !done || visual],
    ["编辑原文", beginEdit, !selectable || inflight || editing],
    ...(split
      ? ([
          [
            "分词：智能" + (granularity === "smart" ? " ✓" : ""),
            () => {
              clear();
              setGranularity("smart");
            },
          ],
          [
            "分词：按字" + (granularity === "char" ? " ✓" : ""),
            () => {
              clear();
              setGranularity("char");
            },
          ],
          [
            "分词：按行" + (granularity === "line" ? " ✓" : ""),
            () => {
              clear();
              setGranularity("line");
            },
          ],
        ] as Choice[])
      : []),
    [
      "重新识别",
      () => run(false, lang, "normal", scene, false, true),
      inflight,
    ],
    [
      "重新截图",
      () =>
        void invoke("start_capture", {
          mode: translated ? "translate" : "screenshot",
        }).catch(errorOf),
    ],
  ];
  const strategies: Choice[] = [
    ["普通翻译", () => run(true, lang, "normal")],
    ["AI 精翻", () => run(true, lang, "llm")],
    ["视觉翻译 · 发送选区图片", () => run(true, lang, "vlm")],
    ...(strategy !== "normal"
      ? PROMPT_TEMPLATES.map(
          (p) =>
            [
              p.shortName + (scene === p.id ? " ✓" : ""),
              () => {
                if (scene !== p.id) run(true, lang, strategy, p.id);
              },
            ] as Choice,
        )
      : [["场景仅适用于 AI 或视觉翻译", () => {}, true] as Choice]),
  ];
  const word = all[side].find((w) => selected.has(w.key));
  const actions: Choice[] = [
    ["解释", () => act("解释")],
    ["翻译", () => act("翻译")],
    ["搜索", () => act("搜索")],
  ];
  const ctx: Choice[] = [
    [
      "复制",
      () => copy(),
      invalid || (!has && (inflight || (lastMode && phase === "error"))),
    ],
    ...(both && done && split && related.size
      ? [
          [
            "复制双语",
            () => {
              const other = selectedString(
                all[side === "original" ? "translated" : "original"],
                related,
              );
              return copy(
                side === "original"
                  ? picked + "\n" + other
                  : other + "\n" + picked,
              );
            },
          ] as Choice,
        ]
      : []),
    ...(word && selected.size === 1
      ? [["拆分为单字", () => explode(word, side)] as Choice]
      : []),
    ...(has && !invalid ? actions : []),
    [
      "加入画板",
      () => void sendToBoard(has && !invalid ? picked || undefined : undefined),
      invalid || (!full && !has) || inflight,
    ],
  ];
  function popup(name: string, items: Choice[]) {
    return menu === name ? (
      <Menu
        onClose={closeMenuRestoreFocus}
        items={items.map(([label, fn, d]) => [
          label,
          () => {
            open("");
            fn();
          },
          d,
        ])}
      />
    ) : null;
  }
  return (
    <div
      className="rsLayout glass-surface"
      data-tier={t.glassTier ?? "L2"}
      onMouseDown={(e) => {
        const node = e.target as HTMLElement;
        if (!node.closest(".rsMenu,.rsPopover,[aria-expanded]")) open("");
        if (node.closest("button") && has) e.preventDefault();
      }}
    >
      <header>
        <button
          title="截图"
          aria-pressed={picture}
          onClick={() => show(!picture)}
        >
          <Photo />
          <span>截图</span>
        </button>
        {translated && (
          <>
            <div className="relative">
              <button
                aria-expanded={menu === "language"}
                title="翻译语言"
                onClick={() => toggle("language")}
              >
                {langs[lang] || lang}
                <ChevronDown />
              </button>
              {popup(
                "language",
                Object.entries(langs).map(([id, label]) => [
                  label,
                  () => {
                    if (id !== lang) run(true, id);
                  },
                ]),
              )}
            </div>
            {!visual && (
              <button
                title="对照"
                aria-pressed={compare}
                onClick={toggleCompare}
              >
                <Columns2 />
                <span>对照</span>
              </button>
            )}
          </>
        )}
        <div className="drag" data-tauri-drag-region="true" />
        <button
          className="wide"
          title="置顶"
          aria-pressed={top}
          onClick={toggleTop}
        >
          <Pin />
        </button>
        <div className="relative">
          <button
            title="更多"
            aria-expanded={menu === "more"}
            onClick={() => toggle("more")}
          >
            <Ellipsis />
          </button>
          {popup("more", more)}
        </div>
        <button title="关闭" onClick={() => close()}>
          <X />
        </button>
      </header>
      {t.parent && (
        <button className="rsBack" onClick={() => close("resume")}>
          返回上层截图
        </button>
      )}
      {editing && (
        <div className="rsEditBar" role="region" aria-label="编辑原文">
          <span>正在修正识别原文</span>
          <div>
            <button onClick={() => setEditing(false)}>取消</button>
            <button onClick={() => void commitEdit(false)}>完成</button>
            <button className="main" onClick={() => void commitEdit(true)}>
              保存并重译
            </button>
          </div>
        </div>
      )}
      {picture && (
        <ScreenshotPreview
          src={src}
          rendered={rendered}
          paint={paint}
          zoom={zoom}
          done={done}
          visual={visual}
          taskWidth={t.width}
          taskHeight={t.height}
          blocks={blocks}
          translations={tr}
          hoveredBlock={hoveredBlock}
          imgRef={img}
          onToggleZoom={() => magnify(!zoom)}
          onRenderTranslated={render}
          onTogglePaint={() => overlay(!paint)}
          onExport={(action) => void exportImage(action)}
          onHoverBlock={setHoveredBlock}
          onJumpToBlock={(id) => {
            const el = body.current?.querySelector<HTMLElement>(
              'article[data-para-id="' + id + '"]',
            );
            el?.scrollIntoView({ behavior: "smooth", block: "nearest" });
            setPulsedBlock(id);
            if (pulseTimer.current !== undefined)
              window.clearTimeout(pulseTimer.current);
            pulseTimer.current = window.setTimeout(
              () => setPulsedBlock(null),
              1200,
            );
          }}
        />
      )}
      <div
        ref={body}
        className={
          "rsBody" + (split ? " droplets" : "") + (both ? " both" : "")
        }
        onMouseDown={(e) => {
          if (e.button === 0 && !(e.target as HTMLElement).closest("button")) {
            clear();
            if (
              phase === "translating" &&
              !compare &&
              (e.target as HTMLElement).closest(".original")
            )
              hold(true);
          }
        }}
        onMouseUp={() => {
          captureSelection();
        }}
        onKeyUp={() => {
          captureSelection();
        }}
        onContextMenu={(e) => {
          e.preventDefault();
          captureSelection();
          locate({
            left: Math.min(e.clientX, innerWidth - 186),
            top: Math.min(e.clientY, innerHeight - 210),
          });
          open("context");
        }}
      >
        {phase === "ocr" && !blocks.length && (
          <div className="rsEmpty">
            <LoaderCircle className="animate-spin" />
            识别中…
          </div>
        )}
        {keepSource && done && (
          <button
            onClick={() => {
              clear();
              hold(false);
            }}
          >
            查看译文
          </button>
        )}
        {both && (
          <div className="rsHead">
            <span>原文</span>
            <span>译文</span>
          </div>
        )}
        {rows.map((b) => (
          <article
            key={b.id}
            data-para-id={b.id}
            className={
              pulsedBlock === b.id
                ? "pulsed"
                : hoveredBlock === b.id
                  ? "spotlit"
                  : undefined
            }
            onMouseEnter={() => {
              if (picture && !visual) setHoveredBlock(b.id);
            }}
            onMouseLeave={() => {
              if (hoveredBlock === b.id) setHoveredBlock(null);
            }}
          >
            {editing && !visual ? (
              <textarea
                className="rsEditArea"
                aria-label={"编辑第 " + b.id + " 段原文"}
                value={drafts[b.id] ?? b.original}
                rows={Math.max(
                  2,
                  (drafts[b.id] ?? b.original).split("\n").length,
                )}
                onChange={(e) =>
                  setDrafts((prev) => ({ ...prev, [b.id]: e.target.value }))
                }
                onKeyDown={(e) => {
                  if (e.key === "Escape") {
                    e.stopPropagation();
                    setEditing(false);
                  }
                }}
              />
            ) : (
              (!translated || both || keepSource || (!done && !b.translated)) &&
              !visual &&
              pane(b.id, "original", b.original)
            )}
            {translated &&
              !keepSource &&
              (both || b.translated || visual) &&
              pane(b.id, "translated", b.translated)}
          </article>
        ))}
        {phase === "error" && (
          <div className="rsError" role="alert">
            <p>{error}</p>
            {/配置|API Key/.test(error) && (
              <button
                onClick={() =>
                  void invoke("show_settings_window").catch(errorOf)
                }
              >
                打开设置
              </button>
            )}
            <button
              onClick={() =>
                run(lastMode, lang, strategy, scene, true, !lastMode)
              }
            >
              {lastMode && Object.keys(completed.current).length > 0
                ? "重试失败段"
                : "重试"}
            </button>
            <button
              onClick={() =>
                void invoke("start_capture", {
                  mode: t.translate ? "translate" : "screenshot",
                }).catch(errorOf)
              }
            >
              重新截图
            </button>
            <button onClick={() => run(true, lang, "vlm")}>
              视觉翻译 · 发送选区图片
            </button>
          </div>
        )}
      </div>
      {card && (
        <section className="rsCard">
          <button
            title="关闭解释"
            onClick={() => {
              request.current++;
              result("");
            }}
          >
            <X />
          </button>
          <button onClick={() => copy(card)}>复制</button>
          {card}
        </section>
      )}
      {menu === "context" && (
        <div style={{ position: "fixed", ...point, zIndex: 8 }}>
          {popup("context", ctx)}
        </div>
      )}
      {both&&done&&split&&selected.size>0&&picked&&!picture&&!editing&&(
        <GlossBar source={picked} meaning={meaning} detail={detail}
          pending={!!queryKey&&querying===queryKey || !!missing.size&&!meaning&&!detail}
          lookup={single&&single.text.length<=120&&!gloss?.contextualTranslation&&!gloss?.literalTranslation?lookup:undefined}
          expand={phrase.size>1?{label:selectedString(all[side],phrase),apply:()=>select(phrase)}:undefined}
          copy={copy}/>
      )}
      <footer>
        {has ? (
          <>
            <button title="取消选择" onClick={clear}>
              <X />
            </button>
            <button
              aria-expanded={menu === "preview"}
              onClick={() => toggle("preview")}
            >
              {invalid
                ? "重新选择"
                : split
                  ? "已选 " + selectionLabel
                  : "已选 " + graphemeCount(picked) + " 字"}
            </button>
            {menu === "preview" && !invalid && (
              <div className="rsPopover">{picked}</div>
            )}
            <div className="grow" />
            <div className="relative small">
              <button
                aria-expanded={menu === "actions"}
                onClick={() => toggle("actions")}
              >
                <Ellipsis />
              </button>
              {popup("actions", actions.slice(0, 2))}
            </div>
            {actions.map(([name, fn], i) => (
              <button
                key={name}
                className={i < 2 ? "wide" : ""}
                disabled={invalid}
                onClick={fn}
              >
                {name}
              </button>
            ))}
          </>
        ) : (
          <>
            <div className="relative">
              <button
                aria-pressed={split}
                disabled={!blocks.length || editing}
                title="切换水滴分词（右键切换粒度）"
                onClick={toggleSplit}
                onContextMenu={(e) => {
                  if (!blocks.length || editing) return;
                  e.preventDefault();
                  if (!split) segment(true);
                  toggle("granularity", e.currentTarget);
                }}
              >
                <Scissors />
                分词
              </button>
              {popup("granularity", [
                [
                  "智能分词" + (granularity === "smart" ? " ✓" : ""),
                  () => {
                    clear();
                    setGranularity("smart");
                  },
                ],
                [
                  "按字拆分" + (granularity === "char" ? " ✓" : ""),
                  () => {
                    clear();
                    setGranularity("char");
                  },
                ],
                [
                  "按行选择" + (granularity === "line" ? " ✓" : ""),
                  () => {
                    clear();
                    setGranularity("line");
                  },
                ],
              ])}
            </div>
            {phase === "translating" && (
              <span className="rsStatus">翻译中…</span>
            )}
            <div className="grow" />
            <div className="relative rsStrategy">
              <button
                disabled={inflight || !blocks.length}
                onClick={() => run(true)}
              >
                {done || phase === "translating" ? "重译" : "翻译"}
              </button>
              <button
                aria-expanded={menu === "strategy"}
                title="翻译选项"
                onClick={() => toggle("strategy")}
              >
                <ChevronDown />
              </button>
              {popup("strategy", strategies)}
            </div>
          </>
        )}
        <button
          className="main glass-btn-sky"
          disabled={
            invalid ||
            (!has &&
              (inflight ||
                !full ||
                (visual && !done) ||
                (lastMode && phase === "error")))
          }
          onClick={() => copy()}
        >
          {copied ? <Check /> : <Copy />}
          {copied ? "已复制" : "复制"}
        </button>
      </footer>
    </div>
  );
}
