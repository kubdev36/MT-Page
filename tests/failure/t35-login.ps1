# T35 login (ADR-027), over HTTP.
# A: without the cookie every route answers 401, except webhooks, health, login and logout.
# B: a wrong password and an unknown username get the same answer; the right one gives an HttpOnly cookie.
# C: logout ends the session at once; a lock and a new password within 5 s; a locked account cannot sign in.
# D: after 10 wrong passwords the username is refused for a while, even with the right one.
# E: a note records the name of who wrote it.
# F: a socket needs the cookie and a page of the web app (not another site, not another port of this host);
#    a lock closes an open socket (code 4401).
# G: a made-up X-Forwarded-For is not believed (the address is not known); a change sent from a page of another
#    site is refused (403).
# H: a long Vietnamese password the CLI accepts also signs in; 30 wrong passwords sent at once are not all tried.
# I: 50 wrong passwords through Next do not keep others out; straight to the API they still count by address.
# J: signing in again ends the session of the cookie it replaces; logout with a session that ran out still
#    takes the cookie away (204), and so does logout without one.
# K: staff page: an agent gets 403 on /staff; a director cannot lock himself (409); login hours that leave out
#    the present time refuse the login (403 "hours") and end an open session within 5 s; a director cannot delete
#    himself (409); a deleted account cannot sign in.
# L: Phân quyền: a new group has no rights; a right taken from a group refuses that work to its members within 5 s (403), and only that;
#    staff.manage given to a group opens the staff page to its members; the director group cannot lose it.
# M: such a member cannot reset, lock or delete a director, put anyone in the director group, nor give a right they
#    do not have; nor add, move or reset an account of a group with a right they lack, nor take a right from such a
#    group, rename or delete it, nor lift their own login hours. An account of their own group
#    they still manage. On one page only, they give no more pages to themselves or others, cannot act on an account
#    working on every page, and an account they add gets their page.
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$run = New-RunId "t35"
$Password = "t35-password-1"
# Sent with every login, as Next does: without TRUSTED_PROXIES the API must not believe it, and counts
# such logins by username only (the address is not known).
$FromIp = "10.35.$(Get-Random -Maximum 255).$(Get-Random -Maximum 255)"
# Wrong passwords are counted by address too, and every test calls from here: start this run from zero.
$null = Invoke-Psql "DELETE FROM login_events WHERE ip IN ('127.0.0.1', '::1')"

function Add-Staff([string]$Name, [string]$Pass = $Password) {
    Push-Location $Backend
    try { $env:MTM_STAFF_PASSWORD = $Pass; & $ApiExe staff add $Name "Tester $Name" *> $null; if ($LASTEXITCODE) { throw "cannot add $Name" } }
    finally { Remove-Item env:MTM_STAFF_PASSWORD -ErrorAction SilentlyContinue; Pop-Location }
}
function Invoke-StaffCli([string[]]$CliArgs, [string]$Pass = $null) {
    Push-Location $Backend
    try { if ($Pass) { $env:MTM_STAFF_PASSWORD = $Pass }; & $ApiExe staff @CliArgs *> $null; $LASTEXITCODE }
    finally { Remove-Item env:MTM_STAFF_PASSWORD -ErrorAction SilentlyContinue; Pop-Location }
}
# -q: without the cookie that Connect-Api put in .curlrc. Answers @{ Status; Cookie; Body }.
# -Direct: without forwarding headers, as a program on this machine that calls the API itself.
function Invoke-Login([string]$User, [string]$Pass, [switch]$Direct, [string]$Cookie = $null) {
    $body = Join-Path ([IO.Path]::GetTempPath()) "$run-login.json"
    [IO.File]::WriteAllText($body, (@{ username = $User; password = $Pass } | ConvertTo-Json -Compress))
    $via = if ($Direct) { @() } else { @("-H", "X-Forwarded-For: $FromIp", "-H", "X-Forwarded-Host: localhost:3000") }
    $out = & $Curl -q -s -i -X POST -H "Content-Type: application/json" @via @(if ($Cookie) { "-H", "Cookie: mtm_session=$Cookie" }) --data-binary "@$body" "$ApiUrl/auth/login"
    $status = [int](($out | Select-Object -First 1) -split " ")[1]
    $cookie = ($out | Where-Object { $_ -match "^set-cookie: mtm_session=" } | Select-Object -First 1)
    @{ Status = $status; Cookie = $cookie; Token = if ($cookie -match "mtm_session=([^;]+)") { $Matches[1] } else { $null }; Body = $out[-1] }
}
function Get-Code([string]$Path, [string]$Token = $null, [string]$Method = "GET") {
    $cookie = if ($Token) { @("-H", "Cookie: mtm_session=$Token") } else { @() }
    & $Curl -q -s -o $NullOut -w "%{http_code}" -X $Method @cookie "$ApiUrl$Path"
}

