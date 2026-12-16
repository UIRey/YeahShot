# Build quick_trial with tauri/custom-protocol first. All data and WebView profiles are isolated.
$Mode="quick"
$ErrorActionPreference="Stop"
$dir=Join-Path $env:TEMP ("YeahShot-Memory-"+[guid]::NewGuid())
New-Item -ItemType Directory -Path $dir | Out-Null
New-Item -ItemType File -Path "$dir/portable.flag" | Out-Null
Copy-Item -LiteralPath src-tauri/target/debug/examples/quick_trial.exe -Destination $dir
$prior=$env:WEBVIEW2_USER_DATA_FOLDER
try{
 $env:WEBVIEW2_USER_DATA_FOLDER="$dir/web"
 $proc=Start-Process "$dir/quick_trial.exe" -PassThru -WindowStyle Hidden -RedirectStandardOutput "$dir/out" -RedirectStandardError "$dir/err"
}finally{$env:WEBVIEW2_USER_DATA_FOLDER=$prior}
$watch=[Diagnostics.Stopwatch]::StartNew()
$rows=while(!$proc.WaitForExit(350)){
 if($watch.Elapsed.TotalSeconds -gt 65){throw "Timeout $dir"}
 $stage=(Get-Content "$dir/out" | Select-String "^stage " | Select-Object -Last 1)
 if(!$stage){continue}
 $tree=Get-CimInstance Win32_Process -Property ProcessId,ParentProcessId,PrivatePageCount,Name
 $ids=@($proc.Id)
 foreach($level in 1..4){$ids+=@(($tree|Where-Object ParentProcessId -in $ids).ProcessId)}
 $all=@($tree|Where-Object ProcessId -in $ids)
 if($proc.HasExited){break}
 $proc.Refresh()
 [pscustomobject]@{cpuMs=[math]::Round($proc.TotalProcessorTime.TotalMilliseconds,2);ms=$watch.ElapsedMilliseconds;stage=$stage.Line.Split(" ")[1];processes=$all.Count;privateMiB=[math]::Round(($all|Measure-Object -Property PrivatePageCount -Sum).Sum/1MB,2)}
}
Get-Content "$dir/out"
if($proc.ExitCode -ne 0){Get-Content "$dir/err" -Tail 10;throw "Trial failed $dir"}
$rows|Export-Csv -NoTypeInformation ".memory-$Mode.csv"
$rows | Format-Table
