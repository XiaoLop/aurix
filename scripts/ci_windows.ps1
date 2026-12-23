# Prepare a private OCR runtime on a GitHub-hosted Windows runner.
$ErrorActionPreference = 'Stop'
$root = Join-Path $env:RUNNER_TEMP 'aurix-ocr'
New-Item -ItemType Directory -Path "$root\tessdata" -Force | Out-Null

function Get-VerifiedDownload($Url, $File, $Sha256) {
    Invoke-WebRequest -Uri $Url -OutFile $File -TimeoutSec 180
    if ((Get-FileHash -LiteralPath $File -Algorithm SHA256).Hash -ne $Sha256) {
        throw "Checksum mismatch for $Url"
    }
}

$version = '5.4.0.20240606'
Get-VerifiedDownload "https://github.com/UB-Mannheim/tesseract/releases/download/v$version/tesseract-ocr-w64-setup-$version.exe" "$root\setup.exe" 'C885FFF6998E0608BA4BB8AB51436E1C6775C2BAFC2559A19B423E18678B60C9'
& 7z x "$root\setup.exe" "-o$root" -y 'tesseract.exe' '*.dll' 'doc\*'
if ($LASTEXITCODE -ne 0 -or !(Test-Path "$root\doc\LICENSE")) {
    throw 'Cannot extract Tesseract and its license'
}
$models = @{
    chi_sim = 'A5FCB6F0DB1E1D6D8522F39DB4E848F05984669172E584E8D76B6B3141E1F730'
    eng = '7D4322BD2A7749724879683FC3912CB542F19906C83BCC1A52132556427170B2'
}
foreach ($lang in $models.Keys) {
    Get-VerifiedDownload "https://raw.githubusercontent.com/tesseract-ocr/tessdata_fast/4.1.0/$lang.traineddata" "$root\tessdata\$lang.traineddata" $models[$lang]
}
"AURIX_TESSERACT_DIR=$root" >> $env:GITHUB_ENV