$user = "$run-a"
Add-Staff $user

Write-Step "A ${run}: closed without the cookie"
$closed = "/conversations", "/conversations/unread-count", "/label-groups", "/quick-message-groups", "/media/x", "/auth/me", "/ws" |
    ForEach-Object { "$_=$(Get-Code $_)" }
$closedPost = "/conversations/1/read" | ForEach-Object { "$_=$(Get-Code $_ -Method POST)" }
$open = "/health/live=$(Get-Code /health/live) /webhooks/mock=$(Get-Code /webhooks/mock -Method POST) /auth/logout=$(Get-Code /auth/logout -Method POST)"
Write-Host "$closed $closedPost | open: $open"
$allClosed = -not (($closed + $closedPost) | Where-Object { $_ -notmatch "=401$" })
$stillOpen = $open -match "/health/live=200" -and $open -notmatch "/webhooks/mock=401" -and $open -match "/auth/logout=204"

Write-Step "B sign in"
$wrong = Invoke-Login $user "not-the-password"
$unknown = Invoke-Login "$run-nobody" $Password
$ok = Invoke-Login $user.ToUpper() $Password
$me = & $Curl -q -s -H "Cookie: mtm_session=$($ok.Token)" "$ApiUrl/auth/me" | ConvertFrom-Json
Write-Host "wrong=$($wrong.Status) $($wrong.Body) unknown=$($unknown.Status) $($unknown.Body) ok=$($ok.Status) me=$($me.username)/$($me.displayName)"
Write-Host "cookie: $($ok.Cookie)"
$sameAnswer = $wrong.Status -eq 401 -and $unknown.Status -eq 401 -and $wrong.Body -eq $unknown.Body -and -not $wrong.Token
$goodCookie = $ok.Status -eq 200 -and $ok.Token.Length -eq 43 -and $ok.Cookie -match "HttpOnly" -and $ok.Cookie -match "SameSite=Lax" -and $ok.Cookie -match "Path=/" -and $me.username -eq $user

Write-Step "C sessions end"
$second = (Invoke-Login $user $Password).Token
$beforeLogout = Get-Code "/auth/me" $ok.Token
$logout = Get-Code "/auth/logout" $ok.Token "POST"
$afterLogout = Get-Code "/auth/me" $ok.Token
$otherKept = Get-Code "/auth/me" $second
$lock = Invoke-StaffCli @("lock", $user)
# The API keeps a session it has checked for 5 s (SESSION_CACHE_FOR): a lock or a new password reaches it that late.
Start-Sleep -Seconds 6
$afterLock = Get-Code "/auth/me" $second
$whileLocked = Invoke-Login $user $Password
$unlock = Invoke-StaffCli @("unlock", $user)
$third = (Invoke-Login $user $Password).Token
$newPassword = Invoke-StaffCli @("password", $user) "t35-password-2"
Start-Sleep -Seconds 6
$afterPassword = Get-Code "/auth/me" $third
$oldPassword = (Invoke-Login $user $Password).Status
$withNew = Invoke-Login $user "t35-password-2"
Write-Host "me=$beforeLogout logout=$logout after=$afterLogout other session=$otherKept | lock=$lock after=$afterLock login while locked=$($whileLocked.Status) $($whileLocked.Body) unlock=$unlock | new password=$newPassword after=$afterPassword old=$oldPassword new=$($withNew.Status)"
$ended = $beforeLogout -eq "200" -and $logout -eq "204" -and $afterLogout -eq "401" -and $otherKept -eq "200" -and $lock -eq 0 -and $afterLock -eq "401" -and
    $whileLocked.Status -eq 403 -and -not $whileLocked.Token -and $unlock -eq 0 -and $third -and $newPassword -eq 0 -and $afterPassword -eq "401" -and $oldPassword -eq 401 -and $withNew.Status -eq 200

