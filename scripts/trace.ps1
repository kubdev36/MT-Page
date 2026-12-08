# Show the full journey of one message, from logs (API + every worker log) and from the database.
#   .\scripts\trace.ps1 <trace_id>
#   .\scripts\trace.ps1 -MessageId t01-1208151614-000042
param([string]$TraceId, [string]$MessageId)
. "$PSScriptRoot\lib.ps1"
if (-not $TraceId -and -not $MessageId) { Write-Host "usage: trace.ps1 <trace_id> | -MessageId <external message id>"; exit 1 }

# Find the trace id from the message id if needed (webhook log has both).
if (-not $TraceId) {
    $hit = Get-Content "$Logs\api.out.log" | Select-String "`"message_id`":`"$MessageId`"" | Select-Object -First 1
    if (-not $hit) { Write-Host "message $MessageId not found in api log"; exit 1 }
    $TraceId = ($hit.Line | ConvertFrom-Json).trace_id
}

$files = @(Get-ChildItem $Logs -Filter "*.out.log" | Sort-Object Name)
$events = foreach ($f in $files) {
    foreach ($line in (Get-Content $f.FullName | Select-String -SimpleMatch $TraceId)) {
        try { $j = $line.Line | ConvertFrom-Json } catch { continue }
        $j | Add-Member -NotePropertyName file -NotePropertyValue $f.BaseName -Force
        $j
    }
}
# Batch lines carry batch_id, not trace_id: pull the batch this message belonged to.
$batchId = ($events | Where-Object { $_.batch_id -and $_.batch_id -ne "-" } | Select-Object -First 1).batch_id
if ($batchId) {
    $events += foreach ($f in $files) {
        foreach ($line in (Get-Content $f.FullName | Select-String -SimpleMatch "`"stage`":`"batch." | Select-String -SimpleMatch $batchId)) {
            $j = $line.Line | ConvertFrom-Json
            $j | Add-Member -NotePropertyName file -NotePropertyValue $f.BaseName -Force
            $j
        }
    }
}

Write-Step "Journey of trace_id=$TraceId (logs)"
$skip = "timestamp", "level", "stage", "file", "message", "trace_id"
$events | Sort-Object timestamp | ForEach-Object {
    $extra = ($_.PSObject.Properties | Where-Object { $skip -notcontains $_.Name } | ForEach-Object { "$($_.Name)=$($_.Value)" }) -join " "
    "{0}  {1,-14} {2,-26} {3}" -f ($_.timestamp.Substring(11, 12)), $_.file, $_.stage, $extra
} | Out-Host

$key = ($events | Where-Object message_key | Select-Object -First 1).message_key
if ($key) {
    Write-Step "Database state for $key"
    $ext = $key.Substring($key.IndexOf(":") + 1)
    Write-Host "queue job:"
    Invoke-Psql "SELECT 'id=' || id || ' status=' || status || ' attempts=' || attempts || '/' || max_attempts || ' done_at=' || coalesce(done_at::text, '-') || ' lock_by=' || coalesce(lock_by, '-') FROM apalis.jobs WHERE idempotency_key = '$key'" | Out-Host
    Write-Host "message + outbox:"
    Invoke-Psql "SELECT 'message id=' || m.id || ' conversation=' || m.conversation_id || ' received=' || m.received_at::time || ' persisted=' || m.persisted_at::time || ' (' || round(extract(epoch FROM m.persisted_at - m.received_at)::numeric * 1000) || ' ms)' || ' | outbox published=' || coalesce(o.published_at::time::text, 'NO') FROM messages m LEFT JOIN outbox_events o ON o.message_id = m.id WHERE m.external_message_id = '$ext'" | Out-Host
}
