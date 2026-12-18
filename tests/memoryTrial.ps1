# Build idle_trial with tauri/custom-protocol first. All data and WebView profiles are isolated.
param([ValidateSet("baseline","optimized","guards","stress")][string]$Mode="optimized")
$ErrorActionPreference="Stop"
$dir=Join-Path $env:TEMP ("YeahShot-Memory-"+[guid]::NewGuid())
New-Item -ItemType Directory -Path $dir | Out-Null
New-Item -ItemType File -Path "$dir/portable.flag" | Out-Null
Copy-Item -LiteralPath src-tauri/target/debug/examples/idle_trial.exe -Destination $dir
$prior=$env:WEBVIEW2_USER_DATA_FOLDER
try{
 $env:WEBVIEW2_USER_DATA_FOLDER="$dir/web"
 $flags=@{baseline="--keep";optimized="--release";guards="--guards";stress="--stress"}
 $proc=Start-Process "$dir/idle_trial.exe" -ArgumentList $flags[$Mode] -PassThru -WindowStyle Hidden -RedirectStandardOutput "$dir/out" -RedirectStandardError "$dir/err"
}finally{$env:WEBVIEW2_USER_DATA_FOLDER=$prior}
$watch=[Diagnostics.Stopwatch]::StartNew()
$rows=while(!$proc.WaitForExit(350)){
 if($watch.Elapsed.TotalSeconds -gt 120){throw "Timeout $dir"}
 $stage=(Get-Content "$dir/out" | Select-String "^stage " | Select-Object -Last 1)
 if(!$stage){continue}
 $tree=Get-CimInstance Win32_Process -Property ProcessId,ParentProcessId,PrivatePageCount,Name
 # CIM enumeration can span a transition from idle to reopening.
 $after=(Get-Content "$dir/out" | Select-String "^stage " | Select-Object -Last 1)
 if($after.Line -ne $stage.Line){continue}
 $ids=@($proc.Id)
 foreach($level in 1..4){$ids+=@(($tree|Where-Object ParentProcessId -in $ids).ProcessId)}
 $all=@($tree|Where-Object ProcessId -in $ids)
 [pscustomobject]@{ms=$watch.ElapsedMilliseconds;stage=$stage.Line.Split(" ")[1];processes=$all.Count;webviews=@($all | Where-Object Name -eq "msedgewebview2.exe").Count;privateMiB=[math]::Round(($all|Measure-Object -Property PrivatePageCount -Sum).Sum/1MB,2)}
}
Get-Content "$dir/out"
if($proc.ExitCode -ne 0){Get-Content "$dir/err" -Tail 10;throw "Trial failed $dir"}
$rows|Export-Csv -NoTypeInformation ".memory-$Mode.csv"
$idle=@($rows | Where-Object stage -eq idle)
$idle | Format-Table
if($Mode -ne "baseline" -and (!$idle.Count -or $idle[-1].webviews -ne 0)){
 throw "No idle sample without WebView2 in $dir"
}
