import type { ParagraphBlock } from "@/lib/types";
import type { BlockRange, Side } from "@/lib/selectionCopy";

export type Task = {
  id: number;
  width: number;
  height: number;
  translate: boolean;
  repeat: boolean;
  parent: number | null;
  parentHasWork?: boolean;
  targetLang: string;
  prompt: string;
  ai: boolean;
  glassTier?: "L0" | "L1" | "L2";
  align: boolean;
  committed?: boolean;
  revision?: number;
  blocks?: ParagraphBlock[];
  translations?: Record<number, string>;
  done?: boolean;
  visual?: boolean;
};

export type Phase = "ocr" | "original" | "translating" | "done" | "error";
export type Strategy = "normal" | "llm" | "vlm";
export type ConfirmMode = "none" | "close" | "queued";
export type View = { lang: string; compare: boolean; split: boolean };
export type Choice = [string, () => void, boolean?];
export type SelSnapshot = {
  status: "none" | "valid" | "invalid";
  side: Side;
  text: string;
  ranges: BlockRange[];
};

export const langs: Record<string, string> = {
  auto: "中↔英",
  zh: "中文",
  en: "英语",
  ja: "日语",
  ko: "韩语",
};

export const pref = (name: string) => localStorage.getItem("result." + name);
export const remember = (name: string, value: boolean) =>
  localStorage.setItem("result." + name, String(value));
export const empty = () => new Set<string>();
export const emptySnap = (side: Side = "original"): SelSnapshot => ({
  status: "none",
  side,
  text: "",
  ranges: [],
});
