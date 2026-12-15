# Worker drain throughput, isolated from the API: enqueue $Count with the worker stopped, then time it until all are
# committed. Reports msg/s, PG commits and row writes during the drain only, business statements (pg_stat_statements).
#   .\tests\load\bench-drain.ps1 -Count 5000 -Repeat 3     (summary = median of the repeats)
param([int]$Count = 5000, [int]$Rate = 300, [int]$Conversations = 200, [int]$Repeat = 1)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
Invoke-Psql "CREATE EXTENSION IF NOT EXISTS pg_stat_statements" | Out-Null

function Get-PgCounters {
    Start-Sleep 2   # PG flushes per-backend stats at most once per second
    $p = ("$(Invoke-Psql "SELECT xact_commit, tup_inserted, tup_updated FROM pg_stat_database WHERE datname = 'mtmpage'")").Trim().Split("|")
    [pscustomobject]@{ Commits = [long]$p[0]; Rows = [long]$p[1] + [long]$p[2] }
}

$rows = foreach ($rep in 1..$Repeat) {
    $run = New-RunId "drain"
    Write-Step "enqueue $Count messages with the worker stopped (run=$run)"
    Get-Process mtm-worker -ErrorAction SilentlyContinue | Stop-Process -Force
    Invoke-Sim @("send", "--run", $run, "--count", $Count, "--rate", $Rate, "--conversations", $Conversations, "--concurrency", 128) | Out-Null
    $accepted = (Get-Content (Join-Path $Backend "runs\$run\accepted.txt") | Measure-Object -Line).Lines

    $before = Get-PgCounters
    Invoke-Psql "SELECT pg_stat_statements_reset()" | Out-Null
    $t0 = ("$(Invoke-Psql "SELECT to_char(clock_timestamp() AT TIME ZONE 'UTC', 'YYYY-MM-DD HH24:MI:SS.US')")").Trim()
    Write-Step "start worker, drain $accepted queued messages"
    Start-Worker "drain" | Out-Null
    $ok = Invoke-Sim @("verify", "--run", $run, "--wait", 300)
    $after = Get-PgCounters

    $drain = [double]("$(Invoke-Psql "SELECT extract(epoch FROM max(persisted_at) - '$t0'::timestamp AT TIME ZONE 'UTC') FROM messages WHERE external_message_id LIKE '$run-%'")").Trim()
    $stmts = [long]("$(Invoke-Psql "SELECT coalesce(sum(calls),0) FROM pg_stat_statements s JOIN pg_database d ON d.oid = s.dbid WHERE d.datname = 'mtmpage' AND query ~* '(customers|conversations|messages|outbox_events)' AND query !~* '^\s*select'")").Trim()
    $batches = (Get-Content "$Logs\worker.drain.out.log" | Select-String '"stage":"batch.committed"').Count
    [pscustomobject]@{
        Run                = $rep
        Result             = if ($ok) { "PASS" } else { "FAIL" }
        Messages           = $accepted
        "Drain s"          = [math]::Round($drain, 2)
        "Msg/s"            = [math]::Round($accepted / $drain, 0)
        "PG commits"       = $after.Commits - $before.Commits
        "Commits/msg"      = [math]::Round(($after.Commits - $before.Commits) / $accepted, 2)
        "Rows written"     = $after.Rows - $before.Rows
        "Business stmts"   = $stmts
        Batches            = $batches
        "Avg batch"        = if ($batches) { [math]::Round($accepted / $batches, 1) } else { "-" }
    }
}

Write-Step "Drain benchmark ($Count messages queued before the worker starts)"
$rows | Format-Table -AutoSize | Out-Host
if ($Repeat -gt 1) {
    Write-Step "Median of $Repeat runs (min..max)"
    & {
        $g = $rows; $msgRates = $g | ForEach-Object { [double]$_."Msg/s" }
        [pscustomobject]@{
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
