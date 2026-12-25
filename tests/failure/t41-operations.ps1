# T41: operational diagnostics query the real schema, detect an API outage, and recover.
. "$PSScriptRoot\..\..\scripts\lib.ps1"
Wait-Ready
$env:OPS_API_URL = $ApiUrl
function Snapshot {
    Push-Location $Backend
    try { $lines = & $ApiExe ops check 2>&1; $script:checkExit = $LASTEXITCODE } finally { Pop-Location }
    $line = $lines | Where-Object { "$_" -match '"stage":"ops.snapshot"' } | Select-Object -Last 1
    if (-not $line) { throw "ops check returned no snapshot" }
    return ("$line" | ConvertFrom-Json)
}
try {
    $before = Snapshot
    $schemaOk = $null -ne $before.metrics -and $before.alerts -notcontains "database_unavailable"
    Stop-Ours mtm-api
    $down = Snapshot
    $detected = $checkExit -ne 0 -and $down.alerts -contains "api_unavailable"
} finally {
    Start-Api | Out-Null
    Wait-Ready
}
$after = Snapshot
$recovered = $after.alerts -notcontains "api_unavailable" -and $null -ne $after.metrics
Remove-Item env:OPS_API_URL -ErrorAction SilentlyContinue
Write-Host "schema=$schemaOk outage=$detected recovered=$recovered"
Write-Result "T41" ($schemaOk -and $detected -and $recovered)
