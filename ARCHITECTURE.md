# 技术架构与工程设计文档（ARCHITECTURE）

> **技术选型定稿**：Windows 10 / 11 专属 · **Tauri v2**（Rust 后端 + React / TypeScript / WebGL2 前端）· **内置 PP-OCRv4 ONNX 模型**全离线推理。

---

## 1. 总体架构分层

系统按“原生系统底座（Rust）+ 交互与渲染层（WebView2 + WebGL2/Canvas2D）”严格分层，以**物理像素坐标系**与**结构化段落协议**作为前后端唯一契约：

```mermaid
flowchart TB
    subgraph UI["前端交互与渲染层 (React + TS + WebGL2/Canvas2D)"]
        Overlay["全屏预热覆盖层<br/>(选区/放大镜/取色/原地译文/胶囊UI)"]
        Glass["Liquid Glass 渲染器<br/>(L2 WebGL2静态折射 / L1 模糊 / L0 纯色)"]
        Panel["V1.5 特色交互<br/>(双语侧滑联动 / 大爆炸水滴 / 5件套标注)"]
        Settings["设置与历史库窗口"]
    end

    subgraph IPC["Tauri v2 通信层 (Commands + Channels + Custom Protocol)"]
        Cmd["Commands (控制指令/配置/剪贴板)"]
        Stream["Tauri Channel (流式译文推送/OCR进度)"]
        Asset["自定义内存协议 capture:// (零拷贝传输抓屏帧)"]
    end

    subgraph Core["Rust 核心引擎层 (src-tauri)"]
        Capture["多屏抓屏引擎<br/>(DXGI Desktop Duplication + BitBlt兜底)"]
        Hotkey["热键/托盘/单实例/窗口管理"]
        OCR["本地 OCR 引擎<br/>(ort + PP-OCRv4 ONNX + 空闲卸载)"]
        Layout["段落聚类 + 取色/复杂度分析"]
        LLM["流式翻译网关<br/>(OpenAI兼容 / 段落流解析 / VLM兜底)"]
        Pin["桌面钉选贴图管理器<br/>(原生轻量分层窗 / 共享WebView池)"]
        Store["安全存储<br/>(Windows DPAPI + SQLite + 缓存治理)"]
    end

    UI <--> IPC <--> Core
```

---

## 2. 精确技术栈清单

### 2.1 Rust 后端（`src-tauri`）
- **应用框架**：`tauri` v2 + `tauri-plugin-global-shortcut` + `tauri-plugin-single-instance` + `tauri-plugin-autostart` + `tauri-plugin-dialog`
- **多屏抓屏与 Windows 原生互操作**：`xcap`（M1 快速跑通多屏物理抓帧，后续可按需切 `windows-capture` WGC/DXGI 持续帧）+ `windows` crate（Per-Monitor DPI v2 查询、鼠标所在显示器物理边界、DPAPI `CryptProtectData` / `CryptUnprotectData`、Win32 分层窗口/鼠标穿透）+ `arboard`（系统剪贴板写入图片与文本）
- **本地 OCR 推理**：`ort`（ONNX Runtime Rust 绑定，DirectML + CPU 自动回退）+ `paddleocr_rs_onnx` / `oar-ocr` 参考管线 + `image` + `imageproc`
- **网络与流式翻译**：`reqwest`（支持系统/手动代理、SSE 流式读取、取消令牌 `tokio_util::sync::CancellationToken`）+ `tokio`
- **本地存储**：`rusqlite`（V2.0 统一历史记录库，V1.0 配置使用 JSON + DPAPI 加密密文字段）
- **日志与诊断**：`tracing` + `tracing-appender`（本地脱敏轮转日志）

### 2.2 前端（`src`）
- **框架与构建**：`React 19` + `TypeScript` + `Vite`
- **状态管理**：`Zustand`（独立划分 `captureStore`、`translationStore`、`settingsStore`）
- **渲染与动效**：
  - **截图画布 / 放大镜 / 标注**：原生 `Canvas 2D`（零 React 重渲染开销，1:1 物理像素绘制）
  - **液态玻璃折射背景**：轻量自定义 `WebGL2` Fragment Shader（仅采样静态截图纹理，零依赖重型 3D 库）
  - **胶囊/侧滑/大爆炸动效**：CSS Transform + 轻量弹簧物理驱动（如 `motion` 或自写 `requestAnimationFrame` 弹簧）
