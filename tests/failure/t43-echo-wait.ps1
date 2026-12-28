# T43: messages of the page that may be the echo of a reply on its way wait for it without holding a worker slot.
# A reply of a conversation is held "being sent" (its platform id never recorded), and more messages written in
# Zalo's own OA page in that conversation are queued than the worker runs at once (WORKER_CONCURRENCY, 100), all
# waiting for it.
# A: customers' messages to other conversations, sent right after, are stored at once, not after the 20 s wait.
# B: the waiting jobs are put back as not started, with no attempt used up.
# C: after the 20 s, every message of the page is kept for reconciliation (shop_message_review), none in the DLQ.
# At the end the page is one of the configuration again, and the API runs without the Zalo webhook, as before.
param([int]$Echoes = 150, [int]$Customers = 20)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$run = New-RunId "t43"
$oa = "oa-test-001"
$key = [Convert]::ToBase64String([byte[]](1..32 | ForEach-Object { Get-Random -Maximum 256 }))
$zaloEnv = @{ ZALO_APP_ID = "zalo-app-test"; ZALO_OA_SECRET_KEY = "zalo-oa-secret-test"; CHANNEL_SECRET_KEY = $key }
$workerEnv = @{ ZALO_API_URL = $PlatformUrl; CHANNEL_SECRET_KEY = $key }
$refresh = 7   # the API and the worker read the pages every 5 s

function Send-Json([string]$Url, $Body) {
    $bytes = [Text.Encoding]::UTF8.GetBytes(($Body | ConvertTo-Json -Depth 5 -Compress))
    Invoke-RestMethod -Method Post -Uri $Url -ContentType "application/json; charset=utf-8" -Body $bytes
}
# The customer writes (no adminId) or an employee writes in Zalo's OA page (adminId).
function Send-Zalo([string]$User, [string]$Text, [switch]$FromPage) {
    $m = @{ oaId = $oa; userId = "$run-$User"; text = $Text }
    if ($FromPage) { $m.adminId = "admin-1" }
    (Send-Json "$PlatformUrl/admin/zalo/message" $m).messageId
}
function Count([string]$Sql) { [int](Invoke-Psql $Sql) }
function Wait-For([scriptblock]$Done, [int]$Seconds) {
    $deadline = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $deadline -and -not (& $Done)) { Start-Sleep -Milliseconds 200 }
    return [bool](& $Done)
}
function In-List([string[]]$Ids) { "(" + (($Ids | ForEach-Object { "'${oa}:$_'" }) -join ",") + ")" }

