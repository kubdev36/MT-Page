# Webhook ingestion bottleneck: API + PostgreSQL only (worker stopped, jobs just pile up).
# For each variant and rate: send $Seconds of webhooks, record accepted / 503 / latency, API CPU and
# what PostgreSQL sessions were waiting on (pg_stat_activity sampled every 100 ms).
# Variants (PG settings are restored at the end):
#   notify             apalis NOTIFY trigger enabled (QUEUE_WAKEUP=notify, the apalis default; before M5)
#   commit_delay       notify + commit_delay=1000us, commit_siblings=5: PG groups commits in one WAL flush
#   redis_wakeup       trigger disabled, API publishes a Redis hint per enqueue (QUEUE_WAKEUP=redis, default)
#   sync_commit_off    notify + synchronous_commit=off: REFERENCE ONLY, a PG crash can lose acknowledged jobs
# The API must run with QUEUE_WAKEUP=redis (default) so redis_wakeup includes the PUBLISH cost.
#   .\tests\load\bench-ingest.ps1
param([int[]]$Rates = @(200, 300, 400, 600), [int]$Seconds = 10,
      [string[]]$Variants = @("notify", "commit_delay", "redis_wakeup", "sync_commit_off"))
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
Get-Process mtm-worker -ErrorAction SilentlyContinue | Stop-Process -Force

$trigger = ("$(Invoke-Psql "SELECT tgname FROM pg_trigger WHERE tgrelid = 'apalis.jobs'::regclass AND NOT tgisinternal AND pg_get_triggerdef(oid) ILIKE '%notify%' LIMIT 1")").Trim()
Write-Host "apalis notify trigger: '$trigger'"

function Set-Variant([string]$v) {
    Invoke-Psql "ALTER SYSTEM RESET commit_delay" | Out-Null
    Invoke-Psql "ALTER SYSTEM RESET commit_siblings" | Out-Null
    Invoke-Psql "ALTER SYSTEM RESET synchronous_commit" | Out-Null
    if ($trigger) { Invoke-Psql "ALTER TABLE apalis.jobs ENABLE TRIGGER $trigger" | Out-Null }
    switch ($v) {
        "commit_delay"    { Invoke-Psql "ALTER SYSTEM SET commit_delay = 1000" | Out-Null; Invoke-Psql "ALTER SYSTEM SET commit_siblings = 5" | Out-Null }
        "redis_wakeup"    { if ($trigger) { Invoke-Psql "ALTER TABLE apalis.jobs DISABLE TRIGGER $trigger" | Out-Null } }
        "sync_commit_off" { Invoke-Psql "ALTER SYSTEM SET synchronous_commit = off" | Out-Null }
    }
    Invoke-Psql "SELECT pg_reload_conf()" | Out-Null
    Start-Sleep 1
}

$sampleSql = @'
CREATE TEMP TABLE w(ev text);
DO $$ BEGIN
  FOR i IN 1..SAMPLES LOOP
    PERFORM pg_stat_clear_snapshot();
    INSERT INTO w SELECT coalesce(wait_event_type || ':' || wait_event, 'CPU (no wait)')
      FROM pg_stat_activity WHERE datname = 'mtmpage' AND state = 'active' AND pid <> pg_backend_pid();
    PERFORM pg_sleep(0.1);
  END LOOP;
END $$;
SELECT ev || '=' || round(100.0 * count(*) / sum(count(*)) OVER ()) || '%' FROM w GROUP BY ev ORDER BY count(*) DESC LIMIT 4;
'@

$rows = foreach ($v in $Variants) {
    Set-Variant $v
    foreach ($rate in $Rates) {
        $run = New-RunId "ing-$v-$rate"
        $count = $rate * $Seconds
        Write-Step "$v @ $rate req/s ($count webhooks, worker stopped) run=$run"
        $sampler = Start-Job -ArgumentList ($sampleSql.Replace("SAMPLES", "$($Seconds * 10)")) {
            param($sql) docker exec mtmpage_poc_pg psql -U poc -d mtmpage -tAq -c $sql 2>&1
        }
        $api = Get-Process mtm-api | Select-Object -First 1
        $cpu0 = $api.TotalProcessorTime.TotalSeconds; $t0 = Get-Date
        Push-Location $Backend
        $send = (& "$Bin\mtm-sim.exe" send --run $run --count $count --rate $rate --conversations 200 --concurrency 256 2>&1 | ForEach-Object { "$_" }) -join "`n"
        Pop-Location
        $api = Get-Process mtm-api | Select-Object -First 1
        $apiCpu = 100 * ($api.TotalProcessorTime.TotalSeconds - $cpu0) / ((Get-Date) - $t0).TotalSeconds
        $waits = (Receive-Job $sampler -Wait -AutoRemoveJob | Where-Object { "$_" -match "=" } | ForEach-Object { "$_".Trim() }) -join ", "
        $num = { param($p) $m = [regex]::Match($send, $p); if ($m.Success) { [double]$m.Groups[1].Value } else { [double]::NaN } }
        [pscustomobject]@{
            Variant = $v; Rate = $rate
            "Sent/s" = & $num "actual (\d+) req/s"
            "Accepted %" = [math]::Round(100 * (& $num "200 new=(\d+)") / $count, 1)
            "503" = & $num "5xx=(\d+)"
            "p50 ms" = & $num "webhook latency \(200\) p50=([\d.]+)ms"
            "p95 ms" = & $num "webhook latency \(200\) p50=[\d.]+ms p95=([\d.]+)ms"
            "API CPU %" = [math]::Round($apiCpu, 0)
            "PG waits (active sessions)" = $waits
        }
        Start-Sleep 2
    }
}
Set-Variant "notify"
# Back to what the API expects (it sets the trigger only at startup).
if ($trigger -and $env:QUEUE_WAKEUP -ne "notify") { Invoke-Psql "ALTER TABLE apalis.jobs DISABLE TRIGGER $trigger" | Out-Null }
Write-Host "PG settings restored, notify trigger matches QUEUE_WAKEUP=$(if ($env:QUEUE_WAKEUP) { $env:QUEUE_WAKEUP } else { 'redis' })"

Write-Step "Webhook ingestion, worker stopped ($Seconds s per rate). API CPU: % of one core"
$rows | Format-Table -AutoSize -Wrap | Out-Host
$stamp = Get-Date -Format "yyyyMMdd-HHmmss"
$rows | Export-Csv -NoTypeInformation -Encoding UTF8 (Join-Path $Backend "runs\ingest-$stamp.csv")
Write-Host "saved runs\ingest-$stamp.csv"
# Drain what piled up so later tests start from an empty queue.
Set-Mode "write-behind" | Out-Null