Write-Step "D too many wrong passwords"
$guessed = "$run-g"
Add-Staff $guessed
$codes = 1..10 | ForEach-Object { (Invoke-Login $guessed "wrong-$_").Status }
$blocked = Invoke-Login $guessed $Password
$others = Invoke-Login $user "t35-password-2"
Write-Host "10 wrong: $($codes -join ',') then right one=$($blocked.Status) $($blocked.Body) other account=$($others.Status)"
$throttled = -not ($codes | Where-Object { $_ -ne 401 }) -and $blocked.Status -eq 429 -and -not $blocked.Token -and $others.Status -eq 200

Write-Step "E notes by name"
$hookFile = Join-Path ([IO.Path]::GetTempPath()) "$run-hook.json"
[IO.File]::WriteAllText($hookFile, (@{
    platform = "mock"; channelId = "oa-test-001"; messageId = "$run-m1"; senderId = "$run-x"; conversationId = "$run-x"
    content = "hi"; sentAt = (Get-Date).ToUniversalTime().ToString("o")
} | ConvertTo-Json -Compress))
$sent = & $Curl -q -s -o $NullOut -w "%{http_code}" -X POST -H "Content-Type: application/json" --data-binary "@$hookFile" "$ApiUrl/webhooks/mock"
$deadline = (Get-Date).AddSeconds(30)
while (-not ($id = Invoke-Psql "SELECT id FROM conversations WHERE external_conversation_id = '$run-x'")) {
    if ((Get-Date) -gt $deadline) { throw "conversation not stored" }
    Start-Sleep -Milliseconds 300
}
$noteFile = Join-Path ([IO.Path]::GetTempPath()) "$run-note.json"
[IO.File]::WriteAllText($noteFile, (@{ clientNoteId = "$run-note-1"; content = "call back" } | ConvertTo-Json -Compress))
$note = & $Curl -q -s -X POST -H "Cookie: mtm_session=$($withNew.Token)" -H "Content-Type: application/json" --data-binary "@$noteFile" "$ApiUrl/conversations/$id/notes" | ConvertFrom-Json
Write-Host "webhook=$sent note by '$($note.actor)'"
$byName = $note.actor -eq "Tester $user"

Write-Step "F the socket"
$wsUrl = ($ApiUrl -replace "^http", "ws") + "/ws"
function Open-Socket([string]$Token, [string]$Origin) {
    $socket = New-Object System.Net.WebSockets.ClientWebSocket
    if ($Token) { $socket.Options.SetRequestHeader("Cookie", "mtm_session=$Token") }
    if ($Origin) { $socket.Options.SetRequestHeader("Origin", $Origin) }
    try { $socket.ConnectAsync([uri]$wsUrl, [Threading.CancellationToken]::None).Wait(5000) | Out-Null } catch {}
    $socket
}
$apiHost = ([uri]$ApiUrl).Host
$foreign = Open-Socket $withNew.Token "http://evil.example:3000"
$noCookie = Open-Socket $null "http://${apiHost}:3000"
$otherPort = Open-Socket $withNew.Token "http://${apiHost}:3002"
$good = Open-Socket $withNew.Token "http://${apiHost}:3000"
Write-Host "foreign page=$($foreign.State) other program on this host=$($otherPort.State) no cookie=$($noCookie.State) web app=$($good.State)"
# The page's heartbeat (apps/web lib/heartbeat): "ping" is answered "pong", whatever else comes first.
$buffer = New-Object 'System.ArraySegment[byte]' -ArgumentList (, (New-Object byte[] 65536))
$pong = $false
if ($good.State -eq "Open") {
    $ping = [Text.Encoding]::UTF8.GetBytes("ping")
    $good.SendAsync((New-Object 'System.ArraySegment[byte]' -ArgumentList (, $ping)), "Text", $true, [Threading.CancellationToken]::None).Wait(5000) | Out-Null
    $until = (Get-Date).AddSeconds(5)
    while (-not $pong -and (Get-Date) -lt $until) {
        $task = $good.ReceiveAsync($buffer, [Threading.CancellationToken]::None)
        if (-not $task.Wait(5000)) { break }
        $pong = [Text.Encoding]::UTF8.GetString($buffer.Array, 0, $task.Result.Count) -eq '{"type":"pong"}'
    }
}
Write-Host "ping answered: $pong"
$null = Invoke-StaffCli @("lock", $user)
# The server checks every 30 s: read until it closes.
$deadline = (Get-Date).AddSeconds(45)
$closeCode = $null
$started = Get-Date
while ((Get-Date) -lt $deadline -and $good.State -eq "Open") {
    try {
        $task = $good.ReceiveAsync($buffer, [Threading.CancellationToken]::None)
        if (-not $task.Wait(([int]($deadline - (Get-Date)).TotalMilliseconds) + 1)) { break }
        if ($task.Result.MessageType -eq "Close") { $closeCode = [int]$good.CloseStatus; break }
    } catch {
        Write-Host "receive failed after $([int]((Get-Date) - $started).TotalSeconds) s: $($_.Exception.GetBaseException().Message)"
        break
    }
}
Write-Host "after the lock: state=$($good.State) close code=$closeCode"
$socketChecks = $foreign.State -ne "Open" -and $otherPort.State -ne "Open" -and $noCookie.State -ne "Open" -and $closeCode -eq 4401 -and $pong
$null = Invoke-StaffCli @("unlock", $user)

