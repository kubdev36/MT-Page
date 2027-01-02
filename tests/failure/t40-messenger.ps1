# T40: Facebook pages on Messenger (ADR-030), with the Messenger simulator of mtm-sim signing its webhooks as Meta does.
# A: connecting the page checks its token and subscribes it; Meta's check of the webhook (GET) gets its challenge.
# B: what a customer sends (text, image, sticker, a quote) is shown once, even when Meta sends the event again.
# C: a wrong signature is refused with 401 and stores nothing.
# D: a reply from MTMPage goes out once, and its echo is not shown again.
# E: a message written in Meta's own Page inbox is shown, as sent by nobody, once.
# F: "read" up to a time marks our replies seen.
# G: the customer gets the name they show on Messenger.
# H: a reply whose answer is lost is found in the conversation, not sent twice.
# I: past the 24 hours after the customer's last message, Meta refuses the reply and the agent reads why.
# J: a token Meta no longer takes: the page shows it, and works again once connected with a new token.
# K: a customer message with more pictures than one message holds (10) is kept, not dropped: the first 9 as sent,
#    the 10th shown as not supported (there were more).
# At the end the page is gone and the API runs without the Messenger webhook, as before.
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$run = New-RunId "t40"
$channel = "fb-test-001"
$pageId = "fb-page-001"
$psid = "$run-p1"
$late = "$run-p2"
$many = "$run-p3"
$key = [Convert]::ToBase64String([byte[]](1..32 | ForEach-Object { Get-Random -Maximum 256 }))
# What the simulated Meta app signs with.
$fbEnv = @{ FB_APP_ID = "fb-app-test"; FB_APP_SECRET = "fb-app-secret-test"; FB_VERIFY_TOKEN = "verify-$run"
    FB_GRAPH_URL = $PlatformUrl; CHANNEL_SECRET_KEY = $key }
$workerEnv = @{ FB_GRAPH_URL = $PlatformUrl; CHANNEL_SECRET_KEY = $key }
$refresh = 7   # the API and the worker read the pages every 5 s

# As UTF-8 bytes: Windows PowerShell would send a string body as Latin-1.
function Send-Json([string]$Url, $Body) {
    $bytes = [Text.Encoding]::UTF8.GetBytes(($Body | ConvertTo-Json -Depth 5 -Compress))
    Invoke-RestMethod -Method Post -Uri $Url -ContentType "application/json; charset=utf-8" -Body $bytes
}
# Vietnamese, from char codes: Windows PowerShell reads a script without a BOM as ANSI. In SQL, from its UTF-8 bytes.
function Sql-Text([string]$Text) { "convert_from(decode('" + (([Text.Encoding]::UTF8.GetBytes($Text) | ForEach-Object { $_.ToString("x2") }) -join "") + "', 'hex'), 'UTF8')" }
$hello = "Xin ch$([char]0xE0)o shop, m$([char]0xE1)y c$([char]0xF2)n kh$([char]0xF4)ng? $([char]0xD83D)$([char]0xDE00) $run"
$fbName = "Kh$([char]0xE1)ch $psid"
function From-Customer([hashtable]$Message, [string]$Who = $psid) { Send-Json "$PlatformUrl/admin/messenger/message" (@{ pageId = $pageId; psid = $Who } + $Message) }
function Send-Again([string]$Mid) { Send-Json "$PlatformUrl/admin/messenger/replay" @{ mid = $Mid } | Out-Null }
function Count([string]$Sql) { [int](Invoke-Psql $Sql) }
function Wait-For([scriptblock]$Done, [int]$Seconds) {
    $deadline = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $deadline -and -not (& $Done)) { Start-Sleep -Milliseconds 500 }
    return [bool](& $Done)
}
function In-Conversation([string]$Who = $psid) { "FROM messages m JOIN conversations c ON c.id = m.conversation_id WHERE c.channel_id = '$channel' AND c.external_conversation_id = '$Who'" }
function Connect-Page([string]$Token) {
    Push-Location $Backend
    try {
        foreach ($k in $fbEnv.Keys) { Set-Item "env:$k" $fbEnv[$k] }
        $env:MTM_PAGE_TOKEN = $Token
        & $ApiExe page connect $channel --platform facebook --external-id $pageId | Out-Host
        return ($LASTEXITCODE -eq 0)
    } finally {
        foreach ($k in @($fbEnv.Keys) + "MTM_PAGE_TOKEN") { Remove-Item "env:$k" -ErrorAction SilentlyContinue }
        Pop-Location
    }
}
function Reply([string]$Id, [string]$Text, [string]$Who = $psid) {
    $conv = Invoke-Psql "SELECT id FROM conversations WHERE channel_id = '$channel' AND external_conversation_id = '$Who'"
    Send-Json "$ApiUrl/conversations/$conv/messages" @{ clientMessageId = $Id; content = $Text } | Out-Null
}
function Status([string]$Id) { Invoke-Psql "SELECT delivery_status FROM messages WHERE external_message_id = 'out-$Id'" }
function Sent-To([string]$Who, [string]$Text) {
    @((Invoke-RestMethod "$PlatformUrl/admin/messenger/state").messages | Where-Object { $_.fromPage -and $_.psid -eq $Who -and $_.text -eq $Text }).Count
}

