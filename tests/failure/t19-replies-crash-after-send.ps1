# T19: the worker dies after the platform accepted a reply but before it recorded "sent" (ADR-009).
# The worker runs with FAULT_SLEEP_AFTER_SEND_MS so every delivered reply waits 3 s before being
# recorded; we kill it in that window. The replies stay claimed, the claim expires (30 s), a new worker
# sends them again with the same Idempotency-Key, and the platform answers with the SAME message id.
# PASS when nothing is lost, customers received each reply exactly once, and the resends really happened.
param([int]$Count = 50, [int]$Conversations = 5)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$mode = if ($env:PROCESSING_MODE) { $env:PROCESSING_MODE } else { "write-behind" }
$run = New-RunId "t19"

Write-Step "T19 ${run}: $Conversations conversations"
$ok0 = Invoke-Sim @("send", "--run", $run, "--count", $Conversations, "--rate", 50, "--conversations", $Conversations)
$ok0 = $ok0 -and (Invoke-Sim @("verify", "--run", $run, "--wait", 30))
Start-Platform

Write-Step "worker with FAULT_SLEEP_AFTER_SEND_MS=3000, then $Count replies"
Get-Process mtm-worker -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 500
Start-Worker "t19-before-kill" @{ FAULT_SLEEP_AFTER_SEND_MS = "3000" } | Out-Null
Start-Sleep 3
$ok1 = Invoke-Sim @("reply", "--run", $run, "--count", $Count)

# The first round (one reply per conversation) is delivered and now sleeping before the record.
Start-Sleep -Milliseconds 1500
$deliveredAtKill = @((Invoke-RestMethod "$PlatformUrl/deliveries?contains=out-$run-r").items).Count
$sentAtKill = [int](Invoke-Psql "SELECT count(*) FROM messages WHERE external_message_id LIKE 'out-$run-r%' AND delivery_status = 'sent'")
Get-Process mtm-worker -ErrorAction SilentlyContinue | Stop-Process -Force
Write-Host "killed the worker: delivered to the platform=$deliveredAtKill, recorded as sent=$sentAtKill"

Write-Step "new worker: the abandoned claims expire after 30 s and are sent again"
Restart-Worker $mode
$ok2 = Invoke-Sim @("verify-out", "--run", $run, "--wait", 120)
$counters = (Invoke-RestMethod "$PlatformUrl/deliveries?contains=out-$run-r").counters
Write-Host "platform: requests=$($counters.requests) delivered=$($counters.delivered) duplicate_requests=$($counters.duplicateRequests)"

$checks = [ordered]@{
    "conversations created, replies accepted"                         = ($ok0 -and $ok1)
    "killed in the window: delivered but not recorded"                = ($deliveredAtKill -gt $sentAtKill)
    "resent after the crash, absorbed by the idempotency key"         = ($counters.duplicateRequests -ge ($deliveredAtKill - $sentAtKill))
    "verify-out: nothing lost, each reply delivered once, order kept" = $ok2
}
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T19" $pass