Write-Step "G forged address, other site"
$recorded = Invoke-Psql "SELECT ip FROM login_events WHERE username = '$guessed' ORDER BY id DESC LIMIT 1"
$withNew2 = (Invoke-Login $user "t35-password-2").Token
$readFrom = { param($Origin) & $Curl -q -s -o $NullOut -w "%{http_code}" -X POST -H "Cookie: mtm_session=$withNew2" -H "Origin: $Origin" -H "X-Forwarded-Host: localhost:3000" "$ApiUrl/conversations/$id/read" }
$fromEvil = & $readFrom "http://evil.example"
$fromOurs = & $readFrom "http://localhost:3000"
$loginFromEvil = & $Curl -q -s -o $NullOut -w "%{http_code}" -X POST -H "Origin: http://evil.example" -H "Content-Type: application/json" --data-binary "@$noteFile" "$ApiUrl/auth/login"
Write-Host "sent X-Forwarded-For $FromIp, recorded '$recorded' | read from another site=$fromEvil, from ours=$fromOurs, login from another site=$loginFromEvil"
# Neither the made-up address nor Next's: not known, so NULL.
$guarded = $recorded -ne $FromIp -and -not $recorded -and $fromEvil -eq "403" -and $fromOurs -eq "200" -and $loginFromEvil -eq "403"

Write-Step "H long Vietnamese password, guesses sent all at once"
# "mật khẩu " 14 times: 126 characters, 182 bytes. Limits count characters, so the CLI and the login agree.
# Built from code points: Windows PowerShell reads this file as ANSI.
$viet = ("m" + [char]0x1EAD + "t kh" + [char]0x1EA9 + "u ") * 14
$vietUser = "$run-v"
Add-Staff $vietUser $viet
$vietLogin = Invoke-Login $vietUser $viet
# 30 wrong passwords in parallel: the failure counts are read before each check, so without a limit on checks
# at once all 30 would see "0 so far" and be tried.
$flooded = "$run-f"
Add-Staff $flooded
$floodBody = Join-Path ([IO.Path]::GetTempPath()) "$run-flood.json"
[IO.File]::WriteAllText($floodBody, (@{ username = $flooded; password = "wrong-password" } | ConvertTo-Json -Compress))
$urls = 1..30 | ForEach-Object { "-o", $NullOut, "$ApiUrl/auth/login" }
$floodCodes = & $Curl -q -s -Z --parallel-max 30 -w "%{http_code}`n" -X POST -H "Content-Type: application/json" --data-binary "@$floodBody" @urls
$tried = [int](Invoke-Psql "SELECT count(*) FROM login_events WHERE username = '$flooded' AND result = 'wrong'")
$grouped = ($floodCodes | Group-Object | ForEach-Object { "$($_.Name)x$($_.Count)" }) -join " "
Write-Host "vietnamese password: cli ok, login=$($vietLogin.Status) | 30 at once: $grouped, passwords tried=$tried"
# At most 10 counted + 8 checked at once (MAX_CHECKING) before the count stops them.
$limited = $vietLogin.Status -eq 200 -and $tried -le 18 -and ($floodCodes -contains "429") -and -not ($floodCodes | Where-Object { $_ -like "2*" })

