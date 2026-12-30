// Universal HTML5 Drag-and-Drop extraction for the Infinite Board.
// Supports local files, local folders (via webkitGetAsEntry), webpage images (<img> / data: / http(s)),
// webpage links, and dragged plain/code text from browsers, editors, and desktop apps.

export type BoardDropPayload =
  | { type: "media"; name?: string; mime?: string; base64: string }
  | { type: "url"; url: string; referer?: string; alt?: string }
  | { type: "text"; text: string; sourceLabel?: string };

const MAX_FOLDER_DEPTH = 2;
const MAX_FILES_PER_DROP = 24;
const MAX_MEDIA_BYTES = 40 * 1024 * 1024;
const MAX_TEXT_BYTES = 512 * 1024;

const IMAGE_EXT_RE = /\.(png|jpe?g|webp|bmp|gif|svg)$/i;
const TEXT_EXT_RE = /\.(txt|md|markdown|json|log|csv|ts|tsx|js|jsx|py|rs|css|html|xml|yaml|yml)$/i;

interface CapturedDropSync {
  entries: FileSystemEntry[];
  files: File[];
  html: string;
  uriList: string;
  plainText: string;
}

/**
 * MUST be called synchronously inside the DOM `drop` event handler before any `await`,
 * because Chromium clears `DataTransfer` items once the event dispatch turn ends.
 */
export function captureDataTransferSync(dt: DataTransfer): CapturedDropSync {
  const entries: FileSystemEntry[] = [];
  if (dt.items && dt.items.length > 0) {
    for (let i = 0; i < dt.items.length; i++) {
      const it = dt.items[i];
      if (it.kind === "file") {
        const entry =
          typeof it.webkitGetAsEntry === "function" ? it.webkitGetAsEntry() : null;
        if (entry) entries.push(entry);
      }
    }
  }
  const files = dt.files ? Array.from(dt.files) : [];
  let html = "";
  let uriList = "";
  let plainText = "";
  try {
    html = dt.getData("text/html") || "";
  } catch {
    // ignore
  }
  try {
    uriList = dt.getData("text/uri-list") || "";
  } catch {
    // ignore
  }
  try {
    plainText = dt.getData("text/plain") || "";
  } catch {
    // ignore
  }
  return { entries, files, html, uriList, plainText };
}

function fileBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const data = String(reader.result);
      resolve(data.slice(data.indexOf(",") + 1));
    };
    reader.onerror = reader.onabort = () => reject(new Error("无法读取文件"));
    reader.readAsDataURL(file);
  });
}

async function rasterizeSvgToPngBase64(svgTextOrDataUrl: string): Promise<string | null> {
  return new Promise((resolve) => {
    const img = new Image();
    img.onload = () => {
      const natW = img.naturalWidth || 512;
      const natH = img.naturalHeight || 512;
      const scale = Math.min(2, 1600 / Math.max(natW, natH, 1));
      const w = Math.max(16, Math.round(natW * scale));
      const h = Math.max(16, Math.round(natH * scale));
      const cv = document.createElement("canvas");
      cv.width = w;
      cv.height = h;
      const ctx = cv.getContext("2d");
      if (!ctx) {
        resolve(null);
        return;
      }
      ctx.drawImage(img, 0, 0, w, h);
      const dataUrl = cv.toDataURL("image/png");
      resolve(dataUrl.split(",")[1] || null);
    };
    img.onerror = () => resolve(null);
    if (svgTextOrDataUrl.startsWith("data:")) {
      img.src = svgTextOrDataUrl;
    } else {
      const blob = new Blob([svgTextOrDataUrl], { type: "image/svg+xml;charset=utf-8" });
      const url = URL.createObjectURL(blob);
      const prevLoad = img.onload;
      const prevErr = img.onerror;
      img.onload = (ev) => {
        URL.revokeObjectURL(url);
        if (typeof prevLoad === "function") prevLoad.call(img, ev);
      };
      img.onerror = (ev) => {
        URL.revokeObjectURL(url);
        if (typeof prevErr === "function") prevErr.call(img, ev);
      };
      img.src = url;
    }
  });
}

