# Mode B tuning: which BATCH_SIZE and FLUSH_INTERVAL_MS to use.
#  1. Interval sweep (latency): $Rate req/s with a WebSocket client, BATCH_SIZE=100,
#     FLUSH_INTERVAL_MS in $Intervals (0 = adaptive: write as soon as nothing else is queued).
#  2. Size sweep (capacity): enqueue $DrainCount messages with the worker stopped, then drain with
#     BATCH_SIZE in $Sizes (FLUSH_INTERVAL_MS=200). Measures msg/s and PG commits per message.
#   .\tests\load\bench-batch-sweep.ps1
param([int]$Rate = 100, [int]$Seconds = 30, [int[]]$Intervals = @(0, 20, 50, 100, 200),
      [int[]]$Sizes = @(25, 50, 100, 200, 500), [int]$DrainCount = 5000, [int]$Repeat = 2)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
. "$PSScriptRoot\loadrun.ps1"
Wait-Ready
$stamp = Get-Date -Format "yyyyMMdd-HHmmss"
function Get-Stage($r, $name, $q) { ($r.Stages | Where-Object Stage -like "$name*" | Select-Object -First 1).$q }

# ---- 1. interval sweep
$lat = foreach ($rep in 1..$Repeat) { foreach ($iv in $Intervals) {
    $r = Invoke-LoadRun -Mode batch -Rate $Rate -Count ($Rate * $Seconds) -WorkerEnv @{ BATCH_SIZE = "100"; FLUSH_INTERVAL_MS = "$iv" } -Tag "iv$iv"
    [pscustomobject]@{
        Interval = if ($iv -eq 0) { "0 (adaptive)" } else { "$iv ms" }; Run = $rep; Result = $r.Result
        "Batch wait p95" = Get-Stage $r "3 batch wait" "P95"
        "DB p50" = Get-Stage $r "= total DB" "P50"; "DB p95" = Get-Stage $r "= total DB" "P95"
        "UI p50" = Get-Stage $r "= total UI persisted" "P50"; "UI p95" = Get-Stage $r "= total UI persisted" "P95"
        "Commits/msg" = $r.Load."commits/msg"; "Stmts/msg" = $r.Load."stmts/msg"
    }
} }

# ---- 2. size sweep (drain)
$cap = foreach ($rep in 1..$Repeat) { foreach ($size in $Sizes) {
    $run = New-RunId "sweep-b$size"
    Write-Step "BATCH_SIZE=${size}: enqueue $DrainCount with the worker stopped (run=$run)"
    Get-Process mtm-worker -ErrorAction SilentlyContinue | Stop-Process -Force
    Invoke-Sim @("send", "--run", $run, "--count", $DrainCount, "--rate", 300, "--conversations", 200, "--concurrency", 128) | Out-Null
    $accepted = (Get-Content (Join-Path $Backend "runs\$run\accepted.txt") | Measure-Object -Line).Lines
    $before = Reset-PgLoad
    $t0 = ("$(Invoke-Psql "/* bench */ SELECT to_char(clock_timestamp() AT TIME ZONE 'UTC', 'YYYY-MM-DD HH24:MI:SS.US')")").Trim()
    $env:PROCESSING_MODE = "batch"
    Start-Worker "sweep-b$size" @{ BATCH_SIZE = "$size"; FLUSH_INTERVAL_MS = "200" } | Out-Null
    $drained = Wait-Drained $run 300
    $load = Get-PgLoad $before $accepted
    $drain = [double]("$(Invoke-Psql "/* bench */ SELECT extract(epoch FROM max(pg_xact_commit_timestamp(xmin)) - '$t0'::timestamp AT TIME ZONE 'UTC') FROM messages WHERE external_message_id LIKE '$run-%'")").Trim()
    $ok = $drained -and (Invoke-Sim @("verify", "--run", $run, "--wait", 30))
    [pscustomobject]@{
        "Batch size" = $size; Run = $rep; Result = if ($ok) { "PASS" } else { "FAIL" }; Messages = $accepted
        "Drain s" = [math]::Round($drain, 2); "Msg/s" = [math]::Round($accepted / $drain, 0)
        "Commits/msg" = $load."commits/msg"; "Stmts/msg" = $load."stmts/msg"; "WAL KB/msg" = $load."WAL KB/msg"
    }
} }

Write-Step "1. FLUSH_INTERVAL_MS sweep at $Rate req/s (BATCH_SIZE=100), median of $Repeat runs, ms"
$latSum = $lat | Group-Object Interval | ForEach-Object {
    $g = $_.Group; $o = [ordered]@{ Interval = $_.Name; Passed = "$(@($g | Where-Object Result -eq 'PASS').Count)/$($g.Count)" }
    foreach ($c in "Batch wait p95", "DB p50", "DB p95", "UI p50", "UI p95", "Commits/msg", "Stmts/msg") { $o[$c] = Get-Median ($g | ForEach-Object { [double]$_.$c }) }
    [pscustomobject]$o
}
$latSum | Format-Table -AutoSize | Out-Host
Write-Step "2. BATCH_SIZE sweep, drain of $DrainCount queued messages (FLUSH_INTERVAL_MS=200), median of $Repeat runs"
$capSum = $cap | Group-Object "Batch size" | Sort-Object { [int]$_.Name } | ForEach-Object {
    $g = $_.Group; $o = [ordered]@{ "Batch size" = [int]$_.Name; Passed = "$(@($g | Where-Object Result -eq 'PASS').Count)/$($g.Count)" }
    foreach ($c in "Drain s", "Msg/s", "Commits/msg", "Stmts/msg", "WAL KB/msg") { $o[$c] = Get-Median ($g | ForEach-Object { [double]$_.$c }) }
    [pscustomobject]$o
}
$capSum | Format-Table -AutoSize | Out-Host
$latSum | Export-Csv -NoTypeInformation -Encoding UTF8 (Join-Path $Backend "runs\sweep-interval-$stamp.csv")
$capSum | Export-Csv -NoTypeInformation -Encoding UTF8 (Join-Path $Backend "runs\sweep-size-$stamp.csv")
Write-Host "saved runs\sweep-interval-$stamp.csv, runs\sweep-size-$stamp.csv"
Set-Mode "write-behind" | Out-Null