Write-Step "I one person cannot keep everyone out"
# Through Next (TRUSTED_PROXIES empty) every browser comes from Next's address: 50 wrong passwords, each for
# another username, must not block the others.
$throughNext = 1..50 | ForEach-Object { (Invoke-Login "$run-n$_" "wrong-password").Status }
$othersThroughNext = Invoke-Login $user "t35-password-2"
# Straight to the API the address is real and still counted: fill it up to 50.
$directSoFar = [int](Invoke-Psql "SELECT count(*) FROM login_events WHERE ip IN ('127.0.0.1', '::1') AND result = 'wrong' AND created_at > now() - interval '15 minutes'")
$directCodes = (1..([Math]::Max(0, 50 - $directSoFar))) | Where-Object { $_ } | ForEach-Object { (Invoke-Login "$run-d$_" "wrong-password" -Direct).Status }
$direct = Invoke-Login $user "t35-password-2" -Direct
$stillThroughNext = Invoke-Login $user "t35-password-2"
Write-Host "50 wrong through Next: $(($throughNext | Group-Object | ForEach-Object { "$($_.Name)x$($_.Count)" }) -join ' '), then another account=$($othersThroughNext.Status) | direct: $directSoFar + $(@($directCodes).Count) wrong, then the right one direct=$($direct.Status), through Next=$($stillThroughNext.Status)"
$notEveryone = -not ($throughNext | Where-Object { $_ -ne 401 }) -and $othersThroughNext.Status -eq 200 -and $direct.Status -eq 429 -and $stillThroughNext.Status -eq 200
# Leave the address with no failures for the tests after this one.
$null = Invoke-Psql "DELETE FROM login_events WHERE ip IN ('127.0.0.1', '::1')"

Write-Step "J signing in again, logging out late"
$first = (Invoke-Login $user "t35-password-2").Token
$firstBefore = Get-Code "/auth/me" $first   # now in the API's 5 s cache too: signing in again must drop it
$again = Invoke-Login $user "t35-password-2" -Cookie $first
$firstAfter = Get-Code "/auth/me" $first
$againWorks = Get-Code "/auth/me" $again.Token
$null = Invoke-StaffCli @("lock", $user)   # ends every session of $user, as running out would
$lateLogout = & $Curl -q -s -i -X POST -H "Cookie: mtm_session=$($again.Token)" "$ApiUrl/auth/logout"
$lateStatus = [int](($lateLogout | Select-Object -First 1) -split " ")[1]
$lateCookie = $lateLogout | Where-Object { $_ -match "^set-cookie: mtm_session=;" } | Select-Object -First 1
$null = Invoke-StaffCli @("unlock", $user)
Write-Host "first session=$firstBefore, after signing in again with its cookie=$firstAfter, new one=$againWorks | logout after the session ended=$lateStatus cookie: $lateCookie"
$replaced = $firstBefore -eq "200" -and $firstAfter -eq "401" -and $againWorks -eq "200" -and $lateStatus -eq 204 -and $lateCookie -match "Max-Age=0"

