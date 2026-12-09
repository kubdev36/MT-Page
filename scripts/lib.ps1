# Shared helpers, dot-sourced by scripts/*.ps1 and tests/**/*.ps1:  . "$PSScriptRoot\..\scripts\lib.ps1"
# Uses release binaries: latency numbers from debug builds are meaningless.

# Not "Stop": in Windows PowerShell 5.1 any stderr line of a native tool (docker/cargo progress output)
# becomes a terminating error when output is redirected. Native failures are checked via $LASTEXITCODE.
$ErrorActionPreference = "Continue"
$Root    = Resolve-Path "$PSScriptRoot\.."
$Backend = Join-Path $Root "backend"
$Bin     = Join-Path $Backend "target\release"
$Logs    = Join-Path $Backend "logs"
$ApiUrl  = "http://127.0.0.1:3001"
$env:Path = "$env:USERPROFILE\.cargo\bin;" + $env:Path
New-Item -ItemType Directory -Force $Logs | Out-Null

function Write-Step($text) { Write-Host "`n==> $text" -ForegroundColor Cyan }

function Build-Release {
    Write-Step "cargo build --release"
    Push-Location $Backend
    try { cargo build --release --workspace; if ($LASTEXITCODE) { throw "build failed" } } finally { Pop-Location }
}

function Start-Api {
    Start-Process -FilePath "$Bin\mtm-api.exe" -ArgumentList serve -WorkingDirectory $Backend -WindowStyle Hidden `
        -RedirectStandardOutput "$Logs\api.out.log" -RedirectStandardError "$Logs\api.err.log" -PassThru
}

# $Tag separates log files when a test restarts the worker (worker.<tag>.out.log).
function Start-Worker([string]$Tag = "main", [hashtable]$Env = @{}) {
    foreach ($k in $Env.Keys) { Set-Item "env:$k" $Env[$k] }
    try {
        Start-Process -FilePath "$Bin\mtm-worker.exe" -WorkingDirectory $Backend -WindowStyle Hidden `
            -RedirectStandardOutput "$Logs\worker.$Tag.out.log" -RedirectStandardError "$Logs\worker.$Tag.err.log" -PassThru
    } finally {
        foreach ($k in $Env.Keys) { Remove-Item "env:$k" -ErrorAction SilentlyContinue }
    }
}

# Restart only the worker in a given processing mode (batch | write-behind; for write-behind the API must run it too, see Set-Mode). The mode is kept in
# $env:PROCESSING_MODE, so workers restarted later by a test (T02, T03) use the same mode.
function Restart-Worker([string]$Mode) {
    $env:PROCESSING_MODE = $Mode
    Get-Process mtm-worker -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Sleep -Milliseconds 500
    Start-Worker "main-$Mode" | Out-Null
    Start-Sleep 2
    Write-Host "worker restarted in mode=$Mode"
}

# Restart API + worker in a processing mode. Needed for write-behind (C): the API writes the pending
# cache and merges it into REST answers, so it must know the mode too (Restart-Worker alone is not enough).
function Set-Mode([string]$Mode) {
    $env:PROCESSING_MODE = $Mode
    Stop-Backend
    Start-Sleep -Milliseconds 500
    Start-Api | Out-Null
    Wait-Ready
    Start-Worker "main-$Mode" | Out-Null
    Start-Sleep 2
    Write-Host "api + worker restarted in mode=$Mode"
}

function Stop-Backend {
    Get-Process mtm-api, mtm-worker -ErrorAction SilentlyContinue | Stop-Process -Force
}

# Mock platform that receives agent replies (`mtm-sim platform`, ADR-009). Found by command line,
# so the `mtm-sim listen/send` processes of a test are never touched.
$PlatformUrl = "http://127.0.0.1:3002"

function Stop-Platform {
    Get-CimInstance Win32_Process -Filter "Name = 'mtm-sim.exe'" |
        Where-Object { $_.CommandLine -match '\splatform(\s|$)' } |
        ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
}

# Restart the mock platform; extra args e.g. @("--fail-rate", "0.3"). State (deliveries) starts empty.
function Start-Platform([string[]]$PlatformArgs = @()) {
    Stop-Platform
    Start-Sleep -Milliseconds 300
    Start-Process -FilePath "$Bin\mtm-sim.exe" -ArgumentList (@("platform") + $PlatformArgs) -WorkingDirectory $Backend `
        -WindowStyle Hidden -RedirectStandardOutput "$Logs\platform.out.log" -RedirectStandardError "$Logs\platform.err.log" | Out-Null
    $deadline = (Get-Date).AddSeconds(10)
    while ((Get-Date) -lt $deadline) {
        if ((curl.exe -s -o NUL -w "%{http_code}" "$PlatformUrl/health") -eq "200") { return }
        Start-Sleep -Milliseconds 200
    }
    throw "mock platform not up after 10 s (see $Logs\platform.err.log)"
}

# Change the platform's behaviour live, e.g. Set-Platform @{ down = $true } or @{ failRate = 0.3 }.
function Set-Platform([hashtable]$Behaviour) {
    Invoke-RestMethod -Method Post -Uri "$PlatformUrl/admin/config" -ContentType "application/json" -Body ($Behaviour | ConvertTo-Json) | Out-Null
}

function Wait-Ready([int]$Seconds = 30) {
    $deadline = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $deadline) {
        $code = curl.exe -s -o NUL -w "%{http_code}" "$ApiUrl/health/ready"
        if ($code -eq "200") { return }
        Start-Sleep -Milliseconds 500
    }
    throw "API not ready after $Seconds s (see $Logs\api.out.log)"
}

# Runs mtm-sim from backend/ (so runs/<id>/ lands in backend/runs). Returns $true when exit code is 0.
function Invoke-Sim([string[]]$SimArgs) {
    Push-Location $Backend
    try { & "$Bin\mtm-sim.exe" @SimArgs | Out-Host; return ($LASTEXITCODE -eq 0) } finally { Pop-Location }
}

function New-RunId([string]$Test) { "$Test-" + (Get-Date -Format "MMddHHmmss") }

function Invoke-Psql([string]$Sql) {
    docker exec mtmpage_poc_pg psql -U poc -d mtmpage -tAc $Sql
}

# Median of the numbers (NaN ignored); benchmarks report the median of -Repeat runs.
function Get-Median([double[]]$Values) {
    $s = @($Values | Where-Object { -not [double]::IsNaN($_) } | Sort-Object)
    if ($s.Count -eq 0) { return [double]::NaN }
    if ($s.Count % 2) { return $s[($s.Count - 1) / 2] }
    return ($s[$s.Count / 2 - 1] + $s[$s.Count / 2]) / 2
}

# Prints the verdict and ends the calling test script with exit code 0 (PASS) or 1 (FAIL).
function Write-Result([string]$Test, [bool]$Pass) {
    if ($Pass) { Write-Host "`n$Test PASS" -ForegroundColor Green } else { Write-Host "`n$Test FAIL" -ForegroundColor Red }
    exit [int](-not $Pass)
}
