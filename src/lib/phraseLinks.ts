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

const irregular: Record<string, string> = {
  went: "go",
  gone: "go",
  written: "write",
  wrote: "write",
  built: "build",
  mice: "mouse",
  ran: "run",
  took: "take",
  taken: "take",
  bought: "buy",
  brought: "bring",
  saw: "see",
  seen: "see",
  made: "make",
  gave: "give",
  given: "give",
  spoke: "speak",
  spoken: "speak",
  sent: "send",
  found: "find",
  lost: "lose",
  kept: "keep",
  held: "hold",
  left: "leave",
  caught: "catch",
  chose: "choose",
  chosen: "choose",
  broke: "break",
  broken: "break",
  drove: "drive",
  driven: "drive",
  children: "child",
  feet: "foot",
  thought: "think",
  knew: "know",
  known: "know",
  began: "begin",
  begun: "begin",
  paid: "pay",
  better: "good",
};
const common: Record<string, string> = {
  go: "去|前往|回|走",
  write: "写成|写|编写",
  build: "建造|建设|构建|建立",
  mouse: "老鼠|鼠标",
  run: "运行|跑步|奔跑|经营|跑",
  smoothly: "顺畅|顺利|平稳|流畅",
  code: "代码|编码",
  bank: "银行|河岸|岸",
  take: "做|拿|带|花费|取",
  buy: "买|购买",
  point: "指向|要点|观点|点",
  pointer: "指针|指示器",
  clipboard: "剪贴板|剪切板",
  shortcut: "快捷键|快捷方式",
  cache: "缓存|高速缓存",
  browser: "浏览器",
  opacity: "不透明度|透明度",
  server: "服务器|服务端",
  client: "客户端|客户",
  account: "账户|账号|帐户",
  upload: "上传",
  download: "下载",
  restart: "重新启动|重启",
  refresh: "刷新",
  clear: "清空|清除|清晰",
  toolbar: "工具栏",
  menu: "菜单",
  button: "按钮",
  click: "点击|单击",
  drag: "拖动|拖拽",
  scroll: "滚动",
  preview: "预览",
  export: "导出",
  import: "导入",
  format: "格式",
  font: "字体",
  icon: "图标",
  sidebar: "侧栏|侧边栏",
  align: "对齐",
  alignment: "对齐",
  pin: "固定|置顶|钉住",
  default: "默认|默认值",
  option: "选项",
  password: "密码",
  keyboard: "键盘",
  screen: "屏幕",
  privacy: "隐私",
  history: "历史记录|历史",
  render: "渲染",
  app: "应用|应用程序",
  network: "网络",
  proxy: "代理",
  memory: "内存|记忆",
  process: "进程|流程|处理",
  device: "设备",
  system: "系统",
  model: "模型",
  install: "安装",
  enable: "启用|开启",
  disable: "禁用|关闭",
  language: "语言",
  target: "目标",
  source: "来源|源",
  database: "数据库",
  interface: "界面|接口",
  debug: "调试",
  request: "请求",
  response: "响应|回复",
  token: "令牌|词元",
  link: "链接|连接",
  task: "任务",
  thread: "线程",
};
const phrases: Record<string, string> = {
  "look forward to": "期待|盼望|期盼",
  "out of the box": "开箱即用|即开即用",
  "old town": "老城区|旧城区|古城|老城",
  "turn on": "打开|开启",
  "turn off": "关闭|关掉",
  "back up": "备份",
  "sign in": "登录",
  "log in": "登录",
  "log out": "退出登录|注销",
  "sign up": "注册",
  "set up": "设置|配置|建立",
  "shut down": "关机|关闭",
  "right click": "右键单击|右击|右键",
  "double click": "双击",
  "drag and drop": "拖放|拖拽",
  "save as": "另存为",
  "in order to": "为了",
  "as soon as possible": "尽快",
  "take care of": "照顾|处理",
  "pay attention to": "注意|关注",
  "give up": "放弃",
  "find out": "弄清楚|发现",
  "look up": "查找|查询",
  "pick up": "捡起|接收|拿起",
  "come back": "回来",
  "by default": "默认情况下|默认",
  "in fact": "事实上|其实",
  "for example": "例如|比如",
  "of course": "当然",
  "at least": "至少",
  "as well as": "以及|和",
  "according to": "根据|按照",
  "because of": "因为|由于",
};
const clean = (s: string) =>
  s.toLowerCase().replace(/^[\p{P}\s]+|[\p{P}\s]+$/gu, "");
function roots(word: string) {
  const out = [word];
  if (Object.hasOwn(irregular, word)) out.push(irregular[word]);
  if (word.length > 3) {
    if (/i(es|ed)$/.test(word)) out.push(word.slice(0, -3) + "y");
    if (word.endsWith("s")) out.push(word.slice(0, -1));
    if (word.endsWith("es")) out.push(word.slice(0, -2));
    if (/(ed|ing)$/.test(word)) {
      const stem = word.replace(/(ed|ing)$/, "");
      out.push(stem, stem + "e", stem.replace(/(.)\1$/, "$1"));
    }
  }
  return out;
}
export function senses(word: string) {
  return [
    ...new Set(
      roots(clean(word))
        .flatMap((k) =>
          [phrases, common, extra, lexicon].flatMap((d) =>
            Object.hasOwn(d, k) ? d[k].split("|") : [],
          ),
        )
        .filter(Boolean),
    ),
  ];
}
type Edge = { a: Word[]; b: Word[]; score: number };

