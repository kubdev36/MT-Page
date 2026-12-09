# Shared helper for the measurement scripts (dot-source after scripts\lib.ps1):
#   Invoke-LoadRun -Mode batch -Rate 50 -Count 1500 [-WorkerEnv @{ BATCH_SIZE = "200" }]
# One run = restart the worker with the given settings, reset PG statistics, start a WebSocket client,
# send at a constant rate, wait until queue + outbox are drained, snapshot the PG load per category
# (before verify/stages add their own queries), then verify and compute the stage breakdown.
# Our own monitoring queries carry the comment /* bench */ and are excluded from the PG load.

function Reset-PgLoad {
    Invoke-Psql "CREATE EXTENSION IF NOT EXISTS pg_stat_statements" | Out-Null
    Invoke-Psql "SELECT pg_stat_statements_reset()" | Out-Null
    Start-Sleep 1
    $p = ("$(Invoke-Psql "/* bench */ SELECT d.xact_commit, d.tup_inserted + d.tup_updated + d.tup_deleted, w.wal_bytes FROM pg_stat_database d, pg_stat_wal w WHERE d.datname = 'mtmpage'")").Trim().Split("|")
    [pscustomobject]@{ Commits = [long]$p[0]; Rows = [long]$p[1]; Wal = [decimal]$p[2] }
}

# PG work since Reset-PgLoad, per category of statement (pg_stat_statements) + database totals.
function Get-PgLoad($Before, [int]$Messages) {
    Start-Sleep 2   # PG flushes per-backend stats at most once per second
    $sql = @"
/* bench */ SELECT cat || '|' || sum(calls) || '|' || round(sum(total_exec_time)::numeric, 0) || '|' || sum(rows) || '|' || coalesce(sum(wal_bytes), 0)
FROM (SELECT CASE
        WHEN query ~* '(apalis|pg_notify)' THEN 'queue'
        WHEN query ~* 'FOR KEY SHARE OF x' THEN 'fkcheck'
        WHEN query ~* 'outbox_events' THEN 'outbox'
        WHEN query ~* '(customers|conversations|messages|read_receipts)' THEN 'business'
        WHEN query ~* '^\s*(begin|commit|rollback|start|savepoint|release|set |show )' THEN 'txctl'
        ELSE 'other' END AS cat, s.*
      FROM pg_stat_statements s JOIN pg_database d ON d.oid = s.dbid
      WHERE d.datname = 'mtmpage' AND s.query NOT LIKE '%/* bench */%') x
GROUP BY cat
"@
    $o = [ordered]@{}
    foreach ($line in (Invoke-Psql $sql)) {
        $p = "$line".Trim().Split("|"); if ($p.Count -lt 5) { continue }
        $o["$($p[0]) stmts"] = [long]$p[1]
        $o["$($p[0]) ms"] = [long]$p[2]
    }
    $p = ("$(Invoke-Psql "/* bench */ SELECT d.xact_commit, d.tup_inserted + d.tup_updated + d.tup_deleted, w.wal_bytes FROM pg_stat_database d, pg_stat_wal w WHERE d.datname = 'mtmpage'")").Trim().Split("|")
    $commits = [long]$p[0] - $Before.Commits
    $stmts = 0; foreach ($k in @($o.Keys)) { if ($k -like "* stmts") { $stmts += $o[$k] } }
    $o["total stmts"] = $stmts
    $o["stmts/msg"] = [math]::Round($stmts / [math]::Max(1, $Messages), 2)
    $o["commits"] = $commits
    $o["commits/msg"] = [math]::Round($commits / [math]::Max(1, $Messages), 2)
    $o["rows written"] = [long]$p[1] - $Before.Rows
    $o["WAL KB/msg"] = [math]::Round(([decimal]$p[2] - $Before.Wal) / 1024 / [math]::Max(1, $Messages), 2)
    [pscustomobject]$o
}

