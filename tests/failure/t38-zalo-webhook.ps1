# T38: Zalo's webhook (ADR-030), with the Zalo simulator of mtm-sim sending its events, signed as Zalo signs them.
# A: what a customer sends (text, image, sticker, a quote) is shown once, even when Zalo sends the event again, and
#    even sent the moment the page is connected (before the API reads its pages again).
# B: a wrong signature is refused with 401 and stores nothing.
# C: a reply from MTMPage comes back as Zalo's echo: still one message.
# D: a message an employee writes in Zalo's own OA page is shown, as sent by nobody, once.
# E: "seen" from Zalo marks our reply seen.
# F: the customer gets the name they show on Zalo; the page notes when its last event came.
# G: an event of an OA that is not connected is answered and dropped.
# J: a message and a receipt whose time is ahead of our clock (ours behind) are kept, at our time, not dropped after the 200.
# At the end the page is one of the configuration again, and the API runs without the Zalo webhook, as before.
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$run = New-RunId "t38"
$oa = "oa-test-001"
$other = "oa-test-003"
$user = "$run-u1"
$key = [Convert]::ToBase64String([byte[]](1..32 | ForEach-Object { Get-Random -Maximum 256 }))
# What the simulated Zalo signs with.
$zaloEnv = @{ ZALO_APP_ID = "zalo-app-test"; ZALO_OA_SECRET_KEY = "zalo-oa-secret-test"; CHANNEL_SECRET_KEY = $key }
$workerEnv = @{ ZALO_API_URL = $PlatformUrl; CHANNEL_SECRET_KEY = $key }
$refresh = 7   # the API and the worker read the pages every 5 s

# As UTF-8 bytes: Windows PowerShell would send a string body as Latin-1.
function Send-Json([string]$Url, $Body) {
    $bytes = [Text.Encoding]::UTF8.GetBytes(($Body | ConvertTo-Json -Depth 5 -Compress))
    Invoke-RestMethod -Method Post -Uri $Url -ContentType "application/json; charset=utf-8" -Body $bytes
}
# Vietnamese, from char codes: Windows PowerShell reads a script without a BOM as ANSI. In SQL, from its UTF-8 bytes.
function Sql-Text([string]$Text) { "convert_from(decode('" + (([Text.Encoding]::UTF8.GetBytes($Text) | ForEach-Object { $_.ToString("x2") }) -join "") + "', 'hex'), 'UTF8')" }
$hello = "Xin ch$([char]0xE0)o shop, m$([char]0xE1)y c$([char]0xF2)n kh$([char]0xF4)ng? $run"
$zaloName = "Kh$([char]0xE1)ch $user"
function From-Customer([hashtable]$Message) { Send-Json "$PlatformUrl/admin/zalo/message" (@{ oaId = $oa; userId = $user } + $Message) }
function Send-Again([string]$Id) { Send-Json "$PlatformUrl/admin/zalo/replay" @{ messageId = $Id } | Out-Null }
function Count([string]$Sql) { [int](Invoke-Psql $Sql) }
function Wait-For([scriptblock]$Done, [int]$Seconds) {
    $deadline = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $deadline -and -not (& $Done)) { Start-Sleep -Milliseconds 500 }
    return [bool](& $Done)
}
$inConversation = "FROM messages m JOIN conversations c ON c.id = m.conversation_id WHERE c.channel_id = '$oa' AND c.external_conversation_id = '$user'"
function Get-Page { Invoke-Psql "SELECT source || ' ' || status || ' ' || (credentials IS NOT NULL) FROM pages WHERE channel_id = '$oa'" }

