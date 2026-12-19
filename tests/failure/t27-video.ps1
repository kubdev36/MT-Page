# T27 videos (ADR-017), each message sent twice.
# A: platform down -> stored at once, the pending and the stored message name the same poster; back with 30 % errors ->
#    video and poster copied byte for byte, the video served as video/mp4.
# B: parts of it (Range), which players need to seek.
# C: too big, missing, or not a video; a missing poster: the message is kept.
# D: refused (400): no address, coordinates; an agent's upload of a video.
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$run = New-RunId "t27"
$tmp = Join-Path ([IO.Path]::GetTempPath()) $run
New-Item -ItemType Directory $tmp | Out-Null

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
function Get-Video([string]$Id) {
    $m = (Invoke-RestMethod "$ApiUrl/conversations/$((Get-Conversation).id)/messages").items | Where-Object { $_.externalMessageId -eq "$run-$Id" }
    [pscustomobject]@{ state = $m.state; id = $m.attachments[0].id; type = $m.attachments[0].type; poster = $m.attachments[0].video.posterId; text = $m.attachments[0].video.description }
}
# "<status> <content type> <size>"; the bytes are in $tmp\$Name.
function Get-Bytes([string]$Url, [string]$Name, [string]$Range) {
    $extra = if ($Range) { @("-H", "Range: bytes=$Range") } else { @() }
    & $Curl -s -o (Join-Path $tmp $Name) -w "%{http_code} %{content_type} %{size_download}" @extra $Url
}
function Get-Hash([string]$Name) { (Get-FileHash (Join-Path $tmp $Name) -Algorithm SHA256).Hash }
function Set-Platform-Errors($Down, $Rate) { Set-Platform @{ down = $Down; failRate = $Rate; lostResponseRate = 0 } }

$accepted = 0
$clip = "$PlatformUrl/videos/$run.mp4"; $picture = "$PlatformUrl/images/$run.png"
Set-Platform-Errors $false 0
Get-Bytes $clip "sent.mp4" | Out-Null
Get-Bytes $picture "sent.png" | Out-Null
$size = (Get-Item (Join-Path $tmp "sent.mp4")).Length
try {
    Write-Step "A ${run}: worker stopped, then platform down"
    Stop-Worker
    Send-Twice "m0" @{ type = "video"; url = $clip; thumbnail = $picture; description = "may bi soc" }
    $pending = Get-Video "m0"
} finally { Start-Worker | Out-Null }
try {
    Set-Platform-Errors $true 0
    Send-Twice "m1" @{ type = "video"; url = "$PlatformUrl/files/big.zip" }
    Send-Twice "m2" @{ type = "video"; url = "$PlatformUrl/videos/missing.mp4"; thumbnail = "$PlatformUrl/images/missing.png" }
    Send-Twice "m3" @{ type = "video"; url = "$PlatformUrl/videos/text.mp4"; thumbnail = "javascript:alert(1)" }
    Start-Sleep 3
    Set-Platform-Errors $false 0.3
    $deadline = (Get-Date).AddSeconds(120)
    do {
        Start-Sleep 1
        $stored = [int](Invoke-Psql "SELECT count(*) FROM messages WHERE external_message_id LIKE '$run-%'")
        $waiting = [int](Invoke-Psql "SELECT count(*) FROM media d JOIN messages m ON m.id = d.message_id WHERE m.external_message_id LIKE '$run-%' AND d.status = 'pending'")
    } while (($stored -lt 4 -or $waiting -gt 0) -and (Get-Date) -lt $deadline)
} finally { Set-Platform-Errors $false 0 }
$video = Get-Video "m0"
$url = "$ApiUrl/media/$($video.id)"
$whole = Get-Bytes $url "got.mp4"
$poster = Get-Bytes "$ApiUrl/media/$($video.poster)" "got.png"
$preview = (Get-Conversation).lastMessagePreview
Write-Host "accepted=$accepted stored=$stored waiting=$waiting video -> $whole, poster -> $poster, preview=$preview"

Write-Step "B. parts"
$middle = Get-Bytes $url "part" "1000-1999"
$sent = [IO.File]::ReadAllBytes((Join-Path $tmp "sent.mp4"))[1000..1999] -join ","
$same = ([IO.File]::ReadAllBytes((Join-Path $tmp "part")) -join ",") -eq $sent
$end = Get-Bytes $url "end" "$($size - 10)-"
$beyond = Get-Bytes $url "beyond" "$size-"
Write-Host "1000-1999 -> $middle same=$same; last 10 -> $end; beyond -> $beyond"

Write-Step "C. unusable"
$big = Get-Bytes "$ApiUrl/media/$((Get-Video 'm1').id)" "x"
$missing = Get-Video "m2"
$gone = "$(Get-Bytes "$ApiUrl/media/$($missing.id)" 'x')|$(Get-Bytes "$ApiUrl/media/$($missing.poster)" 'x')"
$other = Get-Video "m3"
$text = Get-Bytes "$ApiUrl/media/$($other.id)" "x"
Write-Host "too big -> $big; missing -> $gone; not a video -> $text, poster '$($other.poster)'"

Write-Step "D. refused"
$refused = @(
    (Send-Attachment "x1" @{ type = "video" }),
    (Send-Attachment "x2" @{ type = "video"; url = "file:///etc/passwd" }),
    (Send-Attachment "x3" @{ type = "video"; url = $clip; coordinates = @{ latitude = 1; longitude = 1 } }),
    (& $Curl -s -o $NullOut -w "%{http_code}" -X POST --data-binary "@$(Join-Path $tmp 'sent.mp4')" "$ApiUrl/conversations/$((Get-Conversation).id)/media?type=video")
) -join ","
Write-Host "answers: $refused"
$hashes = ((Get-Hash "got.mp4") -eq (Get-Hash "sent.mp4")) -and ((Get-Hash "got.png") -eq (Get-Hash "sent.png"))
Remove-Item -Recurse -Force $tmp

$checks = [ordered]@{
    "A every video stored once, named in the list"     = ($accepted -eq 8 -and $stored -eq 4 -and $waiting -eq 0 -and $preview -eq "[Video]")
    "A pending and stored message: same video, poster" = ($pending.state -eq "pending" -and $video.state -eq "persisted" -and $pending.type -eq "video" -and $pending.id -eq $video.id -and $pending.poster -and $pending.poster -eq $video.poster -and $video.text -eq "may bi soc")
    "A video and poster copied byte for byte"          = ($hashes -and $whole -eq "200 video/mp4 $size" -and $poster.StartsWith("200 image/png"))
    "B parts: 206 with the right bytes, 416 beyond"    = ($middle -eq "206 video/mp4 1000" -and $same -and $end -eq "206 video/mp4 10" -and $beyond.StartsWith("416"))
    "C too big or missing: message kept, 410"          = ($big.StartsWith("410") -and $gone -match "^410.*\|410")
    "C not a video: only to save; bad poster dropped"  = ($text.StartsWith("200 application/octet-stream") -and -not $other.poster)
    "D invalid ones refused (400)"                     = ($refused -eq "400,400,400,400")
}
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T27" $pass
