# SPDX-License-Identifier: MIT OR Apache-2.0
# Copyright (c) 2026 hushmic

<#
.SYNOPSIS
  Tries HushMic's setup on this computer: install, start, update, removal.
.DESCRIPTION
  For a computer or a virtual machine made for tests. It installs HushMic for
  this user, changes its settings and removes it with everything; it stops at
  once where a HushMic is already.

  It takes the files build.ps1 left in dist\windows. The update starts from
  work\old-setup.exe, which build.ps1 makes with -ForTests.
.PARAMETER Folder
  Where the files are, if not in dist\windows.
.PARAMETER JUnit
  Writes the results to this file, for a CI system.
#>
param([string]$Folder, [string]$JUnit)
. (Join-Path $PSScriptRoot 'testing.ps1')

if (-not $Folder) { $Folder = Join-Path $PSScriptRoot '..\..\dist\windows' }
$Folder = (Resolve-Path $Folder).ProviderPath
$setup = (Get-Item "$Folder\hushmic-*-windows-x64-setup.exe").FullName
$zip = (Get-Item "$Folder\hushmic-*-windows-x64.zip").FullName
$old = "$Folder\work\old-setup.exe"
$version = [regex]::Match((Split-Path $setup -Leaf), '^hushmic-(.+)-windows').Groups[1].Value
$app = Join-Path $env:LOCALAPPDATA 'Programs\HushMic'
$exe = "$app\hushmic.exe"

$before = Get-Traces
if ((Test-Path $InstallKey) -or (Test-Path $app) -or (Test-Path $Settings) -or (Get-Process hushmic -ErrorAction SilentlyContinue)) {
  Write-Host 'HushMic is on this computer already: this test would remove it, with its settings.'
  $before | Write-Host
  exit 2
}
$path = [Environment]::GetEnvironmentVariable('Path', 'User')
$temp = Join-Path ([IO.Path]::GetTempPath()) "setup test $([char]0xe4)$([char]0x142) $PID"
New-Item -ItemType Directory $temp | Out-Null
Add-Type -AssemblyName System.IO.Compression.FileSystem
[IO.Compression.ZipFile]::ExtractToDirectory($zip, $temp)
Write-Host "HushMic $version on Windows $([Environment]::OSVersion.Version), PowerShell $($PSVersionTable.PSVersion)"

function Get-Names([string]$Of) {
  Get-ChildItem $Of -Recurse -File | ForEach-Object { $_.FullName.Substring($Of.Length + 1) } | Sort-Object
}

function Assert-Answers {
  Wait-Until 'HushMic answers' 30 { (Invoke-Test $exe 'status').Code -eq 0 }
}

# It answers, and none of the processes of before is left.
function Assert-RunsAgain([int[]]$Before) {
  Assert-Answers
  Assert (-not (@(Get-HushMic $app).Id | Where-Object { $_ -in $Before })) 'the old program still runs'
}

function Assert-Version([string]$Program) {
  $first = (Invoke-Test $Program '--version').Out -split "`r?`n" | Select-Object -First 1
  Assert-Equal $first "hushmic $version" 'what the program says'
}

# What is there after an install, and right.
function Assert-Installed([string]$Expected) {
  $key = Get-ItemProperty $InstallKey
  Assert-Equal $key.DisplayName 'HushMic' 'its name in the list of programs'
  Assert-Equal $key.DisplayVersion $Expected 'its version there'
  Assert-Equal $key.InstallLocation $app 'its folder there'
  Assert-Equal $key.UninstallString "`"$app\uninstall.exe`"" 'how to remove it'
  Assert-Version $exe
}

# What this test leaves on the computer, apart from its own files.
function Get-Left {
  (Get-Traces | Where-Object { $_ -notin $before -and -not $_.StartsWith($temp) }) -join "`n"
}

function Assert-Gone {
  Assert (-not (Test-Path $app)) "still there: $((Get-ChildItem $app -Recurse -Force).FullName -join ', ')"
  Assert (-not (Test-Path $InstallKey)) 'still in the list of programs'
  Assert (-not (Test-Path $State)) "still there: $State"
  Assert-Equal ([Environment]::GetEnvironmentVariable('Path', 'User')) $path 'the search path'
}

Test-Case 'not into the folders where HushMic keeps its own files' {
  foreach ($to in $State, "$Settings\program") {
    Assert-Equal (Invoke-Setup $setup "/S /D=$to") 2 "exit code for $to"
  }
  Assert-Equal (Get-Left) '' 'what it left'
}

Test-Case 'a silent install' {
  $clock = [Diagnostics.Stopwatch]::StartNew()
  Assert-Equal (Invoke-Setup $setup '/S') 0 'exit code'
  "$([int]$clock.Elapsed.TotalSeconds) s"
  Assert-Installed $version
  Assert (-not (Get-Process hushmic -ErrorAction SilentlyContinue)) 'it started HushMic, unasked'
}

