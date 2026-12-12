# Run from the workspace root after cargo build --profile fast -p daw.
param(
    [string]$Exe = "target/fast/daw.exe",
    [string]$Output = "target/bench.json",
    [string]$Baseline,
    [string]$CompareExe,
    [switch]$Large,
    [ValidateRange(1, 20)][int]$Runs = 3,
    [ValidateRange(1, 60)][int]$Seconds = 3,
    [ValidateRange(0, 500)][double]$Tolerance = 25
)
$ErrorActionPreference = "Stop"
function Get-MedianValue($values) {
    $sorted = @($values | Sort-Object)
    $sorted[[int][Math]::Floor($sorted.Count / 2)]
}
function Measure-AudioRun($Exe, $tracks, $block) {
    $json = "target/bench-$PID.json"
    $log = "target/bench-$PID.log"
    $argsList = "bench --tracks $tracks --synths 4 --rate 48000 --seconds $Seconds --block $block --json $json"
    $opts = @{ FilePath=$Exe; ArgumentList=$argsList; PassThru=$true; RedirectStandardOutput=$log }
    if ($IsWindows) { $opts.WindowStyle = 'Hidden' }
    $proc = Start-Process @opts
    $peak = 0
    while (!$proc.WaitForExit(20)) {
        $proc.Refresh()
        $peak = [Math]::Max([long]$peak, [long]$proc.PeakWorkingSet64)
    }
    $proc.WaitForExit()
    if ($proc.ExitCode -ne 0) { throw "Benchmark failed. See $log" }
    $proc.Dispose()
    $data = Get-Content -LiteralPath $json -Raw | ConvertFrom-Json
    if ($data.debug) { throw "Use an optimised build" }
    $e = $data.engine
    [pscustomobject]@{ p50=$e.block_ms.p50; p99=$e.block_ms.p99; fader=$e.fader_ms; edit=$e.recompile_ms
        compile=$e.compile_ms; renderMs=1000 * $data.render.seconds; speed=$data.render.realtime; peakMiB=$peak / 1MB; missed=$e.over_budget; blocks=$e.blocks; threads=$e.threads; hash=$data.render.hash }
    Remove-Item -LiteralPath $json, $log
}
function Get-AudioRow($samples, $tracks, $block) {
    $row = [ordered]@{ tracks=$tracks; block=$block; seconds=$Seconds; threads=@($samples)[0].threads; hash=@($samples)[0].hash }
    foreach ($key in 'p50','p99','fader','edit','compile','renderMs','speed','peakMiB','missed','blocks') {
        $row[$key] = Get-MedianValue $samples.$key
    }
    if (@($samples | Where-Object { $_.hash -ne $row.hash }).Count) { throw "Inconsistent render hash at $tracks tracks / $block frames" }
    [pscustomobject]$row
}
if ($CompareExe -and $Baseline) { throw "Choose either CompareExe or Baseline" }
$old = if ($Baseline) { Get-Content -Raw -LiteralPath $Baseline | ConvertFrom-Json }
$results = @()
$references = @()
$failures = @()
$sizes = @(48, 128)
if ($Large) { $sizes += 250, 500 }
foreach ($tracks in $sizes) {
    foreach ($block in 32, 64, 128, 256) {
        if ($tracks -ge 128 -and $block -ne 256) { continue }
        # Reverse order each pair to balance warm-up and gradual CPU clock changes.
        $samples = @()
        $base = @()
        foreach ($i in 1..$Runs) {
            if ($CompareExe -and $i % 2) { $base += Measure-AudioRun $CompareExe $tracks $block }
            $samples += Measure-AudioRun $Exe $tracks $block
            if ($CompareExe -and !($i % 2)) { $base += Measure-AudioRun $CompareExe $tracks $block }
        }
        $row = Get-AudioRow $samples $tracks $block
        $results += $row
        if ($CompareExe) {
            $old = Get-AudioRow $base $tracks $block
            $references += $old
        }
        if ($Baseline -or $CompareExe) {
            $ref = $old | Where-Object { $_.tracks -eq $tracks -and $_.block -eq $block -and $_.seconds -eq $Seconds -and $_.threads -eq $row.threads }
            if (!$ref) { throw "Missing comparable baseline for $tracks tracks at $block frames" }
            if ($ref.hash -ne $row.hash) { $failures += "$tracks tracks / $block frames rendered different samples" }
            $metrics = @('p50','p99','fader','edit','peakMiB')
            if ($ref.renderMs -gt 0) { $metrics += 'renderMs' }
            foreach ($key in $metrics) {
                if ($row[$key] -gt $ref.$key * (1 + $Tolerance / 100)) {
                    $failures += "$tracks tracks / $block frames / $key increased from $($ref.$key) to $($row[$key])"
                }
            }
        }
    }
}
if ($CompareExe) { $references | ConvertTo-Json | Set-Content -LiteralPath "$Output.baseline.json" }
$results | ConvertTo-Json | Set-Content -LiteralPath $Output
$results | Format-Table tracks, block, threads, p50, p99, fader, edit, renderMs, speed, peakMiB, missed, blocks
if ($failures.Count) { throw ($failures -join [Environment]::NewLine) }