# K
$hoursUser = "$run-k"
Add-Staff $hoursUser
$agent = Invoke-Login $hoursUser $Password -Direct
$agentStaff = Get-Code "/staff" $agent.Token
$lockBody = Join-Path ([IO.Path]::GetTempPath()) "$run-lock.json"
[IO.File]::WriteAllText($lockBody, '{"locked":true}')
$selfLock = & $Curl -s -o $NullOut -w "%{http_code}" -X PUT -H "Content-Type: application/json" --data-binary "@$lockBody" "$ApiUrl/staff/$TestUser"
# A window that starts an hour from now (Vietnam time) and lasts an hour: now is outside it.
$vnNow = [DateTime]::UtcNow.AddHours(7)
$from = ($vnNow.Hour * 60 + $vnNow.Minute + 60) % 1440
$to = ($from + 60) % 1440
$hoursBody = Join-Path ([IO.Path]::GetTempPath()) "$run-hours.json"
[IO.File]::WriteAllText($hoursBody, "{""loginHours"":{""enabled"":true,""from"":$from,""to"":$to}}")
$setHours = & $Curl -s -o $NullOut -w "%{http_code}" -X PUT -H "Content-Type: application/json" --data-binary "@$hoursBody" "$ApiUrl/staff/$hoursUser"
Start-Sleep -Seconds 6
$openAfter = Get-Code "/auth/me" $agent.Token
$outside = Invoke-Login $hoursUser $Password -Direct
Write-Host "agent /staff=$agentStaff, director locks himself=$selfLock, set hours=$setHours, open session after=$openAfter, login outside hours=$($outside.Status) $($outside.Body)"
$selfDelete = & $Curl -s -o $NullOut -w "%{http_code}" -X DELETE "$ApiUrl/staff/$TestUser"
$deleted = & $Curl -s -o $NullOut -w "%{http_code}" -X DELETE "$ApiUrl/staff/$hoursUser"
$afterDelete = Invoke-Login $hoursUser $Password -Direct
Write-Host "director deletes himself=$selfDelete, deletes $hoursUser=$deleted, login after=$($afterDelete.Status)"
$staffPage = $selfDelete -eq "409" -and $deleted -eq "204" -and $afterDelete.Status -eq 401 -and $agent.Status -eq 200 -and $agentStaff -eq "403" -and $selfLock -eq "409" -and $setHours -eq "204" -and $openAfter -eq "401" -and $outside.Status -eq 403 -and $outside.Body -match '"hours"'

# L
function Send-Json([string]$Method, [string]$Path, [string]$Json, [string]$Token = $null) {
    $file = Join-Path ([IO.Path]::GetTempPath()) "$run-body.json"
    [IO.File]::WriteAllText($file, $Json)
    $who = if ($Token) { @("-q", "-H", "Cookie: mtm_session=$Token") } else { @() }
    & $Curl @who -s -o $NullOut -w "%{http_code}" -X $Method -H "Content-Type: application/json" --data-binary "@$file" "$ApiUrl$Path"
}
$groupName = "$run-group"
$null = Send-Json "POST" "/permission-groups" "{""name"":""$groupName""}"
$groupId = Invoke-Psql "SELECT id FROM permission_groups WHERE name = '$groupName'"
$rightsUser = "$run-l"
Add-Staff $rightsUser
$moved = Send-Json "PUT" "/staff/$rightsUser" "{""groupId"":$groupId}"
$member = Invoke-Login $rightsUser $Password -Direct
# A new group has no rights: give it notes only.
$rightsAtStart = Invoke-Psql "SELECT count(*) FROM permission_group_rights WHERE group_id = $groupId"
$given = Send-Json "PUT" "/permission-groups/$groupId/rights/conversation.notes" '{"granted":true}'
$taken = Send-Json "PUT" "/permission-groups/$groupId/rights/conversation.reply" '{"granted":false}'
$unknownRight = Send-Json "PUT" "/permission-groups/$groupId/rights/no.such.right" '{"granted":false}'
$staffGiven = Send-Json "PUT" "/permission-groups/$groupId/rights/staff.manage" '{"granted":true}'
$directorKeeps = Send-Json "PUT" "/permission-groups/1/rights/staff.manage" '{"granted":false}'
Start-Sleep -Seconds 6
$memberStaff = Get-Code "/staff" $member.Token
# An empty body: with the right it reaches the handler and is refused there (400), without it the guard says 403.
$replyNow = Send-Json "POST" "/conversations/1/messages?channels=oa-test-001" '{}' $member.Token
$notesNow = Send-Json "POST" "/conversations/1/notes?channels=oa-test-001" '{}' $member.Token
Write-Host "staff.manage given=$staffGiven, member opens /staff=$memberStaff, taken from the director group=$directorKeeps"
Write-Host "group made with $rightsAtStart rights, member moved=$moved, notes given=$given, right taken=$taken, unknown right=$unknownRight, reply without the right=$replyNow, note with it=$notesNow"
$rightsWork = $rightsAtStart -eq "0" -and $given -eq "204" -and $moved -eq "204" -and $taken -eq "204" -and $unknownRight -eq "400" -and $replyNow -eq "403" -and $notesNow -ne "403" -and $staffGiven -eq "204" -and $memberStaff -eq "200" -and $directorKeeps -eq "409"

