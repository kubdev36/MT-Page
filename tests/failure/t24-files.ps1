# T24 files (ADR-013).
# A: platform down -> messages with files are stored at once; back with 30 % errors -> every file is copied, byte for
#    byte, and is only offered as a download, under its cleaned name.
# B: files that cannot be copied (404, over 50 MB, host not allowed) -> the message is kept, GET answers 410.
# C: agent file replies through a flaky platform, each posted twice -> delivered once, byte for byte, with their names.
# D: refused uploads: a type Zalo does not take 415, a program renamed to .pdf 415, over 5 MB 413.
# F: a file that takes about 64 s (more than a claim lasts unextended) is stored whole on its first claim; one whose
#    bytes stop coming is given up after 30 s and retried later.
# E: Zalo-style API, 40 % of answers lost: a text and a file are two messages, in order, each received once. A file
#    whose answer is lost is "unknown" (the history has only its kind) until the agent marks it.
param([int]$Count = 20, [int]$Replies = 8)
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$run = New-RunId "t24"
$tmp = Join-Path ([IO.Path]::GetTempPath()) $run
New-Item -ItemType Directory $tmp | Out-Null
$ofRun = "FROM media d JOIN messages m ON m.id = d.message_id WHERE m.external_message_id LIKE"
# Built from code points: PowerShell 5.1 reads a script without BOM as ANSI. "Bao gia" with its accents.
$vn = "B" + [char]0xE1 + "o gi" + [char]0xE1
$vnUrl = "B%C3%A1o%20gi%C3%A1"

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
function Wait-Decided([string]$Like, [int]$Seconds) {
    $deadline = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $deadline -and [int](Invoke-Psql "SELECT count(*) FROM messages WHERE external_message_id LIKE 'out-$Like' AND delivery_status = 'sending'") -gt 0) { Start-Sleep 1 }
}
# Body from a file: PowerShell 5.1 mangles quotes in native arguments. Returns "<status> <body>".
function Send-Json([string]$Url, $Body) {
    $file = Join-Path $tmp "body.json"
    [IO.File]::WriteAllText($file, ($Body | ConvertTo-Json -Depth 5 -Compress))
    & $Curl -s -w "\n%{http_code}" -X POST -H "Content-Type: application/json" --data-binary "@$file" $Url
}
function Send-Inbound([string]$Id, [string]$Conv, [string]$Text, $Attachment) {
    (Send-Json "$ApiUrl/webhooks/mock" @{
        platform = "mock"; channelId = "oa-test-001"; messageId = "$run-$Id"; senderId = "$run-cust-$Conv"
        conversationId = "$run-conv-$Conv"; content = $Text; sentAt = (Get-Date).ToUniversalTime().ToString("o")
        attachments = @($Attachment)
    })[-1]
}
function New-PdfFile([string]$Name) {
    $file = Join-Path $tmp $Name
    do { $code = & $Curl -s -o $file -w "%{http_code}" "$PlatformUrl/files/$run-$Name" } while ($code -ne "200")
    $file
}
function Send-Upload([string]$File, [string]$UrlName) {
    $out = & $Curl -s -w "\n%{http_code}" -X POST -H "Expect:" --data-binary "@$File" "$ApiUrl/conversations/$conv/media?type=file&name=$UrlName"
    [pscustomobject]@{ Code = $out[-1]; Id = if ($out[-1] -eq "201") { ($out[0] | ConvertFrom-Json).id } }
}

