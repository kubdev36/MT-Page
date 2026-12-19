# T31 messages of a kind we cannot show (ADR-021), each sent twice.
# A: an unknown type is stored once as "unsupported", counts as unread, keeps the original payload; its text stays.
# B: a GIF is an image: downloaded and served.
# C: refused (400): a known type with wrong fields, no type.
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$run = New-RunId "t31"

function Send-Attachment([string]$Id, $Attachment, [string]$Content = "") {
    $body = @{
        platform = "mock"; channelId = "oa-test-001"; messageId = "$run-$Id"; senderId = "$run-cust"; conversationId = "$run-conv"
        content = $Content; sentAt = (Get-Date).ToUniversalTime().ToString("o"); attachments = @($Attachment)
    } | ConvertTo-Json -Depth 6 -Compress
    try { [int](Invoke-WebRequest -UseBasicParsing -Method Post "$ApiUrl/webhooks/mock" -ContentType "application/json" -Body $body).StatusCode }
    catch { [int]$_.Exception.Response.StatusCode }
}
$card = @{ type = "business_card"; payload = @{ phone = "0900000000"; nested = @(1, 2) } }

Write-Step "A ${run}: unknown types"
$answers = @(
    foreach ($n in 1..2) { Send-Attachment "m1" $card "see this" }
    foreach ($n in 1..2) { Send-Attachment "m2" @{ type = "some_new_thing"; url = "not a url" } }
) -join ","
Write-Step "B. GIF"
$gif = Send-Attachment "m3" @{ type = "gif"; url = "$PlatformUrl/images/$run.png"; thumbnail = "$PlatformUrl/images/$run-t.png" }
$deadline = (Get-Date).AddSeconds(30)
do {
    Start-Sleep -Milliseconds 500
    $downloaded = [int](Invoke-Psql "SELECT count(*) FROM media d JOIN messages m ON m.id = d.message_id WHERE m.external_message_id = '$run-m3' AND d.status = 'stored'")
} while ($downloaded -lt 1 -and (Get-Date) -lt $deadline)
$conversation = (Invoke-RestMethod "$ApiUrl/conversations").items | Where-Object { $_.externalConversationId -eq "$run-conv" }
$items = @((Invoke-RestMethod "$ApiUrl/conversations/$($conversation.id)/messages").items | Sort-Object externalMessageId)
$shown = ($items | ForEach-Object { "$($_.content)/$($_.attachments[0].type)" }) -join "|"
$media = [int](Invoke-Psql "SELECT count(*) FROM media d JOIN messages m ON m.id = d.message_id WHERE m.external_message_id LIKE '$run-%'")
$phone = Invoke-Psql "SELECT raw_payload #>> '{attachments,0,payload,phone}' FROM messages WHERE external_message_id = '$run-m1'"
$preview = Invoke-Psql "SELECT message_preview(content, attachments) LIKE '[Tin ch_a h% tr_]' FROM messages WHERE external_message_id = '$run-m2'"
$served = & $Curl -s -o $NullOut -w "%{http_code} %{content_type}" "$ApiUrl/media/$($items[2].attachments[0].id)"
Write-Host "answers: $answers, gif $gif; shown: $shown; unread=$($conversation.unreadCount) media rows=$media phone=$phone preview=$preview gif served: $served"

Write-Step "C. refused"
$refused = @(
    (Send-Attachment "x1" @{ type = "image" }),
    (Send-Attachment "x2" @{ type = "image"; url = "$PlatformUrl/images/a.png"; extra = 1 }),
    (Send-Attachment "x3" @{ url = "$PlatformUrl/images/a.png" }),
    (Send-Attachment "x4" @{ type = "gif" })
) -join ","
Write-Host "answers: $refused"

$checks = [ordered]@{
    "A accepted, stored once, unread counted, text kept" = ($answers -eq "200,200,200,200" -and $shown -eq "see this/unsupported|/unsupported|/image" -and $conversation.unreadCount -eq 3)
    "A original payload kept, conversation list names it" = ($phone -eq "0900000000" -and $preview -eq "t")
    "B GIF downloaded as an image, nothing else downloaded" = ($gif -eq 200 -and $downloaded -eq 1 -and $media -eq 1 -and $served -like "200 image/*")
    "C invalid ones refused (400)"                        = ($refused -eq "400,400,400,400")
}
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T31" $pass