try {
    Write-Step "T40 ${run}: the API takes Meta's webhook, $channel connected as page $pageId"
    Start-Platform
    Send-Json "$PlatformUrl/admin/messenger/config" @{ webhookUrl = "$ApiUrl/webhooks/facebook"; echoDelayMs = 300 } | Out-Null
    Stop-Backend
    Start-Sleep -Milliseconds 500
    Start-Api $fbEnv | Out-Null
    Wait-Ready
    Start-Worker "t40" $workerEnv | Out-Null
    Invoke-Psql "DELETE FROM pages WHERE channel_id = '$channel'" | Out-Null

    Write-Step "A. connect: a user token is refused, the page token subscribes the page"
    $wrong = Connect-Page "not-a-page-token"
    $connected = Connect-Page "pt-$pageId-1"
    $subscribed = @((Invoke-RestMethod "$PlatformUrl/admin/messenger/state").pages.$pageId.subscribed).Count
    $challenge = & $Curl -s "$ApiUrl/webhooks/facebook?hub.mode=subscribe&hub.verify_token=verify-$run&hub.challenge=1158201444"
    $badVerify = & $Curl -s -o $NullOut -w "%{http_code}" "$ApiUrl/webhooks/facebook?hub.mode=subscribe&hub.verify_token=nope&hub.challenge=1"
    Write-Host "wrong token refused=$(-not $wrong) connected=$connected subscribed=$subscribed challenge=$challenge bad verify=$badVerify"
    Start-Sleep $refresh

    Write-Step "B. text, image, sticker and a quote, each sent twice by Meta"
    $text = From-Customer @{ text = $hello }
    $image = From-Customer @{ imageUrl = "$PlatformUrl/images/$run.png" }
    $sticker = From-Customer @{ stickerId = 369239263222822 }
    $quote = From-Customer @{ text = "Cai nay ne $run"; replyTo = $text.mid }
    $okB = Wait-For { (Count "SELECT count(*) $(In-Conversation) AND m.direction = 'inbound'") -ge 4 } 20
    foreach ($m in $text, $image, $sticker, $quote) { Send-Again $m.mid }
    Start-Sleep 3
    $inbound = Count "SELECT count(*) $(In-Conversation) AND m.direction = 'inbound'"
    $kinds = (Invoke-Psql "SELECT string_agg(k, ',' ORDER BY k) FROM (SELECT COALESCE(m.attachments->0->>'type', 'text') AS k $(In-Conversation) AND m.direction = 'inbound') t")
    $quoted = Count "SELECT count(*) $(In-Conversation) AND m.quoted_id = '$($text.mid)'"
    $vietnamese = Count "SELECT count(*) $(In-Conversation) AND m.content = $(Sql-Text $hello)"
    $mediaReady = Wait-For { (Count "SELECT count(*) FROM media WHERE message_id IN (SELECT m.id $(In-Conversation)) AND status = 'stored'") -ge 2 } 20
    Write-Host "inbound=$inbound kinds=$kinds quoted=$quoted vietnamese=$vietnamese image and sticker stored=$mediaReady"

    Write-Step "C. a wrong signature"
    $body = Join-Path ([IO.Path]::GetTempPath()) "$run-forged.json"
    $now = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
    $forged = @{ object = "page"; entry = @(@{ id = $pageId; time = $now; messaging = @(@{ sender = @{ id = $psid }; recipient = @{ id = $pageId }
        timestamp = $now; message = @{ mid = "$run-forged"; text = "forged" } }) }) }
    [IO.File]::WriteAllText($body, ($forged | ConvertTo-Json -Depth 6 -Compress))
    $status = & $Curl -s -o $NullOut -w "%{http_code}" -X POST "$ApiUrl/webhooks/facebook" -H "Content-Type: application/json" `
        -H "X-Hub-Signature-256: sha256=$('0' * 64)" --data-binary "@$body"
    Remove-Item $body -ErrorAction SilentlyContinue
    $forgedStored = Count "SELECT count(*) FROM messages WHERE external_message_id = '$run-forged'"
    Write-Host "status=$status stored=$forgedStored"

    Write-Step "D. a reply from MTMPage and its echo"
    Reply "$run-d" "Da con a $run"
    $sentD = Wait-For { (Status "$run-d") -eq "sent" } 20
    Start-Sleep 3   # the echo comes 300 ms after the send
    $outboundD = Count "SELECT count(*) $(In-Conversation) AND m.direction = 'outbound'"
    $atMetaD = Sent-To $psid "Da con a $run"
    Write-Host "sent=$sentD outbound messages=$outboundD at Meta=$atMetaD"

    Write-Step "E. an employee answers in Meta's Page inbox"
    $inbox = From-Customer @{ text = "Shop gui gia nhe $run"; fromInbox = $true }
    $storedE = Wait-For { (Count "SELECT count(*) $(In-Conversation) AND m.external_message_id = '$($inbox.mid)' AND m.direction = 'outbound' AND m.delivery_status = 'sent' AND m.staff_id IS NULL") -eq 1 } 20
    Send-Again $inbox.mid
    Start-Sleep 2
    $outboundE = Count "SELECT count(*) $(In-Conversation) AND m.direction = 'outbound'"
    Write-Host "stored=$storedE outbound messages=$outboundE"

    Write-Step "F. the customer read up to now"
    $replyId = Invoke-Psql "SELECT provider_message_id FROM messages WHERE external_message_id = 'out-$run-d'"
    Send-Json "$PlatformUrl/admin/messenger/receipt" @{ pageId = $pageId; psid = $psid; event = "read" } | Out-Null
    $seen = Wait-For { (Count "SELECT count(*) FROM message_receipts WHERE channel_id = '$channel' AND provider_message_id = '$replyId' AND seen_at IS NOT NULL") -eq 1 } 10
    Write-Host "seen=$seen"

    Write-Step "G. the customer's name from Messenger"
    $named = Wait-For { (Count "SELECT count(*) FROM customers WHERE channel_id = '$channel' AND external_customer_id = '$psid' AND name = $(Sql-Text $fbName)") -eq 1 } 40
    $noted = Count "SELECT count(*) FROM pages WHERE channel_id = '$channel' AND last_event_at > now() - interval '5 minutes'"
    Write-Host "named=$named last event noted=$noted"

    Write-Step "H. the answer to a send is lost"
    Set-Platform @{ lostResponseRate = 1 }
    Reply "$run-h" "Gia 12 trieu a $run"
    $sentH = Wait-For { (Status "$run-h") -eq "sent" } 60
    Set-Platform @{ lostResponseRate = 0 }
    Start-Sleep 2
    $atMetaH = Sent-To $psid "Gia 12 trieu a $run"
    $outboundH = Count "SELECT count(*) $(In-Conversation) AND m.content = 'Gia 12 trieu a $run'"
    Write-Host "sent=$sentH at Meta=$atMetaH shown=$outboundH status=$(Status "$run-h")"

    Write-Step "I. a customer who wrote 25 hours ago"
    From-Customer @{ text = "hoi gia $run"; hoursAgo = 25 } $late | Out-Null
    $okI = Wait-For { (Count "SELECT count(*) $(In-Conversation $late)") -eq 1 } 20
    Reply "$run-i" "Da shop bao gia a" $late
    $failedI = Wait-For { (Status "$run-i") -eq "failed" } 20
    $whyI = Invoke-Psql "SELECT delivery_error FROM messages WHERE external_message_id = 'out-$run-i'"
    Write-Host "failed=$failedI why=$whyI"

    Write-Step "J. Meta no longer takes the token, then the page is connected with a new one"
    $newToken = (Send-Json "$PlatformUrl/admin/messenger/token" @{ pageId = $pageId }).accessToken
    Reply "$run-j1" "Ban moi a $run"
    $failedJ = Wait-For { (Invoke-Psql "SELECT status FROM pages WHERE channel_id = '$channel'") -eq "token_invalid" } 20
    $reconnected = Connect-Page $newToken
    Start-Sleep $refresh
    $active = (Invoke-Psql "SELECT status FROM pages WHERE channel_id = '$channel'") -eq "active"
    Reply "$run-j2" "Ban moi nhat a $run"
    $sentJ = Wait-For { (Status "$run-j2") -eq "sent" } 20
    Write-Host "token_invalid=$failedJ reconnected=$reconnected active=$active sent again=$sentJ"

    Write-Step "K. one message with 12 pictures"
    $pictures = @(1..12 | ForEach-Object { @{ type = "image"; payload = @{ url = "$PlatformUrl/images/$run-k$_.png" } } })
    $k = From-Customer @{ attachments = $pictures } $many
    $storedK = Wait-For { (Count "SELECT count(*) $(In-Conversation $many)") -eq 1 } 20
    $kindsK = Invoke-Psql "SELECT string_agg(a->>'type', ',' ORDER BY n) FROM messages m, jsonb_array_elements(m.attachments) WITH ORDINALITY AS t(a, n) WHERE m.external_message_id = '$($k.mid)'"
    $expectedK = ((@("image") * 9) + "unsupported") -join ","
    Write-Host "stored=$storedK kinds=$kindsK"
} finally {
    Invoke-Psql "DELETE FROM pages WHERE channel_id = '$channel'" | Out-Null
    Start-Platform @("--receipts-url", "$ApiUrl/webhooks/mock/receipts")
    Restart-Backend
    Start-Sleep $refresh
}
$gone = Count "SELECT count(*) FROM pages WHERE channel_id = '$channel'"
$closed = & $Curl -s -o $NullOut -w "%{http_code}" -X POST "$ApiUrl/webhooks/facebook" -H "Content-Type: application/json" --data-binary "{}"

$checks = [ordered]@{
    "A a user token refused, the page connected and subscribed"        = (-not $wrong -and $connected -and $subscribed -eq 4)
    "A Meta's check of the webhook answered, a wrong token refused"     = ($challenge -eq "1158201444" -and $badVerify -eq "403")
    "B every customer message once, though Meta sent each twice"        = ($okB -and $inbound -eq 4 -and $kinds -eq "image,sticker,text,text")
    "B Vietnamese and emoji as written, the quote linked, files stored" = ($vietnamese -eq 1 -and $quoted -eq 1 -and $mediaReady)
    "C wrong signature: 401, nothing stored"                            = ($status -eq "401" -and $forgedStored -eq 0)
    "D our reply sent once, its echo not shown again"                   = ($sentD -and $outboundD -eq 1 -and $atMetaD -eq 1)
    "E the Page inbox's message shown once, by nobody"                  = ($storedE -and $outboundE -eq 2)
    "F read up to now: our reply seen"                                  = $seen
    "G the name from Messenger, the last event noted"                   = ($named -and $noted -eq 1)
    "H a lost answer: found, sent once"                                 = ($sentH -and $atMetaH -eq 1 -and $outboundH -eq 1)
    "I past 24 hours: refused, and the agent reads why"                 = ($okI -and $failedI -and $whyI -match "24 gi")
    "J a dead token shown on the page, a new one sends again"           = ($failedJ -and $reconnected -and $active -and $sentJ)
    "K 12 pictures in one message: kept, 9 as sent and 1 'not supported'" = ($storedK -and $kindsK -eq $expectedK)
    "back as before: no page, webhook off"                              = ($gone -eq 0 -and $closed -eq "404")
}
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T40" $pass
