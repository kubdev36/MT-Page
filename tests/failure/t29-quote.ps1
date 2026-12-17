# T29 quotes (ADR-019): a message that answers another one.
# A: the agent quotes the customer, request sent twice, platform with 30 % errors and 20 % lost answers -> delivered
#    once, naming the platform's id of the quoted message.
# B: the customer quotes that reply, each message sent twice: shown while still pending, stored, and in the live event.
#    Quoted message stored later -> found; unknown one -> the message is kept.
# C: refused (400): a quote with a picture or a sticker, of another conversation, of an unknown message; an empty id.
# D: Zalo-style API, every answer lost -> found in the history, received once, with its quote.
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$run = New-RunId "t29"

function Send-Json([string]$Url, $Body) {
    try { $r = Invoke-WebRequest -UseBasicParsing -Method Post $Url -ContentType "application/json" -Body ($Body | ConvertTo-Json -Depth 5 -Compress) }
    catch { return [pscustomobject]@{ status = [int]$_.Exception.Response.StatusCode; body = $null } }
    [pscustomobject]@{ status = [int]$r.StatusCode; body = $r.Content | ConvertFrom-Json }
}
function Send-Customer([string]$Id, [string]$Conv, $Quote, [string]$User = "$run-cust") {
    $body = @{
        platform = "mock"; channelId = "oa-test-001"; messageId = $Id; senderId = $User; conversationId = "$run-$Conv"
        content = "text of $Id"; sentAt = (Get-Date).ToUniversalTime().ToString("o")
    }
    if ($null -ne $Quote) { $body.quoteMessageId = $Quote }
    (Send-Json "$ApiUrl/webhooks/mock" $body).status
}
function Get-Conversation([string]$Conv) { ((Invoke-RestMethod "$ApiUrl/conversations").items | Where-Object { $_.externalConversationId -eq "$run-$Conv" }).id }
function Get-Message([string]$Conv, [string]$Id) {
    (Invoke-RestMethod "$ApiUrl/conversations/$(Get-Conversation $Conv)/messages").items | Where-Object { $_.externalMessageId -eq $Id }
}
function Wait-Stored([string]$Id) {
    $deadline = (Get-Date).AddSeconds(30)
    while ((Get-Date) -lt $deadline -and [int](Invoke-Psql "SELECT count(*) FROM messages WHERE external_message_id = '$Id'") -eq 0) { Start-Sleep -Milliseconds 300 }
}
function Wait-Sent([string]$Id) {
    $deadline = (Get-Date).AddSeconds(90)
    while ((Get-Date) -lt $deadline -and (Invoke-Psql "SELECT delivery_status FROM messages WHERE external_message_id = 'out-$Id'") -eq "sending") { Start-Sleep -Milliseconds 500 }
}

