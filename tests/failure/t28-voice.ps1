# T28 voice messages (ADR-018), each sent twice. Needs ffmpeg and ffprobe.
# A: platform down -> stored at once, the pending and the stored message name the same voice; back with 30 % errors ->
#    the AMR is stored as MP3 of the same length, and can be read in parts (Range).
# B: cannot be converted, or is no sound: the original is kept to download; missing or too big: the message is kept.
# C: a worker without ffmpeg: the original is kept.
# D: refused (400): no address, a file address, a description; an agent's upload of a voice.
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$run = New-RunId "t28"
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
function Send-Twice([string]$Id, [string]$Url) {
    foreach ($n in 1..2) { if ((Send-Attachment $Id @{ type = "audio"; url = $Url }) -eq 200) { $script:accepted++ } }
}
function Get-Conversation { (Invoke-RestMethod "$ApiUrl/conversations").items | Where-Object { $_.externalConversationId -eq "$run-conv" } }
function Get-Voice([string]$Id) {
    $m = (Invoke-RestMethod "$ApiUrl/conversations/$((Get-Conversation).id)/messages").items | Where-Object { $_.externalMessageId -eq "$run-$Id" }
    [pscustomobject]@{ state = $m.state; id = $m.attachments[0].id; type = $m.attachments[0].type }
}
# "<status> <content type> <size>"; the bytes are in $tmp\$Name.
function Get-Bytes([string]$Url, [string]$Name, [string]$Range) {
    $extra = if ($Range) { @("-H", "Range: bytes=$Range") } else { @() }
    & $Curl -s -o (Join-Path $tmp $Name) -w "%{http_code} %{content_type} %{size_download}" @extra $Url
}
function Get-Media([string]$Id, [string]$Name) { Get-Bytes "$ApiUrl/media/$((Get-Voice $Id).id)" $Name }
function Test-Same([string]$A, [string]$B) { (Get-FileHash (Join-Path $tmp $A)).Hash -eq (Get-FileHash (Join-Path $tmp $B)).Hash }
# Decoded, not read from a header: the length that is heard.
function Get-Seconds([string]$Name) {
    $wav = Join-Path $tmp "$Name.wav"
    ffmpeg -v error -y -i (Join-Path $tmp $Name) $wav
    [double]::Parse((ffprobe -v error -show_entries format=duration -of csv=p=0 $wav), [Globalization.CultureInfo]::InvariantCulture)
}
function Set-Platform-Errors($Down, $Rate) { Set-Platform @{ down = $Down; failRate = $Rate; lostResponseRate = 0 } }
function Wait-Copied([int]$Messages) {
    $deadline = (Get-Date).AddSeconds(120)
    do {
        Start-Sleep 1
        $script:stored = [int](Invoke-Psql "SELECT count(*) FROM messages WHERE external_message_id LIKE '$run-%'")
        $script:waiting = [int](Invoke-Psql "SELECT count(*) FROM media d JOIN messages m ON m.id = d.message_id WHERE m.external_message_id LIKE '$run-%' AND d.status = 'pending'")
    } while (($script:stored -lt $Messages -or $script:waiting -gt 0) -and (Get-Date) -lt $deadline)
}

