# Dot-source in a dedicated PowerShell session. No machine-wide environment changes.
param(
    [Parameter(Mandatory)][string]$BuildRoot,
    [Parameter(Mandatory)][string]$ToolchainBin
)
$BuildRoot = [IO.Path]::GetFullPath($BuildRoot)
$ToolchainBin = (Resolve-Path -LiteralPath $ToolchainBin -ErrorAction Stop).Path
foreach ($tool in 'x86_64-w64-mingw32-clang.exe','llvm-ar.exe','x86_64-w64-mingw32-windres.exe') {
    if (!(Test-Path -LiteralPath (Join-Path $ToolchainBin $tool) -PathType Leaf)) {
        throw "Missing LLVM-MinGW tool: $tool"
    }
}
$env:CC = Join-Path $ToolchainBin 'x86_64-w64-mingw32-clang.exe'
$env:AR = Join-Path $ToolchainBin 'llvm-ar.exe'
$env:WINDRES = Join-Path $ToolchainBin 'x86_64-w64-mingw32-windres.exe'
$env:PATH = "$ToolchainBin;$env:PATH"
$env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER = $env:CC
$env:RUSTFLAGS = "$env:RUSTFLAGS -C link-self-contained=yes".Trim()
$env:CARGO_TARGET_DIR = "$BuildRoot-target"
$env:TEMP = [IO.Directory]::CreateDirectory("$BuildRoot-temp").FullName
$env:TMP = $env:TEMP
