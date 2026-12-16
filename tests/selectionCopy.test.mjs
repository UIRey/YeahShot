import { test } from "node:test";
import assert from "node:assert/strict";
import {
  words,
  selectedString,
  rangeSelection,
  graphemeCount,
  rangesFromWords,
  wordsForRanges,
  reconcileSelected,
} from "../src/lib/selectionCopy.ts";
function list(raw, id = 1) {
  return words(
    raw,
    id,
    Array.from(raw.matchAll(/\S+/gu), (m) => ({
      text: m[0],
      utf16Start: m.index,
      utf16End: m.index + m[0].length,
    })),
    new Set(),
  );
}
test("continuous source survives all whitespace and technical punctuation", () => {
  for (const raw of [
    "😀中 A  A",
    "Tip: upon first launch, DPAPI-encrypted",
    "A\tB\r\n  C",
    "C:\\Program Files\\YeahShot",
    "a@b.com https://example.com/v1.3",
  ]) {
    const a = list(raw);
    assert.equal(selectedString(a, new Set(a.map((w) => w.key))), raw);
  }
});
test("noncontinuous ASCII, Chinese and paragraph gaps", () => {
  const a = [...list("你 不 好"), ...list("a b c", 2)];
  assert.equal(
    selectedString(a, new Set([a[5].key, a[0].key, a[2].key, a[3].key])),
    "你好\na c",
  );
});
test("range drag reversal and deselection", () => {
  const keys = ["a", "b", "c"];
  assert.deepEqual([...rangeSelection(keys, 2, 0, new Set())], keys);
  assert.deepEqual([...rangeSelection(keys, 1, 2, new Set(keys))], ["a"]);
});
test("UTF16 grapheme-safe split", () => {
  const text = "👨‍👩‍👧‍👦é";
  assert.deepEqual(
    words(
      text,
      1,
      [{ text, utf16Start: 0, utf16End: text.length }],
      new Set(["1-0-" + text.length]),
    ).map((w) => w.text),
    ["👨‍👩‍👧‍👦", "é"],
  );
});

test("technical entities keep punctuation outside the selected token", () => {
  for (const value of [
    "https://example.com/a?q=1",
    "user+name@domain.com",
    "Ctrl+Shift+A",
    "%APPDATA%\\YeahShot\\config.json",
  ]) {
    const raw = value + "。";
    const chars = Array.from(raw, (text, i) => ({
      text,
      utf16Start: i,
      utf16End: i + 1,
    }));
    const result = words(raw, 1, chars, new Set());
    assert.deepEqual(
      result.map((t) => t.text),
      [value, "。"],
    );
    assert.equal(
      words(raw, 1, chars, new Set([result[0].key])).length,
      chars.length,
    );
  }
});


test("graphemeCount handles family emoji and combining diacritics", () => {
  assert.equal(graphemeCount(""), 0);
  assert.equal(graphemeCount("👨‍👩‍👧‍👦é中A"), 4);
});

test("rangesFromWords and wordsForRanges preserve selection across split toggles", () => {
  const tokens = [...list("hello  world", 1), ...list("foo bar", 2)];
  const chosen = new Set([tokens[1].key, tokens[2].key]);
  const ranges = rangesFromWords(tokens, chosen);
  assert.deepEqual(ranges, [
    { block: 1, start: 7, end: 12 },
    { block: 2, start: 0, end: 3 },
  ]);
  const mapped = wordsForRanges(tokens, ranges);
  assert.deepEqual([...mapped], [tokens[1].key, tokens[2].key]);
});

test("reconcileSelected drops mutated streaming keys while keeping intact keys", () => {
  const before = list("hello world", 1);
  const sel = new Set([before[0].key, before[1].key]);
  const after = list("hello wonderful", 1);
  const reconciled = reconcileSelected(after, sel);
  assert.deepEqual([...reconciled], [before[0].key]);
});

test("char and line granularities preserve exact UTF-16 source slices", () => {
  const raw = "  第一行😀\r\n第二行 AB  ";
  const chars = words(raw, 1, [], new Set(), "char");
  assert.deepEqual(
    chars.map((w) => w.text),
    ["第", "一", "行", "😀", "第", "二", "行", "A", "B"],
  );
  assert.equal(
    selectedString(chars, new Set([chars[0].key, chars[1].key, chars[2].key, chars[3].key])),
    "第一行😀",
  );
  const lines = words(raw, 1, [], new Set(), "line");
  assert.deepEqual(
    lines.map((w) => w.text),
    ["第一行😀", "第二行 AB"],
  );
  assert.equal(
    selectedString(lines, new Set([lines[0].key, lines[1].key])),
    "第一行😀\r\n第二行 AB",
  );
});