- **样式**：`Tailwind CSS v4` + CSS 变量管理渲染降级档位（`data-glass-tier="L2|L1|L0"`）

---

## 3. 核心模块深度设计

### 3.1 多屏异构 DPI 抓屏与零延迟唤起（Screen Engine）

**痛点**：多显示器常见主屏 150% + 副屏 100%，传统截屏容易出现坐标偏移、高分屏发糊、窗口弹出白屏闪烁。

**设计方案**：
1. **物理像素唯一真相源**：
   - 启动时声明进程为 `PerMonitorV2` DPI Aware。
   - 热键按下瞬间，查询当前鼠标光标所在的 `HMONITOR`，获取其物理矩形 `(x_px, y_px, w_px, h_px)` 与精确缩放系数 `scale_factor`。
   - 通过 **DXGI Desktop Duplication** 抓取该显示器原始 BGRA 物理像素帧（若遇到受保护/远程桌面/全屏独占失败，自动在 20ms 内无感回退到 GDI `BitBlt`）。
2. **零拷贝帧传输**：
   - 将抓屏帧缓存在 Rust 内存（`Arc<CapturedFrame>`），前端通过 Tauri 自定义协议 `capture://frame/{id}`（返回未压缩 RGBA 或高速编码 BMP/WebP）直接拉入 WebGL2 Texture / Canvas `ImageData`，避免 Base64 序列化带来的卡顿与内存翻倍。
   - **像素取色直接读物理帧**：前端鼠标移动时，逻辑坐标 `(x_css, y_css)` 乘以 `scale_factor` 四舍五入得到物理像素索引 `(px, py)`，直接从物理帧缓冲区读取准确 RGB，确保高分屏下 **0 像素偏移**。
3. **预热隐藏覆盖窗口**：
   - 应用启动后在后台预创建一个透明无边框、跳过任务栏的 `overlay` WebView2 窗口并保持隐藏。
   - 热键触发 → Rust 抓帧 → 将 `overlay` 窗口定位到目标显示器物理边界 → 通知前端渲染冻结帧 → 置顶显示（`SetWindowPos HWND_TOPMOST`）。实测可把唤起延迟压到 `< 80ms` 且完全消除冷启动白屏。

---

### 3.2 内置 PP-OCRv4 引擎与内存治理（OCR Pipeline）

**内置模型选型（打包进安装包资源目录 `resources/models/`）**：
- 检测模型：`ch_PP-OCRv4_det_infer.onnx`（~4.5 MB）
- 方向分类：`ch_ppocr_mobile_v2.0_cls_infer.onnx`（~1.5 MB，可按需开关）
- 识别模型：`ch_PP-OCRv4_rec_infer.onnx`（~10.5 MB）+ 字典文件 `ppocr_keys_v1.txt`
- 模型总计约 **16.5 MB**，直接随安装包分发，保证首次打开零下载、纯离线可用。

**推理管线与段落聚类（Rust 独立模块）**：
1. **裁剪**：按用户选区的物理像素矩形直接从 `CapturedFrame` 零拷贝裁剪子图。
2. **检测与识别**：`det` → 透视矫正裁剪文本行 → `rec` 得到带置信度的行列表 `LineBox[]`。
3. **段落聚类算法（`layout::cluster_paragraphs`）**：
   - 按中位行高 `H_med` 归一化几何关系；
   - 先做水平投影 / X 轴重叠检测识别**多栏排版**（避免双栏论文左右串行）；
   - 同一栏内按垂直间隙 `gap <= 0.85 * H_med` 且左缩进/对齐一致合并为语义段落 `ParagraphBlock`。
4. **背景取色与复杂度判定（`layout::analyze_background`）**：
   - 在每个 `ParagraphBlock` 边界外扩 2–4px 采样环带像素，计算颜色中位数/众数作为 `bg_color`，并统计色差方差 `variance`；
   - `variance < threshold` → 标记为**纯色背景**（原地填充羽化实色块，按 WCAG 亮度公式自动选黑/白/深灰文字色）；
   - `variance >= threshold` → 标记为**复杂背景**（前端采用局部高斯模糊 + 半透明玻璃底板）。
