# T12: with the worker stopped, accepted messages exist only as queue jobs + Redis pending entries; REST must
# already return them as state=pending, including conversations not in PG yet (provisional negative id).
# PASS when, after the worker starts, all are persisted, REST shows no pending and the Redis pending hash is empty for the run.
param([int]$Count = 200, [int]$Conversations = 10)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$run = New-RunId "t12"

function Get-RunView {
    $convs = @((Invoke-RestMethod "$ApiUrl/conversations?limit=200").items | Where-Object { $_.externalConversationId -like "$run-*" })
    $msgs = @{}
    foreach ($c in $convs) {
        foreach ($m in (Invoke-RestMethod "$ApiUrl/conversations/$($c.id)/messages?limit=200").items) { $msgs[$m.messageKey] = $m.state }
    }
    [pscustomobject]@{
        Conversations = $convs.Count
        Provisional   = @($convs | Where-Object { $_.id -lt 0 }).Count
        Messages      = $msgs.Count
        Pending       = @($msgs.Values | Where-Object { $_ -eq "pending" }).Count
        Persisted     = @($msgs.Values | Where-Object { $_ -eq "persisted" }).Count
    }
}
function Get-RedisPending { @(cmd /c "docker exec mtmpage_poc_redis redis-cli HKEYS mtm:pending 2>&1" | Where-Object { "$_" -like "*:$run-*" }).Count }

Write-Step "T12 ${run}: worker stopped, send $Count messages over $Conversations new conversations"
Get-Process mtm-worker -ErrorAction SilentlyContinue | Stop-Process -Force
Invoke-Sim @("send", "--run", $run, "--count", $Count, "--rate", 100, "--conversations", $Conversations) | Out-Null
$before = Get-RunView
$redisBefore = Get-RedisPending
Write-Host "REST before worker (F5): $($before | Out-String)".Trim()
Write-Host "redis pending entries of the run: $redisBefore"

Write-Step "start the worker"
Start-Worker "t12" | Out-Null
$ok = Invoke-Sim @("verify", "--run", $run, "--wait", 60)
Start-Sleep 1
$after = Get-RunView
$redisAfter = Get-RedisPending
Write-Host "REST after worker: $($after | Out-String)".Trim()
Write-Host "redis pending entries of the run: $redisAfter"

$checks = [ordered]@{
    "before: every accepted message visible over REST as pending" = ($before.Messages -eq $Count -and $before.Pending -eq $Count)
    "before: new conversations shown with a provisional id"       = ($before.Provisional -eq $Conversations)
    "before: redis holds one pending entry per message"           = ($redisBefore -eq $Count)
    "after: every message persisted, none pending"                = ($after.Persisted -eq $Count -and $after.Pending -eq 0)
    "after: provisional conversations replaced by stored ones"     = ($after.Provisional -eq 0 -and $after.Conversations -eq $Conversations)
    "after: redis pending entries of the run cleared"             = ($redisAfter -eq 0)
    "verify (PG): no loss, no duplicate"                           = $ok
}
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T12" $pass
