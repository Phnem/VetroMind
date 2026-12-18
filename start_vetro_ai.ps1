$ErrorActionPreference = "Stop"
$root = $PSScriptRoot
Push-Location (Join-Path $root "app-kmp")
try {
    & .\gradlew.bat :composeApp:run
    if ($LASTEXITCODE -ne 0) { throw "Vetro AI Desktop exited with code $LASTEXITCODE" }
} finally {
    Pop-Location
}
