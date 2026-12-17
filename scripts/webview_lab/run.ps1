param([ValidateSet('Manual','Auto','Missing')][string]$Mode='Manual', [ValidateRange(1,50)][int]$Cycles=4)
$ErrorActionPreference='Stop'
$lab=[IO.Directory]::CreateTempSubdirectory('AURIX C1 中文 ').FullName
Write-Host "C1 report: $lab/report.txt"
$version='1.0.4402.50'
$zip=Join-Path $env:TEMP "webview2-$version.zip"
if (!(Test-Path -LiteralPath $zip)) {
    Invoke-WebRequest "https://api.nuget.org/v3-flatcontainer/microsoft.web.webview2/$version/microsoft.web.webview2.$version.nupkg" -OutFile $zip
}
if ((Get-FileHash $zip).Hash -ne 'CE932A5FC2E49A050839434EEC3D31F8FF0B7CB8E2FFCC79CB541B256F4B1F2B') { throw 'WebView2 SDK digest mismatch' }
Expand-Archive -LiteralPath $zip -DestinationPath "$lab/sdk"
Copy-Item "$lab/sdk/lib/net462/Microsoft.Web.WebView2.Core.dll","$lab/sdk/lib/net462/Microsoft.Web.WebView2.WinForms.dll","$lab/sdk/runtimes/win-x64/native/WebView2Loader.dll" $lab
New-Item -ItemType Directory "$lab/ui" | Out-Null
foreach ($file in 'index.html','style.css','editor.js') { Copy-Item "$PSScriptRoot/ui/$file" "$lab/ui" }
& "$env:windir/Microsoft.NET/Framework64/v4.0.30319/csc.exe" /nologo /platform:x64 /codepage:65001 "/out:$lab/Lab.exe" "/r:$lab/Microsoft.Web.WebView2.Core.dll" "/r:$lab/Microsoft.Web.WebView2.WinForms.dll" (Join-Path $PSScriptRoot Lab.cs)
if ($LASTEXITCODE) { throw 'C1 adapter build failed' }
Push-Location "$PSScriptRoot/../.."
try {
    $build = cargo test --release --locked --bin aurix --no-run --message-format=json
    if ($LASTEXITCODE) { throw 'C1 host build failed' }
    $exe = ($build | ConvertFrom-Json | Where-Object { $_.target.name -eq 'aurix' -and $_.executable }).executable
    $info=[Diagnostics.ProcessStartInfo]::new($exe,'--ignored c1_detached_editor --nocapture')
    $info.UseShellExecute=$false
    $info.Environment['AURIX_DATA_DIR']="$lab/data"
    $info.Environment['AURIX_C1_EXE']="$lab/Lab.exe"
    $info.Environment['AURIX_C1_MODE']=$Mode
    $info.Environment['AURIX_C1_CYCLES']=[string]$Cycles
    $info.Environment['AURIX_PYTHON']="$PWD/.venv/Scripts/python.exe"
    $proc=[Diagnostics.Process]::Start($info)
    $proc.WaitForExit()
    Get-Content "$lab/report.txt" -Encoding utf8
    if ($proc.ExitCode) { throw 'C1 check failed' }
} finally { Pop-Location }
