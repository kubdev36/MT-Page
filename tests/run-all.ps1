# Run every POC test in order. Assumes .\scripts\start-all.ps1 was run (API + worker up).
#   .\tests\run-all.ps1                 mode C, default (+ T12 read merge, T13 subscriber drop, T14 Redis down)
#   .\tests\run-all.ps1 -Mode batch     mode B (micro-batch only, no early display)
# Mode A (baseline) was removed (ADR-007).
param([ValidateSet("batch", "write-behind")][string]$Mode = "write-behind")
. "$PSScriptRoot\..\scripts\lib.ps1"

Set-Mode $Mode
$tests = @(
    "load\t01-unique-messages.ps1",
    "load\t07-duplicates-out-of-order.ps1",
    "failure\t02-kill-worker.ps1",
    "failure\t03-crash-after-commit.ps1",
    "failure\t04-postgres-down.ps1",
    "failure\t11-websocket-resync.ps1",
    "failure\t15-jobs-cleanup.ps1",
    "failure\t16-multi-worker.ps1",
    "failure\t17-outbox-cleanup.ps1",
    "failure\t18-replies-flaky-platform.ps1",
    "failure\t19-replies-crash-after-send.ps1",
    "failure\t20-replies-platform-down.ps1"
)
if ($Mode -eq "write-behind") {
    $tests += "failure\t12-read-merge-pending.ps1", "failure\t13-redis-subscriber-drop.ps1", "failure\t14-redis-down.ps1"
}
$results = foreach ($t in $tests) {
    & (Join-Path $PSScriptRoot $t)   # each test exits 0 on PASS, 1 on FAIL
    [pscustomobject]@{ Mode = $Mode; Test = $t; Result = if ($LASTEXITCODE -eq 0) { "PASS" } else { "FAIL" } }
}
Write-Step "Summary (mode=$Mode)"
$results | Format-Table -AutoSize | Out-Host
if ($results.Result -contains "FAIL") { exit 1 }