Write-Step "M staff.manage of another group reaches no more than it has: no director, no stronger group, no more pages"
$directorGroup = Invoke-Psql "SELECT id FROM permission_groups WHERE kind = 'director' ORDER BY id LIMIT 1"
# An account of the member's own group: within its rights. One of the default group (it can reply): beyond them.
$plainUser = "$run-m"
Add-Staff $plainUser
$null = Send-Json "PUT" "/staff/$plainUser" "{""groupId"":$groupId}"
$wideUser = "$run-r"
Add-Staff $wideUser
$null = Send-Json "PUT" "/staff/$wideUser" "{""groupId"":$groupId}"
$strongUser = "$run-o"
Add-Staff $strongUser
$strongGroupName = "$run-strong"
$null = Send-Json "POST" "/permission-groups" "{""name"":""$strongGroupName""}"
$strongGroup = Invoke-Psql "SELECT id FROM permission_groups WHERE name = '$strongGroupName'"
$null = Send-Json "PUT" "/permission-groups/$strongGroup/rights/conversation.reply" '{"granted":true}'
$mPassword = Send-Json "PUT" "/staff/$TestUser/password" '{"password":"t35-taken-over-1"}' $member.Token
$mLock = Send-Json "PUT" "/staff/$TestUser" '{"locked":true}' $member.Token
$mPromote = Send-Json "PUT" "/staff/$plainUser" "{""groupId"":$directorGroup}" $member.Token
$mAdd = Send-Json "POST" "/staff" "{""username"":""$run-n"",""displayName"":""N"",""password"":""$Password"",""groupId"":$directorGroup}" $member.Token
$mDelete = Get-Code "/staff/$TestUser" $member.Token "DELETE"
$mGrant = Send-Json "PUT" "/permission-groups/$groupId/rights/conversation.reply" '{"granted":true}' $member.Token
$mStrongAdd = Send-Json "POST" "/staff" "{""username"":""$run-p"",""displayName"":""P"",""password"":""$Password"",""groupId"":$strongGroup}" $member.Token
$mStrongMove = Send-Json "PUT" "/staff/$plainUser" "{""groupId"":$strongGroup}" $member.Token
$mStrongPassword = Send-Json "PUT" "/staff/$strongUser/password" '{"password":"t35-taken-over-2"}' $member.Token
# Nor narrow that group first to bring its account within reach, rename or remove it, or lift its own login hours.
$mRevoke = Send-Json "PUT" "/permission-groups/$strongGroup/rights/conversation.reply" '{"granted":false}' $member.Token
$mRename = Send-Json "PUT" "/permission-groups/$strongGroup" "{""name"":""$run-renamed""}" $member.Token
$mRemoveGroup = Get-Code "/permission-groups/$strongGroup" $member.Token "DELETE"
$mOwnHours = Send-Json "PUT" "/staff/$rightsUser" '{"loginHours":{"enabled":false,"from":0,"to":1}}' $member.Token
$mOwnGroupRight = Send-Json "PUT" "/permission-groups/$groupId/rights/conversation.notes" '{"granted":false}' $member.Token
$mPlain = Send-Json "PUT" "/staff/$plainUser/password" '{"password":"t35-plain-new-1"}' $member.Token
# Had it worked, the tests after this one need the tester back as it was.
if ($mPassword -eq "204") { $null = Invoke-StaffCli @("password", $TestUser) $TestPassword }
if ($mLock -eq "204") { $null = Invoke-StaffCli @("unlock", $TestUser) }
$testerStill = (Invoke-Login $TestUser $TestPassword -Direct).Status
Write-Host "member on the director: password=$mPassword lock=$mLock delete=$mDelete; promote=$mPromote add director=$mAdd; grant a right not had=$mGrant"
Write-Host "stronger group: add into it=$mStrongAdd move into it=$mStrongMove its member's password=$mStrongPassword; own group's account password=$mPlain; director signs in=$testerStill"
Write-Host "stronger group: take a right=$mRevoke rename=$mRename delete=$mRemoveGroup; own login hours=$mOwnHours; a right off its own group=$mOwnGroupRight"
$directorsSafe = $mPassword -eq "403" -and $mLock -eq "403" -and $mDelete -eq "403" -and $mPromote -eq "403" -and $mAdd -eq "403" -and
    $mGrant -eq "403" -and $mStrongAdd -eq "403" -and $mStrongMove -eq "403" -and $mStrongPassword -eq "403" -and $mRevoke -eq "403" -and $mRename -eq "403" -and $mRemoveGroup -eq "403" -and $mOwnHours -eq "409" -and $mOwnGroupRight -eq "204" -and $mPlain -eq "204" -and $testerStill -eq 200

