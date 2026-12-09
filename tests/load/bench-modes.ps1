# Benchmark mode B (batch) vs mode C (write-behind) at several arrival rates. Mode A was removed (ADR-007).
# For each (mode, rate): restart the worker in that mode, send N messages, verify, and record
# webhook latency, persistence latency, throughput, PostgreSQL write counters, batches.
#   .\tests\load\bench-modes.ps1                          default 5000 msgs @ 200/500/1000 req/s
#   .\tests\load\bench-modes.ps1 -Count 10000 -Rates 1000,2000
#   .\tests\load\bench-modes.ps1 -Rates 100,200 -Repeat 3     (summary = median of the repeats)
param([int]$Count = 5000, [int[]]$Rates = @(200, 500, 1000), [string[]]$Modes = @("batch", "write-behind"), [int]$Conversations = 200, [int]$Repeat = 1)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready

function Get-PgCounters {
    Start-Sleep 2   # PG flushes per-backend stats at most once per second
    $row = Invoke-Psql "SELECT xact_commit, tup_inserted, tup_updated, tup_deleted FROM pg_stat_database WHERE datname = 'mtmpage'"
    $p = "$row".Trim().Split("|")
    [pscustomobject]@{ Commits = [long]$p[0]; Inserted = [long]$p[1]; Updated = [long]$p[2]; Deleted = [long]$p[3] }
}

function Invoke-SimText([string[]]$SimArgs) {
    Push-Location $Backend
    try { (& "$Bin\mtm-sim.exe" @SimArgs 2>&1 | ForEach-Object { "$_" }) -join "`n" } finally { Pop-Location }
}

function Get-Num([string]$Text, [string]$Pattern) {
    $m = [regex]::Match($Text, $Pattern)
    if ($m.Success) { [double]$m.Groups[1].Value } else { [double]::NaN }
}

$rows = foreach ($rep in 1..$Repeat) { foreach ($rate in $Rates) {
    foreach ($mode in $Modes) {
        Restart-Worker $mode
        $run = New-RunId "bench-$mode-$rate"
        Write-Step "$mode @ $rate req/s ($Count messages) run=$run"
        $before = Get-PgCounters
        $send = Invoke-SimText @("send", "--run", $run, "--count", $Count, "--rate", $rate, "--conversations", $Conversations, "--concurrency", 256)
        $verify = Invoke-SimText @("verify", "--run", $run, "--wait", 180)
        $after = Get-PgCounters
        $log = Get-Content "$Logs\worker.main-$mode.out.log" -ErrorAction SilentlyContinue
        $batches = ($log | Select-String '"stage":"batch.committed"').Count
        $stored = Get-Num $verify "stored=(\d+)"
        $row = [pscustomobject]@{
            Mode            = $mode
            Rate            = $rate
            Run             = $rep
            Result          = if ($verify -match "RESULT PASS") { "PASS" } else { "FAIL" }
            "Sent/s"        = Get-Num $send "actual (\d+) req/s"
            "Hook p95"      = Get-Num $send "webhook latency \(200\) p50=[\d.]+ms p95=([\d.]+)ms"
            "Persist p50"   = Get-Num $verify "persistence latency .*? p50=([\d.]+)ms"
            "Persist p95"   = Get-Num $verify "persistence latency .*? p95=([\d.]+)ms"
            "Persist p99"   = Get-Num $verify "persistence latency .*? p99=([\d.]+)ms"
            "Commit msg/s"  = Get-Num $verify "= (\d+) msg/s"
            Commits         = $after.Commits - $before.Commits
            "Rows ins+upd"  = ($after.Inserted - $before.Inserted) + ($after.Updated - $before.Updated)
            Batches         = if ($mode -eq "batch") { $batches } else { "-" }
            "Avg batch"     = if ($mode -eq "batch" -and $batches) { [math]::Round($stored / $batches, 1) } else { "-" }
        }
        $row | Format-List | Out-Host
        if ($row.Result -ne "PASS") { Write-Host $verify }
        $row
    }
} }

Write-Step "Benchmark summary ($Count messages per run, latencies in ms)"
$rows | Format-Table -AutoSize | Out-Host
if ($Repeat -gt 1) {
    Write-Step "Median of $Repeat runs per (mode, rate), latencies in ms"
    $rows | Group-Object Mode, Rate | ForEach-Object {
        $g = $_.Group
        $med = { param($col) Get-Median ($g | ForEach-Object { [double]$_.$col }) }
        [pscustomobject]@{
            Mode           = $g[0].Mode
            Rate           = $g[0].Rate
            Passed         = "$(@($g | Where-Object Result -eq 'PASS').Count)/$($g.Count)"
            "Hook p95"     = & $med "Hook p95"
            "Persist p50"  = & $med "Persist p50"
            "Persist p95"  = & $med "Persist p95"
            "Persist p99"  = & $med "Persist p99"
            "Commit msg/s" = & $med "Commit msg/s"
            "Commits"      = & $med "Commits"
        }
    } | Format-Table -AutoSize | Out-Host
}
$out = Join-Path $Backend ("runs\bench-" + (Get-Date -Format "yyyyMMdd-HHmmss") + ".csv")
New-Item -ItemType Directory -Force (Split-Path $out) | Out-Null
$rows | Export-Csv -NoTypeInformation -Encoding UTF8 $out
Write-Host "saved $out"
