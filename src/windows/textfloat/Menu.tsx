import { useEffect, useRef } from "react";
import type { Choice, ConfirmMode } from "./types";

export function Menu({
  items,
  onClose,
}: {
  items: Choice[];
  onClose?: () => void;
}) {
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const first = ref.current?.querySelector<HTMLButtonElement>(
      'button[role="menuitem"]:not(:disabled)',
    );
    first?.focus();
  }, []);

  return (
    <div
      ref={ref}
      className="rsMenu"
      role="menu"
      onKeyDown={(e) => {
        const nodes = Array.from(
          ref.current?.querySelectorAll<HTMLButtonElement>(
            'button[role="menuitem"]:not(:disabled)',
          ) ?? [],
        );
        if (!nodes.length) return;
        const idx = nodes.indexOf(document.activeElement as HTMLButtonElement);
        if (e.key === "ArrowDown") {
          e.preventDefault();
          nodes[(idx + 1 + nodes.length) % nodes.length]?.focus();
        } else if (e.key === "ArrowUp") {
          e.preventDefault();
          nodes[(idx - 1 + nodes.length) % nodes.length]?.focus();
        } else if (e.key === "Home") {
          e.preventDefault();
          nodes[0]?.focus();
        } else if (e.key === "End") {
          e.preventDefault();
          nodes[nodes.length - 1]?.focus();
        } else if (e.key === "Escape" && onClose) {
          e.preventDefault();
          e.stopPropagation();
          onClose();
        }
      }}
    >
      {items.map(([name, act, disabled]) => (
        <button key={name} role="menuitem" disabled={disabled} onClick={act}>
          {name}
        </button>
      ))}
    </div>
  );
}

export function ConfirmDialog({
  mode,
  onAction,
}: {
  mode: ConfirmMode;
  onAction: (action: string) => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  if (mode === "none") return null;
  return (
    <div className="rsShade">
      <div
        ref={ref}
        role="alertdialog"
        aria-modal="true"
        className="rsDialog"
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.preventDefault();
            onAction("cancel");
            return;
          }
          if (e.key === "Tab") {
            const buttons = Array.from(
              ref.current?.querySelectorAll<HTMLButtonElement>("button:not(:disabled)") ?? [],
            );
            if (!buttons.length) return;
            const idx = buttons.indexOf(document.activeElement as HTMLButtonElement);
            const next = e.shiftKey
              ? (idx <= 0 ? buttons.length - 1 : idx - 1)
              : (idx + 1) % buttons.length;
            e.preventDefault();
            buttons[next]?.focus();
          }
        }}
      >
        <strong>上层截图尚未完成</strong>
        <p>
          {mode === "queued"
            ? "继续新截图将放弃所有挂起的选区和标注。"
            : "结束截图将放弃所有挂起的选区和标注。"}
        </p>
        <button onClick={() => onAction("resume")}>返回上层</button>
        <button
          onClick={() =>
            onAction(mode === "queued" ? "discard_and_continue" : "discard")
          }
        >
          {mode === "queued" ? "放弃并继续" : "结束截图"}
        </button>
        <button className="main" autoFocus onClick={() => onAction("cancel")}>
          取消
        </button>
      </div>
    </div>
  );
}