function readEntryFile(entry: FileSystemFileEntry): Promise<File | null> {
  return new Promise((resolve) => {
    entry.file(
      (f) => resolve(f),
      () => resolve(null),
    );
  });
}

async function readAllDirectoryEntries(dir: FileSystemDirectoryEntry): Promise<FileSystemEntry[]> {
  const reader = dir.createReader();
  const all: FileSystemEntry[] = [];
  for (;;) {
    const batch = await new Promise<FileSystemEntry[]>((resolve) => {
      reader.readEntries(
        (list) => resolve(list),
        () => resolve([]),
      );
    });
    if (!batch.length) break;
    all.push(...batch);
    if (all.length >= 200) break;
  }
  return all;
}

async function collectFilesFromEntries(
  entries: FileSystemEntry[],
  depth = 0,
  out: File[] = [],
): Promise<File[]> {
  for (const entry of entries) {
    if (out.length > MAX_FILES_PER_DROP) break;
    if (entry.isFile) {
      const f = await readEntryFile(entry as FileSystemFileEntry);
      if (f && isSupportedDroppedFile(f)) {
        out.push(f);
      }
    } else if (entry.isDirectory && depth < MAX_FOLDER_DEPTH) {
      const children = await readAllDirectoryEntries(entry as FileSystemDirectoryEntry);
      children.sort((a, b) => a.name.localeCompare(b.name));
      await collectFilesFromEntries(children, depth + 1, out);
    }
  }
  return out;
}

function isSupportedDroppedFile(f: File): boolean {
  const t = (f.type || "").toLowerCase();
  if (t.startsWith("image/")) return true;
  if (IMAGE_EXT_RE.test(f.name)) return true;
  if (t.startsWith("text/") || t === "application/json") return true;
  if (TEXT_EXT_RE.test(f.name)) return true;
  return false;
}

export async function fileToPayload(file: File): Promise<BoardDropPayload | null> {
  const typeLower = (file.type || "").toLowerCase();
  const isSvg = typeLower === "image/svg+xml" || /\.svg$/i.test(file.name);
  const isImage = typeLower.startsWith("image/") || IMAGE_EXT_RE.test(file.name);

  if (isSvg) {
    if (file.size > MAX_MEDIA_BYTES) return null;
    const svgText = await file.text();
    const pngBase64 = await rasterizeSvgToPngBase64(svgText);
    if (!pngBase64) return null;
    return { type: "media", name: file.name, mime: "image/png", base64: pngBase64 };
  }

  if (isImage) {
    if (file.size === 0 || file.size > MAX_MEDIA_BYTES) return null;
    return {
      type: "media",
      name: file.name || undefined,
      mime: file.type || undefined,
      base64: await fileBase64(file),
    };
  }

  // Plain text / Markdown / Code files
  if (file.size > 0 && file.size <= MAX_TEXT_BYTES) {
    const text = (await file.text()).trim();
    if (text) {
      return { type: "text", text, sourceLabel: file.name || undefined };
    }
  }
  return null;
}

function extractRefererOrigin(url: string): string | undefined {
  try {
    return new URL(url).origin + "/";
  } catch {
    return undefined;
  }
}

