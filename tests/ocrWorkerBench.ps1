# Measure the actual worker pipe without clipboard, screenshots or client-side memoization.
param([string]$Exe = "src-tauri/target/release/yeahshot.exe")
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing
$Exe = (Resolve-Path $Exe).Path
function New-OcrInput([int]$Lines) {
    $width = 620
    $height = 54 * $Lines + 56
    $image = [Drawing.Bitmap]::new($width,$height)
    $g = [Drawing.Graphics]::FromImage($image)
    $font = [Drawing.Font]::new("Microsoft YaHei",24)
    try {
        $g.Clear([Drawing.Color]::FromArgb(28,28,28))
        for($i=0;$i -lt $Lines;$i++) {
            $g.DrawString("智能词组识别  完整词",$font,[Drawing.Brushes]::White,24,30+54*$i)
        }
        $rect = [Drawing.Rectangle]::new(0,0,$width,$height)
        $data = $image.LockBits($rect,[Drawing.Imaging.ImageLockMode]::ReadOnly,[Drawing.Imaging.PixelFormat]::Format32bppArgb)
        try {
            # Greyscale fixture, so RGBA and BGRA coincide.
            $buf = [byte[]]::new(16+$width*$height*4)
            [Text.Encoding]::ASCII.GetBytes("OCR2").CopyTo($buf,0)
            [BitConverter]::GetBytes([int]$width).CopyTo($buf,5)
            [BitConverter]::GetBytes([int]$height).CopyTo($buf,9)
            $buf[13]=$buf[14]=$buf[15]=28
            [Runtime.InteropServices.Marshal]::Copy($data.Scan0,$buf,16,$buf.Length-16)
            return ,$buf
        } finally { $image.UnlockBits($data) }
    } finally { $font.Dispose(); $g.Dispose(); $image.Dispose() }
}
foreach($lines in 1,10) {
    $payload = New-OcrInput $lines
    foreach($mode in "0","1") {
        $info = [Diagnostics.ProcessStartInfo]::new($Exe,"--yeahshot-ocr-worker-v1")
        $info.CreateNoWindow = $true
        $info.UseShellExecute = $false
        $info.RedirectStandardInput = $true
        $info.RedirectStandardOutput = $true
        $info.Environment["YEAHSHOT_OCR_PIPE"]="1"
        $info.Environment["YEAHSHOT_DIRECTML"]=$mode
        $worker = [Diagnostics.Process]::Start($info)
        try {
            $reader = [IO.BinaryReader]::new($worker.StandardOutput.BaseStream)
            $samples = foreach($trial in 0..5) {
                $sw = [Diagnostics.Stopwatch]::StartNew()
                $worker.StandardInput.BaseStream.Write($payload,0,$payload.Length)
                $worker.StandardInput.BaseStream.Flush()
                $size = $reader.ReadUInt32()
                if ($size -gt 16MB) { throw "Invalid response" }
                $result = [Text.Encoding]::UTF8.GetString($reader.ReadBytes($size))
                $sw.Stop()
                if (([regex]::Matches($result,"智能词组识别")).Count -ne $lines -or
                    ([regex]::Matches($result,"完整词")).Count -ne $lines) { throw "OCR mismatch: $result" }
                [Math]::Round($sw.Elapsed.TotalMilliseconds,1)
            }
            [pscustomobject]@{Lines=$lines;DirectMLRequested=$mode;ColdMs=$samples[0];WarmMedianMs=($samples[1..5] | Sort-Object)[2]}
        } finally {
            $worker.StandardInput.Close()
            if (!$worker.WaitForExit(5000)) { $worker.Kill() }
            $worker.Dispose()
        }
    }
}