try {
    Write-Step "A ${run}: the agent quotes the customer"
    foreach ($m in @("$run-m1", "a"), @("$run-o1", "b")) { Send-Customer $m[0] $m[1] $null | Out-Null; Wait-Stored $m[0] }
    $conv = Get-Conversation "a"; $first = Get-Message "a" "$run-m1"; $other = Get-Message "b" "$run-o1"
    Set-Platform @{ failRate = 0.3; lostResponseRate = 0.2 }
    $reply = @{ clientMessageId = "$run-r1"; content = "R1 $run"; quoteMessageId = $first.id }
    $answers = @(1..2 | ForEach-Object { Send-Json "$ApiUrl/conversations/$conv/messages" $reply })
    Wait-Sent "$run-r1"
    Set-Platform @{ failRate = 0; lostResponseRate = 0 }
    $delivered = @((Invoke-RestMethod "$PlatformUrl/deliveries?contains=$run-r1").items)
    $sent = Get-Message "a" "out-$run-r1"
    Write-Host "answers: $($answers.status -join ','); delivered $($delivered.Count), quoting $($delivered[0].quoteMessageId); shown: $($sent.quote.message.messageKey)"

    Write-Step "B. the customer quotes"
    Stop-Worker
    $provider = $sent.delivery.providerMessageId
    $accepted = @(1..2 | ForEach-Object { Send-Customer "$run-m2" "a" $provider }) + @(1..2 | ForEach-Object { Send-Customer "$run-m3" "a" "$run-late" }) + (Send-Customer "$run-m4" "a" "no-such-message")
    $pending = Get-Message "a" "$run-m2"
    Start-Worker | Out-Null
    Wait-Stored "$run-m2"; Wait-Stored "$run-m3"; Wait-Stored "$run-m4"
    $before = (Get-Message "a" "$run-m3").quote.message
    Send-Customer "$run-late" "a" $null | Out-Null; Wait-Stored "$run-late"
    $quoted = Get-Message "a" "$run-m2"; $late = Get-Message "a" "$run-m3"; $unknown = Get-Message "a" "$run-m4"
    $live = Invoke-Psql "SELECT count(*) || ' ' || max(e.payload #>> '{message,quote,message,messageKey}') FROM outbox_events e JOIN messages m ON m.id = e.message_id WHERE m.external_message_id = '$run-m2'"
    Write-Host "pending: $($pending.state) $($pending.quote.id); stored: $($quoted.quote.message.messageKey); live: $live; late: $($late.quote.message.messageKey)"

    Write-Step "C. refused"
    $url = "$ApiUrl/conversations/$conv/messages"
    $refused = @(
        (Send-Json $url @{ clientMessageId = "$run-x1"; content = "x"; quoteMessageId = $first.id; attachmentIds = @("a") }).status,
        (Send-Json $url @{ clientMessageId = "$run-x2"; content = ""; quoteMessageId = $first.id; stickerId = "d90a1f6c2229cb779238" }).status,
        (Send-Json $url @{ clientMessageId = "$run-x3"; content = "x"; quoteMessageId = $other.id }).status,
        (Send-Json $url @{ clientMessageId = "$run-x4"; content = "x"; quoteMessageId = 999999999999 }).status,
        (Send-Customer "$run-x5" "a" "")
    ) -join ","
    Write-Host "answers: $refused"

    Write-Step "D. Zalo-style API, answers lost"
    $atZalo = (Send-Json "$PlatformUrl/admin/zalo/message" @{ oaId = "oa-test-001"; userId = "$run-zalo"; text = "hi" }).body.messageId
    Send-Customer $atZalo "z" $null "$run-zalo" | Out-Null; Wait-Stored $atZalo
    Stop-Worker
    Start-Worker "t29-zalo" @{ ZALO_API_URL = $PlatformUrl; ZALO_ACCESS_TOKENS = "oa-test-001=at-oa-test-001-1" } | Out-Null
    Set-Platform @{ lostResponseRate = 1 }
    $id = (Get-Message "z" $atZalo).id
    Send-Json "$ApiUrl/conversations/$(Get-Conversation 'z')/messages" @{ clientMessageId = "$run-z1"; content = "Z1 $run"; quoteMessageId = $id } | Out-Null
    Start-Sleep 1
    Set-Platform @{ lostResponseRate = 0 }   # the history must be readable
    $lost = [int](Invoke-Psql "SELECT count(*) FROM messages WHERE external_message_id = 'out-$run-z1' AND send_started_at IS NOT NULL")
    Wait-Sent "$run-z1"
    $status = Invoke-Psql "SELECT delivery_status FROM messages WHERE external_message_id = 'out-$run-z1'"
    $atCustomer = @((Invoke-RestMethod "$PlatformUrl/admin/zalo/state").messages | Where-Object { $_.text -eq "Z1 $run" })
    Write-Host "answer lost=$lost status=$status received=$($atCustomer.Count) quoting $($atCustomer[0].quoteMessageId), expected $atZalo"
} finally {
    Set-Platform @{ failRate = 0; lostResponseRate = 0 }
    Restart-Worker
}

$key = "oa-test-001:"
$checks = [ordered]@{
    "A stored once (201, then 200), delivered once"     = (($answers.status -join ",") -eq "201,200" -and $delivered.Count -eq 1 -and $sent.delivery.status -eq "sent")
    "A the platform is told which message is quoted"    = ($delivered[0].quoteMessageId -eq "$run-m1" -and $sent.quote.message.messageKey -eq "$key$run-m1")
    "B quote known while pending, and once stored"      = (($accepted -join ",") -eq "200,200,200,200,200" -and $pending.state -eq "pending" -and $pending.quote.id -eq $provider -and $quoted.quote.message.messageKey -eq "${key}out-$run-r1")
    "B the live event has it too, once"                 = ($live -eq "1 ${key}out-$run-r1")
    "B quoted message stored later: found then"         = (-not $before -and $late.quote.message.messageKey -eq "$key$run-late")
    "B unknown quoted message: the message is kept"     = ($unknown.quote.id -eq "no-such-message" -and -not $unknown.quote.message)
    "C invalid ones refused (400)"                      = ($refused -eq "400,400,400,400,400")
    "D Zalo: answer lost, received once with its quote" = ($lost -eq 1 -and $status -eq "sent" -and $atCustomer.Count -eq 1 -and $atZalo -and $atCustomer[0].quoteMessageId -eq $atZalo)
}
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T29" $pass
