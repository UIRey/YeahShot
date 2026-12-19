// Fixtures use spaces as droplet boundaries. Target offsets come from the unsplit Chinese string.
const fs = require("node:fs"),
  assert = require("node:assert/strict");
const moduleText = require("esbuild").buildSync({
  entryPoints: ["src/lib/phraseLinks.ts"],
  bundle: true,
  platform: "node",
  write: false,
}).outputFiles[0].text;
const lib = {};
new Function("module", moduleText)(lib);
const cases = [
  ["The code runs smoothly", "代码 运行 顺畅", "runs", "运行"],
  ["They went home", "他们 回 家 了", "went", "回"],
  ["Written in English", "用 英文 写成", "Written", "写成"],
  ["We built a bridge", "我们 建造 了 一座 桥", "built", "建造"],
  ["Two mice escaped", "两只 老鼠 逃跑 了", "mice", "老鼠"],
  ["A better way", "更好 的 办法", "better", "更好"],
  ["I look forward to it", "我 期待 它", "look forward to", "期待"],
  ["It works out of the box", "它 开箱 即用", "out of the box", "开箱 即用"],
  ["Turn on the light", "打开 灯", "Turn on", "打开"],
  ["Back up files", "备份 文件", "Back up", "备份"],
  ["Open the clipboard", "打开 剪贴板", "clipboard", "剪贴板"],
  ["Press the shortcut", "按下 快捷键", "shortcut", "快捷键"],
  ["Clear the cache", "清空 缓存", "cache", "缓存"],
  ["Check the browser", "检查 浏览器", "browser", "浏览器"],
  ["Adjust opacity", "调整 不透明度", "opacity", "不透明度"],
  ["Restart the server", "重启 服务器", "server", "服务器"],
  ["Save the screenshot", "保存 截图", "screenshot", "截图"],
  ["Close the window", "关闭 窗口", "Close", "关闭"],
  ["Select all text", "选择 全部 文本", "text", "文本"],
  ["Open file then open folder", "打开 文件 再 打开 文件夹", "open", "打开", 1],
  ["Right turn right answer", "右 转 正确 答案", "right", "正确", 1],
  ["The mouse pointer", "鼠标 指针", "mouse", "鼠标"],
  ["Point to the point", "指向 这个 点", "Point", "指向"],
  ["The bank account", "银行 账户", "bank", "银行"],
  ["The river bank", "河 岸", "bank", "岸"],
  ["She bought books", "她 买 了 书", "bought", "买"],
  ["He took notes", "他 做 了 笔记", "took", "做"],
  ["Go back to the old town", "回到 老城区", "old town", "老城区"],
  ["Does it work", "它 有效 吗", "Does", ""],
  ["The user", "用户", "The", ""],
];
function tokens(s, en) {
  const raw = en ? s : s.replaceAll(" ", "");
  let i = 0;
  return s.split(" ").map((text, index) => {
    const utf16Start = i;
    i += text.length + (en ? 1 : 0);
    return {
      index,
      raw,
      text,
      block: 1,
      key: String(index),
      utf16Start,
      utf16End: utf16Start + text.length,
    };
  });
}
let ok = 0,
  wrong = 0,
  miss = 0;
for (const [src, dst, from, to, n = 0] of cases) {
  const a = tokens(src, true),
    b = tokens(dst, false),
    links = lib.exports.localLinks(a, b);
  const start = a.filter(
    (x) => x.text.toLowerCase() === from.split(" ")[0].toLowerCase(),
  )[n].index;
  const selected = a.slice(start, start + from.split(" ").length);
  const offset = to
    ? b
        .filter((x) => x.text === to.split(" ")[0])
        .at(to === "打开" && n ? 1 : 0).index
    : 0;
  const expected = to ? b.slice(offset, offset + to.split(" ").length) : [];
  const equal = (a, b) =>
    a.length === b.length && b.every((x) => a.includes(x));
  const hits = (x) => [...(links.get(x) || [])];
  if (
    selected.every((x) => equal(hits(x), expected)) &&
    expected.every((x) => equal(hits(x), selected))
  )
    ok++;
  else {
    console.log(
      from,
      selected.map((x) => hits(x).map((y) => y.text)),
    );
    if (selected.some((x) => hits(x).length)) wrong++;
    else miss++;
  }
}
console.log({ ok, wrong, miss });
if (!process.argv.includes("--baseline")) assert.equal(ok, cases.length);
