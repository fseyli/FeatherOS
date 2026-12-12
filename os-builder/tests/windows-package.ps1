# Intended for an ephemeral Windows Actions runner.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$version = $env:TAG.Substring(1)
$test = $env:REHEARSE -eq 'yes'
$secret = Join-Path $env:RUNNER_TEMP 'feather.pfx'
$cert = $null
try {
    if ($test) {
        $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject 'CN=Feather CI only' -CertStoreLocation Cert:\CurrentUser\My
    } else {
        if (!$env:PFX -or !$env:PFX_PASSWORD) { throw 'Missing Windows production signing credentials' }
        $password = ConvertTo-SecureString $env:PFX_PASSWORD -AsPlainText -Force
        [IO.File]::WriteAllBytes($secret, [Convert]::FromBase64String($env:PFX))
        $cert = Import-PfxCertificate -FilePath $secret -CertStoreLocation Cert:\CurrentUser\My -Password $password |
            Where-Object HasPrivateKey | Select-Object -First 1
        if (!$cert) { throw 'No signing key in supplied certificate' }
    }
    $env:PFX = $null
    $env:PFX_PASSWORD = $null
    $windows = @{certificateThumbprint=$cert.Thumbprint; digestAlgorithm='sha256'}
    if (!$test) { $windows.timestampUrl = 'http://timestamp.digicert.com' }
    $settings = @{bundle=@{windows=$windows}} | ConvertTo-Json -Depth 4 -Compress
    Push-Location windows-client
    try {
        npx tauri build --bundles nsis --config $settings
    } finally { Pop-Location }
    $setup = @(Get-ChildItem windows-client/src-tauri/target/release/bundle/nsis/*.exe)
    if ($setup.Count -ne 1) { throw 'Expected one Windows installer' }
    $sig = Get-AuthenticodeSignature $setup[0].FullName
    if ($sig.SignerCertificate.Thumbprint -ne $cert.Thumbprint -or (!$test -and $sig.Status -ne 'Valid')) {
        throw 'Windows signature verification failed'
    }
    New-Item -ItemType Directory -Path dist-release | Out-Null
    $candidate = Join-Path $PWD "dist-release/Feather_$($version)_x64-setup.exe"
    Copy-Item -LiteralPath $setup[0].FullName -Destination $candidate
} finally {
    if (Test-Path -LiteralPath $secret) { Remove-Item -LiteralPath $secret }
    if ($cert) { Remove-Item -LiteralPath "Cert:\CurrentUser\My\$($cert.Thumbprint)" }
}
gh release download --pattern 'Feather_*_x64-setup.exe' --dir previous
$previous = (Get-Item previous/*.exe).FullName
$dest = Join-Path $env:RUNNER_TEMP 'FeatherUpgrade'
# Compare the upgraded file with the actual signed NSIS payload, independently
# of any packaging-time changes to Cargo's output directory.
$payload = Join-Path $env:RUNNER_TEMP 'FeatherPayload'
$exe = 'feather-windows-client.exe'
7z e -y "-o$payload" $candidate -r $exe
$expected = Join-Path $payload $exe
$payloadSig = Get-AuthenticodeSignature -LiteralPath $expected
if ($payloadSig.SignerCertificate.Thumbprint -ne $sig.SignerCertificate.Thumbprint -or
    (!$test -and $payloadSig.Status -ne 'Valid')) {
    throw 'Packaged program signature verification failed'
}
$installed = Join-Path $dest $exe
$before = $null
foreach ($installer in @($previous, $candidate)) {
    $flags = if ($installer -eq $candidate) { '/S /UPDATE' } else { '/S' }
    $proc = Start-Process -WindowStyle Hidden -FilePath $installer -ArgumentList "$flags /D=$dest" -Wait -PassThru
    if ($proc.ExitCode -ne 0) { throw 'Silent installation failed' }
    if (!(Test-Path -LiteralPath $installed)) { throw 'Missing installed application' }
    $actual = (Get-FileHash -LiteralPath $installed).Hash
    $product = (Get-Item -LiteralPath $installed).VersionInfo.ProductVersion
    Write-Host "Installed $product with SHA-256 $actual"
    if ($installer -eq $previous) { $before = $actual }
}
$expectedHash = (Get-FileHash -LiteralPath $expected).Hash
if ($before -eq $actual -or $actual -ne $expectedHash -or $product -notin @($version, "$version.0")) {
    throw "Expected installed version $version and SHA-256 $expectedHash after upgrade"
}
