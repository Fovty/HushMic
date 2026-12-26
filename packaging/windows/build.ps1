# SPDX-License-Identifier: MIT OR Apache-2.0
# Copyright (c) 2026 hushmic

<#
.SYNOPSIS
  Builds HushMic for Windows: the setup and the portable zip.
.DESCRIPTION
  From a clean checkout to the finished files, the same way on every
  computer. In dist\windows:

    hushmic-<version>-windows-x64-setup.exe   the setup
    hushmic-windows-x64-setup.exe             the same file, for links without a version
    hushmic-<version>-windows-x64.zip         the program folder, for use without a setup
    sha256sums.txt                            their checksums

  and what is not published: hushmic-<version>-windows-x64.pdb (the names and
  lines a crash note needs; keep it with the release), HushMic\ (the program
  folder) and work\ (what the setup was made from).

  Needed: Rust for x86_64-pc-windows-msvc, Visual Studio's C++ tools with a
  Windows SDK, and LLVM's clang for the noise engine. The script says which
  one is missing. The model weights and NSIS it fetches itself, by checksum.

  With HUSHMIC_SIGN set the program, the setup, its libraries and the
  uninstaller are signed (sign.ps1); without it nothing is.
.PARAMETER VbCable
  VB-CABLE's package as VB-Audio publishes it (VBCABLE_Driver_Pack46.zip, or
  its unpacked files), to go into drivers\vbcable: HushMic then starts its
  setup from there instead of opening the download page. Only with VB-Audio's
  consent.
.PARAMETER ForTests
  Also makes what the tests need, in work\: old-setup.exe, a setup that says
  it is version 0.0.1-rc.1 and has files this one does not have (test-setup.ps1
  updates it); wav-mic.exe, a USB microphone that plays noisy.wav.
.PARAMETER SetupOnly
  Takes hushmic.exe as the last build left it: for work on the setup.
#>
param([string]$VbCable, [switch]$ForTests, [switch]$SetupOnly)
. (Join-Path $PSScriptRoot 'common.ps1')
$started = Get-Date
$Target = 'x86_64-pc-windows-msvc'

# The official zip: the checksum is of the file SourceForge has under this
# name, whose MD5 its file list gives.
$NsisVersion = '3.13'
$NsisSha256 = 'ba63dffc4410ee89193e1cb5a41989991bd77c61068da17e3156d136b7b0b3d8'
$NsisAddresses = @(
  "https://downloads.sourceforge.net/project/nsis/NSIS%203/$NsisVersion/nsis-$NsisVersion.zip"
  "https://prdownloads.sourceforge.net/nsis/nsis-$NsisVersion.zip"
)

