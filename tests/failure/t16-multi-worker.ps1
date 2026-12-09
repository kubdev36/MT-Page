# T16: several worker processes at once (horizontal scaling) under maximum contention.
# - $Workers worker processes in the current mode, all on the same queue.
# - $Count messages, each sent twice (duplicate webhooks), shuffled, over only $Conversations
#   conversations: concurrent batches keep hitting the same conversation rows.
# - Worker #2 is killed at $KillAfterSec and NOT restarted: the others must recover its jobs
#   (orphan timeout = heartbeat x missed = 10 s).
# Pass: verify OK (no loss, no duplicate, unread sum, newest last message, outbox, no DLQ),
#       every worker processed jobs, the killed worker really held jobs when it died.
# Deadlocks / retries are reported; they are allowed only if they resolved (no DLQ, verify OK).
param([int]$Count = 3000, [int]$Rate = 200, [int]$Workers = 3, [int]$Conversations = 5, [int]$KillAfterSec = 8)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$mode = if ($env:PROCESSING_MODE) { $env:PROCESSING_MODE } else { "write-behind" }
$run = New-RunId "t16"
$tags = 1..$Workers | ForEach-Object { "t16-w$_" }

Write-Step "T16 ${run} (mode=$mode): $Workers workers, $Count messages x2 shuffled over $Conversations conversations, kill w2 at ${KillAfterSec}s"
Get-Process mtm-worker -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 500
$procs = @{}
foreach ($t in $tags) { $procs[$t] = Start-Worker $t }
Start-Sleep 3

$sender = Start-Job -ArgumentList $Bin, $Backend, $run, $Count, $Rate, $Conversations {
    param($bin, $dir, $run, $count, $rate, $conv)
    Set-Location $dir
    & "$bin\mtm-sim.exe" send --run $run --count $count --rate $rate --conversations $conv --dup-each 1 --shuffle 2>&1
}
Start-Sleep $KillAfterSec

# Kill worker 2 and record what it held: jobs it locked that are still Running.
$victim = "t16-w2"
# Every apalis instance id the process used (the supervisor rebuilds a dead instance under a new id).
$victimIds = @(Select-String -Path "$Logs\worker.$victim.out.log" -Pattern '"worker instance starting"' |
    ForEach-Object { ($_.Line | ConvertFrom-Json).worker_id })
Stop-Process -Id $procs[$victim].Id -Force
$idList = ($victimIds | ForEach-Object { "'$_'" }) -join ","
$heldAtKill = [int]("$(Invoke-Psql "SELECT count(*) FROM apalis.jobs WHERE lock_by IN ($idList) AND status = 'Running'")".Trim())
Write-Host "killed $victim ($($victimIds.Count) instance id(s)); it held $heldAtKill Running jobs"

Receive-Job $sender -Wait -AutoRemoveJob | Out-Host
$ok = Invoke-Sim @("verify", "--run", $run, "--wait", 120)

# Per-worker work and contention signals.
$stats = foreach ($t in $tags) {
    $log = "$Logs\worker.$t.out.log"
    [pscustomobject]@{
        Worker    = $t
        JobsDone  = @(Select-String -Path $log -Pattern '"stage":"job.done"').Count
        Retries   = @(Select-String -Path $log -Pattern '"stage":"(batch|db)\.retry"').Count
        Deadlocks = @(Select-String -Path $log -Pattern '40P01|deadlock').Count
        Failed    = @(Select-String -Path $log -Pattern '"stage":"(batch|db)\.failed"').Count
    }
}
$stats | Format-Table -AutoSize | Out-Host
$recovered = [int]("$(Invoke-Psql "SELECT count(*) FROM apalis.jobs WHERE idempotency_key LIKE '%:$run-%' AND attempts > 1")".Trim())
Write-Host "jobs of the run that needed more than one attempt (recovered or retried): $recovered"

# Back to one normal worker.
Get-Process mtm-worker -ErrorAction SilentlyContinue | Stop-Process -Force
Restart-Worker $mode

$checks = [ordered]@{
    "verify: no loss, no duplicate, unread, newest last message, outbox, no DLQ" = $ok
    "every worker processed jobs"                                                = (@($stats | Where-Object { $_.JobsDone -eq 0 }).Count -eq 0)
    "killed worker held jobs when it died (the kill proves something)"          = ($heldAtKill -gt 0)
    "its jobs were taken over by the other workers"                              = ($recovered -gt 0)
}
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T16" $pass
