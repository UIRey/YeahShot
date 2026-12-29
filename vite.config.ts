import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import fs from "fs";
import { resolve } from "path";

// Workaround for VMware Shared Folders (HGFS) where:
// 1) fs.realpathSync.native maps Z:\ to \\vmware-host\Shared Folders\
// 2) fs.watch throws EISDIR on HGFS files (requires chokidar usePolling: true)
let isVmShare = false;
const origRealpathNative = fs.realpathSync.native;
if (typeof origRealpathNative === "function") {
  const cwd = process.cwd();
  try {
    const nativeCwd = origRealpathNative(cwd);
    if (nativeCwd.startsWith("\\\\vmware-host\\Shared Folders\\") && /^[A-Za-z]:\\/.test(cwd)) {
      isVmShare = true;
      const drivePrefix = cwd.slice(0, 3);
      const uncPrefix = "\\\\vmware-host\\Shared Folders\\";
      fs.realpathSync.native = ((p: fs.PathLike, options?: fs.EncodingOption) => {
        const res = origRealpathNative(p, options as never);
        if (typeof res === "string" && res.startsWith(uncPrefix)) {
          return drivePrefix + res.slice(uncPrefix.length);
        }
        return res;
      }) as typeof fs.realpathSync.native;
    }
  } catch {
    // ignore on non-VMware filesystems
  }
}

const host = process.env.TAURI_DEV_HOST;

export default defineConfig({
  plugins: [react(), tailwindcss()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1421,
        }
      : undefined,
    watch: {
      usePolling: isVmShare,
      interval: 300,
      ignored: ["**/src-tauri/**", "**/node_modules/**"],
    },
  },
  resolve: {
    preserveSymlinks: true,
    alias: {
      "@": resolve(process.cwd(), "src"),
    },
  },
  build: {
    rollupOptions: {
      input: {
        tray:resolve(process.cwd(),"tray.html"),clipboard:resolve(process.cwd(),"clipboard.html"),
        main: resolve(process.cwd(), "index.html"),
        overlay: resolve(process.cwd(), "overlay.html"),
        pin: resolve(process.cwd(), "pin.html"),
        stitch_frame: resolve(process.cwd(), "stitch_frame.html"),
        stitch_hud: resolve(process.cwd(), "stitch_hud.html"),
        gif_frame: resolve(process.cwd(), "gif_frame.html"),
        gif_hud: resolve(process.cwd(), "gif_hud.html"),
        staged: resolve(process.cwd(), "staged.html"),
        matting: resolve(process.cwd(),"matting.html"),
        text_float: resolve(process.cwd(), "text_float.html"),
      },
    },
  },
});
