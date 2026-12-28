import { useLayoutEffect, useRef, useState, type RefObject } from "react";

// Keep variable-height cards in normal flow. Measure only mounted rows and
// preserve the scrollable extent of both off-screen slices.
export function useVirtualRows<T extends { id: string }>(
  wall: RefObject<HTMLDivElement | null>, items: T[], enabled: boolean,
  estimate: (item: T) => number, filter: string,
  group?: (item: T) => string,
) {
  const sizes = useRef(new Map<string, number>());
  const [view, setView] = useState({ y: 0, height: 720 });
  const [, measure] = useState(0);
  const virtual = enabled && items.length > 40;
  useLayoutEffect(() => {
    if (!enabled || !wall.current) return;
    wall.current.scrollTop = 0;
    setView({ y: 0, height: wall.current.clientHeight });
  }, [enabled, filter, wall]);

  const offsets = [0];
  let start = 0, end = items.length;
  if (virtual) {
    let previous = "";
    for (const item of items) {
      const label = group?.(item) ?? "";
      const header = label !== previous ? 30 : 0;
      offsets.push(offsets[offsets.length - 1] + header + 8 +
        (sizes.current.get(item.id) ?? estimate(item)));
      previous = label;
    }
    while (start + 1 < end && offsets[start + 1] < view.y - 650) start++;
    while (end > start + 1 && offsets[end - 1] > view.y + view.height + 650) end--;
  }

  useLayoutEffect(() => {
    const el = wall.current;
    if (!virtual || !el) return;
    const update = () => setView(prev => {
      const y = el.scrollTop, height = el.clientHeight;
      return Math.abs(prev.y - y) < 150 && prev.height === height ? prev : { y, height };
    });
    update();
    el.addEventListener("scroll", update, { passive: true });
    const observer = new ResizeObserver(entries => {
      let changed = false;
      for (const entry of entries) {
        const row = entry.target as HTMLElement;
        if (row === el) { update(); continue; }
        const id = row.dataset.assetRow;
        if (id && row.offsetHeight && sizes.current.get(id) !== row.offsetHeight) {
          sizes.current.set(id, row.offsetHeight);
          changed = true;
        }
      }
      if (changed) measure(v => v + 1);
    });
    observer.observe(el);
    el.querySelectorAll("[data-asset-row]").forEach(row => observer.observe(row));
    return () => {
      el.removeEventListener("scroll", update);
      observer.disconnect();
    };
  }, [virtual, start, end, wall, items]);

  return {
    visible: virtual ? items.slice(start, end) : items,
    padding: virtual ? {
      paddingTop: Math.max(0, offsets[start] - (group && start > 0 && group(items[start]) === group(items[start - 1]) ? 30 : 0)),
      paddingBottom: offsets[items.length] - offsets[end],
    } : undefined,
  };
}
