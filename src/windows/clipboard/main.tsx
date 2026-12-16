import { FloatingGlass } from "@/components/glass/FloatingGlass";
import { createRoot } from "react-dom/client";
import "@/styles/index.css";
import { ClipboardPanel } from "@/components/clipboard/ClipboardPanel";
createRoot(document.getElementById("root")!).render(
  <>
    <FloatingGlass />
    <main
      className="ys-hud-shell h-screen p-3 rounded-2xl"
      style={{ backgroundColor: "rgba(10,18,34,.96)" }}
    >
      <ClipboardPanel quick />
    </main>
  </>,
);
