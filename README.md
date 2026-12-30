<div align="center">

<img src="src-tauri/icons/128x128@2x.png" alt="YeahShot Logo" width="96" height="96" />

# YeahShot

**1D上下滚动截图，2D全景截图，视频，你能看到的全都能截下来！**

**精准OCR，大爆炸分词，无束缚的标注体验**

**极简·易用·轻量，免费开源**

[![License: GPL v3](https://img.shields.io/badge/License-GPLv3-blue.svg)](LICENSE)
[![Platform: Windows 10/11](https://img.shields.io/badge/Platform-Windows%2010%20%2F%2011-0078D6?logo=windows)](https://github.com/UIRey/YeahShot/releases)
[![Built with Tauri 2](https://img.shields.io/badge/Tauri-2.x%20%2B%20Rust-24C8D8?logo=tauri)](https://tauri.app/)
[![Version](https://img.shields.io/badge/Version-v2.13.4-brightgreen)](https://github.com/UIRey/YeahShot/releases)

**简体中文** | [English](README.en.md)

</div>

---

> [!TIP]
> **GPLv3 完全开源免费**：在 [GitHub Releases](https://github.com/UIRey/YeahShot/releases) 免费下载安装版与绿色便携版。
> 如果你喜欢 YeahShot，希望享受**自动静默更新 + 微软官方签名免 SmartScreen 拦截**，也欢迎在 **Microsoft Store（即将上架）** 购买赞助版支持作者持续迭代！

<p align="center">
  <strong>🎬 核心功能动图直达：</strong>
  <a href="#demo-pan2d">二维全景截图与实时预览</a> ·
  <a href="#demo-bilingual-droplets">大爆炸水滴双语双向联动</a> ·
  <a href="#demo-unbounded-annotate">无界标注智能柔焦外扩</a> ·
  <a href="#demo-pixel-snap">智能吸附（不局限系统窗口）</a>
</p>

## 🌟 YeahShot 能帮你做什么？

不用为了截图、翻译、拼图、取色、贴图装一堆软件来回切换。**YeahShot 把日常高频的屏幕操作收进一个轻量工具里，装上就能顺手用：**

| 核心功能 | 直观体验与使用场景 |
| :--- | :--- |
| **二维全景截图 + 实时预览** | 大地图、宽表格、设计画布都能上下左右自由拖着拼，边拼边看实时预览小地图 |
| **截图抠图** | 截图框选或在画板选中一张图片后点击抠图，可按颜色去背景或智能识别主体，支持手动修补和透明 PNG。轻量版首次使用智能抠图时下载或导入 [InSPyReNet](https://github.com/plemeri/InSPyReNet)，之后可离线处理。 |
| **滚动截图** | 长网页、聊天记录、文档列表边滚动边自动拼接成一张完整长图 |
| **水滴大爆炸 + 双语联动** | 文字一键拆成独立词块，点选或滑选即可双语互相高亮、复制、搜索或查看语境解释 |
| **无界标注** | 选区太小也不怕，箭头和文字直接拉到框外，自动补柔和留白并扩大导出范围，不挡原图 |
| **智能吸附（不局限系统窗口）** | 聊天框、网页卡片、图标、代码块、虚拟机画面，凡是有明显边界的区域都能自动贴边识别 |
| **截截截图** | 在已冻结的截图画面里继续反复切图，多张局部图收进常驻待选框，不错过动态界面 |
| **原地截图翻译** | 框选松手直接在原位置盖上译文，按住空格随时对照原图，不填 Key 也能直接用 |
| **常用桌面工具一站配齐** | 桌面贴图（原图/译文一键切换、支持鼠标穿透）、屏幕取色、GIF 录屏、剪贴板历史与历史库 |

---

## ✨ 八大特色功能

<a id="demo-pan2d"></a>
### 1. 🗺️ 不止一维长截图：支持「二维全景截图」+实时截图预览
- 支持**上下左右任意方向拖拽拼接**——大地图、白板画布（Figma / Miro）、宽表格、游戏大地图都能一路拖着拼成一张完整的高清大图。
- 拼接时自带**实时截图预览小地图**，一眼看清当前窗口在哪里、哪些区域已经拼好；如果中间漏了一块会自动标出来并提示拖拽方向，导出时自动对齐裁齐，减少错位和接缝。

<p align="center">
  <img src="docs/assets/demo-pan2d.gif" alt="二维全景截图与实时截图预览演示" width="88%" />
</p>

### 2. 📜 滚动截图：长网页、聊天记录一滚到底
- 框选需要截取的区域后，正常滚动鼠标滚轮或拖动滚动条，画面就会实时自动拼接成长图，并同步在侧边小窗预览最新进度。
- 随时可按空格暂停/继续，截完一键复制、保存或直接钉选到桌面，适合截取长文章、聊天记录、报错日志与设置清单。

<a id="demo-bilingual-droplets"></a>
### 3. 💧 停靠式 OCR「水滴大爆炸」& 双语词级双向联动（感谢锤子手机的大爆炸）
- 提取文字或看双语对照时，一键把整段文字按中英文拆成一颗颗独立词块；**点左边英文会自动亮起右边对应中文，滑选右边中文也会同步高亮左边英文**（不接大模型也能用），松手即可**复制、网页搜索、单独重译或查看语境解释**。
- 支持**固定区域一键重译**：记住上次框选的位置，按一下快捷键直接重新截取并刷新译文——追生肉番、玩外语游戏、看外文直播非常省事。

<p align="center">
  <img src="docs/assets/demo-bilingual-droplets.gif" alt="大爆炸水滴双语词级双向联动演示" width="88%" />
</p>

<a id="demo-unbounded-annotate"></a>
### 4. ✨ 无界标注：告别截图框裁切束缚
- 截图选区太小、写不下批注？不用退回去重截一大片空白，直接把**箭头、序号和说明文字**拖到截图框外面。
- 标注超出选区边界时，四周会自动变成柔和的毛玻璃留白（也支持一键切换纯白或纯黑批注边），导出范围跟着虚线框实时扩大，既不遮挡原图内容，发文档或沟通演示也更清爽直观。

<p align="center">
  <img src="docs/assets/demo-unbounded-annotate.gif" alt="无界标注与智能柔焦外扩演示" width="88%" />
</p>

<a id="demo-pixel-snap"></a>
### 5. 🎯 智能吸附：不再局限系统窗口。你看到的所有带明显边界的包括聊天框，网页卡片，图标等等都能智能识别
- 普通截图吸附大多只能识别系统窗口边框，遇到远程桌面、虚拟机画面或网页里的独立元素时常常框不准。
- YeahShot 能直接看懂画面里的清晰边界：无论是**聊天框、网页卡片、应用图标、代码块、弹窗还是虚拟机里的子窗口**，鼠标移上去就能自动精准贴边，点一下直接选中，省去反复手动拉框的麻烦。

<p align="center">
  <img src="docs/assets/demo-pixel-snap.gif" alt="智能吸附（不局限系统窗口）演示" width="88%" />
</p>

### 6. 🪆 「截截截图」+ 常驻待选框
- 遇到稍纵即逝的菜单、弹窗或动态画面时，先冻住当前屏幕，接着就能在冻结画面里**继续多次截图**（最多支持 3 层连续切图）——一次精准截出多个局部细节，或边看译文边截取对比图。
- 切出来的局部图会自动收纳进**独立的「截截截图待选框」**，关闭主截图框也不会丢失，随时一键复制、保存或另存。

### 7. 🌐 真正的「原地」截图翻译，不弹挡视线的独立窗口
- **框选松手就出译文**：自带离线文字识别，双栏英文论文也能按正常段落顺序排版不串行，不用切窗口、不用手动复制粘贴。
- **译文自然融入画面**：纯色背景自动取色平滑覆盖并匹配清晰字色；图片或渐变等复杂背景自动加上柔和毛玻璃底板，读起来不刺眼。
- **按住 `Space` 随时看原图**：按住空格立即透出底层原图，松手恢复译文，逐句对照非常顺手。
- **开箱即用，也支持接入常见大模型**：
  - 不填 API Key 也能直接使用**内置免费翻译通道**，装好就能用；
  - 需要更地道或专业领域的译文时，支持接入 **DeepSeek、智谱 GLM、通义千问、Kimi** 等接口，内置技术文档、学术论文、游戏对话、漫画小说等常用风格模板；
  - 遇到竖排漫画、艺术字或复杂公式时，一键切换**视觉大模型**直接看图翻译。

### 8. 🧊 从液态玻璃到极简扁平自由选择 + 超低常驻内存占用
- 支持在**通透液态玻璃**与**清爽极简扁平**风格之间自由切换，遇到配置较低的电脑或远程桌面时也会自动降级特效，保持操作跟手流畅；平时闲置会自动释放内存，长期挂在后台几乎不占资源。
- **日常高频工具一步到位**：多显示器不同缩放比例精准截图、常用标注与马赛克打码、**桌面钉选贴图**（支持原图/译文一键切换、缩放、调透明度、鼠标穿透）、屏幕放大镜取色（`HEX / RGB / HSL / OKLCH`）、GIF 录屏编辑、剪贴板历史、独立图片/文本翻译工作台、历史记录库与无痕模式，个人 API Key 使用系统本地加密保存。

---

## 📦 下载与安装

- **轻量安装版** `YeahShot_2.13.4_x64-setup.exe`，包含基础文字识别，其他模型按需下载。
- **离线安装版** `YeahShot_2.13.4_x64-offline-setup.exe`，包含 InSPyReNet、三档文字识别模型及 WebView2 离线安装程序。在线翻译服务仍需联网。
- **便携版** `YeahShot_2.13.4_x64-portable.zip`，完整解压后运行，模型与轻量安装版相同。

| 渠道 | 说明 | 链接 |
| :--- | :--- | :--- |
| **GitHub Releases** | 免费开源，提供 NSIS 安装包与绿色便携版 | [前往下载](https://github.com/UIRey/YeahShot/releases) |
| **国内镜像（Gitee / GitCode）** | 适合国内高速直连下载 | *(发布后补充镜像链接)* |
| **Microsoft Store（赞助版）** | 自动静默更新 + 微软官方签名免拦截，购买即赞助作者 | *(审核通过后补充商店链接)* |

> **系统要求**：Windows 10 (1809+) 或 Windows 11（64 位），需安装 Microsoft Edge WebView2 运行时（Windows 11 默认内置）。

---

### 离线模型

已有对应模型的用户无需重复下载。基础文字识别随软件提供。

| 功能 | 国内下载 | 备用下载 |
| :--- | :--- | :--- |
| 智能抠图 · InSPyReNet-768（377 MiB） | [魔搭](https://www.modelscope.cn/models/ReyneX/YeahShot-InSPyReNet-768/files) | [Hugging Face](https://huggingface.co/ReyneX/YeahShot-Models/resolve/main/inspyrenet-768.onnx) |
| 文字识别 · PP-OCRv6 | [魔搭](https://www.modelscope.cn/models/ReyneX/YeahShot-PP-OCRv6/files) | [均衡版 25 MiB](https://huggingface.co/ReyneX/YeahShot-Models/resolve/main/YeahShot-PP-OCRv6-small.zip) · [旗舰版 97 MiB](https://huggingface.co/ReyneX/YeahShot-Models/resolve/main/YeahShot-PP-OCRv6-medium.zip) |

[离线安装说明](https://huggingface.co/ReyneX/YeahShot-Models) · [GitHub 备用下载与校验文件](https://github.com/UIRey/YeahShot/releases/tag/v2.13.1)

## ⌨️ 默认快捷键

所有快捷键均可在设置面板自由修改并自动检测冲突：

| 功能 | 默认快捷键 | 说明 |
| :--- | :--- | :--- |
| **截图翻译** | `Alt + Q` | 框选松手直接离线 OCR + 原地流式翻译 |
| **普通截图** | `F1` | 截图、智能吸附、无界标注、贴图、滚动截图/二维全景截图或一键转翻译 |
| **截截截图** | 设置内可配 | 在已冻结的截图画面里继续多次局部截图 |
| **独立取色** | `Alt + C` | 直接呼出像素放大镜，单击复制色值 |
| **截图态取色** | `C` / `Shift` | 任意截图模式下按 `C` 复制色值，`Shift` 切换 `HEX/RGB/HSL/OKLCH` |
| **瞬时透视原图** | 按住 `Space` | 翻译态下淡出覆盖层透视底层原图 |
| **钉选到桌面** | `T` | 将截图 / 双层译文 / 色卡钉选置顶 |

---

## 🛠️ 本地开发与构建

### 环境要求
- [Node.js](https://nodejs.org/) >= 18
- [Rust](https://www.rust-lang.org/) (Stable, `msvc` toolchain)
- Windows 10/11 + Visual Studio C++ Build Tools + WebView2

### 运行与打包

```bash
# 1. 克隆仓库
git clone https://github.com/UIRey/YeahShot.git
cd YeahShot

# 2. 安装前端依赖
npm install

# 3. 启动开发模式
npm run tauri dev

# 4. 构建生产安装包（NSIS）
npm run tauri build
```

构建产物默认输出在 `src-tauri/target/release/bundle/nsis/` 目录。项目架构细节可参阅 [ARCHITECTURE.md](ARCHITECTURE.md)。

---

## 🤝 参与贡献与反馈

- **反馈邮箱** [nexrey777@gmail.com](mailto:nexrey777@gmail.com)
- **QQ 群** `1108882660`
- **GitHub** [提交问题或建议](https://github.com/UIRey/YeahShot/issues)

反馈问题时，请尽量附上软件版本、复现步骤和截图。可在「设置 → 通用设置 → 关于与反馈」复制联系方式或导出脱敏诊断报告。

- 如果 YeahShot 帮到了你，点个 ⭐ **Star** 就是对开源作者最大的鼓励！

---

## 📄 开源协议与致谢

本项目基于 **[GNU General Public License v3.0 (GPL-3.0-or-later)](LICENSE)** 开源。

感谢以下优秀开源项目与社区：
- [Tauri](https://tauri.app/) — 轻量安全的桌面应用框架
- [PaddleOCR (PP-OCRv4)](https://github.com/PaddlePaddle/PaddleOCR) & [oar-ocr](https://crates.io/crates/oar-ocr) — 高精度本地离线 OCR 推理
- [jieba-rs](https://github.com/messense/jieba-rs) — 高性能中文分词引擎
- [ECDICT](https://github.com/skywind3000/ECDICT)（MIT License，见 [ECDICT-LICENSE.txt](src-tauri/resources/ECDICT-LICENSE.txt)）— 离线双语词块联动基础词表
- [React](https://react.dev/) / [Tailwind CSS](https://tailwindcss.com/) / [Lucide Icons](https://lucide.dev/)
