# T23: agent replies through a platform WITHOUT idempotency keys, like Zalo, that loses 10 % of responses.
# PASS when the customer never receives a reply twice.
# KNOWN TO FAIL until the sender stops resending when the outcome is unknown. Not in run-all.ps1 until then.
param([int]$Count = 200, [int]$Conversations = 10)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$run = New-RunId "t23"

Write-Step "T23 ${run}: $Conversations conversations (inbound messages)"
$ok0 = Invoke-Sim @("send", "--run", $run, "--count", $Conversations, "--rate", 50, "--conversations", $Conversations)
$ok0 = $ok0 -and (Invoke-Sim @("verify", "--run", $run, "--wait", 30))

Write-Step "platform without idempotency keys, loses 10 % of responses; $Count replies"
Start-Platform @("--no-idempotency", "--lost-response-rate", "0.1", "--latency-ms", "20")
$ok1 = Invoke-Sim @("reply", "--run", $run, "--count", $Count)
Invoke-Sim @("verify-out", "--run", $run, "--wait", 180) | Out-Null
$platform = Invoke-RestMethod "$PlatformUrl/deliveries?contains=out-$run-r"
$copies = @($platform.items | Group-Object key)
$twice = @($copies | Where-Object { $_.Count -gt 1 }).Count
Write-Host "replies received by customers=$($copies.Count) copies=$(@($platform.items).Count) received more than once=$twice lost_responses=$($platform.counters.lostResponses)"

Start-Platform   # back to a healthy platform for the next tests

$checks = [ordered]@{
    "conversations created, replies accepted"    = ($ok0 -and $ok1)
    "responses really lost"                      = ($platform.counters.lostResponses -gt 0)
    "every reply reached the customer"           = ($copies.Count -eq $Count)
    "no reply received more than once ($twice)"  = ($twice -eq 0)
}
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T23" $pass
