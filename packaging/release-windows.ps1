# Runs on a fresh Windows Actions runner after xtask package.
param([string]$Compiler = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe")

$ErrorActionPreference = 'Stop'
$arguments = @("/DAppVersion=$env:VERSION")
$tool = $null
if ($env:WINDOWS_PFX_BASE64 -or $env:WINDOWS_PFX_PASSWORD) {
    if (!$env:WINDOWS_PFX_BASE64 -or !$env:WINDOWS_PFX_PASSWORD) {
        throw 'Set both WINDOWS_PFX_BASE64 and WINDOWS_PFX_PASSWORD for signing.'
    }
    $tool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" |
        Sort-Object FullName -Descending | Select-Object -First 1
    if (!$tool) { throw 'Could not locate signtool.exe in the Windows SDK.' }

    # Inno Setup logs the sign command, so pass only the public thumbprint.
    $pfx = Join-Path $env:RUNNER_TEMP 'keywave.pfx'
    try {
        $password = ConvertTo-SecureString -String $env:WINDOWS_PFX_PASSWORD -AsPlainText -Force
        [IO.File]::WriteAllBytes($pfx, [Convert]::FromBase64String($env:WINDOWS_PFX_BASE64))
        $cert = @(Import-PfxCertificate -FilePath $pfx -CertStoreLocation Cert:\CurrentUser\My -Password $password |
            Where-Object HasPrivateKey)
        if ($cert.Count -ne 1) { throw 'Expected one signing identity in the PFX.' }
    } finally {
        Remove-Item -LiteralPath $pfx -ErrorAction SilentlyContinue
        $env:WINDOWS_PFX_BASE64 = $env:WINDOWS_PFX_PASSWORD = $null
    }
    $arguments += '/DSignKeywave'
    $arguments += '/SKeywaveSigner=$q{0}$q sign /sha1 {1} /fd SHA256 /tr http://timestamp.digicert.com /td SHA256 $f' -f $tool.FullName, $cert[0].Thumbprint
} else {
    Write-Warning 'No Windows certificate configured. Producing unsigned executables.'
}

# The sign flag signs the source executable before it goes into the installer.
& $Compiler @arguments packaging/windows.iss
if ($LASTEXITCODE -ne 0) { throw 'Inno Setup compilation failed.' }
Copy-Item dist/Keywave-windows-x86_64-setup.exe release/
Copy-Item dist/Keywave.exe release/Keywave-windows-x86_64.exe
if ($tool) {
    foreach ($file in Get-ChildItem release/*.exe) {
        & $tool.FullName verify /pa $file.FullName
        if ($LASTEXITCODE -ne 0) { throw "Signature verification failed for $file." }
    }
}
