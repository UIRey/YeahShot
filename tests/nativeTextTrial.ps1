# Run after npm run build and cargo build --manifest-path src-tauri/Cargo.toml --example text_trial --features tauri/custom-protocol
$ErrorActionPreference='Stop'
$folder=Join-Path $env:TEMP ('YeahShot-RC2-'+[guid]::NewGuid())
New-Item -ItemType Directory -Path $folder | Out-Null
New-Item -ItemType File -Path "$folder/portable.flag" | Out-Null
Copy-Item -LiteralPath src-tauri/target/debug/examples/text_trial.exe -Destination $folder
Add-Type -AssemblyName System.Drawing
foreach ($i in 1..5){
 $bmp=[Drawing.Bitmap]::new(680,108)
 $g=[Drawing.Graphics]::FromImage($bmp)
 $font=[Drawing.Font]::new('Arial',35)
 $g.Clear([Drawing.Color]::White)
 $g.DrawString("YeahShot  $i$i$i$i$i", $font,[Drawing.Brushes]::Black,24,20)
 $bmp.Save("$folder/fixture$i.png",[Drawing.Imaging.ImageFormat]::Png)
 $font.Dispose();$g.Dispose();$bmp.Dispose()
}
Copy-Item -LiteralPath "$folder/fixture1.png" -Destination "$folder/fixture.png"
$env:WEBVIEW2_USER_DATA_FOLDER="$folder/web"
$proc=Start-Process -FilePath "$folder/text_trial.exe" -WindowStyle Hidden -PassThru -RedirectStandardOutput "$folder/out.log" -RedirectStandardError "$folder/err.log"
$null=$proc.Handle
if(!$proc.WaitForExit(90000)){$proc.Kill();throw 'Trial timeout'}
Get-Content "$folder/out.log"
Get-Content "$folder/err.log" | Select-Object -Last 15
Write-Output "exit=$($proc.ExitCode)"
if($proc.ExitCode -ne 0 -or !(Select-String -Path "$folder/out.log" -SimpleMatch "passed native handoff" -Quiet)){throw "Trial failed $folder"}
