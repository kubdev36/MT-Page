# T22 images (ADR-011).
# A: platform down -> messages with images are stored at once, downloads wait; back with 30 % errors -> every image
#    is copied, byte for byte.
# B: an image that can never be copied (404, not an image, host not allowed) -> the message is kept, GET answers 410.
# C: agent image replies through a flaky platform, each posted twice -> delivered once, byte for byte.
# D: refused uploads: not an image 415, over 10 MB 413, the same upload in a second message 400.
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
    $code = curl.exe -s -o $file -w "%{http_code}" $Url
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
    curl.exe -s -w "\n%{http_code}" -X POST -H "Content-Type: application/json" --data-binary "@$file" $Url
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
        do { $code = curl.exe -s -o $file -w "%{http_code}" "$PlatformUrl/images/$run-reply$i.png" } while ($code -ne "200")
        $upload = curl.exe -s -X POST --data-binary "@$file" "$ApiUrl/conversations/$conv/media" | ConvertFrom-Json
        $lastUpload = $upload.id
        $hashes["out-$run-img$i"] = (Get-FileHash $file -Algorithm SHA256).Hash
        $body = @{ clientMessageId = "$run-img$i"; content = ""; attachmentIds = @($upload.id) }
        $first = (Send-Json "$ApiUrl/conversations/$conv/messages" $body)[-1]
        $second = (Send-Json "$ApiUrl/conversations/$conv/messages" $body)[-1]
        if ($first -eq "201" -and $second -eq "200") { $posted++ }
    }
    $deadline = (Get-Date).AddSeconds(180)
    do {
        Start-Sleep 1
        $sent = [int](Invoke-Psql "SELECT count(*) FROM messages WHERE external_message_id LIKE 'out-$run-img%' AND delivery_status = 'sent'")
    } while ($sent -lt $Replies -and (Get-Date) -lt $deadline)
    Set-Platform @{ failRate = 0; lostResponseRate = 0 }
    $delivered = @((Invoke-RestMethod "$PlatformUrl/deliveries?contains=out-$run-img").items)
    $intact = @($delivered | Where-Object {
        $_.mediaIds.Count -eq 1 -and (Get-Hash "$PlatformUrl/media/$($_.mediaIds[0])") -eq $hashes[($_.key -split ":")[1]]
    }).Count
    $order = ($delivered | Sort-Object seq | ForEach-Object { [int](($_.key -split "-img")[1]) }) -join ","
    Write-Host "sent=$sent delivered=$($delivered.Count) intact=$intact order=$order"

    Write-Step "D. refused uploads"
    $text = Join-Path $tmp "fake.png"; [IO.File]::WriteAllText($text, "<svg onload='alert(1)'/>")
    $big = Join-Path $tmp "big.png"; $f = [IO.File]::Create($big); $f.SetLength(10MB + 1); $f.Close()
    $notImage = curl.exe -s -o NUL -w "%{http_code}" -X POST --data-binary "@$text" "$ApiUrl/conversations/$conv/media"
    $tooBig = curl.exe -s -o NUL -w "%{http_code}" -X POST -H "Expect:" --data-binary "@$big" "$ApiUrl/conversations/$conv/media"
    $reused = (Send-Json "$ApiUrl/conversations/$conv/messages" @{ clientMessageId = "$run-reuse"; content = ""; attachmentIds = @($lastUpload) })[-1]
    Write-Host "not an image=$notImage too big=$tooBig reused=$reused"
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
}
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T22" $pass
