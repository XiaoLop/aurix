# Run from the project root with PowerShell 7 and a configured Rust toolchain.
param(
    [ValidateRange(1, 1000)][int]$Samples = 20,
    [string]$TestExe
)
$ErrorActionPreference = 'Stop'
if ($TestExe) {
    $exe = (Get-Item -LiteralPath $TestExe).FullName
} else {
    $build = cargo test --release --bin aurix --no-run --message-format=json
    if ($LASTEXITCODE) { throw "Test build failed" }
    $exe = ($build | ConvertFrom-Json | Where-Object {
        $_.target.name -eq 'aurix' -and $_.executable
    }).executable
}
$rows = foreach ($i in 1..$Samples) {
    $root = [IO.Directory]::CreateTempSubdirectory('aurix-a0-').FullName
    New-Item -ItemType File "$root/a0-fixture" | Out-Null
    foreach ($name in (Get-Content plugins/bundled.json -Raw | ConvertFrom-Json).id) {
        $dir = New-Item -ItemType Directory "$root/plugins/$name" -Force
        Copy-Item "plugins/$name/plugin.json" $dir
        if (Test-Path "plugins/$name/main.py") { Copy-Item "plugins/$name/main.py" $dir }
    }
    Add-Content "$root/plugins/calculator/main.py" @('', 'import os, pathlib',
        '(pathlib.Path(__file__).resolve().parents[2] / "worker").write_text(str(os.getpid()))')
    $info = [Diagnostics.ProcessStartInfo]::new($exe, '--ignored a0_palette_process --nocapture')
    $info.UseShellExecute = $false
    $info.RedirectStandardOutput = $true
    $info.Environment['AURIX_DATA_DIR'] = $root
    $info.Environment['PYTHONPATH'] = "$PWD/python"
    if (!$env:AURIX_PYTHON) { $info.Environment['AURIX_PYTHON'] = (Get-Command python.exe).Source }
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $proc = [Diagnostics.Process]::Start($info)
    $times = @()
    $ready = $null
    $frame = $null
    while ($null -ne ($line = $proc.StandardOutput.ReadLine())) {
        if ($line -match 'A0_READY (\d+)') {
            $ready = $watch.Elapsed.TotalMilliseconds
            $frame = [double]$Matches[1] / 1000
        }
        if ($line -match 'A0_PREVIEW (\d+)') {
            $times += [double]$Matches[1] / 1000
            if ($times.Count -eq 2) {
                Start-Sleep -Milliseconds 100
                $worker = Get-Process -Id (Get-Content "$root/worker")
                $memory = ($proc.WorkingSet64 + $worker.WorkingSet64) / 1MB
            }
        }
    }
    $proc.WaitForExit()
    if ($proc.ExitCode -or !$ready -or $times.Count -ne 2) { throw "Trial failed in $root" }
    if (!$worker.WaitForExit(5000)) { throw "Worker still alive in $root" }
    [pscustomobject]@{ ReadyMs=$ready; FrameMs=$frame; ColdMs=$times[0]; WarmMs=$times[1]; IdleMiB=$memory }
    $proc.Dispose()
    $worker.Dispose()
    $fixture = Get-Item -LiteralPath $root
    if ($fixture.Parent.FullName -eq [IO.Path]::TrimEndingDirectorySeparator([IO.Path]::GetTempPath()) -and
        $fixture.Name.StartsWith('aurix-a0-') -and
        (Test-Path -LiteralPath (Join-Path $fixture.FullName 'a0-fixture'))) {
        Remove-Item -LiteralPath $fixture.FullName -Recurse -Force
    }
}
$rows = @($rows)
$rows | Format-Table
foreach ($key in 'ReadyMs','FrameMs','ColdMs','WarmMs','IdleMiB') {
    $values = $rows.$key | Sort-Object
    "$key P50=$($values[[math]::Ceiling($Samples*.5)-1]) P95=$($values[[math]::Ceiling($Samples*.95)-1])"
}