try {
    Write-Step "A ${run}: $Count messages with a file, platform DOWN"
    Set-Platform @{ down = $true; failRate = 0; lostResponseRate = 0 }
    $accepted = 0
    for ($i = 0; $i -lt $Count; $i++) {
        # The first one tries to escape its directory and to inject a header.
        $name = if ($i -eq 0) { "..\..\$vn`r`nX-Evil: 1.pdf" } else { "$vn $i.pdf" }
        $code = Send-Inbound "a$i" ($i % 3) "" @{ type = "file"; url = "$PlatformUrl/files/$run-a$i.pdf"; name = $name; size = 1000 }
        if ($code -eq "200") { $accepted++ }
    }
    $deadline = (Get-Date).AddSeconds(30)
    do { Start-Sleep 1; $rows = [int](Invoke-Psql "SELECT count(*) $ofRun '$run-a%' AND d.kind = 'file'") } while ($rows -lt $Count -and (Get-Date) -lt $deadline)
    $firstId = Invoke-Psql "SELECT d.id $ofRun '$run-a0'"
    $whileDown = Get-Hash "$ApiUrl/media/$firstId"
    Write-Host "while down: accepted=$accepted/$Count file rows=$rows, GET /media -> $whileDown"

    Set-Platform @{ down = $false; failRate = 0.3 }
    Wait-NoPending "$run-a%" 120
    Set-Platform @{ failRate = 0 }
    Wait-NoPending "$run-a%" 300 # late is not lost: retry delays double
    $same = 0
    foreach ($line in @(Invoke-Psql "SELECT d.id || ' ' || d.source_url $ofRun '$run-a%' AND d.status = 'stored'") | Where-Object { $_ }) {
        $id, $url = $line -split " "
        if ((Get-Hash "$ApiUrl/media/$id") -eq (Get-Hash $url)) { $same++ }
    }
    $headers = (& $Curl -s -D - -o $NullOut "$ApiUrl/media/$firstId") -join "`n"
    $headStatus = & $Curl -s -I -o $NullOut -w "%{http_code}" "$ApiUrl/media/$firstId"
    $download = $headers -match "(?im)^content-disposition: attachment; filename\*=UTF-8''$vnUrl" -and
        $headers -match "(?im)^content-type: application/octet-stream" -and $headers -notmatch "(?im)^x-evil"
    Write-Host "after recovery: $same/$Count files identical; HEAD -> $headStatus`n$headers"

    Write-Step "B. files that cannot be copied"
    $bad = "$PlatformUrl/files/missing.pdf", "$PlatformUrl/files/big.zip", "http://169.254.169.254/latest/meta-data"
    $badOk = 0
    for ($i = 0; $i -lt $bad.Count; $i++) {
        if ((Send-Inbound "bad$i" "bad" "" @{ type = "file"; url = $bad[$i]; name = "bad$i.zip" }) -eq "200") { $badOk++ }
    }
    Start-Sleep 2
    Wait-NoPending "$run-bad%" 60
    $badIds = @(Invoke-Psql "SELECT d.id $ofRun '$run-bad%' AND d.status = 'failed'") | Where-Object { $_ }
    $gone = @($badIds | Where-Object { (Get-Hash "$ApiUrl/media/$_") -eq "HTTP 410" }).Count
    Invoke-Psql "SELECT d.source_url || ' -> ' || d.last_error $ofRun '$run-bad%'" | Out-Host

    Write-Step "F. a slow file (4 MB at 64 KB/s, about 64 s) and one that stops coming"
    $slowSent = Send-Inbound "slow" "slow" "" @{ type = "file"; url = "$PlatformUrl/files/slow-$run.pdf"; name = "slow.pdf" }
    $stallSent = Send-Inbound "stall" "slow" "" @{ type = "file"; url = "$PlatformUrl/files/stall-$run.pdf"; name = "stall.pdf" }
    $deadline = (Get-Date).AddSeconds(150)
    # The rows appear once the messages are stored: wait for a result, not for the end of "pending".
    while ((Get-Date) -lt $deadline -and (Invoke-Psql "SELECT d.status $ofRun '$run-slow'") -notin "stored", "failed") { Start-Sleep 2 }
    while ((Get-Date) -lt $deadline -and -not (Invoke-Psql "SELECT d.last_error $ofRun '$run-stall'")) { Start-Sleep 2 }
    $slow = Invoke-Psql "SELECT d.status || ' ' || coalesce(d.size_bytes, 0) || ' ' || d.attempts $ofRun '$run-slow'"
    $stall = Invoke-Psql "SELECT d.status || ' ' || d.attempts || ' ' || coalesce(d.last_error, '') $ofRun '$run-stall'"
    # Not left retrying (30 s each) during the next tests.
    $null = Invoke-Psql "UPDATE media d SET status = 'failed' FROM messages m WHERE m.id = d.message_id AND m.external_message_id = '$run-stall' AND d.status = 'pending'"
    Write-Host "slow: $slow (status, bytes, claims) | stall: $stall"
    $slowOk = $slowSent -eq "200" -and $slow -eq "stored 4194304 1"
    $stallOk = $stallSent -eq "200" -and $stall -like "pending * read failed*"

    Write-Step "C. $Replies file replies, each posted twice, 30 % errors, 20 % lost answers"
    $conv = Invoke-Psql "SELECT id FROM conversations WHERE external_conversation_id = '$run-conv-0'"
    $hashes = @{}; $posted = 0
    Set-Platform @{ failRate = 0.3; lostResponseRate = 0.2 }
    for ($i = 0; $i -lt $Replies; $i++) {
        $file = New-PdfFile "c$i.pdf"
        $upload = Send-Upload $file "$vnUrl%20$i.pdf"
        $hashes["out-$run-c$i"] = (Get-FileHash $file -Algorithm SHA256).Hash
        $body = @{ clientMessageId = "$run-c$i"; content = ""; attachmentIds = @($upload.Id) }
        $first = (Send-Json "$ApiUrl/conversations/$conv/messages" $body)[-1]
        $second = (Send-Json "$ApiUrl/conversations/$conv/messages" $body)[-1]
        if ($first -eq "201" -and $second -eq "200") { $posted++ }
    }
    Wait-Decided "$run-c%" 180
    Set-Platform @{ failRate = 0; lostResponseRate = 0 }
    $answer = (New-Object Net.WebClient -Property @{ Encoding = [Text.Encoding]::UTF8 }).DownloadString("$PlatformUrl/deliveries?contains=out-$run-c")
    $delivered = @(($answer | ConvertFrom-Json).items | Sort-Object seq)
    $intact = 0
    for ($i = 0; $i -lt $delivered.Count; $i++) {
        $d = $delivered[$i]
        if ($d.key.EndsWith("$run-c$i") -and $d.fileNames[0] -ceq "$vn $i.pdf" -and (Get-Hash "$PlatformUrl/media/$($d.mediaIds[0])") -eq $hashes["out-$run-c$i"]) { $intact++ }
    }
    Write-Host "posted=$posted delivered=$($delivered.Count) intact, named and in order=$intact"

    Write-Step "D. refused uploads"
    $exe = Join-Path $tmp "evil"; [IO.File]::WriteAllBytes($exe, [byte[]](0x4D, 0x5A, 0x90, 0))
    $big = Join-Path $tmp "big.pdf"; $f = [IO.File]::Create($big); $f.Write([Text.Encoding]::ASCII.GetBytes("%PDF-1.4"), 0, 8); $f.SetLength(5MB + 1); $f.Close()
    $excel = (Send-Upload $exe "a.xlsx").Code; $fake = (Send-Upload $exe "invoice.pdf").Code; $tooBig = (Send-Upload $big "big.pdf").Code
    Write-Host ".xlsx=$excel program named .pdf=$fake too big=$tooBig"

    Write-Step "E. Zalo-style API: $Replies replies with a text and a file, 40 % of answers lost"
    Stop-Worker
    Start-Platform
    Invoke-RestMethod -Method Post "$PlatformUrl/admin/zalo/message" -ContentType "application/json" -Body (@{ oaId = "oa-test-001"; userId = "$run-cust-0"; text = "hi" } | ConvertTo-Json) | Out-Null
    Start-Worker "t24" @{ ZALO_API_URL = $PlatformUrl; ZALO_ACCESS_TOKENS = "oa-test-001=at-oa-test-001-1" } | Out-Null
    Start-Sleep 3
    $expected = @()
    for ($i = 0; $i -lt $Replies; $i++) { $expected += New-PdfFile "e$i.pdf" }
    Set-Platform @{ lostResponseRate = 0.4 }
    for ($i = 0; $i -lt $Replies; $i++) {
        $upload = Send-Upload $expected[$i] "$vnUrl%20$i.pdf"
        Send-Json "$ApiUrl/conversations/$conv/messages" @{ clientMessageId = "$run-e$i"; content = "E$i $run"; attachmentIds = @($upload.Id) } | Out-Null
    }
    $markedE = Confirm-Unknown "$run-e%" 240
    $answer = (New-Object Net.WebClient -Property @{ Encoding = [Text.Encoding]::UTF8 }).DownloadString("$PlatformUrl/admin/zalo/state")
    $zalo = $answer | ConvertFrom-Json
    $got = @($zalo.messages | Where-Object { $_.src -eq 0 })
    $pairs = 0
    for ($i = 0; $i -lt $Replies -and 2 * $i + 1 -lt $got.Count; $i++) {
        $text, $doc = $got[2 * $i], $got[2 * $i + 1]
        if ($text.text -eq "E$i $run" -and $doc.file.name -ceq "$vn $i.pdf" -and (Get-Hash $doc.file.url) -eq (Get-FileHash $expected[$i] -Algorithm SHA256).Hash) { $pairs++ }
    }
    $sentE = [int](Invoke-Psql "SELECT count(*) FROM messages WHERE external_message_id LIKE 'out-$run-e%' AND delivery_status = 'sent'")
    Write-Host "sent=$sentE/$Replies messages received=$($got.Count) text+file pairs in order=$pairs lost answers=$($zalo.counters.lostResponses), agent marked $markedE files"
} finally {
    Start-Platform   # back to a healthy platform and a normal worker for the next tests
    Restart-Worker
    Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
}

$checks = [ordered]@{
    "A platform down: every message stored, files waiting (404)" = ($accepted -eq $Count -and $rows -eq $Count -and $whileDown -eq "HTTP 404")
    "A after recovery: every file copied byte for byte"          = ($same -eq $Count)
    "A offered only as a download, under its cleaned name"       = ($download -and $headStatus -eq "200")
    "B unusable files: webhook 200, message kept, GET 410"       = ($badOk -eq 3 -and $badIds.Count -eq 3 -and $gone -eq 3)
    "C file replies stored once (201, then 200)"                 = ($posted -eq $Replies)
    "C delivered once each, in order, intact, with their names"  = ($delivered.Count -eq $Replies -and $intact -eq $Replies)
    "D refused: .xlsx 415, program named .pdf 415, too big 413"  = ($excel -eq "415" -and $fake -eq "415" -and $tooBig -eq "413")
    "E answers really lost"                                      = ($zalo.counters.lostResponses -gt 0)
    "F slow file stored whole, claimed once; a stalled one retried" = ($slowOk -and $stallOk)
    "E text, then file, each received exactly once"              = ($sentE -eq $Replies -and $got.Count -eq 2 * $Replies -and $pairs -eq $Replies)
}
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T24" $pass
