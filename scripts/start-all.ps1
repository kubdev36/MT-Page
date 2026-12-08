# Start infra + API + worker in the background (release build). Web UI: cd apps/web; pnpm dev
#   .\scripts\start-all.ps1            build, migrate, start
#   .\scripts\start-all.ps1 -NoBuild   skip cargo build
param([switch]$NoBuild)
. "$PSScriptRoot\lib.ps1"

Write-Step "docker compose up"
# via cmd: docker prints progress on stderr, which PowerShell 5.1 would render as red error records
Push-Location $Root; try { cmd /c "docker compose up -d --wait 2>&1" | Out-Host } finally { Pop-Location }
if ($LASTEXITCODE) { throw "docker compose up failed" }

Stop-Backend
if (-not $NoBuild) { Build-Release }

Write-Step "migrate"
& "$Bin\mtm-api.exe" migrate | Out-Null
if ($LASTEXITCODE) { throw "migrate failed" }

Write-Step "start api + worker"
$api = Start-Api
$worker = Start-Worker
Wait-Ready
Write-Host "api pid=$($api.Id) worker pid=$($worker.Id)  ready at $ApiUrl  logs: $Logs"
