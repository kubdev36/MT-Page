# A demo with its own database (mtmpage_demo), made again from scratch by every `start`. Other data is not touched.
# It takes the place of the main API and worker, so the web UI needs no change. Needs a release build.
#   .\scripts\demo.ps1 start                           new demo data, then http://localhost:3000
#   .\scripts\demo.ps1 say "<customer>" "<text>"       a customer writes now
#   .\scripts\demo.ps1 rush 20                         20 customers write at once
#   .\scripts\demo.ps1 worker-off | worker-on          kill the worker; start it again
#   .\scripts\demo.ps1 platform-off | platform-on      the messaging platform goes down; comes back
#   .\scripts\demo.ps1 stop                            then .\scripts\start-all.ps1 -NoBuild for the usual data
param([Parameter(Mandatory)][ValidateSet("start", "say", "rush", "worker-off", "worker-on", "platform-off", "platform-on", "stop")][string]$Action,
      [Parameter(ValueFromRemainingArguments)][string[]]$Rest)

$settings = @{
    MTM_DB = "mtmpage_demo"; DATABASE_URL = "postgres://poc:poc@127.0.0.1:55432/mtmpage_demo"; REDIS_URL = "redis://127.0.0.1:56379/1"
    MEDIA_STORE = "local"; MEDIA_DIR = "media-demo"; MEDIA_ALLOWED_HOSTS = "127.0.0.1:3002,127.0.0.1:3003"
}
$saved = @{}
foreach ($k in $settings.Keys) { $saved[$k] = [Environment]::GetEnvironmentVariable($k); Set-Item "env:$k" $settings[$k] }
. "$PSScriptRoot\lib.ps1"
$tool = "$PSScriptRoot\demo\demo.mjs"
$pidFile = Join-Path $Logs "demo-files.pid"

function Stop-Files {
    if (-not (Test-Path $pidFile)) { return }
    # The id may belong to another program by now.
    $p = Get-CimInstance Win32_Process -Filter "ProcessId = $([int](Get-Content $pidFile))" -ErrorAction SilentlyContinue
    if ($p -and $p.CommandLine -like "*demo.mjs*") { Stop-Process -Id $p.ProcessId -Force }
    Remove-Item $pidFile
}
function Start-DemoPlatform { Start-Platform @("--receipts-url", "$ApiUrl/webhooks/mock/receipts") }

try {
    switch ($Action) {
        "start" {
            Push-Location $Root; try { cmd /c "docker compose up -d --wait 2>&1" | Out-Null } finally { Pop-Location }
            if ($LASTEXITCODE) { throw "docker compose up failed" }
            Stop-Backend; Stop-Platform; Stop-Files; Start-Sleep 1
            Write-Step "new database $DbName"
            cmd /c "docker exec mtmpage_poc_pg psql -q -U poc -d postgres -c ""DROP DATABASE IF EXISTS $DbName WITH (FORCE)"" -c ""CREATE DATABASE $DbName"" 2>&1" | Out-Null
            if ($LASTEXITCODE) { throw "cannot create $DbName" }
            docker exec $Redis redis-cli -n 1 FLUSHDB | Out-Null
            Remove-Item (Join-Path $Backend "media-demo") -Recurse -Force -ErrorAction SilentlyContinue
            Push-Location $Backend; & "$Bin\mtm-api.exe" migrate | Out-Null; Pop-Location
            if ($LASTEXITCODE) { throw "migrate failed" }
            $files = Start-Process node -ArgumentList "`"$tool`" files" -WindowStyle Hidden -PassThru
            Set-Content $pidFile $files.Id
            Start-Api | Out-Null; Start-Worker | Out-Null; Start-DemoPlatform; Wait-Ready
            Write-Step "accounts"
            Push-Location $Backend; try { node $tool accounts "$Bin\mtm-api.exe" } finally { Pop-Location }
            if ($LASTEXITCODE) { throw "accounts failed" }
            Write-Step "conversations"
            node $tool seed
            if ($LASTEXITCODE) { throw "seed failed" }
            Write-Host "demo ready: http://localhost:3000 (web UI: pnpm web)"
        }
        "say" { node $tool say @Rest }
        "rush" { node $tool rush @Rest }
        "worker-off" { Stop-Worker; Write-Host "worker killed" }
        "worker-on" { Stop-Worker; Start-Worker | Out-Null; Write-Host "worker started" }
        "platform-off" { Stop-Platform; Write-Host "platform down" }
        "platform-on" { Start-DemoPlatform; Write-Host "platform up" }
        "stop" { Stop-Backend; Stop-Platform; Stop-Files; Write-Host "demo stopped; usual data: .\scripts\start-all.ps1 -NoBuild" }
    }
} finally {
    foreach ($k in $saved.Keys) { if ($null -eq $saved[$k]) { Remove-Item "env:$k" -ErrorAction SilentlyContinue } else { Set-Item "env:$k" $saved[$k] } }
}