// Hungarian assignment for ambiguous single droplets. Zero-weight edges
// can complete a partial matching but are never shown to the user.
function assign(edges: Edge[]) {
  const src = [...new Set(edges.map((e) => e.a[0]))],
    dst = [...new Set(edges.map((e) => e.b[0]))];
  const n = Math.max(src.length, dst.length);
  if (!n || n > 96) return edges;
  const matrix: (Edge | undefined)[][] = Array.from(
    { length: n + 1 },
    () => [],
  );
  for (const edge of edges)
    matrix[src.indexOf(edge.a[0]) + 1][dst.indexOf(edge.b[0]) + 1] ??= edge;
  const u = new Float64Array(n + 1),
    v = new Float64Array(n + 1);
  const owner = new Int32Array(n + 1),
    path = new Int32Array(n + 1);
  for (let i = 1; i <= n; i++) {
    owner[0] = i;
    let j = 0;
    const cost = new Float64Array(n + 1).fill(Infinity),
      visited = new Uint8Array(n + 1);
    do {
      visited[j] = 1;
      const row = owner[j];
      let delta = Infinity,
        next = 0;
      for (let k = 1; k <= n; k++) {
        if (visited[k]) continue;
        const edge = matrix[row][k];
        const d = (edge ? -2 - edge.score : 0) - u[row] - v[k];
        if (d < cost[k]) {
          cost[k] = d;
          path[k] = j;
        }
        if (cost[k] < delta) {
          delta = cost[k];
          next = k;
        }
      }
      for (let k = 0; k <= n; k++) {
        if (visited[k]) {
          u[owner[k]] += delta;
          v[k] -= delta;
        } else cost[k] -= delta;
      }
      j = next;
    } while (owner[j]);
    do {
      const previous = path[j];
      owner[j] = owner[previous];
      j = previous;
    } while (j);
  }
  const result: Edge[] = [];
  for (let j = 1; j <= n; j++) {
    const edge = matrix[owner[j]][j];
    if (edge) result.push(edge);
  }
  return result;
}

export function localLinks(original: Word[], translated: Word[]) {
  const links = new Map<Word, Set<Word>>();
  const blocks = (list: Word[]) => {
    const map = new Map<number, Word[]>();
    for (const w of list) {
      if (!map.has(w.block)) map.set(w.block, []);
      map.get(w.block)!.push(w);
    }
    return map;
  };
  const right = blocks(translated);
  for (const [id, left] of blocks(original)) {
    const other = right.get(id);
    if (
      !other ||
      left.length * other.length > 50000 ||
      left[0].raw.length + other[0].raw.length > 16000
    )
      continue;
    const candidates: Edge[] = [];
    function collect(src: Word[], dst: Word[]) {
      // Index complete droplet spans only. Single characters inside unrelated words are not evidence.
      const index = new Map<string, Word[][]>();
      for (let i = 0; i < dst.length; i++) {
        let term = "";
        for (let j = i; j < Math.min(i + 6, dst.length); j++) {
          if (j > i && /[，。！？,;.!?]$/u.test(dst[j - 1].text)) break;
          term += clean(dst[j].text);
          if (!term || term.length > 16) break;
          if (!index.has(term)) index.set(term, []);
          index.get(term)!.push(dst.slice(i, j + 1));
        }
      }
      for (let i = 0; i < src.length; i++) {
        const key = clean(src[i].text);
        if (!/^[a-z]+$/.test(key)) continue;
        for (let n = 1; n <= 4 && i + n <= src.length; n++) {
          const a = src.slice(i, i + n);
          if (a.slice(0, -1).some((w) => /[.,;!?]$/.test(w.text))) break;
          const phrase = a.map((w) => clean(w.text)).join(" ");
          const terms =
            n === 1
              ? senses(key)
              : roots(key).flatMap((root) => {
                  const k = root + phrase.slice(key.length);
                  return Object.hasOwn(phrases, k) ? phrases[k].split("|") : [];
                });
          for (const [rank, term] of terms.entries()) {
            for (const b of index.get(term) ?? []) {
              const distance = Math.abs(
                (i + n / 2) / src.length -
                  (b[0].index + b.length / 2) / dst.length,
              );
              if (term.length === 1 && distance > 0.48 && terms.length > 5)
                continue;
              candidates.push({
                a,
                b,
                score:
                  (n - 1) * 5 +
                  Math.min(term.length, 4) * 0.32 -
                  distance * 2 -
                  Math.min(rank, 12) * 0.035,
              });
            }
          }
        }
      }
    }
    collect(left, other);
    collect(other, left);
    // Reserve strong, longer phrases first. Every accepted edge is bidirectional.
    candidates.sort((x, y) => y.score - x.score);
    const available = ({ a, b }: Edge) =>
      !a.some((w) => links.has(w)) && !b.some((w) => links.has(w));
    function connect(edge: Edge) {
      if (!available(edge)) return;
      const { a, b } = edge;
      for (const w of a) links.set(w, new Set(b));
      for (const w of b) links.set(w, new Set(a));
    }
    // Reserve known English phrases. Multi-droplet Chinese senses must still
    // compete against exact individual matches (e.g. river + bank).
    for (const edge of candidates) if (edge.a.length > 1) connect(edge);
    const remaining = candidates.filter(available);
    const singles = assign(remaining.filter((edge) => edge.b.length === 1));
    const spans = remaining.filter((edge) => edge.b.length > 1);
    for (const edge of [...singles, ...spans].sort((a, b) => b.score - a.score))
      connect(edge);
    for (const edge of remaining) connect(edge);
  }
  return links;
}
