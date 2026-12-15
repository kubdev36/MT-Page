# T14: Redis stopped for a few seconds during load. The queue is in PG, so webhooks keep answering 200 (the
# pending write is skipped: messages show after commit); the outbox holds events until Redis is back, then `resync`.
# PASS: 0 webhook errors, every accepted message in PG and in the client, fallback really used, /health/ready stays 200.
param([int]$Count = 900, [int]$Rate = 30, [int]$StopAfterSec = 5, [int]$DownSec = 6)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$run = New-RunId "t14"
Write-Step "T14 ${run}: $Count messages @ $Rate/s, Redis down at ${StopAfterSec}s for ${DownSec}s"

$listener = Start-Job -ArgumentList $Bin, $Backend, $run, $Count, ([int]($Count / $Rate) + 90) {
    param($bin, $dir, $run, $count, $secs)
    Set-Location $dir
    & "$bin\mtm-sim.exe" listen --run $run --expect $count --seconds $secs 2>&1
}
Wait-Listener $listener
$sender = Start-Job -ArgumentList $Bin, $Backend, $run, $Count, $Rate {
    param($bin, $dir, $run, $count, $rate)
    Set-Location $dir
    & "$bin\mtm-sim.exe" send --run $run --count $count --rate $rate --conversations 10 2>&1
}
Start-Sleep $StopAfterSec
cmd /c "docker stop -t 1 mtmpage_poc_redis 2>&1" | Out-Null
Write-Host "redis stopped"
Start-Sleep 2
# A load balancer must keep sending webhooks to this API: readiness must not depend on Redis.
$readyWhileDown = curl.exe -s -o NUL -w "%{http_code}" "$ApiUrl/health/ready"
Write-Host "/health/ready while Redis is down: $readyWhileDown (expect 200)"
Start-Sleep ([Math]::Max(0, $DownSec - 2))
cmd /c "docker start mtmpage_poc_redis 2>&1" | Out-Null
Write-Host "redis started again"

$send = ((Receive-Job $sender -Wait -AutoRemoveJob) | ForEach-Object { "$_" }) -join "`n"
Write-Host $send
$errors = [int]([regex]::Match($send, "5xx=(\d+)").Groups[1].Value) + [int]([regex]::Match($send, "network_error=(\d+)").Groups[1].Value)
$ok = Invoke-Sim @("verify", "--run", $run, "--wait", 120)
$listen = ((Receive-Job $listener -Wait -AutoRemoveJob) | ForEach-Object { "$_" }) -join "`n"
Write-Host $listen
$fallback = @(Get-Content "$Logs\api.out.log" | Select-String '"stage":"pending.failed"' | Where-Object { $_.Line -like "*:$run-*" }).Count
Write-Host "webhook errors during the outage: $errors"
Write-Host "messages that took the fallback path (pending write failed, shown after DB commit): $fallback"
Write-Result "T14" ($errors -eq 0 -and $ok -and ($listen -match "(?m)^RESULT PASS") -and $fallback -gt 0 -and $readyWhileDown -eq "200")
