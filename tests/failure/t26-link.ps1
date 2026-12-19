# T26 links (ADR-016): pages customers share, each message sent twice.
# A: stored once; address and description over REST, named in the conversation list; the picture copied, if there is one.
# B: while the worker is down the pending message has the link too.
# C: a picture that cannot be copied, or a bad description, does not lose the message.
# D: refused (400): not http(s), no address, a description on an image.
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$run = New-RunId "t26"
$page = "https://shopee.vn/iphone-17?sp=1&x=%20a"

function Send-Attachment([string]$Id, $Attachment) {
    $body = @{
        platform = "mock"; channelId = "oa-test-001"; messageId = "$run-$Id"; senderId = "$run-cust"; conversationId = "$run-conv"
        content = ""; sentAt = (Get-Date).ToUniversalTime().ToString("o"); attachments = @($Attachment)
    } | ConvertTo-Json -Depth 5 -Compress
    try { [int](Invoke-WebRequest -UseBasicParsing -Method Post "$ApiUrl/webhooks/mock" -ContentType "application/json" -Body $body).StatusCode }
    catch { [int]$_.Exception.Response.StatusCode }
}
function Send-Twice([string]$Id, $Attachment) { foreach ($n in 1..2) { if ((Send-Attachment $Id $Attachment) -eq 200) { $script:accepted++ } } }
function Get-Conversation { (Invoke-RestMethod "$ApiUrl/conversations").items | Where-Object { $_.externalConversationId -eq "$run-conv" } }
function Get-Links {
    @((Invoke-RestMethod "$ApiUrl/conversations/$((Get-Conversation).id)/messages").items | Sort-Object externalMessageId | ForEach-Object {
        $a = $_.attachments[0]; "$($_.state) $($a.type) $($a.link.url) [$($a.link.description)] $($a.link.hasThumbnail)"
    }) -join "|"
}
function Get-Status([string]$Url) { & $Curl -s -o $NullOut -w "%{http_code}" $Url }
function Get-MediaId([string]$Id) { Invoke-Psql "SELECT d.id FROM media d JOIN messages m ON m.id = d.message_id WHERE m.external_message_id = '$run-$Id'" }

$accepted = 0
try {
    Write-Step "B ${run}: worker stopped"
    Stop-Worker
    Send-Twice "m0" @{ type = "link"; url = $page; description = "iPhone 17`r`n Pro"; thumbnail = "$PlatformUrl/images/$run.png" }
    $pending = Get-Links
    Write-Host "pending: $pending"
} finally { Start-Worker | Out-Null }

Write-Step "A, C. worker running"
Send-Twice "m1" @{ type = "link"; url = $page; description = ("x" * 5000); thumbnail = "$PlatformUrl/images/missing.png" }
Send-Twice "m2" @{ type = "link"; url = $page; thumbnail = "javascript:alert(1)" }
$ofRun = "FROM media d JOIN messages m ON m.id = d.message_id WHERE m.external_message_id LIKE '$run-%'"
$deadline = (Get-Date).AddSeconds(30)
do {
    Start-Sleep 1
    $stored = [int](Invoke-Psql "SELECT count(*) FROM messages WHERE external_message_id LIKE '$run-%'")
    $waiting = [int](Invoke-Psql "SELECT count(*) $ofRun AND d.status = 'pending'")
} while (($stored -lt 3 -or $waiting -gt 0) -and (Get-Date) -lt $deadline)
Start-Sleep 1
$persisted = Get-Links
$rows = [int](Invoke-Psql "SELECT count(*) $ofRun")
$copied = Get-Status "$ApiUrl/media/$(Get-MediaId 'm0')"
$failed = Get-Status "$ApiUrl/media/$(Get-MediaId 'm1')"
$preview = (Get-Conversation).lastMessagePreview
Write-Host "accepted=$accepted stored=$stored pictures=$rows copied -> $copied, missing -> $failed"
Write-Host "preview: $preview"

Write-Step "D. refused"
$refused = @(
    (Send-Attachment "x1" @{ type = "link"; url = "javascript:alert(1)" }),
    (Send-Attachment "x2" @{ type = "link"; description = "no address" }),
    (Send-Attachment "x3" @{ type = "image"; url = "$PlatformUrl/images/a.png"; description = "x" })
) -join ","
Write-Host "answers: $refused"

$first = "link $page [iPhone 17 Pro] True"
$checks = [ordered]@{
    "A every link stored once, address and description kept" = ($accepted -eq 6 -and $stored -eq 3 -and $persisted.StartsWith("persisted $first|"))
    "A conversation list names it, picture copied"           = ($preview.StartsWith("[Li") -and $preview.EndsWith("] $page") -and $copied -eq "200")
    "B the pending message has the link"                     = ($pending -eq "pending $first")
    "C bad picture or description: message kept"             = ($persisted.EndsWith("|persisted link $page [$('x' * 300)] True|persisted link $page [] False") -and $rows -eq 2 -and $failed -eq "410")
    "D invalid ones refused (400)"                           = ($refused -eq "400,400,400")
}
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T26" $pass
