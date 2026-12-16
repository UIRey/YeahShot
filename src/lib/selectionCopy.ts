export type Span = { text: string; utf16Start: number; utf16End: number };
export type Side = "original" | "translated";
export type Granularity = "smart" | "char" | "line";
export type BlockRange = { block: number; start: number; end: number };
export type Word = Span & {
  key: string;
  block: number;
  index: number;
  raw: string;
};

const graphemeSegmenter = new Intl.Segmenter(undefined, {
  granularity: "grapheme",
});

export function graphemeCount(text: string): number {
  if (!text) return 0;
  let count = 0;
  for (const _ of graphemeSegmenter.segment(text)) count++;
  return count;
}

export function words(
  raw: string,
  block: number,
  segments: Span[],
  split: Set<string>,
  granularity: Granularity = "smart",
): Word[] {
  if (!raw) return [];
  const result: Word[] = [];
  const push = (start: number, end: number) =>
    result.push({
      key: block + "-" + start + "-" + end,
      block,
      raw,
      index: result.length,
      text: raw.slice(start, end),
      utf16Start: start,
      utf16End: end,
    });

  if (granularity === "char") {
    for (const g of graphemeSegmenter.segment(raw)) {
      if (g.segment.trim()) push(g.index, g.index + g.segment.length);
    }
    return result;
  }

  if (granularity === "line") {
    let pos = 0;
    const parts = raw.split(/(\r?\n)/);
    for (let i = 0; i < parts.length; i++) {
      const part = parts[i];
      if (i % 2 === 0 && part.trim()) {
        const leading = part.length - part.trimStart().length;
        const trimmed = part.trim();
        const start = pos + leading;
        const end = start + trimmed.length;
        if (split.has(block + "-" + start + "-" + end)) {
          for (const g of graphemeSegmenter.segment(raw.slice(start, end))) {
            if (g.segment.trim())
              push(start + g.index, start + g.index + g.segment.length);
          }
        } else {
          push(start, end);
        }
      }
      pos += part.length;
    }
    return result;
  }

  if (!segments.length) return [];
  const graphemes = Array.from(graphemeSegmenter.segment(raw));
  const boundaries = new Set(graphemes.map((g) => g.index));
  // Keep common technical entities selectable in one gesture, without modifying their source.
  const entity =
    /https?:\/\/[^\s<>"，。！？]+|[\w.+-]+@[\w.-]+\.[a-z]{2,}|(?:[a-z]:|%[\w]+%)\\[^\s<>"，。！？]+|(?:ctrl|alt|shift|win)(?:\+[a-z0-9]+)+/gi;
  for (const match of raw.matchAll(entity)) {
    const value = match[0].replace(/[.,;!?。]+$/u, "");
    for (let i = 1; i < value.length; i++) boundaries.delete(match.index + i);
  }
  let start = -1;
  for (const tok of segments) {
    if (start < 0) start = tok.utf16Start;
    const end = tok.utf16End;
    if (end !== raw.length && !boundaries.has(end)) continue;
    if (split.has(block + "-" + start + "-" + end)) {
      for (const g of graphemes)
        if (g.index >= start && g.index < end && g.segment.trim())
          push(g.index, g.index + g.segment.length);
    } else push(start, end);
    start = -1;
  }
  return result;
}

export function selectedString(tokens: Word[], selected: Set<string>) {
  let output = "",
    prev: Word | undefined;
  for (const t of tokens) {
    if (!selected.has(t.key)) continue;
    if (prev) {
      if (prev.block !== t.block) output += "\n";
      else if (prev.index + 1 === t.index)
        output += t.raw.slice(prev.utf16End, t.utf16Start);
      else if (/\w$/.test(prev.text) && /^\w/.test(t.text)) output += " ";
    }
    output += t.text;
    prev = t;
  }
  return output;
}

export function rangeSelection(
  keys: string[],
  start: number,
  end: number,
  base: Set<string>,
) {
  const next = new Set(base),
    remove = base.has(keys[start]);
  for (let i = Math.min(start, end); i <= Math.max(start, end); i++) {
    if (remove) next.delete(keys[i]);
    else next.add(keys[i]);
  }
  return next;
}

export function rangesFromWords(tokens: Word[], selected: Set<string>): BlockRange[] {
  const ranges: BlockRange[] = [];
  let prev: Word | undefined;
  for (const t of tokens) {
    if (!selected.has(t.key)) continue;
    if (prev && prev.block === t.block && prev.index + 1 === t.index) {
      ranges[ranges.length - 1].end = t.utf16End;
    } else {
      ranges.push({ block: t.block, start: t.utf16Start, end: t.utf16End });
    }
    prev = t;
  }
  return ranges;
}

export function wordsForRanges(tokens: Word[], ranges: BlockRange[]): Set<string> {
  const next = new Set<string>();
  if (!ranges.length || !tokens.length) return next;
  for (const t of tokens) {
    for (const r of ranges) {
      if (t.block === r.block && t.utf16Start < r.end && t.utf16End > r.start) {
        next.add(t.key);
        break;
      }
    }
  }
  return next;
}

export function reconcileSelected(tokens: Word[], selected: Set<string>): Set<string> {
  if (!selected.size) return selected;
  const valid = new Set(tokens.map((t) => t.key));
  let changed = false;
  for (const k of selected) {
    if (!valid.has(k)) {
      changed = true;
      break;
    }
  }
  if (!changed) return selected;
  const next = new Set<string>();
  for (const k of selected) {
    if (valid.has(k)) next.add(k);
  }
  return next;
}
