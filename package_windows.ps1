# Run after :composeApp:packageMsi and :composeApp:assembleRelease.
$ErrorActionPreference = 'Stop'
$build = Join-Path $PSScriptRoot 'app-kmp\composeApp\build'
$out = Join-Path $PSScriptRoot 'app-kmp\build\release-081'
New-Item -ItemType Directory -Force -Path $out | Out-Null
$base = Join-Path $out 'Vetro-Mind-0.8.1-Alpha'
$msi = "$base-windows.msi"
$exe = "$base-windows-setup.exe"
Copy-Item -LiteralPath "$build\compose\binaries\main\msi\Vetro Mind-0.8.1.msi" -Destination $msi -Force
Copy-Item -LiteralPath "$build\outputs\apk\release\composeApp-release.apk" -Destination "$base-android-signed.apk" -Force

# Use the WiX ExitDialog already present in the jpackage MSI. This also serves the in-app updater.
function Set-ExitDialog([string]$file) {
    $wi = New-Object -ComObject WindowsInstaller.Installer
    $db = $wi.OpenDatabase($file, 1)
    function Invoke-MsiStatement([string]$statement) {
        $view = $db.OpenView($statement)
        try { $view.Execute() } finally { $view.Close(); [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($view) }
    }
    $view = $db.OpenView('SELECT File, FileName FROM File')
    $view.Execute()
    $id = $null
    while ($row = $view.Fetch()) {
        if (($row.StringData(2) -split '\|')[-1] -eq 'Vetro Mind.exe') { $id = $row.StringData(1) }
    }
    $view.Close()
    [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($view)
    if ($id -notmatch '^file[a-z0-9]+$') { throw 'Missing desktop launcher in MSI' }
    Invoke-MsiStatement "INSERT INTO Property (Property, Value) VALUES ('WIXUI_EXITDIALOGOPTIONALCHECKBOXTEXT', 'Open Vetro Mind after installation')"
    Invoke-MsiStatement "INSERT INTO Property (Property, Value) VALUES ('WIXUI_EXITDIALOGOPTIONALCHECKBOX', '1')"
    # 18 = installed executable, 192 = do not wait for application exit.
    Invoke-MsiStatement "INSERT INTO CustomAction (Action, Type, Source) VALUES ('OpenVetroMind', 210, '$id')"
    Invoke-MsiStatement "INSERT INTO ControlEvent (Dialog_, Control_, Event, Argument, Condition, Ordering) VALUES ('ExitDialog','Finish','DoAction','OpenVetroMind','WIXUI_EXITDIALOGOPTIONALCHECKBOX = 1 AND NOT Installed',1)"
    $db.Commit()
    [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($db)
    [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($wi)
}
Set-ExitDialog $msi
[GC]::Collect()
[GC]::WaitForPendingFinalizers()
$compiler = Join-Path $env:SystemRoot 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
& $compiler /nologo /target:winexe /platform:x64 /optimize+ /codepage:65001 "/out:$exe" "/resource:$msi,VetroMind.msi" "$PSScriptRoot\tools\WindowsSetup.cs"
if ($LASTEXITCODE) { throw 'Setup compiler failed' }
$assets = @($exe, $msi, "$base-android-signed.apk")
$assets | ForEach-Object {
    $hash = (Get-FileHash -LiteralPath $_ -Algorithm SHA256).Hash.ToLowerInvariant()
    "$hash  $([IO.Path]::GetFileName($_))"
} | Set-Content -LiteralPath "$out\SHA256SUMS.txt" -Encoding ascii
Get-Content -LiteralPath "$out\SHA256SUMS.txt"
