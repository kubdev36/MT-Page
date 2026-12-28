# T22 images (ADR-011) and stickers (ADR-014).
# A: platform down -> messages with images are stored at once, downloads wait; back with 30 % errors -> every image
#    is copied, byte for byte.
# B: an image that can never be copied (404, not an image, host not allowed) -> the message is kept, GET answers 410.
# C: agent image replies through a flaky platform, each posted twice -> delivered once, byte for byte.
# D: refused uploads: not an image 415, over 10 MB 413, the same upload in a second message 400.
# E: customers' stickers: stored while the platform is down, then copied byte for byte; a missing one keeps its message.
# F: agents' stickers through a flaky platform, each posted twice -> delivered once, in order. Not with a text, no bad id.
param([int]$Count = 60, [int]$Replies = 10)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$run = New-RunId "t22"
$tmp = Join-Path ([IO.Path]::GetTempPath()) $run
New-Item -ItemType Directory $tmp | Out-Null
$images = [math]::Ceiling($Count / 2)
$ofRun = "FROM media d JOIN messages m ON m.id = d.message_id WHERE m.external_message_id LIKE"

function Get-Hash([string]$Url) {
    $file = Join-Path $tmp "download"
    $code = & $Curl -s -o $file -w "%{http_code}" $Url
    if ($code -ne "200") { return "HTTP $code" }
    (Get-FileHash $file -Algorithm SHA256).Hash
}
function Wait-NoPending([string]$Like, [int]$Seconds) {
    $deadline = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $deadline -and [int](Invoke-Psql "SELECT count(*) $ofRun '$Like' AND d.status = 'pending'") -gt 0) { Start-Sleep 1 }
}
# Body from a file: PowerShell 5.1 mangles quotes in native arguments. Returns "<status> <body>".
function Send-Json([string]$Url, $Body) {
    $file = Join-Path $tmp "body.json"
    [IO.File]::WriteAllText($file, ($Body | ConvertTo-Json -Depth 5 -Compress))
    & $Curl -s -w "\n%{http_code}" -X POST -H "Content-Type: application/json" --data-binary "@$file" $Url
}

