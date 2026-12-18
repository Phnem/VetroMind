# Builds the same tools used by the Desktop chat. No ports, volumes or credentials.
$ErrorActionPreference = 'Stop'
$endpoint = docker context inspect --format '{{.Endpoints.docker.Host}}'
if ($LASTEXITCODE -ne 0 -or $endpoint -notmatch '^(npipe|unix)://') {
    throw 'Select a local Docker context with Linux containers.'
}
$engine = docker --host $endpoint info --format '{{.OSType}}'
if ($engine -ne 'linux') { throw 'Linux containers are required.' }
foreach ($image in @(
    'python@sha256:44cf1793efa7c7a476bb0f2cff81443f4a072c90c1cb127e2924933daa3e8c64',
    'searxng/searxng@sha256:dd79ab04f65f3a68b5fcf5530b6fb51958b2e1e965c9e771318571e600fcd5f2'
)) {
    docker --host $endpoint pull $image
    if ($LASTEXITCODE -ne 0) { throw "Cannot pull $image" }
}
$recipe = Join-Path $PSScriptRoot 'app-kmp/composeApp/src/desktopMain/resources/tools/Dockerfile'
Get-Content -LiteralPath $recipe -Raw | docker --host $endpoint build --tag vetro-mind-browser:0.12.2 -
if ($LASTEXITCODE -ne 0) { throw 'Browser Use build failed.' }
