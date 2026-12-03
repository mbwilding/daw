# Sign files with the certificate in the WINDOWS_CERTIFICATE secret (a base64 .pfx) and
# WINDOWS_CERTIFICATE_PASSWORD. Without the secret it leaves them unsigned.
param([Parameter(ValueFromRemainingArguments)] [string[]] $Files)
if (-not $env:WINDOWS_CERTIFICATE) {
    Write-Host "No WINDOWS_CERTIFICATE secret: leaving $Files unsigned"
    exit 0
}
$pfx = Join-Path $env:RUNNER_TEMP "daw.pfx"
[IO.File]::WriteAllBytes($pfx, [Convert]::FromBase64String($env:WINDOWS_CERTIFICATE))
$kits = "${env:ProgramFiles(x86)}\Windows Kits\10\bin"
$signtool = Get-ChildItem $kits -Recurse -Filter signtool.exe | Where-Object { $_.Directory.Name -eq 'x64' } | Sort-Object FullName | Select-Object -Last 1
if (-not $signtool) { throw "signtool.exe isn't under $kits" }
try {
    & $signtool.FullName sign /f $pfx /p $env:WINDOWS_CERTIFICATE_PASSWORD /fd sha256 /tr http://timestamp.digicert.com /td sha256 $Files
    if ($LASTEXITCODE) { throw "signtool failed" }
} finally {
    Remove-Item $pfx
}
