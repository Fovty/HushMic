# SPDX-License-Identifier: MIT OR Apache-2.0
# Copyright (c) 2026 hushmic

<#
.SYNOPSIS
  Builds the libopus that hushmic.exe links.
.DESCRIPTION
  A build with `--features hushmic/opus` reads Opus recordings and needs a
  static libopus. This builds it from the sources in the crate opusic-sys
  (cargo has checked them against Cargo.lock), with the static C runtime the
  program is built with, and tells the cargo runs that follow in the same
  PowerShell where it is:

    packaging\windows\libopus.ps1
    cargo test --features hushmic/opus

  It is built once and kept in .build-tools. Prints the version of libopus.
#>
. (Join-Path $PSScriptRoot 'common.ps1')

$metadata = Read-Program 'cargo' ('metadata --locked --format-version 1 ' +
  '--filter-platform x86_64-pc-windows-msvc --features hushmic/opus')
$crate = [regex]::Match($metadata, '"manifest_path":"([^"]*[\\/]opusic-sys-([0-9.]+))\\\\Cargo\.toml"')
if (-not $crate.Success) { throw 'cargo metadata does not list the crate opusic-sys' }
$source = Join-Path ($crate.Groups[1].Value -replace '\\\\', '\') 'opus'

$built = Join-Path $Tools "opusic-sys-$($crate.Groups[2].Value)"
$library = Join-Path $built 'lib\opus.lib'
if (-not (Test-Path $library)) {
  $cmake = Find-CMake
  if (-not $cmake) { throw 'cmake not found (it comes with Visual Studio''s C++ workload)' }
  Remove-Item $built -Recurse -Force -ErrorAction SilentlyContinue
  $build = Join-Path $built 'build'
  Invoke-Program $cmake @('-S', $source, '-B', $build, '-DOPUS_STATIC_RUNTIME=ON')
  Invoke-Program $cmake @('--build', $build, '--config', 'Release', '--target', 'opus', '--parallel')
  $made = Get-ChildItem $build -Recurse -Filter 'opus.lib' | Select-Object -First 1
  if (-not $made) { throw 'cmake built no opus.lib' }
  New-Item -ItemType Directory -Force (Split-Path $library) | Out-Null
  Move-Item $made.FullName $library
  Remove-Item $build -Recurse -Force
}
$env:OPUS_LIB_DIR = Split-Path $library
$env:OPUS_LIB_STATIC = 'true'
[regex]::Match([IO.File]::ReadAllText("$source\package_version"), '[0-9][0-9.]*').Value
