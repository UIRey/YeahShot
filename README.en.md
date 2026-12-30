<div align="center">

<img src="src-tauri/icons/128x128@2x.png" alt="YeahShot Logo" width="96" height="96" />

# YeahShot

**A Lightweight Windows Screenshot, 2D Panorama Capture, Color Picker & In-Place Translation Tool**

Capture, translate in place, take 2D panorama & scrolling screenshots, sub-capture freely, and pin to your desktop — all in one clean app

[![License: GPL v3](https://img.shields.io/badge/License-GPLv3-blue.svg)](LICENSE)
[![Platform: Windows 10/11](https://img.shields.io/badge/Platform-Windows%2010%20%2F%2011-0078D6?logo=windows)](https://github.com/UIRey/YeahShot/releases)
[![Built with Tauri 2](https://img.shields.io/badge/Tauri-2.x%20%2B%20Rust-24C8D8?logo=tauri)](https://tauri.app/)
[![Version](https://img.shields.io/badge/Version-v2.13.4-brightgreen)](https://github.com/UIRey/YeahShot/releases)

[简体中文](README.md) | **English**

</div>

---

> [!TIP]
> **100% Free & Open Source (GPLv3)**: Download free NSIS installers and portable builds from [GitHub Releases](https://github.com/UIRey/YeahShot/releases).
> Want automatic silent updates and signed installation without Windows SmartScreen prompts? Support development via the **Microsoft Store Edition (Coming Soon)**.

<p align="center">
  <strong>🎬 Animated Feature Demos:</strong>
  <a href="#demo-pan2d">2D Panorama Screenshot</a> ·
  <a href="#demo-bilingual-droplets">Big-Bang Bilingual Droplets</a> ·
  <a href="#demo-unbounded-annotate">Unbounded Annotations</a> ·
  <a href="#demo-pixel-snap">Smart Visual Snap</a>
</p>

## 🌟 What YeahShot Can Do

No need to juggle separate apps for screenshots, translation, long stitching, color picking, and desktop pins. **YeahShot brings your everyday screen workflows into one lightweight Windows tool:**

| Feature | What It Does for You |
| :--- | :--- |
| **2D Panorama Screenshot + Live Preview** | Capture wide tables, maps, and whiteboards in any direction with a live preview minimap |
| **Scrolling Screenshot** | Scroll smoothly down long web pages, chats, and logs to stitch them into one clean tall image |
| **Big-Bang Word Droplets** | Split text into clickable word chips with two-way bilingual highlighting, quick copy, search, and AI explain |
| **Unbounded Annotations** | Draw arrows and callouts outside the crop box; the margin blurs and expands automatically without covering your subject |
| **Smart Visual Snap** | Goes beyond system windows — detects chat boxes, web cards, icons, code blocks, and regions inside VMs |
| **Remove backgrounds** | Select a region or an image on the board, remove the background by color or automatically, touch up the mask and save a transparent PNG. The offline installer includes the model. For lightweight builds, download or import [InSPyReNet](https://github.com/plemeri/InSPyReNet) once to use automatic removal offline. |
| **Nested Sub-Capture** | Freeze a dynamic screen once, then take multiple follow-up captures inside it without closing the overlay |
| **In-Place Translation** | Select any text on screen to see the translation right over the original spot; hold `Space` to peek at the original |
| **All-in-One Everyday Toolkit** | Desktop pins (toggle original/translated, click-through), color magnifier, GIF recording, clipboard history, and history library |

---

## ✨ 8 Key Features

<a id="demo-pan2d"></a>
### 1. 🗺️ Beyond Vertical Scrolling: 2D Panorama Screenshot + Live Preview
- Supports **2D omnidirectional panning & stitching** for large maps, whiteboards (Figma / Miro), wide spreadsheets, and game worlds.
- Shows a **live preview minimap** as you pan so you can see covered areas and missing spots at a glance, with directional hints to fill gaps and automatic clean cropping on export.

<p align="center">
  <img src="docs/assets/demo-pan2d.gif" alt="2D Panorama Screenshot and Live Preview demo" width="88%" />
</p>

### 2. 📜 Scrolling Screenshot: Capture Long Pages & Chats in One Go
- Select a region and scroll naturally with your mouse wheel or scrollbar — YeahShot stitches frames automatically with a live side preview.
- Pause/resume anytime with `Space`, then copy, save, or pin to desktop in one click — ideal for long articles, chat threads, and logs.

<a id="demo-bilingual-droplets"></a>
### 3. 💧 OCR "Big Bang" Word Droplets & Two-Way Bilingual Linking (Inspired by Smartisan Big Bang)
- Split recognized or translated paragraphs into individual word chips; **clicking or dragging words on one side highlights the matching words on the other** (works even without an LLM key), ready to copy, search, re-translate, or get a quick contextual explanation.
- Includes **One-Key Repeat Region Translation**: remembers your last capture area so one hotkey refreshes the translation — great for foreign games, videos, and live streams.

<p align="center">
  <img src="docs/assets/demo-bilingual-droplets.gif" alt="Big-Bang Bilingual Word Droplets bidirectional linking demo" width="88%" />
</p>

<a id="demo-unbounded-annotate"></a>
### 4. ✨ Unbounded Annotations — Draw Freely Outside the Crop Box
- Tight selection with no room for notes? Drag **arrows, step numbers, and text callouts** straight outside the capture box without re-shooting extra blank space.
- Crossing the edge automatically creates a soft frosted margin (or switch to solid white/black padding) and expands the export area live — keeping every pixel of your screenshot unobstructed.

<p align="center">
  <img src="docs/assets/demo-unbounded-annotate.gif" alt="Unbounded Annotations with Smart Frosted Auto-Expand demo" width="88%" />
</p>

<a id="demo-pixel-snap"></a>
### 5. 🎯 Smart Snap: Not Limited to System Windows — Detects Chat Boxes, Web Cards, Icons & More
- Standard snapping usually only sees OS window frames and struggles inside remote desktops, virtual machines, or modern web pages.
- YeahShot looks directly at visible boundaries on screen — **chat boxes, web cards, app icons, code blocks, popups, and windows inside VMs** snap cleanly under your cursor for one-click capture.

<p align="center">
  <img src="docs/assets/demo-pixel-snap.gif" alt="Smart Snap beyond system windows demo" width="88%" />
</p>

### 6. 🪆 Nested Sub-Capture + Persistent Tray
- Freeze a transient menu, tooltip, or moving UI once, then keep taking follow-up captures right inside the frozen view (up to 3 layers deep) to slice out multiple details or translated snippets.
- Every sub-capture is collected in an independent tray that stays available even after closing the main overlay, ready to copy or save.

### 7. 🌐 In-Place Screenshot Translation — No Blocking Popups
- **Select & Read Immediately**: Built-in offline OCR keeps multi-column layouts (like academic papers) in reading order — no window switching or manual copy-pasting.
- **Blends Naturally into the Screen**: Solid backgrounds are matched smoothly with readable text; photos and gradients get a soft frosted backdrop so translations stay clear.
- **Hold `Space` to Peek**: Press and hold `Space` to view the original pixels anytime, release to return to the translation.
- **Works Out of the Box + Major AI Models**: Includes a built-in free translation channel with zero API setup, or connect **DeepSeek, Zhipu GLM, Qwen, Kimi**, and other compatible models — plus one-click vision model translation for stylized fonts and comics.

### 8. 🧊 Clean Frosted Glass UI + Everyday Desktop Toolkit
- Designed with a light, translucent frosted-glass look that automatically dials back visual effects on lower-spec PCs or remote desktops to stay smooth, and releases idle memory in the background.
- **Everyday tools built in**: multi-monitor mixed-scaling capture, annotation & blur tools, **desktop pins** (toggle original/translated, zoom, opacity, click-through), color picker magnifier (`HEX / RGB / HSL / OKLCH`), GIF recording & editing, clipboard history, standalone image/text translation workbench, history library with Incognito Mode, and locally encrypted API keys.

---

## 📦 Download

| Channel | Notes | Link |
| :--- | :--- | :--- |
| **GitHub Releases** | Lightweight or offline Windows installer and portable ZIP | [Download](https://github.com/UIRey/YeahShot/releases) |
| **Microsoft Store (Supporter Edition)** | Auto-updates + signed installer, supports ongoing development | *(Link coming soon)* |

> **Requirements**: Windows 10 (1809+) or Windows 11 (64-bit) with Microsoft Edge WebView2 Runtime (pre-installed on Windows 11).

---

## ⌨️ Default Shortcuts

All shortcuts are customizable in Settings with conflict detection:

| Action | Default Hotkey | Description |
| :--- | :--- | :--- |
| **Screenshot Translate** | `Alt + Q` | Select region → offline OCR + in-place streaming translation |
| **Standard Screenshot** | `F1` | Capture, smart snap, annotate, pin, 1D/2D stitch, or translate |
| **Nested Capture** | Configurable | Trigger L2 / L3 capture inside an active frozen overlay |
| **Standalone Color Picker** | `Alt + C` | Open pixel magnifier and click to copy color |
| **Quick Color Pick (in capture)** | `C` / `Shift` | Press `C` to copy color, `Shift` to cycle `HEX/RGB/HSL/OKLCH` |
| **Peek Original** | Hold `Space` | Temporarily reveal underlying original image |
| **Pin to Desktop** | `T` | Pin screenshot, dual-layer translation, or color card on top |

---

## 🛠️ Build from Source

### Prerequisites
- [Node.js](https://nodejs.org/) >= 18
- [Rust](https://www.rust-lang.org/) (Stable, `msvc` toolchain)
- Windows 10/11 + Visual Studio C++ Build Tools + WebView2

```bash
git clone https://github.com/UIRey/YeahShot.git
cd YeahShot
npm install
npm run tauri dev     # Run in dev mode
npm run tauri build   # Build NSIS release installer
```

See [ARCHITECTURE.md](ARCHITECTURE.md) for deep technical details.

---

## 📄 License & Acknowledgments

Licensed under **[GNU General Public License v3.0 (GPL-3.0-or-later)](LICENSE)**.

Built with: [Tauri](https://tauri.app/) · [PaddleOCR (PP-OCRv4)](https://github.com/PaddlePaddle/PaddleOCR) & [oar-ocr](https://crates.io/crates/oar-ocr) · [jieba-rs](https://github.com/messense/jieba-rs) · [ECDICT](https://github.com/skywind3000/ECDICT) ([MIT License](src-tauri/resources/ECDICT-LICENSE.txt)) · [React](https://react.dev/) · [Tailwind CSS](https://tailwindcss.com/) · [Lucide Icons](https://lucide.dev/)
