import React from "react";
import type { ParagraphBlock } from "@/lib/types";
import { translatedImage } from "@/lib/translatedImage";

export function ScreenshotPreview({
  src,
  rendered,
  paint,
  zoom,
  done,
  visual,
  taskWidth,
  taskHeight,
  blocks,
  translations,
  hoveredBlock,
  imgRef,
  onToggleZoom,
  onRenderTranslated,
  onTogglePaint,
  onExport,
  onHoverBlock,
  onJumpToBlock,
}: {
  src: string;
  rendered: string;
  paint: boolean;
  zoom: boolean;
  done: boolean;
  visual: boolean;
  taskWidth: number;
  taskHeight: number;
  blocks: ParagraphBlock[];
  translations: Record<number, string>;
  hoveredBlock: number | null;
  imgRef: React.RefObject<HTMLImageElement | null>;
  onToggleZoom: () => void;
  onRenderTranslated: (dataUrl: string) => void;
  onTogglePaint: () => void;
  onExport: (action: "copy" | "save" | "pin") => void;
  onHoverBlock: (id: number | null) => void;
  onJumpToBlock: (id: number) => void;
}) {
  const canLocate =
    !visual && blocks.length > 0 && taskWidth > 0 && taskHeight > 0;

  React.useEffect(() => {
    if (!done || visual || !src) return;
    const el = imgRef.current;
    if (el && el.complete && el.naturalWidth > 0 && !paint) {
      onRenderTranslated(translatedImage(el, blocks, translations));
    }
  }, [done, visual, src, paint, blocks, translations, imgRef, onRenderTranslated]);

  return (
    <section className={zoom ? "rsImage zoom" : "rsImage"}>
      {src && (
        <div className="rsImageStage">
          <img
            onClick={onToggleZoom}
            title="切换原始尺寸"
            ref={imgRef}
            alt={paint ? "译图" : "截图"}
            src={paint && rendered ? rendered : src}
            onLoad={() => {
              if (done && !visual && !paint && imgRef.current)
                onRenderTranslated(
                  translatedImage(imgRef.current, blocks, translations),
                );
            }}
          />
          {canLocate && (
            <div className="rsHotspots" aria-label="截图段落定位">
              {blocks.map((b) => {
                const left = Math.max(0, Math.min(100, (b.x / taskWidth) * 100));
                const top = Math.max(0, Math.min(100, (b.y / taskHeight) * 100));
                const width = Math.max(
                  1,
                  Math.min(100 - left, (b.width / taskWidth) * 100),
                );
                const height = Math.max(
                  1,
                  Math.min(100 - top, (b.height / taskHeight) * 100),
                );
                const active = hoveredBlock === b.id;
                return (
                  <button
                    key={b.id}
                    type="button"
                    className={active ? "rsHotspot active" : "rsHotspot"}
                    style={{
                      left: left + "%",
                      top: top + "%",
                      width: width + "%",
                      height: height + "%",
                    }}
                    title={"定位到第 " + b.id + " 段"}
                    onMouseEnter={() => onHoverBlock(b.id)}
                    onMouseLeave={() => onHoverBlock(null)}
                    onClick={(e) => {
                      e.stopPropagation();
                      onJumpToBlock(b.id);
                    }}
                  />
                );
              })}
            </div>
          )}
        </div>
      )}
      <div>
        <button
          disabled={!done || visual || !src}
          aria-pressed={paint}
          onClick={() => {
            if (!paint && imgRef.current)
              onRenderTranslated(
                translatedImage(imgRef.current, blocks, translations),
              );
            onTogglePaint();
          }}
        >
          译图
        </button>
        <button onClick={() => onExport("copy")}>复制图片</button>
        <button onClick={() => onExport("save")}>保存</button>
        <button onClick={() => onExport("pin")}>贴图</button>
      </div>
    </section>
  );
}