export async function resolveDropPayloads(
  captured: CapturedDropSync,
): Promise<{ payloads: (BoardDropPayload | {type:"file";file:File})[]; folderName?: string; truncated?:boolean }> {
  // 1) Local files & folders (Windows Explorer, desktop, macOS Finder, browser synthesized blobs)
  let folderName: string | undefined;
  let candidateFiles: File[] = [];
  if (captured.entries.length > 0) {
    const firstDir = captured.entries.find((e) => e.isDirectory);
    if (firstDir) folderName = firstDir.name;
    candidateFiles = await collectFilesFromEntries(captured.entries);
  }
  if (candidateFiles.length === 0 && captured.files.length > 0) {
    candidateFiles = captured.files.filter(isSupportedDroppedFile).slice(0, MAX_FILES_PER_DROP+1);
  }
  if (candidateFiles.length > 0) {
    // Keep only file handles until the preceding upload has completed.
    return {
      payloads: candidateFiles.slice(0, MAX_FILES_PER_DROP).map(file=>({type:"file" as const,file})),
      folderName,
      truncated:candidateFiles.length>MAX_FILES_PER_DROP,
    };
  }

  // 2) Dragged webpage HTML (images or rich content from Chrome / Edge / Firefox / Electron)
  const trimmedPlain = captured.plainText.trim();
  if (captured.html) {
    try {
      const doc = new DOMParser().parseFromString(captured.html, "text/html");
      const imgs = Array.from(doc.querySelectorAll("img"))
        .map((img) => ({
          src: (img.getAttribute("src") || "").trim(),
          alt: (img.getAttribute("alt") || "").trim(),
          linkHref: img.closest("a")?.getAttribute("href")?.trim() || "",
        }))
        .filter((x) => x.src.length > 0);

      // Distinguish dragging an image vs dragging a paragraph of selected text that happens to contain an emoji/icon
      const docText = (doc.body?.textContent || "").trim();
      const plainIsUrlOrEmpty =
        !trimmedPlain ||
        /^https?:\/\/\S+$/i.test(trimmedPlain) ||
        (imgs.length === 1 && (docText.length <= 24 || docText === imgs[0].alt));

      if (imgs.length > 0 && plainIsUrlOrEmpty) {
        const payloads: BoardDropPayload[] = [];
        for (const info of imgs.slice(0, 8)) {
          if (info.src.startsWith("data:image/svg+xml")) {
            const b64 = await rasterizeSvgToPngBase64(info.src);
            if (b64) payloads.push({ type: "media", name: info.alt || "web-svg.png", mime: "image/png", base64: b64 });
          } else if (info.src.startsWith("data:image/")) {
            const mimeMatch = info.src.match(/^data:(image\/[a-z0-9.+-]+);base64,/i);
            const b64 = info.src.split(",")[1];
            if (b64) {
              payloads.push({
                type: "media",
                name: info.alt || undefined,
                mime: mimeMatch ? mimeMatch[1] : "image/png",
                base64: b64,
              });
            }
          } else if (/^https?:\/\//i.test(info.src)) {
            const referer =
              (info.linkHref && /^https?:\/\//i.test(info.linkHref)
                ? extractRefererOrigin(info.linkHref)
                : undefined) || extractRefererOrigin(info.src);
            payloads.push({
              type: "url",
              url: info.src,
              referer,
              alt: info.alt || undefined,
            });
          }
        }
        if (payloads.length > 0) {
          return { payloads };
        }
      }
    } catch {
      // Fall through to uri-list / plain text
    }
  }

  // 3) Dragged URL / image URL from browser address bar, tabs, or links
  if (captured.uriList) {
    const urls = captured.uriList
      .split(/\r?\n/)
      .map((l) => l.trim())
      .filter((l) => l && !l.startsWith("#") && /^https?:\/\//i.test(l));
    if (urls.length > 0) {
      return {
        payloads: urls.slice(0, 6).map((url) => ({
          type: "url",
          url,
          referer: extractRefererOrigin(url),
          alt: trimmedPlain && trimmedPlain !== url ? trimmedPlain.slice(0, 80) : undefined,
        })),
      };
    }
  }

  // 4) Dragged selected text from any app (browser, VS Code, Notepad, Word, PDF, etc.)
  if (trimmedPlain) {
    if (/^https?:\/\/\S+\.(png|jpe?g|webp|gif|bmp)(\?\S*)?$/i.test(trimmedPlain)) {
      return {
        payloads: [
          {
            type: "url",
            url: trimmedPlain,
            referer: extractRefererOrigin(trimmedPlain),
          },
        ],
      };
    }
    return {
      payloads: [{ type: "text", text: trimmedPlain }],
    };
  }

  return { payloads: [] };
}
