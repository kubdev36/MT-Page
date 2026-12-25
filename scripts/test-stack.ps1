# The test stack: an API, a worker, a mock platform and (for the browser tests) a web app of their own, on a
# PostgreSQL and a Redis of their own (docker compose profile "test"), next to the main stack. The tests run here
# change settings, stop services and stop PostgreSQL or Redis without touching the data of the main stack, its
# settings or its programs. Binaries are built in backend/target/stack, so a running main stack does not lock them.
#   .\scripts\test-stack.ps1 start              build, new database, API :3101, platform :3102
#   .\scripts\test-stack.ps1 start -NoBuild     the same with the binaries already built
#   .\scripts\test-stack.ps1 run <script.ps1>   one test, e.g. tests\failure\t36-assignment.ps1
#   .\scripts\test-stack.ps1 run core|all       tests\run-all.ps1 -Only core|all
#   .\scripts\test-stack.ps1 e2e [spec ...]     browser tests, web app on http://localhost:3100
#   .\scripts\test-stack.ps1 stop
# Only the action is positional: the rest goes to $Rest, not to -Rate and the other options.
[CmdletBinding(PositionalBinding = $false)]
param([Parameter(Mandatory, Position = 0)][ValidateSet("start", "run", "e2e", "integration", "bench", "stop")][string]$Action,
      [switch]$NoBuild,
      [int]$Rate = 50, [string]$Duration = "5m", [int]$Agents = 100, [int]$Ws = 20,
      [Parameter(ValueFromRemainingArguments)][string[]]$Rest)

$root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$stackTarget = Join-Path $root "backend\target\stack"
$web = "http://localhost:3100"
$api = "http://127.0.0.1:3101"
$platform = "http://127.0.0.1:3102"
$settings = [ordered]@{
    # scripts/lib.ps1 and the tests.
    MTM_BIN = Join-Path $stackTarget "release"
    MTM_LOGS = Join-Path $root "backend\logs\stack"
    MTM_API = $api
    MTM_PLATFORM = $platform
    MTM_DB = "mtmpage_stack"
    MTM_PG = "mtmpage_test_pg"
    MTM_REDIS = "mtmpage_test_redis"
    # The API and the worker.
    DATABASE_URL = "postgres://poc:poc@127.0.0.1:55433/mtmpage_stack"
    REDIS_URL = "redis://127.0.0.1:56380"
    API_BIND = "127.0.0.1:3101"
    PLATFORM_URL = $platform
    ZALO_API_URL = $platform
    ZALO_OAUTH_URL = $platform
    FB_GRAPH_URL = $platform
    MEDIA_STORE = "local"
    MEDIA_DIR = "media-stack"
    MEDIA_ALLOWED_HOSTS = "127.0.0.1:3102"
    # Sockets come from the web app of this stack; 3000 too, as T35 opens them from there.
    WEB_ORIGINS = "$web,http://127.0.0.1:3100,http://localhost:3000,http://127.0.0.1:3000"
    # The browser tests and their web app (apps/web/playwright.config.ts, next.config.ts).
    MTM_WEB = $web
    MTM_API_URL = $api
    NEXT_PUBLIC_WS_URL = "ws://localhost:3101/ws"
    MTM_NEXT_DIR = ".next-test"
}
foreach ($k in $settings.Keys) { Set-Item "env:$k" $settings[$k] }
# Settings of the main stack left in this shell would mix the two.
foreach ($k in "PROCESSING_MODE", "FB_APP_ID", "FB_APP_SECRET", "FB_VERIFY_TOKEN", "CHANNEL_SECRET_KEY") {
    Remove-Item "env:$k" -ErrorAction SilentlyContinue
}
. "$PSScriptRoot\lib.ps1"

function Start-Infra {
    Push-Location $Root
    try { Invoke-Shell "docker compose --profile test up -d --wait postgres-test redis-test 2>&1" | Out-Host } finally { Pop-Location }
    if ($LASTEXITCODE) { throw "docker compose up (test) failed" }
}

