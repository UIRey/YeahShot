import "@/lib/appearance";
import "@/styles/index.css";
import { createRoot } from "react-dom/client";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useCaptureHotkeys } from "@/lib/useCaptureHotkeys";
import { MattingEditor } from "./MattingEditor";

function App() {
  useCaptureHotkeys();
  const win = getCurrentWindow();
  return <MattingEditor onClose={() => void win.close()} onPin={(value) => win.setAlwaysOnTop(value)} />;
}
createRoot(document.getElementById("root")!).render(<App />);