$before = Get-Page
try {
    Write-Step "T38 ${run}: the API takes Zalo's webhook, $oa connected"
    Start-Platform
    Send-Json "$PlatformUrl/admin/zalo/config" @{ webhookUrl = "$ApiUrl/webhooks/zalo_oa"; echoDelayMs = 300 } | Out-Null
    Stop-Backend
    Start-Sleep -Milliseconds 500
    Start-Api $zaloEnv | Out-Null
    Wait-Ready
    Start-Worker "t38" $workerEnv | Out-Null
    Push-Location $Backend
    try {
        $env:CHANNEL_SECRET_KEY = $key; $env:MTM_PAGE_TOKEN = "at-$oa-1"
        & $ApiExe page connect $oa --platform zalo_oa --external-id $oa | Out-Host
        $connected = $LASTEXITCODE -eq 0
    } finally { Remove-Item env:CHANNEL_SECRET_KEY, env:MTM_PAGE_TOKEN -ErrorAction SilentlyContinue; Pop-Location }

    # At once, before the API reads its pages again: the events of a page connected a moment ago are not dropped.
    Write-Step "A. text, image, sticker and a quote, each sent twice by Zalo, right after connecting"
    $text = From-Customer @{ text = $hello }
    $image = From-Customer @{ imageUrl = "$PlatformUrl/images/$run.png" }
    $sticker = From-Customer @{ stickerId = "st-$run" }
    $quote = From-Customer @{ text = "Cai nay ne $run"; quoteMessageId = $text.messageId }
    $okA = Wait-For { (Count "SELECT count(*) $inConversation AND m.direction = 'inbound'") -ge 4 } 20
    foreach ($m in $text, $image, $sticker, $quote) { Send-Again $m.messageId }
    Start-Sleep 3
    $inbound = Count "SELECT count(*) $inConversation AND m.direction = 'inbound'"
    # Zalo sends its events side by side: in any order.
    $kinds = (Invoke-Psql "SELECT string_agg(k, ',' ORDER BY k) FROM (SELECT COALESCE(m.attachments->0->>'type', 'text') AS k $inConversation AND m.direction = 'inbound') t")
    $quoted = Count "SELECT count(*) $inConversation AND m.quoted_id = '$($text.messageId)'"
    $vietnamese = Count "SELECT count(*) $inConversation AND m.content = $(Sql-Text $hello)"
    $mediaReady = Wait-For { (Count "SELECT count(*) FROM media WHERE message_id IN (SELECT m.id $inConversation) AND status = 'stored'") -ge 2 } 20
    Write-Host "inbound=$inbound kinds=$kinds quoted=$quoted vietnamese=$vietnamese image and sticker stored=$mediaReady"

    Write-Step "B. a wrong signature"
    $body = Join-Path ([IO.Path]::GetTempPath()) "$run-forged.json"
    $forged = @{ app_id = "zalo-app-test"; event_name = "user_send_text"; sender = @{ id = $user }; recipient = @{ id = $oa }
        message = @{ msg_id = "$run-forged"; text = "forged" }; timestamp = [string][DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds() }
    [IO.File]::WriteAllText($body, ($forged | ConvertTo-Json -Compress))
    $status = & $Curl -s -o $NullOut -w "%{http_code}" -X POST "$ApiUrl/webhooks/zalo_oa" -H "Content-Type: application/json" `
        -H "X-ZEvent-Signature: mac=$('0' * 64)" --data-binary "@$body"
    Remove-Item $body -ErrorAction SilentlyContinue
    $forgedStored = Count "SELECT count(*) FROM messages WHERE external_message_id = '$run-forged'"
    Write-Host "status=$status stored=$forgedStored"

    # The worker sends through the page once it has read it.
    Start-Sleep $refresh
    Write-Step "C. a reply from MTMPage and its echo"
    $conv = Invoke-Psql "SELECT id FROM conversations WHERE channel_id = '$oa' AND external_conversation_id = '$user'"
    Send-Json "$ApiUrl/conversations/$conv/messages" @{ clientMessageId = "$run-c"; content = "Da con a $run" } | Out-Null
    $sentC = Wait-For { (Count "SELECT count(*) FROM messages WHERE external_message_id = 'out-$run-c' AND delivery_status = 'sent'") -eq 1 } 20
    Start-Sleep 3   # the echo comes 300 ms after the send
    $outboundC = Count "SELECT count(*) $inConversation AND m.direction = 'outbound'"
    $replyId = Invoke-Psql "SELECT provider_message_id FROM messages WHERE external_message_id = 'out-$run-c'"
    Write-Host "sent=$sentC outbound messages=$outboundC"

    Write-Step "D. an employee answers in Zalo's own OA page"
    $outside = From-Customer @{ text = "Shop gui gia nhe $run"; adminId = "admin-1" }
    $storedD = Wait-For { (Count "SELECT count(*) $inConversation AND m.external_message_id = '$($outside.messageId)' AND m.direction = 'outbound' AND m.delivery_status = 'sent' AND m.staff_id IS NULL") -eq 1 } 20
    Send-Again $outside.messageId
    Start-Sleep 2
    $outboundD = Count "SELECT count(*) $inConversation AND m.direction = 'outbound'"
    $lastIsShop = Count "SELECT count(*) FROM conversations c JOIN messages m ON m.id = c.last_message_id WHERE c.id = $conv AND m.external_message_id = '$($outside.messageId)'"
    Write-Host "stored=$storedD outbound messages=$outboundD last message=$lastIsShop"

    Write-Step "E. the customer saw the reply"
    Send-Json "$PlatformUrl/admin/zalo/receipt" @{ oaId = $oa; userId = $user; event = "seen"; messageIds = @($replyId) } | Out-Null
    $seen = Wait-For { (Count "SELECT count(*) FROM message_receipts WHERE channel_id = '$oa' AND provider_message_id = '$replyId' AND seen_at IS NOT NULL") -eq 1 } 10
    Write-Host "seen=$seen"

    Write-Step "F. the customer's name from Zalo, the page's last event"
    $named = Wait-For { (Count "SELECT count(*) FROM customers WHERE channel_id = '$oa' AND external_customer_id = '$user' AND name = $(Sql-Text $zaloName)") -eq 1 } 40
    $noted = Count "SELECT count(*) FROM pages WHERE channel_id = '$oa' AND last_event_at > now() - interval '5 minutes'"
    Write-Host "named=$named last event noted=$noted"

    Write-Step "G. an OA that is not connected"
    $stray = Send-Json "$PlatformUrl/admin/zalo/message" @{ oaId = $other; userId = $user; text = "lost $run" }
    Start-Sleep 2
    $strayStored = Count "SELECT count(*) FROM messages WHERE external_message_id = '$($stray.messageId)'"
    $lost = (Invoke-RestMethod "$PlatformUrl/admin/zalo/state").counters.webhooksLost
    Write-Host "stored=$strayStored events Zalo lost=$lost"

    Write-Step "J. Zalo's clock an hour ahead of ours"
    # Signed as Zalo signs (see B), with the time of an event sent an hour ahead of our clock. The simulator always
    # sends its own time now.
    function Send-Ahead([string]$EventName, $Message) {
        $at = [string]([DateTimeOffset]::UtcNow.AddHours(1).ToUnixTimeMilliseconds())
        $body = (@{ app_id = $zaloEnv.ZALO_APP_ID; event_name = $EventName; sender = @{ id = $user }; recipient = @{ id = $oa }
            message = $Message; timestamp = $at } | ConvertTo-Json -Compress)
        $mac = -join ([Security.Cryptography.SHA256]::Create().ComputeHash([Text.Encoding]::UTF8.GetBytes("$($zaloEnv.ZALO_APP_ID)$body$at$($zaloEnv.ZALO_OA_SECRET_KEY)")) | ForEach-Object { $_.ToString("x2") })
        $file = Join-Path ([IO.Path]::GetTempPath()) "$run-$EventName.json"
        [IO.File]::WriteAllText($file, $body)
        $status = & $Curl -s -o $NullOut -w "%{http_code}" -X POST "$ApiUrl/webhooks/zalo_oa" -H "Content-Type: application/json" `
            -H "X-ZEvent-Signature: mac=$mac" --data-binary "@$file"
        Remove-Item $file -ErrorAction SilentlyContinue
        $status
    }
    $aheadStatus = Send-Ahead "user_send_text" @{ msg_id = "$run-ahead"; text = "Tu tuong lai $run" }
    $storedJ = $aheadStatus -eq "200" -and (Wait-For { (Count "SELECT count(*) $inConversation AND m.external_message_id = '$run-ahead'") -eq 1 } 20)
    $ourTime = Count "SELECT count(*) $inConversation AND m.external_message_id = '$run-ahead' AND m.sent_at BETWEEN now() - interval '2 minutes' AND now() + interval '1 minute'"
    Write-Host "webhook=$aheadStatus stored=$storedJ at our time=$ourTime"
    # And a receipt from that clock: kept too, at our time (no message of ours needed: a receipt is kept by its id).
    $receiptStatus = Send-Ahead "user_received_message" @{ msg_ids = @("$run-ahead-r") }
    $receiptJ = $receiptStatus -eq "200" -and (Count "SELECT count(*) FROM message_receipts WHERE channel_id = '$oa' AND provider_message_id = '$run-ahead-r' AND received_at BETWEEN now() - interval '2 minutes' AND now() + interval '1 minute'") -eq 1
    Write-Host "receipt webhook=$receiptStatus kept at our time=$receiptJ"
    Write-Step "H. identical text from outside is retained for review, not mistaken for an echo"
    Invoke-Psql "UPDATE messages SET delivery_status = 'unknown', unsure_sent_at = now(), provider_message_id = NULL, provider_part_ids = '{}', delivery_dismissed = false WHERE external_message_id = 'out-$run-c'" | Out-Null
    $ambiguous = From-Customer @{ text = "Da con a $run"; adminId = "admin-1" }
    $reviewed = Wait-For { (Count "SELECT count(*) FROM shop_message_review WHERE channel_id = '$oa' AND external_message_id = '$($ambiguous.messageId)' AND resolved_at IS NULL") -eq 1 } 20
    Send-Again $ambiguous.messageId
    $reviewId = Invoke-Psql "SELECT id FROM shop_message_review WHERE channel_id = '$oa' AND external_message_id = '$($ambiguous.messageId)'"
    $retained = $false
    if ($reviewed) {
        Push-Location $Backend
        try { & $ApiExe review store $reviewId --yes | Out-Host; $retained = $LASTEXITCODE -eq 0 } finally { Pop-Location }
    }
    $retained = $retained -and (Count "SELECT count(*) $inConversation AND m.external_message_id = '$($ambiguous.messageId)'") -eq 1

    Write-Step "I. an event waiting longer than 20 seconds survives worker restart"
    Invoke-Psql "UPDATE messages SET delivery_status = 'sending', send_started_at = now(), next_attempt_at = now() + interval '1 day' WHERE external_message_id = 'out-$run-c'" | Out-Null
    $parallel = From-Customer @{ text = "Outside during slow send $run"; adminId = "admin-1" }
    $deferred = Wait-For { (Count "SELECT count(*) FROM shop_message_review WHERE channel_id = '$oa' AND external_message_id = '$($parallel.messageId)' AND resolved_at IS NULL") -eq 1 } 35
    Stop-Worker
    Invoke-Psql "UPDATE messages SET delivery_status = 'sent', send_started_at = NULL, next_attempt_at = NULL, provider_message_id = '$replyId', provider_part_ids = ARRAY['$replyId'] WHERE external_message_id = 'out-$run-c'" | Out-Null
    Start-Worker "t38-reconcile" $workerEnv | Out-Null
    $reconciled = Wait-For { (Count "SELECT count(*) $inConversation AND m.external_message_id = '$($parallel.messageId)'") -eq 1 } 45
} finally {
    Invoke-Psql "UPDATE pages SET source = 'config', external_id = NULL, status = 'active', status_detail = NULL, status_checked_at = NULL, credentials = NULL, credentials_expires_at = NULL, last_event_at = NULL WHERE channel_id = '$oa'" | Out-Null
    Start-Platform @("--receipts-url", "$ApiUrl/webhooks/mock/receipts")
    Restart-Backend
    Start-Sleep $refresh
}
$after = Get-Page
$closed = & $Curl -s -o $NullOut -w "%{http_code}" -X POST "$ApiUrl/webhooks/zalo_oa" -H "Content-Type: application/json" --data-binary "{}"

