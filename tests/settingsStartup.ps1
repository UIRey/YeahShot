# Run after npm run build and cargo build --manifest-path src-tauri/Cargo.toml --example settings_startup --features tauri/custom-protocol
$ErrorActionPreference='Stop'
$folder=Join-Path $env:TEMP ('YeahShot-SettingsTrial-'+[guid]::NewGuid())
New-Item -ItemType Directory -Path $folder | Out-Null
New-Item -ItemType File -Path "$folder/portable.flag" | Out-Null
Copy-Item -LiteralPath src-tauri/target/debug/examples/settings_startup.exe -Destination $folder
$prior=$env:WEBVIEW2_USER_DATA_FOLDER
try {
$env:WEBVIEW2_USER_DATA_FOLDER="$folder/web"
$proc=Start-Process -FilePath "$folder/settings_startup.exe" -WindowStyle Hidden -PassThru -RedirectStandardOutput "$folder/out.log" -RedirectStandardError "$folder/err.log"
} finally { $env:WEBVIEW2_USER_DATA_FOLDER=$prior }
if(!$proc.WaitForExit(25000)){$proc.Kill();throw 'Trial timeout'}
Get-Content "$folder/out.log"
Get-Content "$folder/err.log" | Select-Object -Last 12
Write-Output "exit=$($proc.ExitCode)"
if($proc.ExitCode -ne 0 -or !(Select-String -Path "$folder/out.log" -SimpleMatch "PASS startup" -Quiet)){throw "Trial failed $folder"}
