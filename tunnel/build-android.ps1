# Builds libvetro_tunnel.so for Android and drops it where Gradle packages it.
# Needs: rustup targets aarch64-linux-android and x86_64-linux-android, and an Android NDK.
#   rustup target add aarch64-linux-android x86_64-linux-android
param(
    [string]$Ndk = (Get-ChildItem "$env:LOCALAPPDATA\Android\Sdk\ndk" -Directory | Sort-Object Name -Descending | Select-Object -First 1).FullName,
    [string]$TargetDir = "$PSScriptRoot\target"
)
$ErrorActionPreference = "Stop"
$bin = Join-Path $Ndk "toolchains\llvm\prebuilt\windows-x86_64\bin"
$jni = Join-Path $PSScriptRoot "..\app-kmp\composeApp\src\androidMain\jniLibs"
$env:CARGO_TARGET_DIR = $TargetDir
$env:AR_aarch64_linux_android = "$bin\llvm-ar.exe"
$env:AR_x86_64_linux_android = "$bin\llvm-ar.exe"

$abis = @(
    @{ Triple = "aarch64-linux-android"; Abi = "arm64-v8a" },
    @{ Triple = "x86_64-linux-android"; Abi = "x86_64" }
)
foreach ($t in $abis) {
    $clang = "$bin\$($t.Triple)24-clang.cmd"
    $var = $t.Triple.ToUpper().Replace("-", "_")
    Set-Item "env:CARGO_TARGET_${var}_LINKER" $clang
    Set-Item "env:CC_$($t.Triple.Replace('-', '_'))" $clang
    Push-Location $PSScriptRoot
    # cargo prints progress on stderr, which Windows PowerShell 5.1 would turn into a terminating error.
    $ErrorActionPreference = "Continue"
    try { cargo build --release --lib --target $t.Triple } finally { Pop-Location; $ErrorActionPreference = "Stop" }
    if ($LASTEXITCODE -ne 0) { throw "cargo failed for $($t.Triple)" }
    $dest = Join-Path $jni $t.Abi
    New-Item -ItemType Directory -Force $dest | Out-Null
    Copy-Item "$TargetDir\$($t.Triple)\release\libvetro_tunnel.so" $dest -Force
    Write-Host "$($t.Abi): $((Get-Item "$dest\libvetro_tunnel.so").Length) bytes"
}
