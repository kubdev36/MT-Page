# T18: agent replies through a flaky platform (ADR-009).
# The mock platform fails 20 % of requests (503, nothing delivered) and loses 10 % of responses
# (delivered, then 503: the sender must retry and the idempotency key must prevent a second copy).
# Every reply is posted twice at once with the same clientMessageId (double click).
# PASS when: each reply stored once, every reply sent, each customer received each reply exactly once,
# order kept within each conversation, and the injected faults really happened.
param([int]$Count = 300, [int]$Conversations = 10)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$run = New-RunId "t18"

Write-Step "T18 ${run}: $Conversations conversations (inbound messages)"
$ok0 = Invoke-Sim @("send", "--run", $run, "--count", $Conversations, "--rate", 50, "--conversations", $Conversations)
$ok0 = $ok0 -and (Invoke-Sim @("verify", "--run", $run, "--wait", 30))

Write-Step "flaky platform: fail 20 %, lose 10 % of responses"
Start-Platform @("--fail-rate", "0.2", "--lost-response-rate", "0.1", "--latency-ms", "20")

Write-Step "$Count replies, each posted twice at once (same clientMessageId)"
$ok1 = Invoke-Sim @("reply", "--run", $run, "--count", $Count, "--dup-each", 1)
$ok2 = Invoke-Sim @("verify-out", "--run", $run, "--wait", 180)
$counters = (Invoke-RestMethod "$PlatformUrl/deliveries?contains=out-$run-r").counters
Write-Host "platform: requests=$($counters.requests) delivered=$($counters.delivered) injected_failures=$($counters.injectedFailures) lost_responses=$($counters.lostResponses) duplicate_requests=$($counters.duplicateRequests)"
$stored = [int](Invoke-Psql "SELECT count(*) FROM messages WHERE external_message_id LIKE 'out-$run-r%'")

Start-Platform   # back to a healthy platform for the next tests

$checks = [ordered]@{
    "conversations created"                                      = $ok0
    "every reply accepted by the API"                            = $ok1
    "double submit stored each reply once ($stored/$Count)"      = ($stored -eq $Count)
    "faults really injected (failures and lost responses)"       = ($counters.injectedFailures -gt 0 -and $counters.lostResponses -gt 0)
    "lost responses absorbed by the idempotency key"             = ($counters.duplicateRequests -gt 0)
    "verify-out: all sent, delivered once, order kept"           = $ok2
}
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T18" $pass
