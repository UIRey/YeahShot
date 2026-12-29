# Windows x64 离线抠图发行包

v2.13.1 的安装版和便携版使用 InSPyReNet。源码默认构建保留按需下载的 BiRefNet Lite。两个模型的输入尺寸和输出处理不同，构建与打包要使用同一配置。

在仓库根目录执行以下 PowerShell 命令。先从 v2.13.1 便携版的 resources/models 目录取得 inspyrenet-768.onnx，将其放入 src-tauri/target/matting-dist。模型来源与转换信息见 [MATTING-NOTICES.txt](../src-tauri/resources/MATTING-NOTICES.txt)。

```powershell
$stage = 'src-tauri/target/matting-dist'
$hash = (Get-FileHash "$stage/inspyrenet-768.onnx").Hash
if ($hash -ne 'e84041a1d027a6d1aa23034ce95e7434d1208df5821ad71228c3ec24a678a070') { throw 'Unexpected model' }
npm ci
npm run tauri -- build --no-bundle --features inspyrenet-preview
if ($LASTEXITCODE) { throw 'Build failed' }
Copy-Item src-tauri/target/release/DirectML.dll "$stage/DirectML.dll"
npm run tauri -- bundle --bundles nsis --features inspyrenet-preview --config src-tauri/tauri.inspyrenet.conf.json
if ($LASTEXITCODE) { throw 'Bundle failed' }
node tests/installerSmoke.cjs
```

便携版在根目录放置 YeahShot.exe、DirectML.dll 和空文件 portable.flag，保留打包配置中的 resources 目录结构。不得打包用户数据目录。正式上传前在独立目录确认两种包都能读取内置模型，且损坏的模型被拒绝。
