# T13: the API loses its Redis subscription during load (CLIENT KILL TYPE pubsub).
# Events published while it reconnects are gone (Pub/Sub does not replay). Expected: the API sends
# `resync` after reconnecting, clients reload over REST (mode C: PG + pending read merge).
# PASS: every accepted message is in PG and in the client as persisted, client got >= 1 resync.
param([int]$Count = 600, [int]$Rate = 30, [int]$KillAfterSec = 5)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$run = New-RunId "t13"
$mode = if ($env:PROCESSING_MODE) { $env:PROCESSING_MODE } else { "write-behind" }
Write-Step "T13 ${run} (mode=$mode): $Count messages @ $Rate/s, kill the API Redis subscription at ${KillAfterSec}s"

$listener = Start-Job -ArgumentList $Bin, $Backend, $run, $Count, ([int]($Count / $Rate) + 60) {
    param($bin, $dir, $run, $count, $secs)
    Set-Location $dir
    & "$bin\mtm-sim.exe" listen --run $run --expect $count --seconds $secs 2>&1
}
Start-Sleep 1
$sender = Start-Job -ArgumentList $Bin, $Backend, $run, $Count, $Rate {
    param($bin, $dir, $run, $count, $rate)
    Set-Location $dir
    & "$bin\mtm-sim.exe" send --run $run --count $count --rate $rate --conversations 10 2>&1
}
Start-Sleep $KillAfterSec
$killed = cmd /c "docker exec mtmpage_poc_redis redis-cli CLIENT KILL TYPE pubsub 2>&1"
Write-Host "redis: killed $killed pubsub connection(s)"

Receive-Job $sender -Wait -AutoRemoveJob | Out-Host
$ok = Invoke-Sim @("verify", "--run", $run, "--wait", 60)
$listen = ((Receive-Job $listener -Wait -AutoRemoveJob) | ForEach-Object { "$_" }) -join "`n"
Write-Host $listen
$resyncs = [int]([regex]::Match($listen, "resyncs=(\d+)").Groups[1].Value)
$clientOk = $listen -match "(?m)^RESULT PASS"
Write-Host "client resyncs: $resyncs"
Write-Result "T13" ($ok -and $clientOk -and $resyncs -ge 1 -and [int]"$killed".Trim() -ge 1)