Test-Case 'the same files as in the zip' {
  $own = 'hushmic-files.txt', 'uninstall.exe'
  $there = Get-Names $app | Where-Object { $_ -notin $own }
  $given = Get-Names "$temp\HushMic"
  Assert-Equal ($there -join '|') ($given -join '|') 'the files'
  foreach ($file in $given) {
    Assert ((Get-FileHash "$app\$file").Hash -eq (Get-FileHash "$temp\HushMic\$file").Hash) "$file differs"
  }
  "$($given.Count) files"
}

Test-Case 'signed, or not at all' {
  $signed = foreach ($file in $setup, $exe, "$app\uninstall.exe") {
    $signature = Get-AuthenticodeSignature $file
    Assert ($signature.Status -in 'Valid', 'NotSigned') "${file}: $($signature.StatusMessage)"
    $signature.Status
  }
  Assert-Equal @($signed | Select-Object -Unique).Count 1 'signed the same way, all three'
  "$($signed[0])"
}

Test-Case 'the Start menu starts it, and it answers' {
  $link = (New-Object -ComObject WScript.Shell).CreateShortcut($StartMenu)
  Assert-Equal $link.TargetPath $exe 'what the entry in the Start menu starts'
  Start-Process $StartMenu
  Assert-Answers
  $status = (Invoke-Test $exe 'status --json').Out | ConvertFrom-Json
  Assert-Equal $status.version $version 'the version it answers with'
}

Test-Case 'the Run dialog, "Open with" and the notifications know it' {
  $entry = (New-Object -ComObject Shell.Application).Namespace((Split-Path $StartMenu)).ParseName('HushMic.lnk')
  $id = $entry.ExtendedProperty('System.AppUserModel.ID')
  $sender = Get-ItemProperty "HKCU:\Software\Classes\AppUserModelId\$id"
  Assert-Equal $sender.DisplayName 'HushMic' "who sends the notifications of $id"
  Assert (Test-Path $sender.IconUri) "their picture is missing: $($sender.IconUri)"

  $run = Get-Item 'HKCU:\Software\Microsoft\Windows\CurrentVersion\App Paths\hushmic.exe'
  Assert-Equal $run.GetValue('') $exe 'what the Run dialog starts'

  $program = 'HKCU:\Software\Classes\Applications\hushmic.exe'
  Assert-Equal (Get-Item "$program\shell\open\command").GetValue('') "`"$exe`" open-files `"%1`"" 'what "Open with" starts'
  $kinds = (Get-Item "$program\SupportedTypes").GetValueNames()
  Assert ('.wav' -in $kinds -and '.mp4' -in $kinds) "it opens only $kinds"
  foreach ($kind in $kinds) {
    Assert (Test-Path "HKCU:\Software\Classes\$kind\OpenWithList\hushmic.exe") "not in the menu of $kind"
  }
  "$($kinds.Count) kinds of files"
}

Test-Case 'a terminal finds it' {
  # as a new terminal gets it
  $paths = [Environment]::GetEnvironmentVariable('Path', 'User'), [Environment]::GetEnvironmentVariable('Path', 'Machine')
  $found = $paths -join ';' -split ';' | Where-Object { $_ -and (Test-Path (Join-Path $_ 'hushmic.exe')) }
  Assert-Equal ($found -join '|') $app 'the folders with hushmic.exe on the search path'
}

Test-Case 'the report for a bug says what it is' {
  $doctor = Invoke-Test $exe '--doctor'
  Assert ($doctor.Out.Contains($version)) "exit code $($doctor.Code): $($doctor.Out) $($doctor.Err)"
  "exit code $($doctor.Code)"
}

Test-Case 'the same version again, while it runs' {
  $first = @(Get-HushMic $app).Id
  Assert-Equal (Invoke-Setup $setup '/S') 0 'exit code'
  Assert-Installed $version
  Assert-RunsAgain $first
}

Test-Case 'it comes back in the mode it was in: who is muted stays muted, and only then' {
  foreach ($mode in 'mute', 'bypass', 'off', 'suppress') {
    Assert-Equal (Invoke-Test $exe "mode $mode").Code 0 "exit code of mode $mode"
    $first = @(Get-HushMic $app).Id
    Assert-Equal (Invoke-Setup $setup '/S') 0 "exit code in the mode $mode"
    Assert-RunsAgain $first
    Assert-Equal (Invoke-Test $exe 'mode').Out.Trim() $mode 'the mode'
  }
}

