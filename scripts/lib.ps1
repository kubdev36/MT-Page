# Shared helpers, dot-sourced by scripts and tests. Release binaries only: debug-build latency is meaningless.

# Not "Stop": in Windows PowerShell 5.1 any stderr line of a native tool (docker/cargo progress output)
# becomes a terminating error when output is redirected. Native failures are checked via $LASTEXITCODE.
$ErrorActionPreference = "Continue"
# Windows PowerShell 5.1 (the developer machines) or PowerShell 7 on Linux (CI). $IsWindows is not defined in 5.1.
$OnWindows = $PSVersionTable.PSEdition -eq "Desktop" -or $IsWindows
$Exe     = if ($OnWindows) { ".exe" } else { "" }
# Windows PowerShell has a `curl` alias for Invoke-WebRequest: the real one is curl.exe.
$Curl    = if ($OnWindows) { "curl.exe" } else { "curl" }
$NullOut = if ($OnWindows) { "NUL" } else { "/dev/null" }
$Root    = Resolve-Path (Join-Path $PSScriptRoot "..")
$Backend = Join-Path $Root "backend"
# MTM_* overrides let a test run against a second stack (other ports and database) next to the main one.
$Bin     = if ($env:MTM_BIN) { $env:MTM_BIN } else { Join-Path (Join-Path $Backend "target") "release" }
$Logs    = if ($env:MTM_LOGS) { $env:MTM_LOGS } else { Join-Path $Backend "logs" }
$ApiUrl  = if ($env:MTM_API) { $env:MTM_API } else { "http://127.0.0.1:3001" }
$DbName  = if ($env:MTM_DB) { $env:MTM_DB } else { "mtmpage" }
$Redis   = if ($env:MTM_REDIS) { $env:MTM_REDIS } else { "mtmpage_poc_redis" }
# The PostgreSQL container: T04 stops it, Invoke-Psql runs psql in it.
$Pg      = if ($env:MTM_PG) { $env:MTM_PG } else { "mtmpage_poc_pg" }
$ApiExe    = Join-Path $Bin "mtm-api$Exe"
$WorkerExe = Join-Path $Bin "mtm-worker$Exe"
$SimExe    = Join-Path $Bin "mtm-sim$Exe"
# Background programs get no console window on Windows; -WindowStyle does not exist elsewhere.
$Hidden  = if ($OnWindows) { @{ WindowStyle = "Hidden" } } else { @{} }
if ($OnWindows) { $env:Path = "$env:USERPROFILE\.cargo\bin;" + $env:Path }
# A PROCESSING_MODE left in this shell by an older script makes the API and worker refuse to start.
Remove-Item env:PROCESSING_MODE -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $Logs | Out-Null

function Write-Step($text) { Write-Host "`n==> $text" -ForegroundColor Cyan }

# Migrations, tried a few times: a PostgreSQL container that just made its data directory restarts once after its
# first start, and a connection made in between is reset. Throws with the last output when every try failed.
function Invoke-Migrate {
    Push-Location $Backend
    try {
        for ($try = 1; $try -le 5; $try++) {
            $out = & $ApiExe migrate 2>&1
            if (-not $LASTEXITCODE) { return }
            Start-Sleep -Seconds 2
        }
    } finally { Pop-Location }
    $out | Out-Host
    throw "migrate failed"
}

# A command line for the system shell, e.g. "docker start x 2>&1": cmd on Windows, where PowerShell 5.1 would turn
# the stderr lines of a native tool into red error records, sh elsewhere.
function Invoke-Shell([string]$Command) {
    if ($OnWindows) { cmd /c $Command } else { sh -c $Command }
}

# A program in the background, without a window; returns the process.
function Start-Hidden([string]$FilePath, [string]$ArgumentList) {
    Start-Process -FilePath $FilePath -ArgumentList $ArgumentList @Hidden -PassThru
}

function Build-Release {
    Write-Step "cargo build --release"
    Push-Location $Backend
    try { cargo build --release --workspace; if ($LASTEXITCODE) { throw "build failed" } } finally { Pop-Location }
}

function Start-Api([hashtable]$Env = @{}) {
    foreach ($k in $Env.Keys) { Set-Item "env:$k" $Env[$k] }
    try {
        Start-Process -FilePath $ApiExe -ArgumentList serve -WorkingDirectory $Backend @Hidden `
            -RedirectStandardOutput (Join-Path $Logs "api.out.log") -RedirectStandardError (Join-Path $Logs "api.err.log") -PassThru
    } finally {
        foreach ($k in $Env.Keys) { Remove-Item "env:$k" -ErrorAction SilentlyContinue }
    }
}

function Start-Worker([string]$Tag = "main", [hashtable]$Env = @{}) {
    foreach ($k in $Env.Keys) { Set-Item "env:$k" $Env[$k] }
    try {
        Start-Process -FilePath $WorkerExe -WorkingDirectory $Backend @Hidden `
            -RedirectStandardOutput (Join-Path $Logs "worker.$Tag.out.log") -RedirectStandardError (Join-Path $Logs "worker.$Tag.err.log") -PassThru
    } finally {
        foreach ($k in $Env.Keys) { Remove-Item "env:$k" -ErrorAction SilentlyContinue }
    }
}

