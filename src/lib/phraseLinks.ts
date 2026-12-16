import type { Word } from "./selectionCopy";
import { lexicon } from "./phraseLexicon";

// Common base forms and contextual senses missing from the exam vocabulary.
const extra: Record<string, string> = {
  follow: "沿着|跟着|按照|遵照|关注",
  trail: "小道|步道|路径",
  lighthouse: "灯塔",
  coastal: "海边|海岸线",
  road: "道路|公路|路",
  path: "路径|小道|小路",
  street: "街道|大街",
  walk: "步行|行走|走路|走",
  back: "返回|回到|往回|后面|后退|背部",
  through: "穿过|通过|经过",
  old: "老|旧|古老|老旧",
  new: "新|全新",
  town: "城镇|小镇|城区|镇",
  city: "城市|市区",
  home: "家|主页|首页",
  house: "房屋|房子",
  people: "人们|人民",
  water: "水",
  light: "光|灯光|浅色",
  to: "前往|到达|至|到|向",
  from: "来自|从",
  for: "为了|用于|对于|的",
  is: "是",
  are: "是",
  time: "时间|时刻|时候|次数",
  day: "一天|天|日",
  night: "夜晚|晚上",
  year: "年份|年",
  today: "今天",
  morning: "早晨|上午",
  afternoon: "下午",
  evening: "晚上|傍晚",
  best: "最佳|最好|最优|最好的",
  better: "更好|更佳",
  good: "好|良好|不错",
  bad: "坏|糟糕",
  first: "第一|首次|首先",
  last: "最后|上次",
  next: "下一个|下一步",
  right: "右侧|正确|右",
  left: "左侧|左",
  high: "高|较高",
  low: "低|较低",
  small: "小|较小",
  large: "大|大型",
  big: "大|很大",
  open: "打开|开启|开放",
  close: "关闭|关掉",
  save: "保存|节省",
  file: "文件",
  folder: "文件夹|目录",
  copy: "复制|拷贝",
  paste: "粘贴",
  cut: "剪切",
  delete: "删除",
  edit: "编辑",
  text: "文字|文本",
  settings: "设置",
  window: "窗口|窗户",
  search: "搜索|查找",
  view: "查看|视图",
  page: "页面|网页",
  image: "图片|图像",
  photo: "照片|相片",
  screenshot: "截图|屏幕截图",
  translate: "翻译",
  translation: "翻译|译文",
  error: "错误|报错",
  failed: "失败",
  update: "更新",
  version: "版本",
  select: "选择|选中",
  use: "使用|利用",
  start: "开始|启动",
  end: "结束|末尾",
  help: "帮助",
  user: "用户",
  read: "阅读|读取",
  write: "写入|写作",
  hello: "你好|您好",
  world: "世界",
  thank: "感谢|谢谢",
  thanks: "谢谢|感谢",
  you: "你|您",
  i: "我",
  we: "我们",
};

function senses(word: string) {
  const roots = [word];
  if (word.length > 3) {
    if (word.endsWith("ies")) roots.push(word.slice(0, -3) + "y");
    if (word.endsWith("s")) roots.push(word.slice(0, -1));
    if (word.endsWith("es")) roots.push(word.slice(0, -2));
    if (/(ed|ing)$/.test(word)) {
      const stem = word.replace(/(ed|ing)$/, "");
      roots.push(stem, stem + "e", stem.replace(/(.)\1$/, "$1"));
    }
  }
  return roots.flatMap((k) =>
    [extra, lexicon].flatMap((dict) =>
      Object.hasOwn(dict, k) ? dict[k].split("|") : [],
    ),
  );
}

export function localLinks(original: Word[], translated: Word[]) {
  const links = new Map<Word, Set<Word>>();
  function link(a: Word, b: Word) {
    if (!links.has(a)) links.set(a, new Set());
    links.get(a)!.add(b);
  }
  const byBlock = new Map<number, Word[]>();
  for (const w of translated) {
    if (!byBlock.has(w.block)) byBlock.set(w.block, []);
    byBlock.get(w.block)!.push(w);
  }
  const clean = (s: string) =>
    s.toLowerCase().replace(/^[\p{P}\s]+|[\p{P}\s]+$/gu, "");
  const center = (w: Word) => (w.utf16Start + w.utf16End) / 2 / w.raw.length;
  function connect(en: Word, zh: Word[]) {
    const key = clean(en.text);
    if (!/^[a-z]+$/.test(key)) return;
    const sentence = zh[0].raw;
    let best: Word[] = [],
      score = 0;
    for (const term of new Set(senses(key))) {
      for (
        let i = sentence.indexOf(term);
        i >= 0;
        i = sentence.indexOf(term, i + 1)
      ) {
        const hits = zh.filter(
          (z) => z.utf16Start < i + term.length && z.utf16End > i,
        );
        if (!hits.length) continue;
        const text = clean(
          sentence.slice(hits[0].utf16Start, hits[hits.length - 1].utf16End),
        );
        const weight =
          text === term
            ? 4
            : term.length >= 2 && text.includes(term)
              ? 2
              : term.length === 1 &&
                  text.length <= 3 &&
                  (text.startsWith(term) || text.endsWith(term)) &&
                  ![
                    "的",
                    "是",
                    "到",
                    "向",
                    "至",
                    "从",
                    "我",
                    "你",
                    "您",
                  ].includes(term)
                ? 1
                : 0;
        if (!weight) continue;
        const rank =
          weight +
          term.length * 0.05 -
          Math.abs(center(en) - (i + term.length / 2) / sentence.length);
        if (rank > score) {
          best = hits;
          score = rank;
        }
      }
    }
    for (const hit of best) {
      link(en, hit);
      link(hit, en);
    }
  }
  const left = new Map<number, Word[]>();
  for (const w of original) {
    if (!left.has(w.block)) left.set(w.block, []);
    left.get(w.block)!.push(w);
  }
  for (const [id, a] of left) {
    const b = byBlock.get(id);
    if (
      !b ||
      a.length * b.length > 50000 ||
      a[0].raw.length + b[0].raw.length > 16000
    )
      continue;
    for (const w of a) connect(w, b);
    for (const w of b) connect(w, a);
    // An article has no standalone equivalent. Link it to its noun phrase,
    // without adding the article to reverse single-word selections.
    for (const group of [a, b])
      group.forEach((word, i) => {
        if (!/^(the|a|an)$/.test(clean(word.text))) return;
        const next = group[i + 1];
        if (!next) return;
        for (const target of links.get(next) ?? []) link(word, target);
      });
  }
  return links;
}