$reply = $null
$connected = $false
try {
    Write-Step "setup ${run}: $oa connected to Zalo, a reply held on its way, $Echoes messages of the page queued"
    Start-Platform
    Send-Json "$PlatformUrl/admin/zalo/config" @{ webhookUrl = "$ApiUrl/webhooks/zalo_oa"; echoDelayMs = 300 } | Out-Null
    Stop-Backend
    Start-Sleep -Milliseconds 500
    Start-Api $zaloEnv | Out-Null
    Wait-Ready
    Start-Worker "t43" $workerEnv | Out-Null
    Push-Location $Backend
    try {
        $env:CHANNEL_SECRET_KEY = $key; $env:MTM_PAGE_TOKEN = "at-$oa-1"
        & $ApiExe page connect $oa --platform zalo_oa --external-id $oa | Out-Host
        $connected = $LASTEXITCODE -eq 0
    } finally { Remove-Item env:CHANNEL_SECRET_KEY, env:MTM_PAGE_TOKEN -ErrorAction SilentlyContinue; Pop-Location }
    if (-not $connected) { throw "page not connected" }

    $null = Send-Zalo "hold" "hi $run"
    $conv = $null
    if (-not (Wait-For { $script:conv = Invoke-Psql "SELECT id FROM conversations WHERE channel_id = '$oa' AND external_conversation_id = '$run-hold'"; [bool]$script:conv } 30)) {
        throw "conversation not stored"
    }
    Stop-Worker
    $body = @{ clientMessageId = "$run-reply"; content = "Held $run" } | ConvertTo-Json -Compress
    $reply = (Invoke-RestMethod -Method Post "$ApiUrl/conversations/$conv/messages" -ContentType "application/json" -Body $body).id
    # Being sent, retried only tomorrow: the sender leaves it, and its id never comes.
    $null = Invoke-Psql "UPDATE messages SET delivery_status = 'sending', send_started_at = now(), next_attempt_at = now() + interval '1 day' WHERE id = $reply"
    $echoIds = @(1..$Echoes | ForEach-Object { Send-Zalo "hold" "Shop $_ $run" -FromPage })
    $jobs = "FROM apalis.jobs WHERE idempotency_key IN $(In-List $echoIds)"
    $queued = Wait-For { (Count "SELECT count(*) $jobs") -eq $Echoes } 20
    Write-Host "reply $reply held; messages of the page queued=$(Count "SELECT count(*) $jobs")/$Echoes"

    Write-Step "A: customers write while those wait"
    Start-Worker "t43" $workerEnv | Out-Null
    Start-Sleep -Seconds 2   # the worker has taken the waiting ones first (older)
    $sent = Get-Date
    $customerIds = @(1..$Customers | ForEach-Object { Send-Zalo "c$_" "Khach $_ $run" })
    $customerSql = "SELECT count(*) FROM messages WHERE channel_id = '$oa' AND external_message_id IN ('" + ($customerIds -join "','") + "')"
    $null = Wait-For { (Count $customerSql) -ge $Customers } 30
    $storedIn = ((Get-Date) - $sent).TotalSeconds
    $stored = Count $customerSql
    Write-Host ("customers: {0}/{1} stored in {2:N1} s" -f $stored, $Customers, $storedIn)

    Write-Step "B: the waiting jobs"
    $waiting = Count "SELECT count(*) $jobs AND status = 'Pending' AND lock_by IS NULL"
    $used = Count "SELECT coalesce(max(attempts), 0) $jobs"
    $marked = Count "SELECT count(*) $jobs AND metadata ? 'mtm_waiting_since_ms'"
    Write-Host "waiting, not held by a worker=$waiting/$Echoes, most attempts used=$used, noted as waiting=$marked"

    Write-Step "C: after the wait"
    $null = Wait-For { (Count "SELECT count(*) $jobs AND status <> 'Done'") -eq 0 } 60
    $done = Count "SELECT count(*) $jobs AND status = 'Done'"
    $dead = Count "SELECT count(*) $jobs AND status = 'Failed'"
    $ids = "('" + ($echoIds -join "','") + "')"
    $kept = Count "SELECT count(*) FROM shop_message_review WHERE channel_id = '$oa' AND external_message_id IN $ids"
    $shown = Count "SELECT count(*) FROM messages WHERE channel_id = '$oa' AND external_message_id IN $ids"
    Write-Host "jobs done=$done failed=$dead; kept for reconciliation=$kept, stored as messages=$shown"
} finally {
    if ($reply) {
        $null = Invoke-Psql "UPDATE messages SET send_started_at = NULL, next_attempt_at = NULL, delivery_status = 'failed', delivery_dismissed = TRUE WHERE id = $reply"
    }
    Invoke-Psql "UPDATE pages SET source = 'config', external_id = NULL, status = 'active', status_detail = NULL, status_checked_at = NULL, credentials = NULL, credentials_expires_at = NULL, last_event_at = NULL WHERE channel_id = '$oa'" | Out-Null
    Start-Platform @("--receipts-url", "$ApiUrl/webhooks/mock/receipts")
    Restart-Backend
    Start-Sleep $refresh
}

$checks = [ordered]@{
    "A customers' messages stored at once while $Echoes wait"     = ($stored -eq $Customers -and $storedIn -lt 8)
    "B the waiting ones hold no slot and use up no attempt"       = ($queued -and $waiting -gt 0 -and $used -eq 0 -and $marked -gt 0)
    "C after the wait: all kept for reconciliation, none in DLQ"  = ($done -eq $Echoes -and $dead -eq 0 -and $kept -eq $Echoes -and $shown -eq 0)
}
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T43" $pass