# ---------------------------------------------------------------------------
Write-Step 'Tools'
# ---------------------------------------------------------------------------
$missing = @()
$rust = ''
if (Find-Program 'cargo.exe') {
  $rust = [regex]::Match((Read-Program 'rustc' '-vV'), '(?m)^host: (\S+)').Groups[1].Value
}
if ($rust -ne $Target) { $missing += "Rust for $Target (https://rustup.rs)" }
$vs = Find-VisualStudio
if (-not $vs) {
  $missing += 'Visual Studio or its Build Tools, with "Desktop development with C++"'
}
$kits = 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows Kits\Installed Roots'
$sdk = (Get-ItemProperty $kits -ErrorAction SilentlyContinue).KitsRoot10
if (-not ($sdk -and (Get-ChildItem "$sdk\bin\10.*\x64\rc.exe" -ErrorAction SilentlyContinue))) {
  $missing += 'a Windows SDK (a part of "Desktop development with C++")'
}
if (-not (Find-CMake)) { $missing += 'CMake (a part of "Desktop development with C++")' }
if (-not (Find-Program 'clang.exe' "$env:ProgramFiles\LLVM\bin\clang.exe")) {
  $missing += 'LLVM''s clang (https://releases.llvm.org, or: winget install LLVM.LLVM)'
}
if ($missing) { throw "this computer lacks:`n  - $($missing -join "`n  - ")" }

$metadata = Read-Program 'cargo' 'metadata --locked --no-deps --format-version 1' | ConvertFrom-Json
$version = ($metadata.packages | Where-Object name -eq 'hushmic').version
$release = Join-Path $metadata.target_directory 'release'
$name = "hushmic-$version-windows-x64"
Write-Host "HushMic $version, $(Read-Program 'rustc' '-V')"

$dist = Join-Path $Root 'dist\windows'
$stage = Join-Path $dist 'HushMic'
$work = Join-Path $dist 'work'
if (Test-Path $dist) { Remove-Item $dist -Recurse -Force }
New-Item -ItemType Directory -Force $stage, $work | Out-Null

# ---------------------------------------------------------------------------
Write-Step 'Model weights'
# ---------------------------------------------------------------------------
$weights = & (Join-Path $PSScriptRoot 'weights.ps1')
$weights | ForEach-Object { Write-Host "  $(Split-Path $_ -Leaf)" }

# ---------------------------------------------------------------------------
Write-Step 'hushmic.exe'
# ---------------------------------------------------------------------------
$exe = Join-Path $release 'hushmic.exe'
$licenses = Join-Path $release 'examples\licenses.exe'
$opus = & (Join-Path $PSScriptRoot 'libopus.ps1')
if (-not $SetupOnly) {
  # RUSTFLAGS would replace .cargo/config.toml's, and with them the static
  # C runtime
  Remove-Item env:RUSTFLAGS, env:CARGO_ENCODED_RUSTFLAGS -ErrorAction SilentlyContinue
  # The symbols are a file of their own on Windows: made here, kept apart.
  $env:CARGO_PROFILE_RELEASE_STRIP = 'none'
  $env:CARGO_PROFILE_RELEASE_DEBUG = 'line-tables-only'
  $build = 'build', '--release', '--locked', '--features', 'hushmic/opus',
    '-p', 'hushmic', '--bin', 'hushmic', '--example', 'licenses'
  if ($ForTests) { $build += '-p', 'hushmic-usbmic', '--example', 'wav-mic', '--example', 'to-wav' }
  Invoke-Program 'cargo' $build
}
$is = (Get-Item $exe).VersionInfo.ProductVersion
if ($is -ne $version) { throw "$exe says it is version $is, not $version" }

# It must run on a Windows that has nothing but itself: no C++ runtime, no
# library of ours beside it.
$msvc = Get-Content "$vs\VC\Auxiliary\Build\Microsoft.VCToolsVersion.default.txt" | Select-Object -First 1
$dumpbin = "$vs\VC\Tools\MSVC\$($msvc.Trim())\bin\Hostx64\x64\dumpbin.exe"
$libraries = [regex]::Matches((Read-Program $dumpbin "/nologo /dependents `"$exe`""), '(?m)^\s+(\S+\.dll)\s*$') |
  ForEach-Object { $_.Groups[1].Value }
if (-not $libraries) { throw 'dumpbin lists no libraries' }
$foreign = $libraries | Where-Object {
  $_ -match '^(vcruntime|msvc|concrt|vcomp|ucrtbase|api-ms-win-crt)' -or
  ($_ -notmatch '^(api|ext)-ms-' -and -not (Test-Path "$env:SystemRoot\System32\$_"))
}
if ($foreign) { throw "hushmic.exe needs libraries that not every Windows has: $($foreign -join ', ')" }
Write-Host "It needs only Windows' own libraries ($($libraries.Count))."

# ---------------------------------------------------------------------------
Write-Step 'Program folder'
# ---------------------------------------------------------------------------
Copy-Item $exe $stage
New-Item -ItemType Directory "$stage\models", "$stage\licenses", "$stage\drivers\usbip-win2" | Out-Null
$weights | ForEach-Object { Copy-Item $_ "$stage\models" }

foreach ($license in 'LICENSE-MIT', 'LICENSE-APACHE') {
  Copy-Item (Join-Path $Root $license) "$stage\licenses\$license.txt"
}
$list = Read-Program $licenses ''
if ($list -notmatch "Opus $([regex]::Escape($opus)) ") {
  throw "hushmic.exe links libopus ${opus}: ui/licenses.rs names another version"
}
[IO.File]::WriteAllText("$stage\licenses\THIRD-PARTY.txt", $list)

# The USB microphone's driver, exactly as its checksums say.
$driver = Join-Path $PSScriptRoot 'usbip-win2'
foreach ($line in [IO.File]::ReadAllLines("$driver\SHA256SUMS")) {
  $sum, $file = $line -split '\s+', 2
  if (-not (Test-Sha256 "$driver\$file" $sum)) { throw "$driver\$file is not the file in SHA256SUMS" }
  Copy-Item "$driver\$file" "$stage\drivers\usbip-win2"
}
Copy-Item "$driver\SHA256SUMS", "$driver\LICENSE.txt" "$stage\drivers\usbip-win2"

if ($VbCable) {
  $cable = "$stage\drivers\vbcable"
  New-Item -ItemType Directory $cable | Out-Null
  if (Test-Path $VbCable -PathType Container) {
    Copy-Item "$VbCable\*" $cable -Recurse
  } else {
    Invoke-Program "$env:SystemRoot\System32\tar.exe" @('-x', '-f', $VbCable, '-C', $cable)
  }
  # The program takes these files and no others: it has the list.
  $list = [IO.File]::ReadAllText((Join-Path $Root 'crates\hushmic-live\src\package.rs'))
  $known = [regex]::Matches($list, '(?m)^[0-9a-f]{64}  .+$') | ForEach-Object { $_.Value.Trim() }
  $given = Get-ChildItem $cable -Recurse -File | ForEach-Object {
    '{0}  {1}' -f (Get-FileHash $_.FullName).Hash.ToLowerInvariant(), $_.FullName.Substring($cable.Length + 1)
  }
  $other = Compare-Object @($known) @($given)
  if ($other) { throw "$VbCable is not the package HushMic knows: $($other.InputObject -join ', ')" }
  Write-Host "  with VB-CABLE, $(@($given).Count) files as VB-Audio published them"
}

if ($env:HUSHMIC_SIGN) { & (Join-Path $PSScriptRoot 'sign.ps1') "$stage\hushmic.exe" }

$files = Get-ChildItem $stage -Recurse -File |
  ForEach-Object { $_.FullName.Substring($stage.Length + 1) } | Sort-Object
$files | ForEach-Object { '  {0,12:N0}  {1}' -f (Get-Item "$stage\$_").Length, $_ | Write-Host }

# ---------------------------------------------------------------------------
Write-Step 'Setup'
# ---------------------------------------------------------------------------
$nsis = Join-Path $Tools "nsis-$NsisVersion"
if (-not (Test-Path "$nsis\makensis.exe")) {
  $zip = Join-Path $Tools "nsis-$NsisVersion.zip"
  Get-Pinned $zip $NsisSha256 $NsisAddresses
  Invoke-Program "$env:SystemRoot\System32\tar.exe" @('-x', '-f', $zip, '-C', $Tools)
}
& (Join-Path $PSScriptRoot 'setup-texts.ps1') -Path "$work\texts.nsh"

# The picture on the last page: the app's icon on the window's dark ground.
# The setup draws it in its size (DrawSide in hushmic.nsi). Of the icon's
# light rim, two pixels wide, only white dots at the corners were left there.
# So this draws the tile from inside the rim.
function New-SidePicture([string]$Path) {
  Add-Type -AssemblyName System.Drawing
  $icon = [Drawing.Image]::FromFile((Join-Path $Root 'packaging\tray\hicolor\512x512\apps\hushmic.png'))
  $tile = New-Object Drawing.Bitmap 512, 512
  $edge = New-Object Drawing.Drawing2D.GraphicsPath
  $edge.AddArc(22, 22, 208, 208, 180, 90)
  $edge.AddArc(282, 22, 208, 208, 270, 90)
  $edge.AddArc(282, 282, 208, 208, 0, 90)
  $edge.AddArc(22, 282, 208, 208, 90, 90)
  $edge.CloseFigure()
  $brush = New-Object Drawing.TextureBrush $icon
  $picture = New-Object Drawing.Bitmap $SideIcon, $SideIcon, ([Drawing.Imaging.PixelFormat]::Format24bppRgb)
  $inner = [Drawing.Graphics]::FromImage($tile)
  $graphics = [Drawing.Graphics]::FromImage($picture)
  try {
    # a brush draws by the dots per inch of its picture: both the same
    $tile.SetResolution($icon.HorizontalResolution, $icon.VerticalResolution)
    $inner.SmoothingMode = 'AntiAlias'
    $inner.PixelOffsetMode = 'HighQuality'
    $inner.FillPath($brush, $edge)
    $graphics.Clear([Drawing.Color]::FromArgb(0x0a, 0x0c, 0x0d))
    $graphics.InterpolationMode = 'HighQualityBicubic'
    $graphics.PixelOffsetMode = 'HighQuality'
    $graphics.DrawImage($tile, 0, 0, $SideIcon, $SideIcon)
    $picture.Save($Path, [Drawing.Imaging.ImageFormat]::Bmp)
  } finally {
    $inner, $graphics, $brush, $edge, $tile, $picture, $icon | ForEach-Object { $_.Dispose() }
  }
}
$SideIcon = 512 # pixels: enough for every scale up to 400 %
New-SidePicture "$work\side.bmp"

# The setup unpacks NSIS' own libraries into a temporary folder and loads them
# there: they need the signature as much as the program.
if ($env:HUSHMIC_SIGN) {
  $plugins = New-Item -ItemType Directory "$work\plugins"
  $names = [regex]::Matches([IO.File]::ReadAllText("$PSScriptRoot\hushmic.nsi"), '\b([A-Za-z]+)::[A-Za-z]') |
    ForEach-Object { $_.Groups[1].Value } | Sort-Object -Unique
  $names | ForEach-Object { Copy-Item "$nsis\Plugins\x86-unicode\$_.dll" $plugins }
  & (Join-Path $PSScriptRoot 'sign.ps1') (Get-ChildItem $plugins).FullName
}

function New-Setup([string]$Version, [string]$Folder, [string]$Path) {
  $files = Get-ChildItem $Folder -Recurse -File |
    ForEach-Object { $_.FullName.Substring($Folder.Length + 1) } | Sort-Object
  $odd = $files | Where-Object { $_ -notmatch '^[A-Za-z0-9 ._\\-]+$' }
  if ($odd) { throw "names a setup script could misread: $($odd -join ', ')" }
  $folders = Get-ChildItem $Folder -Recurse -Directory |
    ForEach-Object { $_.FullName.Substring($Folder.Length + 1) } | Sort-Object Length -Descending
  $script = @(
    '; What this version ships: the uninstaller deletes it, and an update keeps it.'
    '!macro DELETE_SHIPPED'
    $files | ForEach-Object { "  Delete `"`$INSTDIR\$_`"" }
    $folders | ForEach-Object { "  RMDir `"`$INSTDIR\$_`"" }
    '!macroend'
    '; Goes to LABEL when FILE is one of them.'
    '!macro SKIP_SHIPPED FILE LABEL'
    $files | ForEach-Object { "  StrCmp `${FILE} `"$_`" `${LABEL}" }
    '!macroend'
    ('!define SHIPPED_KB {0}' -f [int]((Get-ChildItem $Folder -Recurse -File | Measure-Object Length -Sum).Sum / 1KB))
  )
  if ($env:HUSHMIC_SIGN) {
    $shell = (Get-Process -Id $PID).Path
    $sign = Join-Path $PSScriptRoot 'sign.ps1'
    $script += '!define SIGN `"{0}" -NoProfile -ExecutionPolicy Bypass -File "{1}"`' -f $shell, $sign
  }
  [IO.File]::WriteAllLines("$work\files.nsh", [string[]]$script, (New-Object Text.UTF8Encoding $true))
  [IO.File]::WriteAllLines("$work\files.txt", [string[]]$files)
  Invoke-Program "$nsis\makensis.exe" @('/NOCONFIG', '/WX', '/V2', '/INPUTCHARSET', 'UTF8',
    "/DVERSION=$Version", "/DSTAGE=$Folder", "/DWORK=$work", "/DOUT=$Path", "/DSIDE_ICON=$SideIcon",
    "/DICON=$(Join-Path $Root 'crates\hushmic\res\hushmic.ico')", (Join-Path $PSScriptRoot 'hushmic.nsi'))
}
New-Setup $version $stage "$dist\$name-setup.exe"
Copy-Item "$dist\$name-setup.exe" "$dist\hushmic-windows-x64-setup.exe"

if ($ForTests) {
  Copy-Item "$release\examples\wav-mic.exe" $work
  Invoke-Program "$release\examples\to-wav.exe" @(
    (Join-Path $Root 'tests\fixtures\noisy_public_48k.flac'), "$work\noisy.wav")
  $old = Join-Path $work 'old'
  Copy-Item $stage $old -Recurse
  New-Item -ItemType Directory "$old\old-folder" | Out-Null
  'A file that the next version no longer has.' | Set-Content "$old\old-folder\old-file.txt", "$old\models\old-model.txt"
  $keep = "$work\new"
  New-Item -ItemType Directory $keep | Out-Null
  Copy-Item "$work\files.*" $keep
  New-Setup '0.0.1-rc.1' $old "$work\old-setup.exe"
  Move-Item "$keep\files.*" $work -Force
  Remove-Item $old, $keep -Recurse
}

# ---------------------------------------------------------------------------
Write-Step 'Zip, symbols, checksums'
# ---------------------------------------------------------------------------
# File by file: Compress-Archive in Windows PowerShell writes backslashes into
# the names, and Windows' tar took a folder on a ReFS drive for the zip itself
# and left it out.
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
$zip = [IO.Compression.ZipFile]::Open("$dist\$name.zip", 'Create')
foreach ($file in $files) {
  [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, "$stage\$file",
    "HushMic/$($file.Replace('\', '/'))", 'Optimal') | Out-Null
}
$zip.Dispose()
Copy-Item "$release\hushmic.pdb" "$dist\$name.pdb"
$published = "$name-setup.exe", 'hushmic-windows-x64-setup.exe', "$name.zip"
$sums = $published | ForEach-Object {
  '{0}  {1}' -f (Get-FileHash "$dist\$_" -Algorithm SHA256).Hash.ToLowerInvariant(), $_
}
[IO.File]::WriteAllText("$dist\sha256sums.txt", ($sums -join "`n") + "`n")
$sums | Write-Host
$published | ForEach-Object { '{0,12:N0}  {1}' -f (Get-Item "$dist\$_").Length, $_ | Write-Host }
Write-Host ("Signed: {0}. {1:mm\:ss} min." -f $(if ($env:HUSHMIC_SIGN) { 'yes' } else { 'no' }), ((Get-Date) - $started))
