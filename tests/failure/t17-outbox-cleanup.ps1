# T17: outbox cleanup (worker/src/cleanup.rs, database::outbox::delete_published, ADR-008) deletes
# only published events older than the retention, and nothing is lost or delivered twice.
# 1. Send $Count messages, let them persist and publish.
# 2. Add probe events the cleanup must NOT touch: an old UNPUBLISHED event (claimed far in the future,
#    so the dispatcher never sends it) and an event published "later" than the retention window.
# 3. Restart the worker with OUTBOX_RETENTION_SECS=10 and JOBS_RETENTION_SECS=10, small batches, a fast
#    interval; wait until the run's events AND jobs are gone.
# 4. Check: messages untouched, probes kept, several batches used.
# 5. Replay the same messages. Their jobs are gone too, so the queue accepts them as new and the worker
#    processes them again (worst case): the messages unique key must stop them, no event comes back.
# 6. Send a fresh run: it is stored and published normally after the cleanup.
param([int]$Count = 500, [int]$Batch = 100)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$mode = if ($env:PROCESSING_MODE) { $env:PROCESSING_MODE } else { "write-behind" }
$run = New-RunId "t17"
$probe = "t17-probe"

function Get-RunMessages([string]$R) { [int](Invoke-Psql "SELECT count(*) FROM messages WHERE external_message_id LIKE '$R-%'") }
function Get-RunJobs([string]$Where = "") { [int](Invoke-Psql "SELECT count(*) FROM apalis.jobs WHERE idempotency_key LIKE '%:$run-%' $Where") }
function Get-RunEvents([string]$R) {
    [int](Invoke-Psql "SELECT count(*) FROM outbox_events o JOIN messages m ON m.id = o.message_id WHERE m.external_message_id LIKE '$R-%'")
}

Write-Step "T17 ${run} (mode=$mode): send $Count messages, let them persist and publish"
$ok1 = Invoke-Sim @("send", "--run", $run, "--count", $Count, "--rate", 200, "--conversations", 10)
$ok1 = $ok1 -and (Invoke-Sim @("verify", "--run", $run, "--wait", 60))
$msgsBefore = Get-RunMessages $run
$eventsBefore = Get-RunEvents $run
Write-Host "messages: $msgsBefore, outbox events: $eventsBefore"

Write-Step "add probe events the cleanup must keep (old unpublished, published inside the window)"
Invoke-Psql "DELETE FROM outbox_events WHERE event_type = '$probe'" | Out-Null
Invoke-Psql @"
INSERT INTO outbox_events (event_key, event_type, aggregate_id, payload, created_at, published_at, claimed_by, claimed_at)
VALUES ('$run-unpublished', '$probe', 0, '{}', now() - interval '30 days', NULL, 't17', now() + interval '1 day'),
       ('$run-recent',      '$probe', 0, '{}', now(), now() + interval '1 day', NULL, NULL)
"@ | Out-Null

Write-Step "restart the worker: outbox retention 10 s, batch $Batch, every 2 s"
Get-Process mtm-worker -ErrorAction SilentlyContinue | Stop-Process -Force
# Let every event of the run age past the retention, so the first round has several batches to do.
Start-Sleep 12
Start-Worker "t17" @{ OUTBOX_RETENTION_SECS = "10"; JOBS_RETENTION_SECS = "10"; JOBS_CLEANUP_INTERVAL_SECS = "2"; JOBS_CLEANUP_BATCH = "$Batch" } | Out-Null
$deadline = (Get-Date).AddSeconds(60)
do {
    Start-Sleep 2
    $eventsAfter = Get-RunEvents $run
    $jobsAfter = Get-RunJobs
} while (($eventsAfter -gt 0 -or $jobsAfter -gt 0) -and (Get-Date) -lt $deadline)
$msgsAfter = Get-RunMessages $run
$probesLeft = [int](Invoke-Psql "SELECT count(*) FROM outbox_events WHERE event_type = '$probe'")
$rounds = @(Select-String -Path "$Logs\worker.t17.out.log" -Pattern '"cleanup round done"' | ForEach-Object { $_.Line | ConvertFrom-Json })
$maxBatches = ($rounds | Measure-Object -Property batches -Maximum).Maximum
$deleted = ($rounds | Measure-Object -Property deleted_outbox -Sum).Sum
Write-Host "run events left: $eventsAfter, run jobs left: $jobsAfter, messages: $msgsAfter, probe events kept: $probesLeft/2"
Write-Host "cleanup rounds: $($rounds.Count), outbox events deleted: $deleted, max batches in a round: $maxBatches"

Write-Step "replay the same $Count messages: no new message, no event comes back"
Push-Location $Backend
$replay = (& "$Bin\mtm-sim.exe" send --run $run --count $Count --rate 200 --conversations 10 2>&1 | ForEach-Object { "$_" }) -join "`n"
Pop-Location
Write-Host $replay
$newOnReplay = [int]([regex]::Match($replay, "200 new=(\d+)").Groups[1].Value)
# Wait until the worker has finished every replayed job (Done), then count.
$deadline = (Get-Date).AddSeconds(60)
do { Start-Sleep 2; $openJobs = Get-RunJobs "AND status <> 'Done'" } while ($openJobs -gt 0 -and (Get-Date) -lt $deadline)
$doneReplay = Get-RunJobs "AND status = 'Done'"
Write-Host "replay: accepted as new $newOnReplay, jobs Done $doneReplay, still open $openJobs"
$msgsReplay = Get-RunMessages $run
$eventsReplay = Get-RunEvents $run

Write-Step "a fresh run after the cleanup is stored and published normally"
$run2 = New-RunId "t17b"
$ok2 = Invoke-Sim @("send", "--run", $run2, "--count", 200, "--rate", 200, "--conversations", 5)
$ok2 = $ok2 -and (Invoke-Sim @("verify", "--run", $run2, "--wait", 60))

Invoke-Psql "DELETE FROM outbox_events WHERE event_type = '$probe'" | Out-Null
Restart-Worker $mode

$checks = [ordered]@{
    "messages persisted and published before cleanup"        = ($ok1 -and $msgsBefore -eq $Count -and $eventsBefore -eq $Count)
    "every published event (and Done job) of the run deleted" = ($eventsAfter -eq 0 -and $jobsAfter -eq 0 -and $deleted -ge $Count)
    "messages untouched by the cleanup"                      = ($msgsAfter -eq $Count)
    "unpublished and in-window events kept"                  = ($probesLeft -eq 2)
    "deleted in several small batches"                       = ($maxBatches -ge 2)
    "replay reprocessed by the worker (jobs were gone too)"  = ($newOnReplay -gt 0 -and $doneReplay -eq $newOnReplay -and $openJobs -eq 0)
    "replay: no duplicate message, no event re-created"      = ($msgsReplay -eq $Count -and $eventsReplay -eq 0)
    "fresh run after cleanup stored and published, verify OK" = $ok2
}
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T17" $pass