try {
    Write-Step "A ${run}: $Count messages, $images with an image, platform DOWN"
    Set-Platform @{ down = $true; failRate = 0; lostResponseRate = 0 }
    $okSend = Invoke-Sim @("send", "--run", $run, "--count", $Count, "--rate", 50, "--conversations", 5, "--image-every", 2, "--platform", $PlatformUrl)
    $okStored = Invoke-Sim @("verify", "--run", $run, "--wait", 30)
    $storedDown = [int](Invoke-Psql "SELECT count(*) $ofRun '$run-%' AND d.status = 'stored'")
    $rows = [int](Invoke-Psql "SELECT count(*) $ofRun '$run-%'")
    $anyId = Invoke-Psql "SELECT d.id $ofRun '$run-%' LIMIT 1"
    $whileDown = Get-Hash "$ApiUrl/media/$anyId"
    Write-Host "while down: image rows=$rows/$images, copied=$storedDown, GET /media -> $whileDown"

    Set-Platform @{ down = $false; failRate = 0.3 }
    Wait-NoPending "$run-%" 120
    Set-Platform @{ failRate = 0 }
    # Retry delays double: one that failed several times in a row may still have minutes to wait. Late is not lost.
    $late = Invoke-Psql "SELECT count(*) || ' (attempts: ' || COALESCE(string_agg(d.attempts::text, ','), '-') || ')' $ofRun '$run-%' AND d.status = 'pending'"
    Write-Host "still waiting after 120 s: $late"
    Wait-NoPending "$run-%" 300
    $same = 0
    foreach ($line in @(Invoke-Psql "SELECT d.id || ' ' || d.source_url $ofRun '$run-%' AND d.status = 'stored'") | Where-Object { $_ }) {
        $id, $url = $line -split " "
        if ((Get-Hash "$ApiUrl/media/$id") -eq (Get-Hash $url)) { $same++ }
    }
    Write-Host "after recovery: $same/$images images identical to the platform's"

    Write-Step "B. images that cannot be copied"
    $bad = "$PlatformUrl/images/missing.png", "$PlatformUrl/images/text.png", "http://169.254.169.254/latest/meta-data"
    $badOk = 0
    for ($i = 0; $i -lt $bad.Count; $i++) {
        $answer = Send-Json "$ApiUrl/webhooks/mock" @{
            platform = "mock"; channelId = "oa-test-001"; messageId = "$run-bad$i"; senderId = "$run-cust-bad"
            conversationId = "$run-conv-bad"; content = ""; sentAt = (Get-Date).ToUniversalTime().ToString("o")
            attachments = @(@{ type = "image"; url = $bad[$i] })
        }
        if ($answer[-1] -eq "200") { $badOk++ }
    }
    Start-Sleep 2
    Wait-NoPending "$run-bad%" 20
    $badIds = @(Invoke-Psql "SELECT d.id $ofRun '$run-bad%' AND d.status = 'failed'") | Where-Object { $_ }
    $gone = @($badIds | Where-Object { (Get-Hash "$ApiUrl/media/$_") -eq "HTTP 410" }).Count
    Invoke-Psql "SELECT d.source_url || ' -> ' || d.last_error $ofRun '$run-bad%'" | Out-Host

    Write-Step "C. $Replies image replies, each posted twice, 30 % errors, 20 % lost answers"
    $conv = Invoke-Psql "SELECT id FROM conversations WHERE external_conversation_id = '$run-conv-000'"
    $hashes = @{}; $posted = 0; $lastUpload = $null
    Set-Platform @{ failRate = 0.3; lostResponseRate = 0.2 }
    for ($i = 0; $i -lt $Replies; $i++) {
        $file = Join-Path $tmp "reply$i.png"
        do { $code = & $Curl -s -o $file -w "%{http_code}" "$PlatformUrl/images/$run-reply$i.png" } while ($code -ne "200")
        $upload = & $Curl -s -X POST --data-binary "@$file" "$ApiUrl/conversations/$conv/media" | ConvertFrom-Json
        $lastUpload = $upload.id
        $hashes["out-$run-img$i"] = (Get-FileHash $file -Algorithm SHA256).Hash
        $body = @{ clientMessageId = "$run-img$i"; content = ""; attachmentIds = @($upload.id) }
        $first = (Send-Json "$ApiUrl/conversations/$conv/messages" $body)[-1]
        $second = (Send-Json "$ApiUrl/conversations/$conv/messages" $body)[-1]
        if ($first -eq "201" -and $second -eq "200") { $posted++ }
    }
    # The replies of one conversation go one after the other, and a failed one waits longer each time (up to 30 s):
    # errors for a while, then the platform well again and the rest still sent. Late is not lost.
    $sentSql = "SELECT count(*) FROM messages WHERE external_message_id LIKE 'out-$run-img%' AND delivery_status = 'sent'"
    $deadline = (Get-Date).AddSeconds(90)
    do { Start-Sleep 1; $sent = [int](Invoke-Psql $sentSql) } while ($sent -lt $Replies -and (Get-Date) -lt $deadline)
    Set-Platform @{ failRate = 0; lostResponseRate = 0 }
    $deadline = (Get-Date).AddSeconds(300)
    while ($sent -lt $Replies -and (Get-Date) -lt $deadline) { Start-Sleep 1; $sent = [int](Invoke-Psql $sentSql) }
    $delivered = @((Invoke-RestMethod "$PlatformUrl/deliveries?contains=out-$run-img").items)
    $intact = @($delivered | Where-Object {
        $_.mediaIds.Count -eq 1 -and (Get-Hash "$PlatformUrl/media/$($_.mediaIds[0])") -eq $hashes[($_.key -split ":")[1]]
    }).Count
    $order = ($delivered | Sort-Object seq | ForEach-Object { [int](($_.key -split "-img")[1]) }) -join ","
    Write-Host "sent=$sent delivered=$($delivered.Count) intact=$intact order=$order"

    Write-Step "D. refused uploads"
    $text = Join-Path $tmp "fake.png"; [IO.File]::WriteAllText($text, "<svg onload='alert(1)'/>")
    $big = Join-Path $tmp "big.png"; $f = [IO.File]::Create($big); $f.SetLength(10MB + 1); $f.Close()
    $notImage = & $Curl -s -o $NullOut -w "%{http_code}" -X POST --data-binary "@$text" "$ApiUrl/conversations/$conv/media"
    $tooBig = & $Curl -s -o $NullOut -w "%{http_code}" -X POST -H "Expect:" --data-binary "@$big" "$ApiUrl/conversations/$conv/media"
    $reused = (Send-Json "$ApiUrl/conversations/$conv/messages" @{ clientMessageId = "$run-reuse"; content = ""; attachmentIds = @($lastUpload) })[-1]
    Write-Host "not an image=$notImage too big=$tooBig reused=$reused"

    Write-Step "E. stickers, platform DOWN, then 30 % errors"
    Set-Platform @{ down = $true }
    $eids = @(1..5 | ForEach-Object { "$run-$_" }) + "missing"
    $stickerOk = 0
    for ($i = 0; $i -lt $eids.Count; $i++) {
        $answer = Send-Json "$ApiUrl/webhooks/mock" @{
            platform = "mock"; channelId = "oa-test-001"; messageId = "$run-stk$i"; senderId = "$run-cust-stk"
            conversationId = "$run-conv-stk"; content = ""; sentAt = (Get-Date).ToUniversalTime().ToString("o")
            attachments = @(@{ type = "sticker"; url = "$PlatformUrl/api/emoticon/oasticker?eid=$($eids[$i])&size=130" })
        }
        if ($answer[-1] -eq "200") { $stickerOk++ }
    }
    $deadline = (Get-Date).AddSeconds(30)
    do {
        Start-Sleep 1
        $stickerRows = [int](Invoke-Psql "SELECT count(*) $ofRun '$run-stk%' AND d.status = 'pending'")
    } while ($stickerRows -lt $eids.Count -and (Get-Date) -lt $deadline)
    Set-Platform @{ down = $false; failRate = 0.3 }
    Wait-NoPending "$run-stk%" 120
    Set-Platform @{ failRate = 0 }
    Wait-NoPending "$run-stk%" 300 # late is not lost: retry delays double
    $stickerConv = Invoke-Psql "SELECT id FROM conversations WHERE external_conversation_id = '$run-conv-stk'"
    $stickerPreview = ((Invoke-RestMethod "$ApiUrl/conversations").items | Where-Object { $_.id -eq $stickerConv }).lastMessagePreview
    $shown = @((Invoke-RestMethod "$ApiUrl/conversations/$stickerConv/messages").items | Where-Object { $_.attachments[0].type -eq "sticker" })
    $stickerSame = 0; $stickerGone = 0
    foreach ($m in $shown) {
        $eid = $eids[[int](($m.externalMessageId -split "-stk")[1])]
        $copy = Get-Hash "$ApiUrl/media/$($m.attachments[0].id)"
        if ($eid -eq "missing") { if ($copy -eq "HTTP 410") { $stickerGone++ } }
        elseif ($copy -eq (Get-Hash "$PlatformUrl/api/emoticon/oasticker?eid=$eid&size=130")) { $stickerSame++ }
    }
    $stickerUpload = & $Curl -s -o $NullOut -w "%{http_code}" -X POST --data-binary "@$text" "$ApiUrl/conversations/$conv/media?type=sticker"
    Write-Host "accepted=$stickerOk waiting=$stickerRows shown=$($shown.Count) identical=$stickerSame gone=$stickerGone preview=$stickerPreview upload=$stickerUpload"

    Write-Step "F. $Replies sticker replies, each posted twice, 30 % errors, 20 % lost answers"
    $sentIds = @(1..$Replies | ForEach-Object { "{0:x20}" -f (0xabc000 + $_) })
    $stickerPosted = 0
    Set-Platform @{ failRate = 0.3; lostResponseRate = 0.2 }
    for ($i = 0; $i -lt $Replies; $i++) {
        $body = @{ clientMessageId = "$run-osk$i"; content = ""; stickerId = $sentIds[$i] }
        $first = (Send-Json "$ApiUrl/conversations/$conv/messages" $body)[-1]
        $second = (Send-Json "$ApiUrl/conversations/$conv/messages" $body)[-1]
        if ($first -eq "201" -and $second -eq "200") { $stickerPosted++ }
    }
    # The replies of one conversation go one after the other, and a failed one waits longer each time (up to 30 s):
    # errors for a while, then the platform well again and the rest still sent. Late is not lost.
    $sentSql = "SELECT count(*) FROM messages WHERE external_message_id LIKE 'out-$run-osk%' AND delivery_status = 'sent'"
    $deadline = (Get-Date).AddSeconds(90)
    do { Start-Sleep 1; $stickerSent = [int](Invoke-Psql $sentSql) } while ($stickerSent -lt $Replies -and (Get-Date) -lt $deadline)
    Set-Platform @{ failRate = 0; lostResponseRate = 0 }
    $deadline = (Get-Date).AddSeconds(300)
    while ($stickerSent -lt $Replies -and (Get-Date) -lt $deadline) { Start-Sleep 1; $stickerSent = [int](Invoke-Psql $sentSql) }
    $stickerGot = @((Invoke-RestMethod "$PlatformUrl/deliveries?contains=out-$run-osk").items | Sort-Object seq | ForEach-Object { $_.mediaIds -join "+" })
    $badId = (Send-Json "$ApiUrl/conversations/$conv/messages" @{ clientMessageId = "$run-osx1"; content = ""; stickerId = "../../../../etc/pass" })[-1]
    $withText = (Send-Json "$ApiUrl/conversations/$conv/messages" @{ clientMessageId = "$run-osx2"; content = "hi"; stickerId = $sentIds[0] })[-1]
    Write-Host "posted=$stickerPosted sent=$stickerSent delivered=$($stickerGot.Count) bad id=$badId with a text=$withText"
} finally {
    Set-Platform @{ down = $false; failRate = 0; lostResponseRate = 0 }
    Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
}

