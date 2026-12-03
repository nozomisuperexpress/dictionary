# Makes a self-signed code signing certificate for the Windows builds.
# Run it once, on your own computer. It writes nothing into the repository.
#
# It creates, in the signing folder:
#   windows-codesign.pfx  the private key, protected by your password. Keep it secret.
#   windows-codesign.cer  the public certificate. Install this on PCs that should trust the app.

param(
    [string]$Folder = (Join-Path $env:USERPROFILE 'signing'),
    [string]$Name = 'takasky85',
    [int]$Years = 5
)

$ErrorActionPreference = 'Stop'

$pfx = Join-Path $Folder 'windows-codesign.pfx'
$cer = Join-Path $Folder 'windows-codesign.cer'
if (Test-Path $pfx) {
    throw "$pfx already exists. Keep using it, or move it away first if you really want a new certificate."
}

$password = Read-Host 'Choose a password for the certificate file' -AsSecureString
$again = Read-Host 'Type it again' -AsSecureString
$plain = [System.Net.NetworkCredential]::new('', $password).Password
if ($plain.Length -lt 8) { throw 'Use at least 8 characters.' }
if ($plain -cne [System.Net.NetworkCredential]::new('', $again).Password) { throw 'The passwords do not match.' }

New-Item -ItemType Directory -Force $Folder | Out-Null

# The empty 2.5.29.19 extension marks this as an ordinary certificate that
# cannot issue other certificates.
$cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject "CN=$Name" `
    -CertStoreLocation Cert:\CurrentUser\My -KeyAlgorithm RSA -KeyLength 3072 `
    -HashAlgorithm SHA256 -NotAfter (Get-Date).AddYears($Years) `
    -TextExtension '2.5.29.19={text}'

Export-PfxCertificate -Cert $cert -FilePath $pfx -Password $password | Out-Null
Export-Certificate -Cert $cert -FilePath $cer | Out-Null
# The .pfx file is now the only copy of the private key.
Remove-Item "Cert:\CurrentUser\My\$($cert.Thumbprint)" -DeleteKey

Set-Clipboard -Value ([Convert]::ToBase64String([IO.File]::ReadAllBytes($pfx)))

Write-Host ''
Write-Host "Created $pfx"
Write-Host "Created $cer"
Write-Host "Thumbprint: $($cert.Thumbprint)"
Write-Host ''
Write-Host 'The value for the GitHub secret WINDOWS_CERT_PFX_BASE64 is now on your clipboard.'
Write-Host 'The value for WINDOWS_CERT_PASSWORD is the password you just chose.'
