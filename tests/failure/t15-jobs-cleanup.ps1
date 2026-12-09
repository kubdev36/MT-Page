# T15: cleanup of apalis.jobs (worker/src/cleanup.rs) deletes only what is safe to delete.
# 1. Send $Count messages, let them persist (their jobs become Done).
# 2. Add probe rows the cleanup must NOT touch: an old Failed job (DLQ) and an old Pending job
#    (job_type t15-probe, so no worker ever fetches them).
# 3. Restart the worker with a short retention, small batches and a fast interval; wait until the
#    run's Done jobs are gone.
# 4. Check: messages untouched, probe rows still there, several batches were used.
# 5. Replay: send the SAME messages again. Their idempotency keys left with the deleted jobs, so they
#    are enqueued again; the unique key on messages must stop them: still $Count rows, no duplicate.
param([int]$Count = 500, [int]$Batch = 100)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$mode = if ($env:PROCESSING_MODE) { $env:PROCESSING_MODE } else { "write-behind" }
$run = New-RunId "t15"
$probe = "t15-probe"

function Get-RunJobs([string]$Status) { [int](Invoke-Psql "SELECT count(*) FROM apalis.jobs WHERE status = '$Status' AND idempotency_key LIKE '%:$run-%'") }
function Get-RunMessages { [int](Invoke-Psql "SELECT count(*) FROM messages WHERE external_message_id LIKE '$run-%'") }

Write-Step "T15 ${run} (mode=$mode): send $Count messages and let them persist"
$ok1 = Invoke-Sim @("send", "--run", $run, "--count", $Count, "--rate", 200, "--conversations", 10)
$ok1 = $ok1 -and (Invoke-Sim @("verify", "--run", $run, "--wait", 60))
$doneBefore = Get-RunJobs "Done"
$msgsBefore = Get-RunMessages
Write-Host "Done jobs of the run: $doneBefore, messages: $msgsBefore"

Write-Step "add probe rows the cleanup must keep (old Failed = DLQ, old Pending)"
Invoke-Psql "DELETE FROM apalis.jobs WHERE job_type = '$probe'" | Out-Null
Invoke-Psql @"
INSERT INTO apalis.jobs (job, id, job_type, status, attempts, max_attempts, run_at, done_at)
VALUES ('\x00', '$run-failed', '$probe', 'Failed', 10, 10, now() - interval '30 days', now() - interval '30 days'),
       ('\x00', '$run-pending', '$probe', 'Pending', 0, 10, now() + interval '30 days', NULL)
"@ | Out-Null

Write-Step "restart the worker: retention 10 s, batch $Batch, every 2 s"
Get-Process mtm-worker -ErrorAction SilentlyContinue | Stop-Process -Force
# Let every job of the run age past the retention, so the first round has more than one batch to do.
Start-Sleep 12
Start-Sleep -Milliseconds 500
Start-Worker "t15" @{ JOBS_RETENTION_SECS = "10"; JOBS_CLEANUP_INTERVAL_SECS = "2"; JOBS_CLEANUP_BATCH = "$Batch" } | Out-Null
$deadline = (Get-Date).AddSeconds(60)
do { Start-Sleep 2; $doneAfter = Get-RunJobs "Done" } while ($doneAfter -gt 0 -and (Get-Date) -lt $deadline)
$msgsAfter = Get-RunMessages
$probesLeft = [int](Invoke-Psql "SELECT count(*) FROM apalis.jobs WHERE job_type = '$probe'")
$rounds = @(Select-String -Path "$Logs\worker.t15.out.log" -Pattern '"cleanup round done"' | ForEach-Object { $_.Line | ConvertFrom-Json })
$maxBatches = ($rounds | Measure-Object -Property batches -Maximum).Maximum
$deleted = ($rounds | Measure-Object -Property deleted_jobs -Sum).Sum
Write-Host "Done jobs of the run: $doneAfter, messages: $msgsAfter, probe rows kept: $probesLeft/2"
Write-Host "cleanup rounds: $($rounds.Count), jobs deleted: $deleted, max batches in a round: $maxBatches"

Write-Step "replay the same $Count messages (their idempotency keys were deleted with the jobs)"
Push-Location $Backend
$replay = (& "$Bin\mtm-sim.exe" send --run $run --count $Count --rate 200 --conversations 10 2>&1 | ForEach-Object { "$_" }) -join "`n"
Pop-Location
Write-Host $replay
$newOnReplay = [int]([regex]::Match($replay, "200 new=(\d+)").Groups[1].Value)
# A 503 under load (mode A at 200 req/s) is allowed: the provider would retry. What matters is that no
# replay was answered as a queue duplicate, i.e. every idempotency key was freed with its job.
$dupOnReplay = [int]([regex]::Match($replay, "200 duplicate=(\d+)").Groups[1].Value)
$ok2 = Invoke-Sim @("verify", "--run", $run, "--wait", 60)
$msgsReplay = Get-RunMessages

Invoke-Psql "DELETE FROM apalis.jobs WHERE job_type = '$probe'" | Out-Null
Restart-Worker $mode

$checks = [ordered]@{
    "messages persisted before cleanup"                          = ($ok1 -and $doneBefore -eq $Count -and $msgsBefore -eq $Count)
    "every Done job of the run deleted"                          = ($doneAfter -eq 0)
    "messages untouched by the cleanup"                          = ($msgsAfter -eq $Count)
    "old Failed (DLQ) and Pending jobs kept"                     = ($probesLeft -eq 2)
    "deleted in several small batches"                           = ($maxBatches -ge 2)
    "replay accepted as new jobs, none as duplicate (keys freed)" = ($newOnReplay -gt 0 -and $dupOnReplay -eq 0)
    "replay: no duplicate message, verify OK"                    = ($ok2 -and $msgsReplay -eq $Count)
}
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T15" $pass
