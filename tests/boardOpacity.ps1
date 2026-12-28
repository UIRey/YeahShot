# Run after npm run build. Verify the blended pixels over a contrasting desktop.
$ErrorActionPreference="Stop"
$d=Join-Path $env:TEMP ("ys-alpha-pixel-"+[guid]::NewGuid());New-Item -ItemType Directory -Path $d|Out-Null
$css=[regex]::Matches((Get-Content dist/index.html -Raw),'[a-zA-Z0-9_-]+\.css') |ForEach-Object {Get-Content "dist/assets/$($_.Value)" -Raw}
$img=[Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes('<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><rect width="100" height="100" fill="red"/></svg>'))
$cards=foreach($a in 15,50,68,100){
$alpha=$a/100
@"
<div class="ys-workspace prism-shell-bg" style="--board-opacity:$alpha;position:relative;width:150px;height:100px">
<div data-board-stage><div data-board-world style="position:absolute;left:0;top:0">
<div data-board-item style="position:absolute;left:20px;width:110px;height:100px;background:lime"></div>
<div data-board-item style="position:absolute;width:100px;height:100px"><img src="data:image/svg+xml;base64,$img"></div>
</div></div></div>
"@
}
"<style>$css</style><body class='ys-trace'><div id='root' style='display:flex'>$cards</div></body>"|Set-Content "$d/inner.html"
'<style>body{margin:0;background:blue}</style><iframe src="inner.html" width="700" height="200" style="border:none"></iframe>'|Set-Content "$d/outer.html"
$env:YS_PIXEL=$d
@'
const d=process.env.YS_PIXEL
const r=require('child_process').spawnSync(process.env.CHROME_PATH || 'C:/Program Files/Google/Chrome/Application/chrome.exe',['--headless','--allow-file-access-from-files','--no-first-run','--user-data-dir='+d+'/profile','--window-size=800,440','--force-device-scale-factor=1','--virtual-time-budget=2000','--force-prefers-reduced-motion','--screenshot='+d+'/alpha.png',require('url').pathToFileURL(d+'/outer.html').href],{windowsHide:true})
if(r.status!==0)throw Error(r.stderr)
'@ | node
if ($LASTEXITCODE) { throw "Could not render test fixture" }
Add-Type -AssemblyName System.Drawing
$im=[Drawing.Bitmap]::new("$d/alpha.png")
$i=0
foreach($p in 15,50,68,100){
$a=[math]::Round(255*$p/100)
foreach($x in 10,55,115,140){
$color=$im.GetPixel(150*$i+$x,50)
"$p% $x $color"
$r=if($x -lt 100){$a}else{0}
$g=if($x -eq 115){$a}else{0}
if([math]::Abs($color.R-$r) -gt 2 -or [math]::Abs($color.G-$g) -gt 2 -or [math]::Abs($color.B-255+$r+$g) -gt 2){throw 'bad alpha'}
}
$i++
}
$im.Dispose()
Write-Output "Board opacity checks passed"
