# SPDX-License-Identifier: MIT OR Apache-2.0
# Copyright (c) 2026 hushmic

<#
.SYNOPSIS
  Fetches the noise models' weights to assets\models, by checksum.
.DESCRIPTION
  What scripts/setup-assets.sh does on Linux, as far as Windows needs it: only
  the native engine runs there, so neither the .onnx models nor ONNX Runtime
  come along. Where the weights come from and which they are is read from that
  script. Prints the paths of the files.
#>
. (Join-Path $PSScriptRoot 'common.ps1')

$assets = [IO.File]::ReadAllText((Join-Path $Root 'scripts\setup-assets.sh'))
$commit = [regex]::Match($assets, '(?m)^DPDFNET_NATIVE_COMMIT="([0-9a-f]{40})"').Groups[1].Value
$sums = [regex]::Match($assets, '(?s)WEIGHTS_SHA256=\(.*?\n\)').Value
$models = [regex]::Matches($sums, '\[(\w+)\]="([0-9a-f]{64})"')
$version = [regex]::Match([IO.File]::ReadAllText((Join-Path $Root 'Cargo.toml')), '(?m)^version = "([^"]+)"').Groups[1].Value
if (-not $commit -or -not $models.Count -or -not $version) {
  throw 'scripts/setup-assets.sh does not say where the weights come from the way this script reads it'
}
foreach ($model in $models) {
  $id = $model.Groups[1].Value
  $file = Join-Path $Root "assets\models\$id.weights.f32"
  Get-Pinned $file $model.Groups[2].Value @(
    "https://raw.githubusercontent.com/ceva-ip/DPDFNet/$commit/optimized_inference/models/$id/weights.f32"
    "https://github.com/Fovty/hushmic/releases/download/v$version/$id.weights.f32"
    "https://github.com/Fovty/hushmic/releases/latest/download/$id.weights.f32"
  )
  $file
}
