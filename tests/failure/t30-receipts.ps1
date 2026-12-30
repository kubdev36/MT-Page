# T30 "received" and "seen" (ADR-020).
# A: the customer's phone receives, then sees a reply, each told twice -> shown, one live event per change.
# B: told before the worker has recorded what the platform called the message (FAULT_SLEEP_AFTER_SEND_MS) -> not lost.
# C: seen without received; a receipt for an unknown message: accepted, nothing changes.
# D: refused: no ids, unknown event, from the future (400), a channel that is not ours (403).
# E: the platform tells by itself (--receipts-url), 40 replies at once -> all seen, delivered once each.
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$run = New-RunId "t30"

function Send-Json([string]$Url, $Body) {
    try { $r = Invoke-WebRequest -UseBasicParsing -Method Post $Url -ContentType "application/json" -Body ($Body | ConvertTo-Json -Depth 5 -Compress) }
    catch { return [pscustomobject]@{ status = [int]$_.Exception.Response.StatusCode; body = $null } }
    [pscustomobject]@{ status = [int]$r.StatusCode; body = $r.Content | ConvertFrom-Json }
}
function Send-Receipt([string]$Event, [string[]]$Ids, [hashtable]$Other = @{}) {
    $body = @{ platform = "mock"; channelId = "oa-test-001"; conversationId = "$run-conv"; event = $Event; messageIds = @($Ids); at = (Get-Date).ToUniversalTime().ToString("o") }
    foreach ($k in $Other.Keys) { $body[$k] = $Other[$k] }
    Send-Json "$ApiUrl/webhooks/mock/receipts" $body
}
function Send-Reply([string]$Id) { Send-Json "$ApiUrl/conversations/$conv/messages" @{ clientMessageId = "$run-$Id"; content = "$Id $run" } | Out-Null }
function Get-Delivery([string]$Id) {
    ((Invoke-RestMethod "$ApiUrl/conversations/$conv/messages").items | Where-Object { $_.externalMessageId -eq "out-$run-$Id" }).delivery
}
function Wait-Delivery([string]$Id, [scriptblock]$Until) {
    $deadline = (Get-Date).AddSeconds(30)
    do { Start-Sleep -Milliseconds 300; $d = Get-Delivery $Id } while (-not (& $Until $d) -and (Get-Date) -lt $deadline)
    $d
}
function Get-Events([string]$Id) {
    [int](Invoke-Psql "SELECT count(*) FROM outbox_events e JOIN messages m ON m.id = e.message_id WHERE m.external_message_id = 'out-$run-$Id' AND e.event_type = 'message.updated'")
}