# Only programs started from $Bin: a second stack (MTM_BIN) must not stop the main one.
function Stop-Ours([string[]]$Names) {
    Get-Process $Names -ErrorAction SilentlyContinue | Where-Object { $_.Path -and (Split-Path $_.Path) -eq (Resolve-Path $Bin).Path } |
        Stop-Process -Force -ErrorAction SilentlyContinue
}

function Stop-Worker { Stop-Ours mtm-worker }

function Restart-Worker {
    Stop-Worker
    Start-Sleep -Milliseconds 500
    Start-Worker "main" | Out-Null
    Start-Sleep 2
    Write-Host "worker restarted"
}

function Restart-Backend {
    Stop-Backend
    Start-Sleep -Milliseconds 500
    Start-Api | Out-Null
    Wait-Ready
    Start-Worker "main" | Out-Null
    Start-Sleep 2
    Write-Host "api + worker restarted"
}

function Stop-Backend {
    Stop-Ours mtm-api, mtm-worker
}

# Mock platform for agent replies. Only the one listening on our port is stopped: another stack may have its own,
# and a test's `mtm-sim listen/send` must survive.
$PlatformUrl = if ($env:MTM_PLATFORM) { $env:MTM_PLATFORM } else { "http://127.0.0.1:3002" }

function Stop-Platform {
    if ($OnWindows) {
        Get-NetTCPConnection -State Listen -LocalPort ([uri]$PlatformUrl).Port -ErrorAction SilentlyContinue |
            ForEach-Object { Get-Process -Id $_.OwningProcess -ErrorAction SilentlyContinue } |
            Where-Object { $_.Name -eq "mtm-sim" } | Stop-Process -Force -ErrorAction SilentlyContinue
    } else {
        # No Get-NetTCPConnection: find it by its command line, `mtm-sim platform --bind <host:port> ...`.
        $bind = "--bind $(([uri]$PlatformUrl).Authority)"
        Get-Process mtm-sim -ErrorAction SilentlyContinue |
            Where-Object { $_.CommandLine -like "* platform *" -and $_.CommandLine -like "*$bind*" } |
            Stop-Process -Force -ErrorAction SilentlyContinue
    }
}

# e.g. Start-Platform @("--fail-rate", "0.3"). Recorded deliveries start empty.
function Start-Platform([string[]]$PlatformArgs = @()) {
    Stop-Platform
    Start-Sleep -Milliseconds 300
    $errLog = Join-Path $Logs "platform.err.log"
    Start-Process -FilePath $SimExe -ArgumentList (@("platform", "--bind", ([uri]$PlatformUrl).Authority) + $PlatformArgs) -WorkingDirectory $Backend `
        @Hidden -RedirectStandardOutput (Join-Path $Logs "platform.out.log") -RedirectStandardError $errLog | Out-Null
    $deadline = (Get-Date).AddSeconds(10)
    while ((Get-Date) -lt $deadline) {
        if ((& $Curl -s -o $NullOut -w "%{http_code}" "$PlatformUrl/health") -eq "200") { return }
        Start-Sleep -Milliseconds 200
    }
    throw "mock platform not up after 10 s (see $errLog)"
}

# Live change, e.g. Set-Platform @{ down = $true } or @{ failRate = 0.3 }.
function Set-Platform([hashtable]$Behaviour) {
    Invoke-RestMethod -Method Post -Uri "$PlatformUrl/admin/config" -ContentType "application/json" -Body ($Behaviour | ConvertTo-Json) | Out-Null
}

function Wait-Ready([int]$Seconds = 30) {
    $deadline = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $deadline) {
        $code = & $Curl -s -o $NullOut -w "%{http_code}" "$ApiUrl/health/ready"
        if ($code -eq "200") { Connect-Api; return }
        Start-Sleep -Milliseconds 500
    }
    throw "API not ready after $Seconds s (see $(Join-Path $Logs 'api.out.log'))"
}

# Scripts and tests sign in like the web app does (ADR-027), all with this account.
$TestUser = "tester"
$TestPassword = "tester-password-1"

# Makes the account if it is not there, signs in, and makes every later call carry the cookie:
# Invoke-RestMethod and Invoke-WebRequest through $PSDefaultParameterValues, curl through
# CURL_HOME/.curlrc, mtm-sim through MTM_USER and MTM_PASSWORD.
function Connect-Api {
    Push-Location $Backend
    try {
        $env:MTM_STAFF_PASSWORD = $TestPassword
        & $ApiExe staff add $TestUser "Tester" --if-missing *> $null
        if ($LASTEXITCODE) { throw "cannot make the account $TestUser" }
        # Tests also manage staff (the staff settings page), which needs the director role.
        & $ApiExe staff role $TestUser director *> $null
        if ($LASTEXITCODE) { throw "cannot make $TestUser a director" }
    } finally { Remove-Item env:MTM_STAFF_PASSWORD -ErrorAction SilentlyContinue; Pop-Location }
    foreach ($c in "Invoke-RestMethod", "Invoke-WebRequest") { $global:PSDefaultParameterValues.Remove("${c}:WebSession") }
    $body = @{ username = $TestUser; password = $TestPassword } | ConvertTo-Json -Compress
    $null = Invoke-WebRequest -UseBasicParsing -Method Post "$ApiUrl/auth/login" -ContentType "application/json" -Body $body -SessionVariable session
    foreach ($c in "Invoke-RestMethod", "Invoke-WebRequest") { $global:PSDefaultParameterValues["${c}:WebSession"] = $session }
    $token = $session.Cookies.GetCookies($ApiUrl)["mtm_session"].Value
    if (-not $token) { throw "signed in, but no session cookie" }
    $curlHome = Join-Path ([IO.Path]::GetTempPath()) "mtm-curl-$PID"
    New-Item -ItemType Directory -Force $curlHome | Out-Null
    Set-Content -Encoding ascii (Join-Path $curlHome ".curlrc") "header = `"Cookie: mtm_session=$token`""
    $env:CURL_HOME = $curlHome
    $env:MTM_USER = $TestUser
    $env:MTM_PASSWORD = $TestPassword
}

