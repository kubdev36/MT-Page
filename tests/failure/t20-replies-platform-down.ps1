# T20: the platform is down, refuses some replies, and the agent retries by hand (ADR-009).
# A. Platform down while agents reply: replies stay "sending", nothing is delivered and nothing is
#    lost; when it is back everything goes out in order. Replies containing "#reject" are refused (400)
#    and end "failed" without retrying.
# B. With OUTBOUND_MAX_ATTEMPTS=2 and the platform down, replies end "failed". After the platform is
#    back, the agent presses "Thử lại" (POST /messages/{id}/retry, twice = double click): all sent once.
param([int]$Count = 40, [int]$Conversations = 4)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$mode = if ($env:PROCESSING_MODE) { $env:PROCESSING_MODE } else { "write-behind" }
$run = New-RunId "t20"
$rejects = [math]::Floor($Count / 10)

Write-Step "T20 ${run}: $Conversations conversations, platform DOWN"
$ok0 = Invoke-Sim @("send", "--run", $run, "--count", $Conversations, "--rate", 50, "--conversations", $Conversations)
$ok0 = $ok0 -and (Invoke-Sim @("verify", "--run", $run, "--wait", 30))
Start-Platform
Set-Platform @{ down = $true }

Write-Step "A. $Count replies while the platform is down (every 10th contains #reject)"
$okA1 = Invoke-Sim @("reply", "--run", $run, "--count", $Count, "--reject-every", 10)
Start-Sleep 8
$sendingDown = [int](Invoke-Psql "SELECT count(*) FROM messages WHERE external_message_id LIKE 'out-$run-r%' AND delivery_status = 'sending'")
$deliveredDown = @((Invoke-RestMethod "$PlatformUrl/deliveries?contains=out-$run-r").items).Count
Write-Host "after 8 s down: sending=$sendingDown/$Count, delivered=$deliveredDown"
Set-Platform @{ down = $false }
$okA2 = Invoke-Sim @("verify-out", "--run", $run, "--wait", 120, "--expect-failed", $rejects)

Write-Step "B. OUTBOUND_MAX_ATTEMPTS=2, platform down: replies end failed"
$tagB = "$run-b"
Get-Process mtm-worker -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 500
Start-Worker "t20-max-attempts" @{ OUTBOUND_MAX_ATTEMPTS = "2" } | Out-Null
Start-Sleep 3
Set-Platform @{ down = $true }
$okB1 = Invoke-Sim @("reply", "--run", $run, "--tag", $tagB, "--count", 6)
$deadline = (Get-Date).AddSeconds(30)
do {
    Start-Sleep 1
    $failedB = [int](Invoke-Psql "SELECT count(*) FROM messages WHERE external_message_id LIKE 'out-$tagB-r%' AND delivery_status = 'failed'")
} while ($failedB -lt 6 -and (Get-Date) -lt $deadline)
$gaveUp = [int](Invoke-Psql "SELECT count(*) FROM messages WHERE external_message_id LIKE 'out-$tagB-r%' AND delivery_error LIKE 'gave up after 2 attempts%'")
Write-Host "failed=$failedB/6 (gave up after 2 attempts: $gaveUp)"

Set-Platform @{ down = $false }
Write-Step "agent presses 'Thử lại' twice on each failed reply"
$ids = @(Invoke-Psql "SELECT id FROM messages WHERE external_message_id LIKE 'out-$tagB-r%' ORDER BY id") | Where-Object { $_ }
$retryOk = 0
foreach ($id in $ids) {
    foreach ($i in 1..2) {
        try {
            $m = Invoke-RestMethod -Method Post "$ApiUrl/messages/$id/retry"
            if ($m.delivery.status -ne "failed") { $retryOk++ }
        } catch { Write-Host "retry $id failed: $_" }
    }
}
$okB2 = Invoke-Sim @("verify-out", "--run", $run, "--tag", $tagB, "--wait", 60)
Restart-Worker $mode

$checks = [ordered]@{
    "conversations created, replies accepted while down"          = ($ok0 -and $okA1 -and $okB1)
    "while down: all replies wait as sending, nothing delivered"  = ($sendingDown -eq $Count -and $deliveredDown -eq 0)
    "after recovery: all sent in order, #reject ones failed"      = $okA2
    "attempts exhausted -> failed with a reason"                  = ($failedB -eq 6 -and $gaveUp -eq 6)
    "manual retry (double click) accepted"                        = ($retryOk -eq 2 * $ids.Count -and $ids.Count -eq 6)
    "after manual retry: all sent exactly once"                   = $okB2
}
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T20" $pass
