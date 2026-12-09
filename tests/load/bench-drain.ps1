# Worker throughput, mode A vs mode B, isolated from the API:
#   1. stop the worker, enqueue N messages through the API (queue backlog)
#   2. start the worker in the mode under test, measure until every message is committed
# Reports drain throughput (msg/s), PostgreSQL commits and row writes during the drain only,
# and number of statements per mode (pg_stat_statements).
#   .\tests\load\bench-drain.ps1 -Count 5000 -Repeat 3     (summary = median of the repeats)
param([int]$Count = 5000, [string[]]$Modes = @("batch", "write-behind"), [int]$Rate = 300, [int]$Conversations = 200, [int]$Repeat = 1)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
Invoke-Psql "CREATE EXTENSION IF NOT EXISTS pg_stat_statements" | Out-Null

function Get-PgCounters {
    Start-Sleep 2   # PG flushes per-backend stats at most once per second
    $p = ("$(Invoke-Psql "SELECT xact_commit, tup_inserted, tup_updated FROM pg_stat_database WHERE datname = 'mtmpage'")").Trim().Split("|")
    [pscustomobject]@{ Commits = [long]$p[0]; Rows = [long]$p[1] + [long]$p[2] }
}

$rows = foreach ($rep in 1..$Repeat) { foreach ($mode in $Modes) {
    $run = New-RunId "drain-$mode"
    Write-Step "${mode}: enqueue $Count messages with the worker stopped (run=$run)"
    Get-Process mtm-worker -ErrorAction SilentlyContinue | Stop-Process -Force
    Invoke-Sim @("send", "--run", $run, "--count", $Count, "--rate", $Rate, "--conversations", $Conversations, "--concurrency", 128) | Out-Null
    $accepted = (Get-Content (Join-Path $Backend "runs\$run\accepted.txt") | Measure-Object -Line).Lines

    $before = Get-PgCounters
    Invoke-Psql "SELECT pg_stat_statements_reset()" | Out-Null
    $t0 = ("$(Invoke-Psql "SELECT to_char(clock_timestamp() AT TIME ZONE 'UTC', 'YYYY-MM-DD HH24:MI:SS.US')")").Trim()
    Write-Step "${mode}: start worker, drain $accepted queued messages"
    $env:PROCESSING_MODE = $mode
    Start-Worker "drain-$mode" | Out-Null
    $ok = Invoke-Sim @("verify", "--run", $run, "--wait", 300)
    $after = Get-PgCounters

    $drain = [double]("$(Invoke-Psql "SELECT extract(epoch FROM max(persisted_at) - '$t0'::timestamp AT TIME ZONE 'UTC') FROM messages WHERE external_message_id LIKE '$run-%'")").Trim()
    $stmts = [long]("$(Invoke-Psql "SELECT coalesce(sum(calls),0) FROM pg_stat_statements s JOIN pg_database d ON d.oid = s.dbid WHERE d.datname = 'mtmpage' AND query ~* '(customers|conversations|messages|outbox_events)' AND query !~* '^\s*select'")").Trim()
    $batches = (Get-Content "$Logs\worker.drain-$mode.out.log" | Select-String '"stage":"batch.committed"').Count
    [pscustomobject]@{
        Mode               = $mode
        Run                = $rep
        Result             = if ($ok) { "PASS" } else { "FAIL" }
        Messages           = $accepted
        "Drain s"          = [math]::Round($drain, 2)
        "Msg/s"            = [math]::Round($accepted / $drain, 0)
        "PG commits"       = $after.Commits - $before.Commits
        "Commits/msg"      = [math]::Round(($after.Commits - $before.Commits) / $accepted, 2)
        "Rows written"     = $after.Rows - $before.Rows
        "Business stmts"   = $stmts
        Batches            = if ($mode -eq "batch") { $batches } else { "-" }
        "Avg batch"        = if ($mode -eq "batch" -and $batches) { [math]::Round($accepted / $batches, 1) } else { "-" }
    }
} }

Write-Step "Drain benchmark ($Count messages queued before the worker starts)"
$rows | Format-Table -AutoSize | Out-Host
if ($Repeat -gt 1) {
    Write-Step "Median of $Repeat runs (min..max)"
    $rows | Group-Object Mode | ForEach-Object {
        $g = $_.Group; $msgRates = $g | ForEach-Object { [double]$_."Msg/s" }
        [pscustomobject]@{
            Mode          = $_.Name
            Passed        = "$(@($g | Where-Object Result -eq 'PASS').Count)/$($g.Count)"
            "Msg/s"       = Get-Median $msgRates
            "Msg/s range" = "$(($msgRates | Measure-Object -Minimum).Minimum)..$(($msgRates | Measure-Object -Maximum).Maximum)"
            "Drain s"     = Get-Median ($g | ForEach-Object { [double]$_."Drain s" })
            "Commits/msg" = Get-Median ($g | ForEach-Object { [double]$_."Commits/msg" })
        }
    } | Format-Table -AutoSize | Out-Host
}
$out = Join-Path $Backend ("runs\drain-" + (Get-Date -Format "yyyyMMdd-HHmmss") + ".csv")
$rows | Export-Csv -NoTypeInformation -Encoding UTF8 $out
Write-Host "saved $out"
$env:PROCESSING_MODE = "write-behind"
