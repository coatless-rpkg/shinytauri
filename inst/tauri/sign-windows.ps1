# Signs one file with the certificate file of a shinytauri build. The Tauri CLI
# runs this for the app, its DLLs and its installers.
#
# The environment gives SHINYTAURI_SIGN_CERTIFICATE, the path of the .pfx file,
# SHINYTAURI_SIGN_PASSWORD, SHINYTAURI_SIGN_TIMESTAMP_URL,
# SHINYTAURI_SIGN_DESCRIPTION, the app's name, and TAURI_WINDOWS_SIGNTOOL_PATH,
# the path of signtool.exe.
#
# signtool takes a password only as an argument, which other programs can read.
# So the certificate goes into the user's certificate store while signtool
# runs, and signtool gets its hash.
param([Parameter(Mandatory = $true)][string]$File)
# PowerShell 7 leaves its own modules on this path, also for R and Tauri when
# they were started from it, and Windows PowerShell cannot load them. Almost
# every command is in a module, so none can come before this line.
$env:PSModulePath = [IO.Path]::Combine($PSHOME, 'Modules')
$ErrorActionPreference = 'Stop'

$store = 'Cert:\CurrentUser\My'
$pfx = @{ FilePath = $env:SHINYTAURI_SIGN_CERTIFICATE }
if ($env:SHINYTAURI_SIGN_PASSWORD) {
  $pfx.Password = ConvertTo-SecureString $env:SHINYTAURI_SIGN_PASSWORD -AsPlainText -Force
}

# The file can also hold the certificates of those who issued the first one.
# The import adds them all, but returns only those with a private key.
$data = Get-PfxData @pfx
$inFile = @($data.EndEntityCertificates) + @($data.OtherCertificates) |
  ForEach-Object { $_.Thumbprint }
$before = @(Get-ChildItem $store | ForEach-Object { $_.Thumbprint })
try {
  $certificate = Import-PfxCertificate @pfx -CertStoreLocation $store |
    Where-Object { $_.HasPrivateKey } | Select-Object -First 1
  if (-not $certificate) {
    throw 'The certificate file holds no private key.'
  }
  # A timestamp server can be busy, and an app has many files.
  foreach ($wait in 2, 10, 0) {
    & $env:TAURI_WINDOWS_SIGNTOOL_PATH sign /fd sha256 /sha1 $certificate.Thumbprint `
      /d $env:SHINYTAURI_SIGN_DESCRIPTION `
      /tr $env:SHINYTAURI_SIGN_TIMESTAMP_URL /td sha256 $File
    $status = $LASTEXITCODE
    if ($status -eq 0) { break }
    Start-Sleep -Seconds $wait
  }
} finally {
  # A certificate that the user already had there stays, and so does one that
  # another program has added meanwhile.
  foreach ($found in @(Get-ChildItem $store)) {
    if ($inFile -contains $found.Thumbprint -and $before -notcontains $found.Thumbprint) {
      Remove-Item -Path "$store\$($found.Thumbprint)" -DeleteKey:$found.HasPrivateKey
    }
  }
}
exit $status
