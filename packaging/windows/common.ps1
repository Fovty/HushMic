# SPDX-License-Identifier: MIT OR Apache-2.0
# Copyright (c) 2026 hushmic

# What the scripts in this folder share. Windows PowerShell 5.1 and
# PowerShell 7 both run them.
$ErrorActionPreference = 'Stop'
# a progress bar slows Invoke-WebRequest down many times over
$ProgressPreference = 'SilentlyContinue'

$Root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).ProviderPath
# downloaded tools and what is built once, kept between builds (git ignores it)
$Tools = Join-Path $Root '.build-tools'

function Write-Step([string]$Text) {
  Write-Host ''
  Write-Host "=== $Text ==="
}

# Runs a program and stops when it fails.
function Invoke-Program([string]$Program, [string[]]$Arguments) {
  & $Program @Arguments | Out-Host
  if ($LASTEXITCODE -ne 0) {
    throw "$(Split-Path $Program -Leaf) ended with exit code $LASTEXITCODE"
  }
}

# What a program prints, read as UTF-8 whatever the console is set to.
function Read-Program([string]$Program, [string]$Arguments) {
  $start = New-Object Diagnostics.ProcessStartInfo $Program, $Arguments
  $start.UseShellExecute = $false
  $start.RedirectStandardOutput = $true
  $start.StandardOutputEncoding = [Text.Encoding]::UTF8
  $start.WorkingDirectory = $Root
  $run = [Diagnostics.Process]::Start($start)
  $text = $run.StandardOutput.ReadToEnd()
  $run.WaitForExit()
  if ($run.ExitCode -ne 0) { throw "$Program ended with exit code $($run.ExitCode)" }
  $text
}

function Test-Sha256([string]$Path, [string]$Sha256) {
  (Test-Path -LiteralPath $Path) -and
    (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash -eq $Sha256
}

# The file $Path with this SHA-256: kept when it is there, else from the first
# address that serves it.
function Get-Pinned([string]$Path, [string]$Sha256, [string[]]$Addresses) {
  if (Test-Sha256 $Path $Sha256) { return }
  $name = Split-Path $Path -Leaf
  New-Item -ItemType Directory -Force (Split-Path $Path) | Out-Null
  $part = "$Path.part"
  foreach ($address in $Addresses) {
    Write-Host "  $name from $address"
    try {
      # some download sites answer a browser with a page instead of the file
      Invoke-WebRequest $address -OutFile $part -UseBasicParsing -UserAgent 'curl'
    } catch {
      Write-Host "  not available: $($_.Exception.Message)"
      continue
    }
    if (Test-Sha256 $part $Sha256) {
      Move-Item -LiteralPath $part $Path -Force
      return
    }
    Write-Host '  not the file it should be (SHA-256), ignored'
  }
  Remove-Item -LiteralPath $part -ErrorAction SilentlyContinue
  throw "no address served $name with the SHA-256 $Sha256"
}

# The newest Visual Studio with the C++ tools for x64, or nothing.
function Find-VisualStudio {
  $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
  if (Test-Path $vswhere) {
    & $vswhere -latest -products * -property installationPath `
      -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64
  }
}

# A program on PATH, else the first of these files that is there, or nothing.
function Find-Program([string]$Name, [string[]]$Places) {
  $found = Get-Command $Name -CommandType Application -ErrorAction SilentlyContinue |
    Select-Object -First 1
  if ($found) { return $found.Source }
  $Places | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
}

function Find-CMake {
  $vs = Find-VisualStudio
  $own = if ($vs) { Join-Path $vs 'Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin\cmake.exe' }
  Find-Program 'cmake.exe' $own
}
