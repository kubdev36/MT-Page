# Stop API + worker started by start-all.ps1 or the tests. Docker containers keep running.
. "$PSScriptRoot\lib.ps1"
Stop-Backend
Write-Host "api + worker stopped"
