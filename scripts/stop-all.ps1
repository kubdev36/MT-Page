# Stop API + worker + mock platform started by start-all.ps1 or the tests. Docker containers keep running.
. "$PSScriptRoot\lib.ps1"
Stop-Backend
Stop-Platform
Write-Host "api + worker + mock platform stopped"
