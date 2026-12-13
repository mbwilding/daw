# Run from the repository root. Never package a live profile.
param([Parameter(Mandatory)][string]$OutputDirectory)
$ErrorActionPreference = 'Stop'
$revision = git rev-parse --short=10 HEAD
if ($LASTEXITCODE -ne 0 -or !$revision) { throw 'Cannot identify build' }
if (git status --porcelain) { throw 'Commit changes before packaging' }
$stage = Join-Path ([IO.Path]::GetFullPath($OutputDirectory)) "daw-private-$revision"
if ((Test-Path -LiteralPath $stage) -or (Test-Path -LiteralPath "$stage.zip")) { throw 'Use a fresh output directory' }
$previous = $env:DAW_BUILD_ID
try {
    $env:DAW_BUILD_ID = $revision
    cargo build --locked --profile fast -p daw
    if ($LASTEXITCODE -ne 0) { throw 'Build failed' }
} finally {
    $env:DAW_BUILD_ID = $previous
}
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
$exe = Join-Path $target 'fast/daw.exe'
@"
from pathlib import Path
import sys
exe = Path(sys.argv[1]).read_bytes()
if sys.argv[2].encode() not in exe:
    raise SystemExit("Build ID missing")
for rel in ("models/Granophyre.nam", "models/Plumes.nam", "impulses/ZillaCabDjent.wav"):
    data = (Path("crates/daw-assets/src") / rel).read_bytes()
    if not data or data not in exe:
        raise SystemExit("Missing embedded asset " + rel)
    print("Verified", rel)
"@ | python - $exe $revision
if ($LASTEXITCODE -ne 0) { throw 'Executable verification failed' }
New-Item -ItemType Directory -Path $stage | Out-Null
Copy-Item -LiteralPath $exe, 'LICENSE', 'docs/LICENSING.md', 'packaging/windows/START-HERE.txt' -Destination $stage
New-Item -ItemType File -Path (Join-Path $stage 'portable') | Out-Null
Set-Content -LiteralPath (Join-Path $stage 'build.txt') -Value $revision -Encoding ascii
Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip = [IO.Compression.ZipFile]::Open("$stage.zip", 'Create')
try {
    foreach ($name in 'daw.exe','portable','build.txt','LICENSE','LICENSING.md','START-HERE.txt') {
        [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, (Join-Path $stage $name), $name) | Out-Null
    }
} finally {
    $zip.Dispose()
}
$hash = (Get-FileHash -LiteralPath "$stage.zip" -Algorithm SHA256).Hash
Set-Content -LiteralPath "$stage.zip.sha256" -Value "$hash  $([IO.Path]::GetFileName($stage)).zip" -Encoding ascii
Write-Output "$stage.zip $hash"
