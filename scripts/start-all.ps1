# Start infra + API + worker + mock platform in the background (release build). Web UI: pnpm web
#   .\scripts\start-all.ps1            build, migrate, start
#   .\scripts\start-all.ps1 -NoBuild   skip cargo build
param([switch]$NoBuild)
. "$PSScriptRoot\lib.ps1"

Write-Step "docker compose up"
# via cmd: docker prints progress on stderr, which PowerShell 5.1 would render as red error records
Push-Location $Root; try { cmd /c "docker compose up -d --wait 2>&1" | Out-Host } finally { Pop-Location }
if ($LASTEXITCODE) { throw "docker compose up failed" }

Stop-Backend
Stop-Platform   # holds mtm-sim.exe open, the build would fail to replace it
if (-not $NoBuild) { Build-Release }

Write-Step "migrate"
& "$Bin\mtm-api.exe" migrate | Out-Null
if ($LASTEXITCODE) { throw "migrate failed" }

# Only the sticker picker needs them: no reason to stop without internet.
Write-Step "sticker pictures"
node "$PSScriptRoot\get-stickers.mjs"

Write-Step "start api + worker + mock platform"
$api = Start-Api
$worker = Start-Worker
Start-Platform @("--receipts-url", "$ApiUrl/webhooks/mock/receipts")
Wait-Ready
Write-Host "api pid=$($api.Id) worker pid=$($worker.Id)  ready at $ApiUrl  mock platform at $PlatformUrl  logs: $Logs"