try {
    Send-Json "$ApiUrl/webhooks/mock" @{ platform = "mock"; channelId = "oa-test-001"; messageId = "$run-m1"; senderId = "$run-cust"; conversationId = "$run-conv"; content = "hi"; sentAt = (Get-Date).ToUniversalTime().ToString("o") } | Out-Null
    $deadline = (Get-Date).AddSeconds(30)
    do { Start-Sleep -Milliseconds 300; $conv = Invoke-Psql "SELECT id FROM conversations WHERE external_conversation_id = '$run-conv'" } while (-not $conv -and (Get-Date) -lt $deadline)

    Write-Step "A ${run}: received, then seen"
    Send-Reply "a"
    $a0 = Wait-Delivery "a" { param($d) $d.status -eq "sent" }
    $eventsBefore = Get-Events "a"
    $a1 = @(1..2 | ForEach-Object { Send-Receipt "received" $a0.providerMessageId }); $received = Get-Delivery "a"
    $a2 = @(1..2 | ForEach-Object { Send-Receipt "seen" $a0.providerMessageId }); $seen = Get-Delivery "a"
    $eventsA = (Get-Events "a") - $eventsBefore
    $liveA = Invoke-Psql "SELECT e.payload #>> '{message,delivery,seenAt}' IS NOT NULL FROM outbox_events e JOIN messages m ON m.id = e.message_id WHERE m.external_message_id = 'out-$run-a' ORDER BY e.id DESC LIMIT 1"
    Write-Host "changed: $($a1.body.changed -join ','), $($a2.body.changed -join ','); received=$($received.receivedAt) seen=$($seen.seenAt) events=$eventsA live=$liveA"

    Write-Step "B. told before the worker has recorded the message"
    Stop-Worker
    Start-Worker "t30-slow" @{ FAULT_SLEEP_AFTER_SEND_MS = "4000" } | Out-Null
    Send-Reply "b"
    $deadline = (Get-Date).AddSeconds(20)
    do { Start-Sleep -Milliseconds 200; $sentB = (Invoke-RestMethod "$PlatformUrl/deliveries?contains=$run-b").items } while (-not $sentB -and (Get-Date) -lt $deadline)
    $early = Send-Receipt "received" $sentB[0].providerMessageId
    $statusThen = (Get-Delivery "b").status
    $b = Wait-Delivery "b" { param($d) $d.status -eq "sent" }
    Restart-Worker
    Write-Host "at the receipt: $statusThen, changed $($early.body.changed); then: $($b.status), received=$($b.receivedAt)"

    Write-Step "C. seen only; unknown message"
    Send-Reply "c"
    $c0 = Wait-Delivery "c" { param($d) $d.status -eq "sent" }
    Send-Receipt "seen" $c0.providerMessageId | Out-Null
    $c = Get-Delivery "c"
    $nobody = Send-Receipt "seen" "no-such-message"
    Write-Host "received=$($c.receivedAt) seen=$($c.seenAt); unknown -> $($nobody.status), changed $($nobody.body.changed)"

    Write-Step "D. refused"
    $refused = @(
        (Send-Receipt "seen" @()).status,
        (Send-Receipt "read" "pm-1").status,
        (Send-Receipt "seen" "pm-1" @{ at = (Get-Date).AddHours(1).ToUniversalTime().ToString("o") }).status,
        (Send-Receipt "seen" "pm-1" @{ channelId = "not-ours" }).status
    ) -join ","
    Write-Host "answers: $refused"

    Write-Step "E. the platform tells by itself"
    Start-Platform @("--receipts-url", "$ApiUrl/webhooks/mock/receipts")
    1..40 | ForEach-Object { Send-Reply "e$_" }
    $deadline = (Get-Date).AddSeconds(60)
    do {
        Start-Sleep 1
        $seenE = [int](Invoke-Psql "SELECT count(*) FROM messages WHERE external_message_id LIKE 'out-$run-e%' AND message_receipts_of(channel_id, provider_message_id, provider_part_ids) ->> 'seenAt' IS NOT NULL")
    } while ($seenE -lt 40 -and (Get-Date) -lt $deadline)
    $deliveredE = (Invoke-RestMethod "$PlatformUrl/deliveries?contains=$run-e").items.Count
    $unpublished = 1; $deadline = (Get-Date).AddSeconds(10)
    while ($unpublished -gt 0 -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 500; $unpublished = [int](Invoke-Psql "SELECT count(*) FROM outbox_events WHERE published_at IS NULL AND aggregate_id = $conv") }
    Write-Host "delivered=$deliveredE seen=$seenE unpublished events=$unpublished"
} finally {
    Start-Platform
    Restart-Worker
}

$checks = [ordered]@{
    "A nothing claimed before the customer's phone tells" = ($a0.status -eq "sent" -and -not $a0.receivedAt -and -not $a0.seenAt)
    "A received, then seen; told twice counts once"       = (($a1.body.changed -join ",") -eq "1,0" -and ($a2.body.changed -join ",") -eq "1,0" -and $received.receivedAt -and -not $received.seenAt -and $seen.seenAt)
    "A one live event per change, carrying it"            = ($eventsA -eq 2 -and $liveA -eq "t")
    "B receipt ahead of our own record is not lost"       = ($statusThen -eq "sending" -and $early.body.changed -eq 0 -and $b.status -eq "sent" -and $b.receivedAt)
    "C seen counts as received"                           = ($c.seenAt -and $c.receivedAt)
    "C unknown message: accepted, nothing changed"        = ($nobody.status -eq 200 -and $nobody.body.changed -eq 0)
    "D invalid ones refused"                              = ($refused -eq "400,400,400,403")
    "E 40 replies: delivered once each, all seen"         = ($deliveredE -eq 40 -and $seenE -eq 40 -and $unpublished -eq 0)
}
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T30" $pass
