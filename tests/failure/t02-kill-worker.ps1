# T02: kill -9 the worker during load, restart it -> no accepted message lost, no duplicate.
# Running jobs are recovered after heartbeat x missed (2 s x 5 = 10 s). A long FLUSH_INTERVAL_MS keeps a batch
# in worker RAM at kill time (Running jobs whose message is not in PG yet), so in-flight work is really lost.
param([int]$Count = 2000, [int]$Rate = 100, [int]$KillAfterSec = 6, [int]$DownSec = 4)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
$run = New-RunId "t02"
Wait-Ready

Stop-Worker
Start-Worker "t02-before-kill" @{ FLUSH_INTERVAL_MS = "3000"; BATCH_SIZE = "1000" } | Out-Null
Start-Sleep 2
Write-Host "worker restarted with FLUSH_INTERVAL_MS=3000 so batches stay in RAM ~3 s"

Write-Step "T02 ${run}: $Count messages @ $Rate/s, kill worker at ${KillAfterSec}s"
$sender = Start-Job -ArgumentList $Bin, $Backend, $run, $Count, $Rate {
    param($bin, $dir, $run, $count, $rate)
    Set-Location $dir
    & "$bin\mtm-sim.exe" send --run $run --count $count --rate $rate --conversations 50 2>&1
}
function Get-InRam { [int]("$(Invoke-Psql "SELECT count(*) FROM apalis.jobs j WHERE j.idempotency_key LIKE '%:$run-%' AND j.status = 'Running' AND NOT EXISTS (SELECT 1 FROM messages m WHERE m.channel_id || ':' || m.external_message_id = j.idempotency_key)")".Trim()) }
Start-Sleep $KillAfterSec
# Right after a flush nothing is in RAM: wait for the next batch to fill up.
$deadline = (Get-Date).AddSeconds(8)
while ((Get-InRam) -eq 0 -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 100 }
Stop-Worker
$inRam = Get-InRam
Write-Host "worker killed; jobs of this run by status:"
Invoke-Psql "SELECT status || '=' || count(*) FROM apalis.jobs WHERE idempotency_key LIKE '%:$run-%' GROUP BY status" | Out-Host
Write-Host "in flight at kill (Running, message not committed): $inRam"
Start-Sleep $DownSec
Start-Worker "t02" | Out-Null
Write-Host "worker restarted (normal settings)"

Receive-Job $sender -Wait -AutoRemoveJob | Out-Host
$ok = Invoke-Sim @("verify", "--run", $run, "--wait", 90)
# A batch must be in RAM at kill time, otherwise the run proves nothing.
$inFlightOk = $inRam -gt 0
if (-not $inFlightOk) { Write-Host "nothing was in RAM at kill time: the run proves nothing, rerun" -ForegroundColor Yellow }
Write-Result "T02" ($ok -and $inFlightOk)
