import "@/lib/appearance";
import { FloatingGlass } from "@/components/glass/FloatingGlass";
import { createRoot } from "react-dom/client";
import "@/styles/index.css";
import { ClipboardPanel } from "@/components/clipboard/ClipboardPanel";
import { useCaptureHotkeys } from "@/lib/useCaptureHotkeys";

function ClipboardPopupApp() {
  useCaptureHotkeys();
  return (
    <>
      <FloatingGlass />
      <main
        className="ys-hud-shell h-screen p-3 rounded-2xl"
        style={{ backgroundColor: "rgba(32,33,35,.96)" }}
      >
        <ClipboardPanel quick />
      </main>
    </>
  );
}

createRoot(document.getElementById("root")!).render(<ClipboardPopupApp />);