function Wait-Drained([string]$Run, [int]$TimeoutSec = 120) {
    $deadline = (Get-Date).AddSeconds($TimeoutSec)
    while ((Get-Date) -lt $deadline) {
        $n = [int]("$(Invoke-Psql "/* bench */ SELECT (SELECT count(*) FROM apalis.jobs WHERE idempotency_key LIKE '%:$Run-%' AND status IN ('Pending','Queued','Running')) + (SELECT count(*) FROM outbox_events WHERE published_at IS NULL)")".Trim())
        if ($n -eq 0) { return $true }
        Start-Sleep -Milliseconds 500
    }
    return $false
}

# Parses "stage <name> n=.. p50=..ms p95=..ms p99=..ms max=..ms" lines of mtm-sim stages.
function ConvertFrom-Stages([string]$Text) {
    foreach ($m in [regex]::Matches($Text, "(?m)^stage (.+?)\s+n=(\d+)\s+p50=\s*([-\d.]+)ms p95=\s*([-\d.]+)ms p99=\s*([-\d.]+)ms max=\s*([-\d.]+)ms")) {
        [pscustomobject]@{ Stage = $m.Groups[1].Value.Trim(); N = [int]$m.Groups[2].Value
            P50 = [double]$m.Groups[3].Value; P95 = [double]$m.Groups[4].Value; P99 = [double]$m.Groups[5].Value }
    }
}

function Invoke-LoadRun([string]$Mode, [int]$Rate, [int]$Count, [hashtable]$WorkerEnv = @{}, [int]$Conversations = 50, [string]$Tag = "") {
    $env:PROCESSING_MODE = $Mode
    # API restarted too: in mode C it writes the pending cache (and a fresh api.out.log for the stages).
    Stop-Backend
    Start-Sleep -Milliseconds 500
    Start-Api | Out-Null
    Wait-Ready
    $label = if ($Tag) { $Tag } else { $Mode }
    Start-Worker "lr-$label" $WorkerEnv | Out-Null
    Start-Sleep 3
    $run = New-RunId "lr-$label"
    Write-Step "$label @ $Rate req/s, $Count msgs, worker env: $(($WorkerEnv.GetEnumerator() | ForEach-Object { "$($_.Key)=$($_.Value)" }) -join ' ') run=$run"

    $before = Reset-PgLoad
    $listener = Start-Job -ArgumentList $Bin, $Backend, $run, $Count, ([int]($Count / [math]::Max(1, $Rate)) + 90) {
        param($bin, $dir, $run, $count, $secs)
        Set-Location $dir
        & "$bin\mtm-sim.exe" listen --run $run --expect $count --seconds $secs 2>&1
    }
    Start-Sleep 1
    Push-Location $Backend
    $send = (& "$Bin\mtm-sim.exe" send --run $run --count $Count --rate $Rate --conversations $Conversations --concurrency 128 2>&1 | ForEach-Object { "$_" }) -join "`n"
    Pop-Location
    $drained = Wait-Drained $run
    $load = Get-PgLoad $before $Count
    Push-Location $Backend
    $verify = (& "$Bin\mtm-sim.exe" verify --run $run --wait 60 2>&1 | ForEach-Object { "$_" }) -join "`n"
    $listen = ((Receive-Job $listener -Wait -AutoRemoveJob) | ForEach-Object { "$_" }) -join "`n"
    $stagesText = (& "$Bin\mtm-sim.exe" stages --run $run 2>&1 | ForEach-Object { "$_" }) -join "`n"
    Pop-Location
    $stages = @(ConvertFrom-Stages $stagesText)
    $ok = ($verify -match "RESULT PASS") -and ($listen -match "RESULT PASS") -and $drained
    if (-not $ok) { Write-Host $verify; Write-Host $listen }
    $hook = [regex]::Match($send, "webhook latency \(200\) p50=([\d.]+)ms p95=([\d.]+)ms")
    [pscustomobject]@{
        Label = $label; Mode = $Mode; Rate = $Rate; Run = $run; Result = if ($ok) { "PASS" } else { "FAIL" }
        HookP95 = if ($hook.Success) { [double]$hook.Groups[2].Value } else { [double]::NaN }
        Stages = $stages; StagesText = $stagesText; Load = $load
    }
}