# Runs from backend/ so runs/<id>/ lands in backend/runs.
function Invoke-Sim([string[]]$SimArgs) {
    Push-Location $Backend
    try { & $SimExe --api $ApiUrl @SimArgs | Out-Host; return ($LASTEXITCODE -eq 0) } finally { Pop-Location }
}

function New-RunId([string]$Test) { "$Test-" + (Get-Date -Format "MMddHHmmss") }

function Invoke-Psql([string]$Sql) {
    docker exec $Pg psql -U poc -d $DbName -tAc $Sql
}

# Plays the agent who looked on the platform: every reply part left "unknown" (a lost answer the history cannot settle,
# such as a photo) is marked as arrived, until none is sending or unknown. Returns how many times that was needed.
# Only for tests where the platform did keep each message whose answer it lost.
function Confirm-Unknown([string]$Like, [int]$Seconds) {
    $deadline = (Get-Date).AddSeconds($Seconds)
    $confirmed = 0
    while ((Get-Date) -lt $deadline) {
        $unknown = @(Invoke-Psql "SELECT id FROM messages WHERE external_message_id LIKE 'out-$Like' AND delivery_status = 'unknown'") | Where-Object { $_ }
        foreach ($id in $unknown) { Invoke-RestMethod -Method Post "$ApiUrl/messages/$id/confirm-sent" | Out-Null; $confirmed++ }
        if (-not $unknown -and [int](Invoke-Psql "SELECT count(*) FROM messages WHERE external_message_id LIKE 'out-$Like' AND delivery_status = 'sending'") -eq 0) { break }
        Start-Sleep 1
    }
    $confirmed
}

function Get-Median([double[]]$Values) {
    $s = @($Values | Where-Object { -not [double]::IsNaN($_) } | Sort-Object)
    if ($s.Count -eq 0) { return [double]::NaN }
    if ($s.Count % 2) { return $s[($s.Count - 1) / 2] }
    return ($s[$s.Count / 2 - 1] + $s[$s.Count / 2]) / 2
}

# Block until a background `mtm-sim listen` job has its WebSocket open. A fixed sleep is not enough:
# Start-Job alone takes ~1.5 s, and messages sent before the socket is open are never seen by it.
function Wait-Listener($Job, [int]$TimeoutSec = 30) {
    $deadline = (Get-Date).AddSeconds($TimeoutSec)
    while ((Get-Date) -lt $deadline) {
        if (@(Receive-Job $Job -Keep) -match "^listening on") { return }
        if ($Job.State -ne "Running") { break }
        Start-Sleep -Milliseconds 100
    }
    throw "WebSocket listener not ready after ${TimeoutSec}s (job state: $($Job.State))"
}

# Ends the calling test script: exit 0 (PASS) or 1 (FAIL).
function Write-Result([string]$Test, [bool]$Pass) {
    if ($Pass) { Write-Host "`n$Test PASS" -ForegroundColor Green } else { Write-Host "`n$Test FAIL" -ForegroundColor Red }
    exit [int](-not $Pass)
}
