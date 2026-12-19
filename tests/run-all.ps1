# Run every POC test in order. Assumes .\scripts\start-all.ps1 was run (API + worker up).
#   .\tests\run-all.ps1
. "$PSScriptRoot\..\scripts\lib.ps1"

Restart-Backend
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
    "failure\t20-replies-platform-down.ps1",
    "failure\t21-worker-watchdog.ps1",
    "failure\t22-images.ps1",
    "failure\t23-replies-zalo.ps1",
    "failure\t24-files.ps1",
    "failure\t25-location.ps1",
    "failure\t26-link.ps1",
    "failure\t27-video.ps1",
    "failure\t28-voice.ps1",
    "failure\t29-quote.ps1",
    "failure\t30-receipts.ps1",
    "failure\t31-unsupported.ps1",
    "failure\t32-labels.ps1",
    "failure\t33-notes.ps1",
    "failure\t34-quick-messages.ps1",
    "failure\t35-login.ps1",
    "failure\t36-assignment.ps1",
    "failure\t12-read-merge-pending.ps1",
    "failure\t13-redis-subscriber-drop.ps1",
    "failure\t14-redis-down.ps1"
)
$results = foreach ($t in $tests) {
    & (Join-Path $PSScriptRoot $t)   # each test exits 0 on PASS, 1 on FAIL
    [pscustomobject]@{ Test = $t; Result = if ($LASTEXITCODE -eq 0) { "PASS" } else { "FAIL" } }
}
Write-Step "Summary"
$results | Format-Table -AutoSize | Out-Host
if ($results.Result -contains "FAIL") { exit 1 }