$checks = [ordered]@{
    "page connected"                                                   = $connected
    "A every customer message once, though Zalo sent each twice"       = ($okA -and $inbound -eq 4 -and $kinds -eq "image,sticker,text,text")
    "A Vietnamese text as written, the quote linked, files stored"     = ($vietnamese -eq 1 -and $quoted -eq 1 -and $mediaReady)
    "B wrong signature: 401, nothing stored"                           = ($status -eq "401" -and $forgedStored -eq 0)
    "C our reply sent, its echo not shown again"                       = ($sentC -and $outboundC -eq 1)
    "D the OA page's message shown once, by nobody, as the last one"   = ($storedD -and $outboundD -eq 2 -and $lastIsShop -eq 1)
    "E seen from Zalo"                                                 = $seen
    "F the name from Zalo, the last event noted"                       = ($named -and $noted -eq 1)
    "G an OA not connected: answered, nothing stored"                  = ($strayStored -eq 0 -and $lost -eq 0)
    "H ambiguous identical text is durable and can be stored once"     = ($reviewed -and $retained)
    "I deferred event survives restart and is reconciled"              = ($deferred -and $reconciled)
    "J a message timed ahead of our clock: kept, at our time"         = ($storedJ -and $ourTime -eq 1)
    "J a receipt timed ahead of our clock: kept, at our time"         = $receiptJ
    "back as before: page of the configuration, webhook off"           = ($after -eq $before -and $closed -eq "404")
}
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T38" $pass
