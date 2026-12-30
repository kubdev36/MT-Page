# T16: $Workers workers on one queue; $Count messages sent twice, shuffled, over only $Conversations conversations
# (max row contention); worker #2 is killed and not restarted, the others recover its jobs (heartbeat x missed = 10 s).
# PASS: verify OK, every worker processed jobs, the killed one held jobs. Deadlocks/retries allowed only if resolved.
param([int]$Count = 3000, [int]$Rate = 200, [int]$Workers = 3, [int]$Conversations = 5, [int]$KillAfterSec = 8)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$run = New-RunId "t16"
$tags = 1..$Workers | ForEach-Object { "t16-w$_" }

Write-Step "T16 ${run}: $Workers workers, $Count messages x2 shuffled over $Conversations conversations, kill w2 at ${KillAfterSec}s"
Stop-Worker
Start-Sleep -Milliseconds 500
$procs = @{}
foreach ($t in $tags) { $procs[$t] = Start-Worker $t }
Start-Sleep 3

$sender = Start-Job -ArgumentList $SimExe, $Backend, $run, $Count, $Rate, $Conversations {
    param($sim, $dir, $run, $count, $rate, $conv)
    Set-Location $dir
    & $sim send --run $run --count $count --rate $rate --conversations $conv --dup-each 1 --shuffle 2>&1
}
Start-Sleep $KillAfterSec

# Record what worker 2 held (locked, still Running) so the kill proves something.
$victim = "t16-w2"
# All instance ids: the supervisor rebuilds a dead instance under a new id.
$victimIds = @(Select-String -Path "$Logs\worker.$victim.out.log" -Pattern '"worker instance starting"' |
    ForEach-Object { ($_.Line | ConvertFrom-Json).worker_id })
$idList = ($victimIds | ForEach-Object { "'$_'" }) -join ","
# Killed while it holds jobs, not between two batches (then nothing is left for the others to take over): looked at
# every 100 ms, for up to 6 s more while the messages still come.
$holding = "SELECT count(*) FROM apalis.jobs WHERE lock_by IN ($idList) AND status = 'Running'"
$deadline = (Get-Date).AddSeconds(6)
while ((Get-Date) -lt $deadline -and [int]("$(Invoke-Psql $holding)".Trim()) -eq 0) { Start-Sleep -Milliseconds 100 }
Stop-Process -Id $procs[$victim].Id -Force
$heldAtKill = [int]("$(Invoke-Psql "SELECT count(*) FROM apalis.jobs WHERE lock_by IN ($idList) AND status = 'Running'")".Trim())
Write-Host "killed $victim ($($victimIds.Count) instance id(s)); it held $heldAtKill Running jobs"

Receive-Job $sender -Wait -AutoRemoveJob | Out-Host
$ok = Invoke-Sim @("verify", "--run", $run, "--wait", 120)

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

Stop-Worker
Restart-Worker

$checks = [ordered]@{
    "verify: no loss, no duplicate, unread, newest last message, outbox, no DLQ" = $ok
    "every worker processed jobs"                                                = (@($stats | Where-Object { $_.JobsDone -eq 0 }).Count -eq 0)
    "killed worker held jobs when it died (the kill proves something)"          = ($heldAtKill -gt 0)
    "its jobs were taken over by the other workers"                              = ($recovered -gt 0)
}
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T16" $pass
