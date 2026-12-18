# Connect one authorised Android device to the local Vetro Mind host over USB.
# No Wi-Fi listener or change to firewall rules is needed.
param([string]$Serial = "", [ValidateRange(1,65535)][int]$Port = 11435)
$ErrorActionPreference = "Stop"
$adb = (Get-Command adb.exe -ErrorAction SilentlyContinue).Source
if (-not $adb) { $adb = Join-Path $env:LOCALAPPDATA "Android\Sdk\platform-tools\adb.exe" }
if (-not (Test-Path -LiteralPath $adb)) { throw "Install Android SDK platform-tools." }
$devices = @(& $adb devices -l | Where-Object { $_ -match '^\S+\s+device\s+' } | ForEach-Object { ($_ -split '\s+')[0] })
if (-not $Serial) {
    if ($devices.Count -ne 1) { throw "Connect one authorised device or specify -Serial." }
    $Serial = $devices[0]
}
if ($Serial -notin $devices) { throw "Android device not authorised or offline." }
$health = Invoke-RestMethod -Uri "http://127.0.0.1:$Port/api/v1/health" -TimeoutSec 5
if ($health.service -ne "vetro-hostd" -or $health.status -ne "ok") {
    throw "Start Inference Host in Vetro Mind on this PC first."
}
$existing = & $adb -s $Serial reverse --list
if ($LASTEXITCODE) { throw "Cannot inspect USB mapping." }
if (-not ($existing -match " tcp:11435 tcp:$Port\s*$")) {
    & $adb -s $Serial reverse --no-rebind tcp:11435 "tcp:$Port"
    if ($LASTEXITCODE) { throw "Phone port 11435 is in use, or reverse forwarding is unavailable." }
}
Write-Output "Vetro Mind is ready. Enter usb in the Host URL field on the phone. Re-run this script after unplugging."
