# T02: kill -9 the worker during load, restart it -> no accepted message lost, no duplicate.
# Jobs left in Running are recovered after heartbeat x missed (2 s x 5 = 10 s).
param([int]$Count = 2000, [int]$Rate = 100, [int]$KillAfterSec = 6, [int]$DownSec = 4)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
$run = New-RunId "t02"
Wait-Ready

Write-Step "T02 ${run}: $Count messages @ $Rate/s, kill worker at ${KillAfterSec}s"
$sender = Start-Job -ArgumentList $Bin, $Backend, $run, $Count, $Rate {
    param($bin, $dir, $run, $count, $rate)
    Set-Location $dir
    & "$bin\mtm-sim.exe" send --run $run --count $count --rate $rate --conversations 50 2>&1
}
Start-Sleep $KillAfterSec
Get-Process mtm-worker | Stop-Process -Force
Write-Host "worker killed; jobs of this run by status:"
Invoke-Psql "SELECT status || '=' || count(*) FROM apalis.jobs WHERE idempotency_key LIKE '%:$run-%' GROUP BY status" | Out-Host
Start-Sleep $DownSec
Start-Worker "t02" | Out-Null
Write-Host "worker restarted"

Receive-Job $sender -Wait -AutoRemoveJob | Out-Host
Write-Result "T02" (Invoke-Sim @("verify", "--run", $run, "--wait", 90))
