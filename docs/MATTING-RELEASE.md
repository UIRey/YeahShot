# Windows x64 轻量版

v2.13.3 的安装版与便携版包含基础 OCR 和 DirectML。智能抠图使用 InSPyReNet-768，首次使用时可下载或导入。模型和许可说明见 [模型仓库](https://huggingface.co/ReyneX/YeahShot-Models)。

在仓库根目录执行以下 PowerShell 命令。打包前请确保 resources/models 仅含基础 OCR 文件。

```powershell
$stage = 'src-tauri/target/matting-dist'
New-Item -ItemType Directory -Force -Path $stage | Out-Null
npm ci
npm run tauri -- build --no-bundle
if ($LASTEXITCODE) { throw 'Build failed' }
Copy-Item src-tauri/target/release/DirectML.dll "$stage/DirectML.dll"
npm run tauri -- bundle --bundles nsis --config src-tauri/tauri.lite.conf.json
if ($LASTEXITCODE) { throw 'Bundle failed' }
node tests/installerSmoke.cjs
```

便携版在根目录放置 YeahShot.exe、DirectML.dll 和空文件 portable.flag，保留打包配置中的 resources 目录结构。不得打包用户数据目录。正式上传前在独立目录确认两种包都能导入模型，且损坏的模型被拒绝。
