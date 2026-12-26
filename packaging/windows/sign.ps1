# SPDX-License-Identifier: MIT OR Apache-2.0
# Copyright (c) 2026 hushmic

<#
.SYNOPSIS
  Signs programs with the command in HUSHMIC_SIGN and checks the result.
.DESCRIPTION
  HUSHMIC_SIGN is a command line that signs the file whose path is put after
  it, and puts a timestamp on it: a signature without one ends with the
  certificate. For example

    signtool sign /fd sha256 /td sha256 /tr <timestamp server> /sha1 <certificate>
    jsign --storetype <store> --storepass <secret> --tsaurl <timestamp server>

  build.ps1 signs hushmic.exe and the libraries NSIS puts into the setup with
  it, and has makensis call it for the uninstaller and the setup. Whatever
  Windows would not trust ends the build.
#>
param([Parameter(Mandatory)] [string[]]$Files)
. (Join-Path $PSScriptRoot 'common.ps1')

if (-not $env:HUSHMIC_SIGN) { throw 'HUSHMIC_SIGN is not set' }
foreach ($file in $Files) {
  $name = Split-Path $file -Leaf
  # The command may hold a password: only its own output is shown.
  $start = New-Object Diagnostics.ProcessStartInfo
  $start.FileName = $env:ComSpec
  $start.Arguments = '/d /s /c "{0} "{1}""' -f $env:HUSHMIC_SIGN, $file
  $start.UseShellExecute = $false
  $run = [Diagnostics.Process]::Start($start)
  $run.WaitForExit()
  if ($run.ExitCode -ne 0) { throw "signing $name ended with exit code $($run.ExitCode)" }

  $signature = Get-AuthenticodeSignature -LiteralPath $file
  if ($signature.Status -ne 'Valid') {
    throw "Windows does not trust the signature of ${name}: $($signature.StatusMessage)"
  }
  if (-not $signature.TimeStamperCertificate) { throw "the signature of $name has no timestamp" }
  Write-Host "  $name is signed: $($signature.SignerCertificate.Subject)"
}
