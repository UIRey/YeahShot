# Run from repository root. The desktop check discards all pixels after
# validating dimensions and alpha. The other trials use synthetic media.
param(
    [ValidateSet("reference","desktop","soak")][string]$Mode="reference",
    [ValidateRange(1,86400)][int]$Seconds=1800
)
$ErrorActionPreference="Stop"
$dir=Join-Path $env:TEMP ("ys-capture-trial-"+[guid]::NewGuid())
New-Item -ItemType Directory -Path $dir | Out-Null
New-Item -ItemType File -Path "$dir/portable.flag" | Out-Null
Write-Output "Results $dir"
cargo test --offline --locked --release --manifest-path src-tauri/Cargo.toml --lib --no-run --message-format=json > "$dir/build.jsonl"
if ($LASTEXITCODE) { throw "Build failed" }
$binary=Get-Content "$dir/build.jsonl" | ForEach-Object { ConvertFrom-Json $_ } |
    Where-Object { $_.reason -eq "compiler-artifact" -and $_.profile.test -and $_.executable -and $_.target.name -eq "yeahshot_lib" } |
    Select-Object -Last 1 -ExpandProperty executable
if (!$binary) { throw "No release test binary" }
Copy-Item -LiteralPath $binary -Destination "$dir/trial.exe"
$cases=@{
    reference="reference_webview_lifecycle"
    desktop="capture::continuous"
    soak="sustained_capture_trial"
}
$oldProfile=$env:WEBVIEW2_USER_DATA_FOLDER
$oldDuration=$env:YS_TRIAL_SECONDS
try {
    $env:WEBVIEW2_USER_DATA_FOLDER="$dir\web"
    $env:YS_TRIAL_SECONDS=[string]$Seconds
    $proc=Start-Process "$dir/trial.exe" -ArgumentList $cases[$Mode],"--include-ignored","--nocapture","--test-threads=1" -PassThru -WindowStyle Hidden -RedirectStandardOutput "$dir/out" -RedirectStandardError "$dir/err"
} finally {
    $env:WEBVIEW2_USER_DATA_FOLDER=$oldProfile
    $env:YS_TRIAL_SECONDS=$oldDuration
}
$last=""
"sec,round,private,working,peakWorking,handles,threads" | Set-Content "$dir/stats.csv"
while (!$proc.WaitForExit(1000)) {
    if ($Mode -ne "soak") {continue}
    $line=Get-Content "$dir/out" -Tail 3 | Select-String 'idle [0-9]+ [0-9]+' | Select-Object -Last 1
    if (!$line -or $last -eq $line.Line) {continue}
    $last=$line.Line
    $proc.Refresh()
    $parts=$line.Matches[0].Value.Split(' ')
    "$($parts[2]),$($parts[1]),$($proc.PrivateMemorySize64),$($proc.WorkingSet64),$($proc.PeakWorkingSet64),$($proc.HandleCount),$($proc.Threads.Count)" | Add-Content "$dir/stats.csv"
}
Get-Content "$dir/out" -Tail 15
Get-Content "$dir/err" -Tail 15
if ($proc.ExitCode) {throw "Trial failed, inspect $dir"}