Test-Case 'in use by another program: all stays as it is, and HushMic runs again' {
  # as a virus scanner or a backup reads it
  $reader = [IO.File]::Open($exe, 'Open', 'Read', 'Read')
  try {
    Assert-Equal (Invoke-Test $exe 'mode mute').Code 0 'exit code of mode mute'
    $first = @(Get-HushMic $app).Id
    Assert-Equal (Invoke-Setup $setup '/S') 5 'exit code'
    Assert-RunsAgain $first
    $second = @(Get-HushMic $app).Id
    # (with "_?=" it stays where it is, and the exit code is its own)
    Assert-Equal (Invoke-Test "$app\uninstall.exe" "/S _?=$app" 180).Code 5 'exit code of the uninstaller'
    Assert-Installed $version
    Assert-RunsAgain $second
    Assert-Equal (Invoke-Test $exe 'mode').Out.Trim() 'mute' 'the mode'
  } finally { $reader.Dispose() }
}

Test-Case 'it quits' {
  Assert-Equal (Invoke-Test $exe 'quit').Code 0 'exit code of quit'
  Wait-Until 'no process is left' 10 { -not (Get-HushMic $app) }
}

Test-Case 'removed, and only the settings are left' {
  Assert-Equal (Invoke-Test $exe 'config set attn_limit 42').Code 0 'exit code of config set'
  Invoke-Uninstaller '/S'
  Assert-Gone
  Assert (Test-Path $Settings) 'the settings are gone'
  Assert-Equal (Get-Left) $Settings 'what is left'
}

if (Test-Path $old) {
  Test-Case 'an update of a HushMic that runs' {
    Assert-Equal (Invoke-Setup $old '/S') 0 'exit code of the old setup'
    $was = (Get-ItemProperty $InstallKey).DisplayVersion
    Assert ($was -ne $version) "the old setup is no other version ($was)"
    Assert (Test-Path "$app\old-folder\old-file.txt") 'the old setup has no file of its own'
    Assert-Equal (Invoke-Test $exe 'config get attn_limit').Out.Trim() '42' 'the setting of before'
    Start-Process $StartMenu
    Assert-Answers
    Assert-Equal (Invoke-Setup $setup '/S') 0 'exit code'
    Assert-Installed $version
    Assert-Answers
    foreach ($gone in 'old-folder', 'models\old-model.txt') {
      Assert (-not (Test-Path "$app\$gone")) "$gone is still there"
    }
    Assert-Equal (Invoke-Test $exe 'config get attn_limit').Out.Trim() '42' 'the setting'
    "from $was"
  }

  Test-Case 'removed while it runs, with the settings' {
    Invoke-Uninstaller '/S /PURGE'
    Assert (-not (Get-Process hushmic -ErrorAction SilentlyContinue)) 'it still runs'
    Assert-Gone
    Assert-Equal (Get-Left) '' 'what is left'
  }
}

Test-Case 'in a folder of the user''s choice, with files of the user' {
  $script:app = "$temp\here please"
  $script:exe = "$app\hushmic.exe"
  # one is a list of the others, as "dir /b > files.txt" makes it
  New-Item -ItemType Directory $app | Out-Null
  'mine' | Set-Content "$app\photo.txt"
  'photo.txt', '*.*' | Set-Content "$app\files.txt"
  Assert-Equal (Invoke-Setup $setup "/S /D=$app") 0 'exit code'
  Assert-Installed $version
  'mine' | Set-Content "$app\models\mine.txt"
  # an update stays there, whatever /D says
  Assert-Equal (Invoke-Setup $setup "/S /D=$temp\elsewhere") 0 'exit code of the update'
  Assert-Installed $version
  Assert (-not (Test-Path "$temp\elsewhere")) 'a second one elsewhere'
  Invoke-Uninstaller '/S /PURGE'
  Assert-Equal ((Get-Names $app) -join '|') 'files.txt|models\mine.txt|photo.txt' 'what is left in the folder'
  Remove-Item $app -Recurse
  Assert-Gone
}

Test-Case 'the zip runs without a setup' {
  $env:HUSHMIC_HOME = "$temp\home"
  try {
    $portable = "$temp\HushMic\hushmic.exe"
    Assert-Version $portable
    $run = [Diagnostics.Process]::Start($portable, '--tray')
    Wait-Until 'HushMic answers' 30 { (Invoke-Test $portable 'status').Code -eq 0 }
    Assert-Equal (Invoke-Test $portable 'quit').Code 0 'exit code of quit'
    Assert $run.WaitForExit(10000) 'it still runs'
  } finally {
    Remove-Item env:HUSHMIC_HOME
  }
  # Apart from Windows' own note about the icon next to the clock, and from
  # who sends the notifications, which is gone when the user signs out.
  $left = (Get-Left) -split "`n" | Where-Object {
    $_ -notmatch '\\NotifyIconSettings\\|\\AppUserModelId\\org\.hushmic\.HushMic\.'
  }
  Assert-Equal ($left -join "`n") '' 'what is left'
}

Remove-Item $temp -Recurse -Force -ErrorAction SilentlyContinue
$failed = Save-Cases $JUnit 'setup'
exit [int]($failed -gt 0)
