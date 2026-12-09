# T02: kill -9 the worker during load, restart it -> no accepted message lost, no duplicate.
# Jobs left in Running are recovered after heartbeat x missed (2 s x 5 = 10 s).
#
# Evidence that work was really in flight: at the moment of the kill we count jobs that are
# Running but whose message is NOT in the database yet = messages held in worker RAM
# (mode B: waiting in the batch; mode A: inside an uncommitted transaction).
# In mode B the worker runs with a long FLUSH_INTERVAL_MS before the kill, so a batch is
# guaranteed to be sitting in RAM.
param([int]$Count = 2000, [int]$Rate = 100, [int]$KillAfterSec = 6, [int]$DownSec = 4)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
$run = New-RunId "t02"
$mode = if ($env:PROCESSING_MODE) { $env:PROCESSING_MODE } else { "write-behind" }
Wait-Ready

if ($mode -in @("batch", "write-behind")) {
    Get-Process mtm-worker -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Worker "t02-before-kill" @{ FLUSH_INTERVAL_MS = "3000"; BATCH_SIZE = "1000" } | Out-Null
    Start-Sleep 2
    Write-Host "mode=${mode}: worker restarted with FLUSH_INTERVAL_MS=3000 so batches stay in RAM ~3 s"
}

Write-Step "T02 ${run} (mode=$mode): $Count messages @ $Rate/s, kill worker at ${KillAfterSec}s"
$sender = Start-Job -ArgumentList $Bin, $Backend, $run, $Count, $Rate {
    param($bin, $dir, $run, $count, $rate)
    Set-Location $dir
    & "$bin\mtm-sim.exe" send --run $run --count $count --rate $rate --conversations 50 2>&1
}
Start-Sleep $KillAfterSec
Get-Process mtm-worker | Stop-Process -Force
$inRam = [int]("$(Invoke-Psql "SELECT count(*) FROM apalis.jobs j WHERE j.idempotency_key LIKE '%:$run-%' AND j.status = 'Running' AND NOT EXISTS (SELECT 1 FROM messages m WHERE m.channel_id || ':' || m.external_message_id = j.idempotency_key)")".Trim())
Write-Host "worker killed; jobs of this run by status:"
Invoke-Psql "SELECT status || '=' || count(*) FROM apalis.jobs WHERE idempotency_key LIKE '%:$run-%' GROUP BY status" | Out-Host
Write-Host "in flight at kill (Running, message not committed): $inRam"
Start-Sleep $DownSec
Start-Worker "t02" | Out-Null
Write-Host "worker restarted (normal settings)"

Receive-Job $sender -Wait -AutoRemoveJob | Out-Host
$ok = Invoke-Sim @("verify", "--run", $run, "--wait", 90)
# Mode B must have a batch in RAM at kill time, otherwise the run proves nothing.
$inFlightOk = ($mode -notin @("batch", "write-behind")) -or ($inRam -gt 0)
if (-not $inFlightOk) { Write-Host "nothing was in RAM at kill time: the run proves nothing, rerun" -ForegroundColor Yellow }
Write-Result "T02" ($ok -and $inFlightOk)