$checks = [ordered]@{
    "A platform down: every message stored, images waiting (404)" = ($okSend -and $okStored -and $rows -eq $images -and $storedDown -eq 0 -and $whileDown -eq "HTTP 404")
    "A after recovery: every image copied byte for byte"          = ($same -eq $images)
    "B unusable images: webhook 200, message kept, GET 410"       = ($badOk -eq 3 -and $badIds.Count -eq 3 -and $gone -eq 3)
    "C image replies stored once (201, then 200)"                 = ($posted -eq $Replies)
    "C delivered once each, in order, byte for byte"              = ($sent -eq $Replies -and $delivered.Count -eq $Replies -and $intact -eq $Replies -and $order -eq ((0..($Replies - 1)) -join ","))
    "D refused: not an image 415, too big 413, reused 400"        = ($notImage -eq "415" -and $tooBig -eq "413" -and $reused -eq "400")
    "E stickers: stored at once, copied byte for byte"             = ($stickerOk -eq 6 -and $stickerRows -eq 6 -and $shown.Count -eq 6 -and $stickerSame -eq 5 -and $stickerGone -eq 1)
    "E preview [Sticker], agents cannot upload one (400)"         = ($stickerPreview -eq "[Sticker]" -and $stickerUpload -eq "400")
    "F sticker replies stored once, delivered once, in order"      = ($stickerPosted -eq $Replies -and $stickerSent -eq $Replies -and ($stickerGot -join ",") -eq ($sentIds -join ","))
    "F refused: bad id 400, with a text 400"                      = ($badId -eq "400" -and $withText -eq "400")
}
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T22" $pass
