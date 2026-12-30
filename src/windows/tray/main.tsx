import "@/lib/appearance";
import { useCaptureHotkeys } from "@/lib/useCaptureHotkeys";
import { FloatingGlass } from "@/components/glass/FloatingGlass";
import { useEffect, useState, useLayoutEffect, useRef } from "react";
import { createRoot } from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import {
  Scissors,
  Languages,
  ScanText,
  Clipboard,
  Pipette,
  Timer,History, LayoutGrid,FolderOpen, Settings, Power, EyeOff, Layers,
} from "lucide-react";
import "@/styles/index.css";

type Snapshot = {
  private: boolean;
  gif: boolean;
  tracing?: boolean;
  pins: boolean;
  hidden: boolean;
  boardCount?: number;
  keys: Record<string, string>;
};
function TrayMenuApp() {
  const [s, set] = useState<Snapshot>({
    private: false,
    gif: false,
    pins: false,
    hidden: false,
    keys: {},
  });
  const body=useRef<HTMLElement>(null);
  const [n, tick] = useState(3);
  const countdown = getCurrentWebviewWindow().label === "countdown";
  useCaptureHotkeys(countdown);
  const run = async (action: string) => {
    const value = await invoke<Snapshot>("panel_action", { action });
    if (value) set(value);
  };
  useEffect(() => {
    if (countdown) {
      const event = listen<number>("tick", (e) => tick(e.payload));
      return () => {
        void event.then((f) => f());
      };
    }
    const esc = (e: KeyboardEvent) => {
      if (e.key === "Escape") void run("close");
    };
    window.addEventListener("keydown", esc);
    const events = ["tray-menu-state", "settings-updated"].map((name) =>
      listen(name, () => run("state")),
    );
    void run("state");
    return () => {
      events.forEach((p) => void p.then((f) => f()));
      window.removeEventListener("keydown", esc);
    };
  }, []);
  useLayoutEffect(()=>{
    const node=body.current;
    if(!node||!Object.keys(s.keys).length)return;
    const measure=()=>void invoke("tray_height",{height:Math.ceil(node.getBoundingClientRect().height)});
    measure();
    const observer=new ResizeObserver(measure);
    observer.observe(node);
    return ()=>observer.disconnect()
  },[s]);
  if (countdown)
    return (
      <div className="ys-hud-shell grid place-items-center bg-slate-950/95 text-sky-300 text-3xl rounded-2xl h-screen">
        {n}
      </div>
    );
  const actions = [
    ["screenshot", "截图", Scissors, "screenshotCapture"],
    ["translate", "截屏翻译", Languages, "translateCapture"],
    ["ocr", "提取文字", ScanText, "OCR"],
    ["workbench", "翻译剪贴板", Clipboard, "clipboardTranslate"],
    ["color_picker", "屏幕取色", Pipette, "colorPicker"],
    ["delay", "延时截图", Timer, "3s"],
  ] as const;
  const row=(bottom=false)=>{
    const items=bottom?[
      ["folder","截图目录",FolderOpen],["general","偏好设置",Settings],["quit","退出",Power]
    ] as const:[
      ["history","历史记录",History],["home","工作台",LayoutGrid],["clipboard","剪贴板",Clipboard]
    ] as const;
    return <div className="grid grid-cols-3 gap-1.5">{items.map(([key,label,Icon])=>
      <button key={key} onClick={()=>run(key)} className={"flex items-center justify-center gap-1 whitespace-nowrap border border-white/10 text-xs transition active:bg-sky-500/25 "+(bottom?"h-8 bg-white/[.045] text-slate-200 ":"h-[34px] bg-white/[.085] ")+(key==="quit"?"hover:text-red-300":"")}>
        <Icon size={bottom?13:14} strokeWidth={1.85}/>{label}
      </button>)}</div>
  }
  return (
    <main ref={body} className="ys-hud-shell tray-card flex flex-col gap-2 p-2.5 text-xs text-slate-100 [&_button]:rounded-[10px] [&_button:hover]:bg-white/10 [&_button]:outline-none [&_button:focus-visible]:ring-2 [&_button:focus-visible]:ring-sky-400/70">
      <header className="flex items-center gap-[9px] mt-0.5 mb-0.5">
        <img src={new URL("../../../src-tauri/icons/128x128.png",import.meta.url).href} alt="" className="ys-logo-dark size-[34px]"/>
        <img src={new URL("../../../src-tauri/icons/128x128-light.png",import.meta.url).href} alt="" className="ys-logo-light size-[34px]"/>
        <div className="flex-1"><strong className="text-[15px] font-semibold leading-5">YeahShot</strong>
          <div className="text-slate-300 text-[11px] whitespace-nowrap">{s.private?"无痕模式 · 不留记录":"就绪"}</div>
        </div>
        <button className="h-8 w-[90px] bg-sky-500/25 border border-sky-300/35 text-sky-100 font-medium" onClick={()=>run("canvas")}>打开主界面</button>
      </header>
      <div className="grid grid-cols-3 gap-1.5">
        {actions.map(([k, v, Icon, key]) => (
          <button
            className="flex flex-col items-center gap-0.5 py-1.5 bg-white/5 border border-white/10"
            key={k}
            onClick={() => run(k)}
          >
            <Icon className="text-sky-300" size={18} />
            {v}
            <small className="text-slate-300">
              {s.keys[key] ?? (["3s", "OCR"].includes(key) ? key : "—")}
            </small>
          </button>
        ))}
      </div>
      {row()}
      <button
        className="flex h-8 items-center gap-2 border border-white/10 bg-white/[.065] px-2.5 text-xs"
        onClick={() => run("board")}
      >
        <Layers size={14} className="text-sky-300" />
        <span>画板</span>
        {!!s.boardCount && (
          <span className="rounded bg-sky-500/25 px-1.5 py-0.5 font-mono text-[10px] text-sky-200">
            {s.boardCount}
          </span>
        )}
        <small className="ml-auto text-slate-300">{s.keys.boardToggle || "Alt+B"}</small>
      </button>
      {s.tracing && <button onClick={()=>run("board-restore")}>恢复画板交互</button>}
      {s.gif && (
        <div className="flex justify-around h-8 rounded-[10px] bg-white/5">
          <button onClick={() => run("gif-controls")}>找回并暂停</button>
          <button className="text-red-300" onClick={() => run("gif")}>停止 GIF 录制</button>
        </div>
      )}
      {s.pins && (
        <div className="flex justify-around h-8 rounded-[10px] bg-white/5">
          <button onClick={() => run("pins")}>
            {s.hidden ? "显示" : "隐藏"}全部贴图
          </button>
          <button onClick={() => run("restore")}>恢复交互</button>
        </div>
      )}
      <button
        role="switch"
        aria-checked={s.private}
        className="flex items-center gap-2 py-1.5 px-1.5 border-y border-white/10"
        onClick={() => run("private")}
      >
        <EyeOff size={15}/>无痕模式
        <span
          className={
            "ml-auto w-[38px] h-5 rounded-full p-0.5 " +
            (s.private ? "bg-sky-500" : "bg-white/25")
          }
        >
          <i
            className={
              "block size-4 rounded-full bg-white shadow transition " +
              (s.private ? "translate-x-[18px]" : "")
            }
          />
        </span>
      </button>
      {row(true)}
    </main>
  );
}
createRoot(document.getElementById("root")!).render(
  <>
    {getCurrentWebviewWindow().label !== "countdown" && <FloatingGlass />}
    <TrayMenuApp />
  </>,
);
