# Delete ALL test data (business tables + queue jobs). Schema stays. Requires -Yes.
#   .\scripts\reset-db.ps1 -Yes
param([switch]$Yes)
. "$PSScriptRoot\lib.ps1"
if (-not $Yes) { Write-Host "This deletes all messages, conversations and queue jobs. Re-run with -Yes."; exit 1 }

Invoke-Psql "TRUNCATE read_receipts, outbox_events, messages, conversations, customers RESTART IDENTITY CASCADE; DELETE FROM apalis.jobs; DELETE FROM apalis.workers;"
Remove-Item (Join-Path $Backend "media") -Recurse -Force -ErrorAction SilentlyContinue   # images, see MEDIA_DIR
Remove-Item (Join-Path $Backend "runs") -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "database reset (refresh the web UI)"
