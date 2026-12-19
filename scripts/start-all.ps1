# Start infra + API + worker + mock platform in the background (release build). Web UI: pnpm web
#   .\scripts\start-all.ps1            build, migrate, start
#   .\scripts\start-all.ps1 -NoBuild   skip cargo build
#   .\scripts\start-all.ps1 -NoStickers   skip downloading the sticker pictures (CI: the tests do not need them)
param([switch]$NoBuild, [switch]$NoStickers)
. "$PSScriptRoot\lib.ps1"

Write-Step "docker compose up"
# via the shell: docker prints progress on stderr, which PowerShell 5.1 would render as red error records
Push-Location $Root; try { Invoke-Shell "docker compose up -d --wait 2>&1" | Out-Host } finally { Pop-Location }
if ($LASTEXITCODE) { throw "docker compose up failed" }

Stop-Backend
Stop-Platform   # holds mtm-sim open, the build would fail to replace it
if (-not $NoBuild) { Build-Release }

Write-Step "migrate"
& $ApiExe migrate | Out-Null
if ($LASTEXITCODE) { throw "migrate failed" }

# Only the sticker picker needs them: no reason to stop without internet.
if (-not $NoStickers) {
    Write-Step "sticker pictures"
    node (Join-Path $PSScriptRoot "get-stickers.mjs")
}

Write-Step "start api + worker + mock platform"
$api = Start-Api
$worker = Start-Worker
Start-Platform @("--receipts-url", "$ApiUrl/webhooks/mock/receipts")
Wait-Ready
Write-Host "api pid=$($api.Id) worker pid=$($worker.Id)  ready at $ApiUrl  mock platform at $PlatformUrl  logs: $Logs"
