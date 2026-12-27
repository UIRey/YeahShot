# YeahShot M0 跨平台接口审计清单（Windows / macOS）

- **审计基线**：`v2.11.9` → 主窗口整合第一阶段
- **目标**：盘点 `src-tauri` 现有平台耦合边界，在第一阶段先隔离实际改动调用链，为 M1 macOS 真机原型提供清晰输入。

---

## 1. 平台无关核心层（已可直接复用于 macOS）

以下模块零 Win32 依赖，无需平台重写：
- `src/board.rs`（画板布局、版本迁移、独立素材管理、纯 Rust 拼图合成）— 窗口显示/隐藏与文件链接已收口到 `platform::*`
- `src/storage/history.rs`（历史索引与缩略图）
- `src/clipboard/store.rs`（剪贴板索引与持久化）
- `src/ocr/*`（PP-OCRv4/v6 ONNX 推理与独立子进程协议 — M1 需核对 Apple Silicon `ort` 动态库）
- `src/layout/*`、`src/segment/*`、`src/redact/*`、`src/stitch/*`、`src/image_util.rs`、`src/gif_rec/editor.rs`
- `src/platform/coords.rs`（逻辑/物理/画布世界坐标换算、多屏混合 DPI 选区切分、显示器热拔插窗口回收）

---

## 2. Win32 依赖模块盘点（M1 / M2 / M3 分批适配）

| 模块 | 主要 Win32 能力 | macOS 拟替代方案 | 目标里程碑 |
| :--- | :--- | :--- | :--- |
| `src/platform/windows.rs` | 无激活显隐、工作集采样、打开目录 | AppKit `orderFront` / `mach_task_info` / `open` | **M0 已建边界** |
| `src/security/mod.rs` | DPAPI (`CryptProtectData`) 凭据加密 | macOS Keychain (`security-framework`) | M1 |
| `src/capture/mod.rs` & `direct.rs` | GDI `BitBlt` / DXGI 虚拟桌面采集 | ScreenCaptureKit（按需申请屏幕录制权限） | M1 |
| `src/capture/hotkey_hook.rs` | `WH_KEYBOARD_LL` 全局钩子 | Carbon / CGEventTap 或 Tauri global-shortcut | M1 |
| `src/pin/*` | 原生 Win32 分层窗口贴图（GDI / 穿透） | AppKit `NSPanel` (`NSFloatingWindowLevel`) | M1 |
| `src/commands/mod.rs` | `AttachThreadInput` 焦点抢占、DWM 标题栏 | AppKit 窗口激活 + 交通灯左侧预留 | M1 / M2 |
| `src/clipboard/watcher.rs` | `AddClipboardFormatListener` | `NSPasteboard.changeCount` 轻量轮询 | M2 |
| `src/popup.rs` & `popup/tray.rs` | 原生 Direct2D 托盘菜单、`SendInput` 模拟粘贴 | 原生 `NSMenu` + Accessibility 模拟 `⌘V`（降级仅复制） | M2 |
| `src/capture/windows_snap.rs` | UI Automation 窗口/控件边界识别 | `CGWindowListCopyWindowInfo` + Accessibility | M2 |
| `src/translate/mod.rs` | 注册表系统代理读取 | `SCDynamicStoreCopyProxies` | M2 |
| `src/glass.rs` | 透明毛玻璃背景采样 | `NSVisualEffectView`（适配降低透明度） | M2 |
| `src/gif_rec/mod.rs`、`commands/hud.rs`、`commands/assist.rs` | 区域录制与辅助条窗口定位 | ScreenCaptureKit 区域流 + `NSPanel` | M3 |

---

## 3. 构建与打包提前标红项

1. **Bundle Identifier（`tauri.conf.json`）**：当前 `"com.yeahshot.app"` 的 `.app` 后缀在 macOS 会触发打包冲突。保持 Windows 现有配置不变（不破坏升级与数据目录），M1 新增 `src-tauri/tauri.macos.conf.json` 覆盖为 `io.github.uirey.yeahshot`。
2. **ARM64 SIMD 条件编译（`Cargo.toml`）**：`safe_arch` 当前仅在 `target_arch = "x86_64"` 启用，M1 在 Apple Silicon (`aarch64-apple-darwin`) 编译前需核查 `stitch/coarse_simd.rs` 与 `capture/pixels.rs` 的标量回退路径。
3. **跨卷独立素材（`platform::link_or_copy_file`）**：Windows NTFS 与 macOS APFS 均原生支持 `fs::hard_link`，跨卷自动回退 `fs::copy`，已纳入 M0 单元测试覆盖。