$accepted = 0
$voice = "$PlatformUrl/voices/$run.amr"
Set-Platform-Errors $false 0
Get-Bytes $voice "sent.amr" | Out-Null
Get-Bytes "$PlatformUrl/voices/broken.amr" "broken.amr" | Out-Null
$size = (Get-Item (Join-Path $tmp "sent.amr")).Length
try {
    Write-Step "A ${run}: worker stopped, then platform down"
    Stop-Worker
    Send-Twice "m0" $voice
    $pending = Get-Voice "m0"
} finally { Start-Worker | Out-Null }
try {
    Set-Platform-Errors $true 0
    Send-Twice "m1" "$PlatformUrl/voices/broken.amr"
    Send-Twice "m2" "$PlatformUrl/voices/text.amr"
    Send-Twice "m3" "$PlatformUrl/voices/missing.amr"
    Send-Twice "m4" "$PlatformUrl/files/big.zip"
    Start-Sleep 3
    Set-Platform-Errors $false 0.3
    Wait-Copied 5
} finally { Set-Platform-Errors $false 0 }
$first = Get-Voice "m0"
$url = "$ApiUrl/media/$($first.id)"
$whole = Get-Bytes $url "got.mp3"
$part = Get-Bytes $url "part" "1000-1999"
$seconds = Get-Seconds "got.mp3"; $expected = Get-Seconds "sent.amr"
# PowerShell 5.1 reads JSON without a charset as Latin-1.
$shown = (Get-Conversation).lastMessagePreview
$decoded = [Text.Encoding]::UTF8.GetString([Text.Encoding]::GetEncoding(28591).GetBytes($shown))
$previewOk = @($shown, $decoded) -contains "[Tin tho$([char]0x1EA1)i]"
Write-Host "accepted=$accepted stored=$stored waiting=$waiting voice -> $whole, part -> $part, $seconds s of $expected s, preview ok=$previewOk"

Write-Step "B. unusable"
$broken = Get-Media "m1" "got-broken"
$brokenSame = Test-Same "got-broken" "broken.amr"
$text = Get-Media "m2" "x"
$missing = Get-Media "m3" "x"
$big = Get-Media "m4" "x"
Write-Host "broken -> $broken same=$brokenSame; no sound -> $text; missing -> $missing; too big -> $big"

Write-Step "C. worker without ffmpeg"
try {
    Stop-Worker
    Start-Worker "no-ffmpeg" @{ FFMPEG = "no-such-ffmpeg" } | Out-Null
    Send-Twice "m5" $voice
    Wait-Copied 6
} finally { Stop-Worker; Start-Worker | Out-Null }
$kept = Get-Media "m5" "got.amr"
$keptSame = Test-Same "got.amr" "sent.amr"
Write-Host "$kept same=$keptSame"

Write-Step "D. refused"
$refused = @(
    (Send-Attachment "x1" @{ type = "audio" }),
    (Send-Attachment "x2" @{ type = "audio"; url = "file:///etc/passwd" }),
    (Send-Attachment "x3" @{ type = "audio"; url = $voice; description = "x" }),
    (& $Curl -s -o $NullOut -w "%{http_code}" -X POST --data-binary "@$(Join-Path $tmp 'sent.amr')" "$ApiUrl/conversations/$((Get-Conversation).id)/media?type=audio")
) -join ","
Write-Host "answers: $refused"
Remove-Item -Recurse -Force $tmp

$checks = [ordered]@{
    "A every voice stored once, named in the list" = ($accepted -eq 12 -and $stored -eq 6 -and $waiting -eq 0 -and $previewOk)
    "A pending and stored message: same voice"     = ($pending.state -eq "pending" -and $first.state -eq "persisted" -and $pending.type -eq "audio" -and $pending.id -and $pending.id -eq $first.id)
    "A AMR became MP3 of the same length"          = ($whole.StartsWith("200 audio/mpeg") -and $expected -gt 5 -and [Math]::Abs($seconds - $expected) -lt 0.3)
    "A part of it: 206"                            = ($part -eq "206 audio/mpeg 1000")
    "B cannot be converted: original kept"         = ($broken.StartsWith("200 audio/amr") -and $brokenSame)
    "B no sound: only to save"                     = ($text.StartsWith("200 application/octet-stream"))
    "B missing or too big: message kept, 410"      = ($missing.StartsWith("410") -and $big.StartsWith("410"))
    "C without ffmpeg: original kept"              = ($kept -eq "200 audio/amr $size" -and $keptSame)
    "D invalid ones refused (400)"                 = ($refused -eq "400,400,400,400")
}
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T28" $pass