# The member works on one page only: it gives no more, to itself or to others, and what it makes gets its page.
$memberId = Invoke-Psql "SELECT id FROM staff WHERE username = '$rightsUser'"
$plainId = Invoke-Psql "SELECT id FROM staff WHERE username = '$plainUser'"
$null = Invoke-Psql "UPDATE staff SET all_pages = false WHERE id IN ($memberId, $plainId); INSERT INTO staff_page_access (staff_id, channel_id) VALUES ($memberId, 'oa-test-001'), ($plainId, 'oa-test-001') ON CONFLICT DO NOTHING"
Start-Sleep -Seconds 6
$pSelfAll = Send-Json "PUT" "/staff/$rightsUser" '{"pageAccess":{"all":true,"channels":[]}}' $member.Token
$pOther = Send-Json "PUT" "/staff/$plainUser" '{"pageAccess":{"all":false,"channels":["oa-test-002"]}}' $member.Token
$pSame = Send-Json "PUT" "/staff/$plainUser" '{"pageAccess":{"all":false,"channels":["oa-test-001"]}}' $member.Token
$pWide = Send-Json "PUT" "/staff/$wideUser" '{"displayName":"R"}' $member.Token
$pAdd = Send-Json "POST" "/staff" "{""username"":""$run-q"",""displayName"":""Q"",""password"":""$Password"",""groupId"":$groupId}" $member.Token
$pNewPages = Invoke-Psql "SELECT s.all_pages::text || ':' || coalesce(string_agg(p.channel_id, ','), '') FROM staff s LEFT JOIN staff_page_access p ON p.staff_id = s.id WHERE s.username = '$run-q' GROUP BY s.all_pages"
Write-Host "one page: itself every page=$pSelfAll, another page to an account=$pOther, its own page=$pSame, an account on every page=$pWide; added=$pAdd with $pNewPages"
$pagesSafe = $pSelfAll -eq "403" -and $pOther -eq "403" -and $pSame -eq "204" -and $pWide -eq "403" -and $pAdd -eq "201" -and $pNewPages -eq "false:oa-test-001"

$checks = [ordered]@{
    "A closed without the cookie; webhooks, health, logout open" = ($allClosed -and $stillOpen)
    "B same answer when wrong, HttpOnly cookie when right"   = ($sameAnswer -and $goodCookie)
    "C logout, lock and new password end the session"        = $ended
    "D 10 wrong passwords block that username for a while"   = $throttled
    "E a note records who wrote it"                          = $byName
    "F socket: cookie and same host; answers ping; closed by a lock" = $socketChecks
    "G forged address ignored, other sites refused"          = $guarded
    "H Vietnamese password signs in; parallel guesses limited" = $limited
    "I wrong passwords through Next do not keep everyone out" = $notEveryone
    "J signing in again ends the old session; late logout clears the cookie" = $replaced
    "K staff page for directors only; login hours; delete" = $staffPage
    "L a right taken from a group is refused to its members" = $rightsWork
    "M staff.manage of another group cannot take over a director or a stronger group" = $directorsSafe
    "M staff.manage on some pages gives no more pages, to itself or others" = $pagesSafe
}
# The accounts of this run, so that they do not pile up on the staff page.
$null = Invoke-Psql "DELETE FROM login_events WHERE username LIKE '$run-%'; DELETE FROM staff WHERE username LIKE '$run-%'; DELETE FROM permission_groups WHERE name LIKE '$run-%'"
$pass = $true
foreach ($k in $checks.Keys) { Write-Host "$(if ($checks[$k]) { 'PASS' } else { 'FAIL' }) $k"; $pass = $pass -and $checks[$k] }
Write-Result "T35" $pass
