# Run the POC tests in order. Assumes .\scripts\start-all.ps1 was run (API + worker up).
#   .\tests\run-all.ps1              every test (about 25 min)
#   .\tests\run-all.ps1 -Only core   the core set, run by CI on every push (about 9 min)
param([ValidateSet("all", "core")][string]$Only = "all")
. "$PSScriptRoot\..\scripts\lib.ps1"

$tests = @(
    "load/t01-unique-messages.ps1",
    "load/t07-duplicates-out-of-order.ps1",
    "failure/t02-kill-worker.ps1",
    "failure/t03-crash-after-commit.ps1",
    "failure/t04-postgres-down.ps1",
    "failure/t11-websocket-resync.ps1",
    "failure/t15-jobs-cleanup.ps1",
    "failure/t16-multi-worker.ps1",
    "failure/t17-outbox-cleanup.ps1",
    "failure/t18-replies-flaky-platform.ps1",
    "failure/t19-replies-crash-after-send.ps1",
    "failure/t20-replies-platform-down.ps1",
    "failure/t21-worker-watchdog.ps1",
    "failure/t22-images.ps1",
    "failure/t23-replies-zalo.ps1",
    "failure/t24-files.ps1",
    "failure/t25-location.ps1",
    "failure/t26-link.ps1",
    "failure/t27-video.ps1",
    "failure/t28-voice.ps1",
    "failure/t29-quote.ps1",
    "failure/t30-receipts.ps1",
    "failure/t31-unsupported.ps1",
    "failure/t32-labels.ps1",
    "failure/t33-notes.ps1",
    "failure/t34-quick-messages.ps1",
    "failure/t35-login.ps1",
    "failure/t36-assignment.ps1",
    "failure/t37-connected-page.ps1",
    "failure/t38-zalo-webhook.ps1",
    "failure/t39-token-renewal.ps1",
    "failure/t40-messenger.ps1",
    "failure/t41-operations.ps1",
    "failure/t42-dlq-replay.ps1",
    "failure/t43-echo-wait.ps1",
    "failure/t44-visibility-reads.ps1",
    # Last: they stop Redis or cut its connections.
    "failure/t12-read-merge-pending.ps1",
    "failure/t13-redis-subscriber-drop.ps1",
    "failure/t14-redis-down.ps1"
)

# One test per main promise, in the order above: nothing lost or doubled when receiving (T01, T07), when the worker
# dies (T02), when PostgreSQL or Redis goes down (T04, T14); replies through a flaky, crashing or absent platform
# (T18, T19, T20); files and voice both ways (T24, T28: T22 and T23 cover the same paths but take 4-5 min each);
# receipts (T30), labels (T32), login and permissions (T35), conversation assignment (T36), Zalo's webhook (T38), Messenger (T40).
$core = "t01", "t07", "t02", "t04", "t18", "t19", "t20", "t24", "t28", "t30", "t32", "t35", "t36", "t38", "t40", "t14"
if ($Only -eq "core") {
    $tests = @($tests | Where-Object { $core -contains (Split-Path $_ -Leaf).Substring(0, 3) })
}

Restart-Backend
$results = foreach ($t in $tests) {
    # Each test exits 0 on PASS, 1 on FAIL. One that throws is a FAIL too, and the next ones still run.
    try { & (Join-Path $PSScriptRoot $t); $code = $LASTEXITCODE }
    catch { Write-Host "$t threw: $_" -ForegroundColor Red; $code = 1 }
    [pscustomobject]@{ Test = $t; Result = if ($code -eq 0) { "PASS" } else { "FAIL" } }
}
Write-Step "Summary"
$results | Format-Table -AutoSize | Out-Host
if ($results.Result -contains "FAIL") { exit 1 }