5. **空闲自动卸载状态机**：
   - Rust 用 `Arc<RwLock<OcrRuntime>>` 管理 ONNX Session；
   - 每次推理刷新 `last_used_at`；后台定时器检查若闲置超过设定值（默认 300s），主动 `drop(sessions)` 归还系统内存；下次截屏到来时自动重新初始化（SSD 下加载约 150–250ms）。

---

### 3.3 结构化分段流式翻译协议（Translation Gateway）

**为什么不用纯 JSON 也不用纯文本？**
- 纯文本无法精准回填到每个原地段落框；
- 严格 JSON 流式解析脆弱，且一旦字段转义失败整段崩溃。

**采用轻量标签分段流协议**：
- System Prompt 约定：输入若干 `[#1] 原文`、`[#2] 原文` 段落，要求模型严格按 `[#1] 译文`、`[#2] 译文` 的格式逐段输出，保留代码块与专有名词，不输出多余解释。
- Rust 侧 `reqwest` 读取 SSE chunk，经由轻量状态机增量解析出 `{ block_id, delta_text, is_done }`，通过 **Tauri Channel** 实时推送给前端。
- 前端收到 `delta_text` 立即更新对应 `ParagraphBlock` 的原地覆盖文字并动态微调字号；按下 `Esc` 时触发 `CancellationToken` 立即断开 HTTP 流，省 Token 且无残留回调。
- **V2.0 VLM 兜底复用同一接口**：将选区图像按最大边长（如 `1280px` / `1600px`）WebP 压缩后，通过同一套 `TranslationProvider` trait 发往多模态端点，输出同样的段落/译文结构。

---

### 3.4 液态玻璃三级渲染与核显降级（Liquid Glass Renderer）

**核心性能巧思**：
截图态下底层画面是**静态冻结帧**。因此不需要每帧实时截取 Windows 桌面做昂贵的 DWM 实时采样——前端 WebGL2 只需把当前的**静态截屏帧**上传一次作为 `u_bgTexture`，即可对胶囊工具栏、双语侧滑面板和大爆炸水滴做极低开销的实时光学折射计算。

| 渲染档位 | 适用场景 | 渲染实现 | 核显负载 |
| :--- | :--- | :--- | :---: |
| **L2（完整液态折射）** | 默认档（现代核显/独显） | WebGL2 Fragment Shader：基于静态底图纹理计算边缘曲面折射 UV 偏移、轻微色散（Chromatic Aberration）、双层高斯模糊与镜面高光描边 | 低–中 |
| **L1（轻毛玻璃）** | 核显高负载 / 贴图拖动中 / 手动选择 | 关闭 WebGL2 折射与色散，回退至标准 `backdrop-filter: blur()` + 半透明高光边框 | 极低 |
| **L0（极速纯色）** | 老旧核显 / 远程桌面 / 帧率连续 `< 40fps` 自动触发 | 纯 CSS 半透明高质感底色 + 细腻阴影描边，零实时模糊计算 | 几乎为零 |

- **V1.0** 落地 L2 + L1 + L0 渲染管线与设置内手动切换开关；
- **V2.0** 接入 `requestAnimationFrame` 帧耗时滑动窗口采样，实现自动降级与恢复。

---

### 3.5 桌面钉选贴图的多窗口内存优化（V1.5）

如果每钉选一张图就开一个独立 WebView2，钉 10 张图可能占用 300–500MB。架构上做**双轨分流**：
1. **纯静态贴图 / 色卡贴图**：优先由 Rust 直接创建极轻量 **Win32 原生分层窗口（`WS_EX_LAYERED | WS_EX_TOPMOST`）**，用 Direct2D / GDI 渲染，单张贴图内存仅 **1–3 MB**，天然支持丝滑缩放、透明度与 `WS_EX_TRANSPARENT` 鼠标穿透；右键需要“二次翻译/大爆炸”时再唤起主交互层。
2. **交互式双语译文贴图**：复用共享同一 `WebView2 CoreWebView2Environment` 的轻量贴图窗，避免多浏览器进程重复开销。

