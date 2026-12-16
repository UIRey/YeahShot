$ErrorActionPreference = 'Stop'
$folder = Join-Path $env:TEMP ('YeahShot-Bench-' + [guid]::NewGuid())
New-Item -ItemType Directory -Path $folder | Out-Null
New-Item -ItemType File -Path "$folder/portable.flag" | Out-Null
Copy-Item -LiteralPath src-tauri/target/debug/examples/text_bench.exe -Destination $folder
Add-Type -AssemblyName System.Drawing
$bmp = [Drawing.Bitmap]::new(680, 108)
$g = [Drawing.Graphics]::FromImage($bmp)
$font = [Drawing.Font]::new('Arial', 35)
$g.Clear([Drawing.Color]::White)
$g.DrawString("YeahShot  11111", $font, [Drawing.Brushes]::Black, 24, 20)
$bmp.Save("$folder/fixture1.png", [Drawing.Imaging.ImageFormat]::Png)
$font.Dispose(); $g.Dispose(); $bmp.Dispose()

$env:WEBVIEW2_USER_DATA_FOLDER = "$folder/web"
$proc = Start-Process -FilePath "$folder/text_bench.exe" -WindowStyle Hidden -PassThru -RedirectStandardOutput "$folder/out.log" -RedirectStandardError "$folder/err.log"
$null = $proc.Handle
if (-not $proc.WaitForExit(180000)) { $proc.Kill(); throw 'Bench timeout' }
Get-Content "$folder/out.log"
$err = Get-Content "$folder/err.log" -ErrorAction SilentlyContinue
if ($err) { Write-Output "--- STDERR ---"; $err | Select-Object -Last 15 }
Write-Output "exit=$($proc.ExitCode)"
if ($proc.ExitCode -ne 0 -or -not (Select-String -Path "$folder/out.log" -SimpleMatch "BENCH_OK" -Quiet)) {
  throw "Bench failed $folder"
}
Remove-Item -LiteralPath $folder -Recurse -Force -ErrorAction SilentlyContinue
