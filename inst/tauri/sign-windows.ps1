# Signs one file with the certificate file of a shinytauri build. The Tauri CLI
# runs this for the app, its DLLs and its installers.
#
# The environment gives SHINYTAURI_SIGN_CERTIFICATE, the path of the .pfx file,
# SHINYTAURI_SIGN_PASSWORD, SHINYTAURI_SIGN_TIMESTAMP_URL, and
# TAURI_WINDOWS_SIGNTOOL_PATH, the path of signtool.exe.
#
# signtool takes a password only as an argument, which other programs can read.
# So the certificate goes into the user's certificate store while signtool
# runs, and signtool gets its hash.
param([Parameter(Mandatory = $true)][string]$File)
$ErrorActionPreference = 'Stop'

$store = 'Cert:\CurrentUser\My'
$import = @{ FilePath = $env:SHINYTAURI_SIGN_CERTIFICATE; CertStoreLocation = $store }
if ($env:SHINYTAURI_SIGN_PASSWORD) {
  $import.Password = ConvertTo-SecureString $env:SHINYTAURI_SIGN_PASSWORD -AsPlainText -Force
}

$before = @(Get-ChildItem $store | ForEach-Object { $_.Thumbprint })
$imported = @(Import-PfxCertificate @import)
try {
  $certificate = $imported | Where-Object { $_.HasPrivateKey } | Select-Object -First 1
  if (-not $certificate) {
    throw 'The certificate file holds no private key.'
  }
  # A timestamp server can be busy, and an app has many files.
  foreach ($wait in 2, 10, 0) {
    & $env:TAURI_WINDOWS_SIGNTOOL_PATH sign /fd sha256 /sha1 $certificate.Thumbprint `
      /tr $env:SHINYTAURI_SIGN_TIMESTAMP_URL /td sha256 $File
    $status = $LASTEXITCODE
    if ($status -eq 0) { break }
    Start-Sleep -Seconds $wait
  }
} finally {
  # A certificate that the user already had there stays.
  foreach ($added in $imported) {
    if ($before -notcontains $added.Thumbprint) {
      Remove-Item -Path (Join-Path $store $added.Thumbprint) -DeleteKey
    }
  }
}
exit $status