switch ($Action) {
    "start" {
        Write-Step "test PostgreSQL and Redis"
        Start-Infra
        Stop-Backend; Stop-Platform; Start-Sleep -Milliseconds 500
        if (-not $NoBuild) {
            Write-Step "cargo build --release (backend/target/stack)"
            Push-Location $Backend
            try {
                $env:CARGO_TARGET_DIR = $stackTarget
                cargo build --release --workspace --locked -j 2
                if ($LASTEXITCODE) { throw "build failed" }
            } finally { Remove-Item env:CARGO_TARGET_DIR -ErrorAction SilentlyContinue; Pop-Location }
        }
        if (-not (Test-Path $ApiExe)) { throw "no ${ApiExe}: run start without -NoBuild" }
        Write-Step "new database $DbName"
        Invoke-Shell "docker exec $Pg psql -q -U poc -d postgres -c ""DROP DATABASE IF EXISTS $DbName WITH (FORCE)"" -c ""CREATE DATABASE $DbName"" 2>&1" | Out-Null
        if ($LASTEXITCODE) { throw "cannot make $DbName" }
        Invoke-Shell "docker exec $Redis redis-cli FLUSHALL 2>&1" | Out-Null
        $mediaTarget = [IO.Path]::GetFullPath((Join-Path $Backend $env:MEDIA_DIR))
        $expectedMedia = [IO.Path]::GetFullPath((Join-Path $root "backend\media-stack"))
        if ($mediaTarget -ne $expectedMedia) { throw "refusing to clear unexpected media path: $mediaTarget" }
        Remove-Item -LiteralPath $mediaTarget -Recurse -Force -ErrorAction SilentlyContinue
        Push-Location $Backend; try { & $ApiExe migrate | Out-Null } finally { Pop-Location }
        if ($LASTEXITCODE) { throw "migrate failed" }
        Write-Step "start api + worker + mock platform"
        Start-Api | Out-Null
        Start-Worker | Out-Null
        Start-Platform @("--receipts-url", "$ApiUrl/webhooks/mock/receipts")
        Wait-Ready
        Write-Host "test stack ready: API $ApiUrl, platform $PlatformUrl, database $DbName on $Pg, logs $Logs"
    }
    "run" {
        if (-not $Rest) { throw "run what? a test script, core or all" }
        $what = $Rest[0]
        if ($what -in "core", "all") {
            # A named parameter: splatting an array would pass "-Only" as a value.
            & (Join-Path $Root "tests\run-all.ps1") -Only $what
        } else {
            $testArgs = @($Rest | Select-Object -Skip 1)
            & (Resolve-Path $what).Path @testArgs
        }
        exit $LASTEXITCODE
    }
    "integration" {
        Start-Infra
        $env:TEST_DATABASE_URL = "postgres://poc:poc@127.0.0.1:55433/mtmpage_review_test"
        $env:REDIS_TEST_URL = "redis://127.0.0.1:56380/15"
        Push-Location $Backend
        try { cargo test --workspace --locked -j 2 -- --include-ignored } finally { Pop-Location }
        exit $LASTEXITCODE
    }
    "bench" {
        & (Join-Path $Root "tests\k6\run-mixed.ps1") -Rate $Rate -Duration $Duration -Agents $Agents -Ws $Ws
        exit $LASTEXITCODE
    }
    "e2e" {
        Push-Location $Root
        try { pnpm --filter mtm-web e2e @Rest } finally { Pop-Location }
        exit $LASTEXITCODE
    }
    "stop" {
        Stop-Backend; Stop-Platform
        Push-Location $Root
        try { Invoke-Shell "docker compose --profile test stop postgres-test redis-test 2>&1" | Out-Null } finally { Pop-Location }
        Write-Host "test stack stopped"
    }
}