---

### 3.6 数据安全与目录结构规划

#### 密钥与隐私存储
- 用户 API Key 在 Rust 端通过 Windows **DPAPI**（绑定当前 Windows 登录用户）加密后以 Base64 密文写入本地配置，绝不明文落盘。
- 日志系统对所有 HTTP Header（`Authorization` / `api-key`）与用户译文内容做强制脱敏。

#### 推荐仓库目录结构
```text
截图翻译工具/
├── PRD.md
├── ARCHITECTURE.md
├── package.json
├── index.html
├── src/                              # React + TypeScript + WebGL2 前端
│   ├── windows/
│   │   ├── overlay/                  # 全屏抓屏/取色/原地译文/胶囊 UI 入口
│   │   ├── settings/                 # 设置与历史库窗口入口
│   │   └── pin/                      # V1.5 交互式译文贴图窗口入口
│   ├── components/
│   │   ├── glass/                    # LiquidGlassSurface (L2/L1/L0) & WebGL2 Shader
│   │   ├── capture/                  # 选区框、像素放大镜、色值 HUD、5件套标注
│   │   ├── translate/                # 原地译文层、胶囊工具栏、侧滑面板、大爆炸水滴
│   │   └── common/                   # Toast、快捷键录入器等
│   ├── stores/                       # Zustand 状态管理
│   └── lib/                          # Tauri IPC 封装、色值转换 (HEX/RGB/HSL/OKLCH)、排版自适应
└── src-tauri/                        # Rust 原生后端
    ├── Cargo.toml
    ├── tauri.conf.json
    ├── resources/
    │   └── models/                   # 内置 PP-OCRv4 ONNX 模型与字典
    └── src/
        ├── main.rs / lib.rs
        ├── capture/                  # DXGI + BitBlt 多屏物理抓屏 & 帧缓存 & capture:// 协议
        ├── ocr/                      # ort 推理、空闲卸载状态机、文本行后处理
        ├── layout/                   # 段落聚类、背景取色、复杂背景判定、WCAG 对比度
        ├── translate/                # OpenAI 兼容流式客户端、段落流协议解析、VLM 适配
        ├── pin/                      # V1.5 原生 Win32 贴图与交互贴图管理
        ├── security/                 # Windows DPAPI 加解密
        ├── storage/                  # 配置管理 & V2.0 SQLite 历史库
        └── commands/                 # 暴露给前端的 Tauri Commands
```

---

## 4. V1.0 (MVP) 工程落地拆分顺序

为保证每一步都可独立运行验证，建议 V1.0 按以下 5 个里程碑推进：

1. **M1 — 工程脚手架与多屏抓屏闭环**
   - 初始化 Tauri v2 + React/TS/Vite 工程，配置 Per-Monitor DPI v2、托盘、单实例锁、双热键；
   - 实现 DXGI + BitBlt 物理帧抓取、`capture://` 帧传输、预热隐藏覆盖窗、框选微调、普通截图复制/保存。
2. **M2 — 像素放大镜与 `C` 键取色闭环**
   - 实现 1:1 物理像素放大镜、坐标与宽高 HUD、`C` 键取色复制、`Shift` 切色值格式（HEX/RGB/HSL/OKLCH）与微光 Toast。
3. **M3 — 内置 PP-OCRv4 离线引擎与段落聚类**
   - 接入 `ort` + 内置 PP-OCRv4 模型（DirectML/CPU 回退）与空闲卸载定时器；
   - 实现段落聚类、背景取色/复杂度判定与覆盖框调试可视化。
4. **M4 — 流式翻译、原地覆盖与空格透视**
   - 实现 DPAPI 加密配置 + 代理设置面板 + OpenAI 兼容分段流式翻译；
   - 实现原地羽化纯色/玻璃底板覆盖、字号自适应与溢出兜底、按住 `Space` 透视原图、一键复制译文/原文、`Esc` 中断。
5. **M5 — 液态玻璃胶囊 UI 与多屏验收打磨**
   - 落地 WebGL2 静态底图折射 Shader（L2）及 L1/L0 手动降级开关；
   - 在多屏异构 DPI（100%/125%/150%/200%）下全链路联调并压测启动延迟与空闲内存。
