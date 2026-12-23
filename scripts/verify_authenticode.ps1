param(
    [Parameter(Mandatory)][string]$Path,
    [Parameter(Mandatory)][string]$Publisher
)
$ErrorActionPreference = 'Stop'
$signature = Get-AuthenticodeSignature -LiteralPath $Path
if ($signature.Status -ne 'Valid' -or $signature.SignatureType -ne 'Authenticode') {
    throw "Expected a trusted embedded Authenticode signature on $Path. Status $($signature.Status)"
}
if (-not $signature.TimeStamperCertificate) {
    throw "Missing timestamp on $Path"
}
if ($signature.SignerCertificate.Subject -cne $Publisher) {
    throw "Unexpected publisher on $Path. Found $($signature.SignerCertificate.Subject)"
}
Write-Host "Verified Authenticode and timestamp on $Path ($Publisher)"
