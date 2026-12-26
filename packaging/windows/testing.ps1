# SPDX-License-Identifier: MIT OR Apache-2.0
# Copyright (c) 2026 hushmic

# What the tests on a real Windows share: cases with a verdict, programs run
# to their end, and the traces HushMic leaves. Windows PowerShell 5.1 and
# PowerShell 7 both run it.
$ErrorActionPreference = 'Stop'

$InstallKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\HushMic'
$StartMenu = Join-Path ([Environment]::GetFolderPath('Programs')) 'HushMic.lnk'
$Settings = Join-Path $env:APPDATA 'HushMic'
$State = Join-Path $env:LOCALAPPDATA 'HushMic'

$Cases = New-Object Collections.ArrayList

# Runs one check: it failed if it throws. The next ones run all the same.
function Test-Case([string]$Name, [scriptblock]$Check) {
  $clock = [Diagnostics.Stopwatch]::StartNew()
  $wrong = $null
  $lines = New-Object Collections.ArrayList
  try { & $Check | ForEach-Object { $lines.Add($_) | Out-Null } } catch {
    $wrong = "$($_.Exception.Message)`n$($_.ScriptStackTrace)"
  }
  $said = ($lines | Out-String).Trim()
  $seconds = $clock.Elapsed.TotalSeconds
  $Cases.Add([pscustomobject]@{ Name = $Name; Seconds = $seconds; Wrong = $wrong; Said = $said }) | Out-Null
  '{0,-6} {1,6:N1} s  {2}' -f $(if ($wrong) { 'FAILED' } else { 'ok' }), $seconds, $Name | Out-Host
  foreach ($text in $said, $wrong) {
    if ($text) { $text -split "`r?`n" | ForEach-Object { "                 $_" } | Out-Host }
  }
}

# $Right as `if` takes it: a list with something in it is right too.
function Assert($Right, [string]$Otherwise) {
  if (-not $Right) { throw $Otherwise }
}

function Assert-Equal($Is, $Expected, [string]$What) {
  if ($Is -ne $Expected) { throw "${What}: '$Is', not '$Expected'" }
}

# Checks again and again until it is so.
function Wait-Until([string]$What, [int]$Seconds, [scriptblock]$Check) {
  $clock = [Diagnostics.Stopwatch]::StartNew()
  while (-not (& $Check)) {
    if ($clock.Elapsed.TotalSeconds -gt $Seconds) { throw "not within $Seconds s: $What" }
    Start-Sleep -Milliseconds 100
  }
}

# The verdicts, as CI systems read them; and how many failed.
function Save-Cases([string]$Path, [string]$Suite) {
  $failed = @($Cases | Where-Object Wrong)
  if ($Path) {
    $writer = [Xml.XmlWriter]::Create($Path, (New-Object Xml.XmlWriterSettings -Property @{
        Indent = $true; CheckCharacters = $false }))
    $writer.WriteStartElement('testsuite')
    $writer.WriteAttributeString('name', $Suite)
    $writer.WriteAttributeString('tests', $Cases.Count)
    $writer.WriteAttributeString('failures', $failed.Count)
    foreach ($case in $Cases) {
      $writer.WriteStartElement('testcase')
      $writer.WriteAttributeString('classname', $Suite)
      $writer.WriteAttributeString('name', $case.Name)
      $writer.WriteAttributeString('time', $case.Seconds.ToString('F1', [Globalization.CultureInfo]::InvariantCulture))
      if ($case.Wrong) { $writer.WriteElementString('failure', $case.Wrong) }
      if ($case.Said) { $writer.WriteElementString('system-out', $case.Said) }
      $writer.WriteEndElement()
    }
    $writer.WriteEndElement()
    $writer.Dispose()
  }
  "$($Cases.Count) cases, $($failed.Count) failed" | Out-Host
  $failed.Count
}

# Runs a program to its end: its exit code and what it printed (UTF-8).
# $Arguments goes to it as it is. What it starts and leaves running must not
# hold its output: a program that captures it would wait forever.
function Invoke-Test([string]$Program, [string]$Arguments, [int]$Seconds = 60) {
  $start = New-Object Diagnostics.ProcessStartInfo $Program, $Arguments
  $start.UseShellExecute = $false
  $start.CreateNoWindow = $true
  $start.RedirectStandardOutput = $true
  $start.RedirectStandardError = $true
  $start.StandardOutputEncoding = $start.StandardErrorEncoding = [Text.Encoding]::UTF8
  $run = [Diagnostics.Process]::Start($start)
  $out = $run.StandardOutput.ReadToEndAsync()
  $err = $run.StandardError.ReadToEndAsync()
  if (-not $run.WaitForExit($Seconds * 1000)) {
    $run.Kill()
    throw "$Program $Arguments did not end within $Seconds s"
  }
  if (-not [Threading.Tasks.Task]::WaitAll(@($out, $err), 10000)) {
    throw "$Program $Arguments has ended, but something still holds its output"
  }
  [pscustomobject]@{ Code = $run.ExitCode; Out = $out.Result; Err = $err.Result }
}

# Runs a setup to its end: the exit code.
function Invoke-Setup([string]$Program, [string]$Arguments) {
  (Invoke-Test $Program $Arguments 180).Code
}

# The folder HushMic is installed in, or nothing.
function Get-Installed {
  if (Test-Path $InstallKey) { (Get-ItemProperty $InstallKey).InstallLocation }
}

# Runs the uninstaller to its end. It copies itself to the temporary folder
# and goes on there, so that it can delete its own file. -Wait waits for that
# one too; the exit code would be of the first, which says nothing.
function Invoke-Uninstaller([string]$Arguments) {
  Start-Process (Join-Path (Get-Installed) 'uninstall.exe') $Arguments -Wait
}

# The processes of the HushMic in this folder.
function Get-HushMic([string]$Folder) {
  Get-Process hushmic -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -and $_.Path.StartsWith("$Folder\", 'OrdinalIgnoreCase') }
}

Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.IO;
using Microsoft.Win32;

public static class HushMicTraces {
  const string Word = "hushmic";

  // What Windows notes down by itself about programs that ran, and keeps for
  // every program that is gone.
  static readonly string[] OfWindows = {
    @"\Software\Classes\Local Settings\",
    @"\Explorer\UserAssist", @"\Explorer\FeatureUsage", @"\Explorer\RecentDocs",
    @"\Explorer\ComDlg32", @"\Explorer\RunMRU", @"\Explorer\TypedPaths",
    @"\Explorer\SessionInfo", @"\Explorer\StartupApproved",
    @"\AppCompatFlags\", @"\AppCompatCache", @"\Search\", @"\CloudStore\",
    @"\CapabilityAccessManager\", @"\Audio\PolicyConfig\", @"\Multimedia\Audio\",
    @"\DirectX\UserGpuPreferences", @"\Direct3D\",
    @"\Start\TileProperties\", @"\CurrentVersion\UFH\",
  };

  static bool Named(string text) {
    return text.IndexOf(Word, StringComparison.OrdinalIgnoreCase) >= 0;
  }

  static bool Skipped(string key) {
    foreach (string s in OfWindows)
      if ((key + "\\").IndexOf(s, StringComparison.OrdinalIgnoreCase) >= 0) return true;
    return false;
  }

  static void Walk(RegistryKey key, List<string> found) {
    foreach (string name in key.GetValueNames()) {
      object value = key.GetValue(name, "", RegistryValueOptions.DoNotExpandEnvironmentNames);
      string text = value is string[] ? string.Join("|", (string[])value) : Convert.ToString(value);
      if (Named(key.Name) || Named(name) || Named(text))
        found.Add(key.Name + " : " + name + " = " + text);
    }
    if (key.ValueCount == 0 && Named(key.Name)) found.Add(key.Name);
    foreach (string name in key.GetSubKeyNames()) {
      if (Skipped(key.Name + "\\" + name)) continue;
      try {
        using (RegistryKey sub = key.OpenSubKey(name)) if (sub != null) Walk(sub, found);
      } catch (System.Security.SecurityException) {
      } catch (UnauthorizedAccessException) {
      }
    }
  }

  // Every key and value of the user that names HushMic.
  public static string[] InRegistry() {
    var found = new List<string>();
    Walk(Registry.CurrentUser, found);
    return found.ToArray();
  }

  static void Files(string folder, List<string> found) {
    string[] files, folders;
    try {
      files = Directory.GetFiles(folder);
      folders = Directory.GetDirectories(folder);
    } catch (UnauthorizedAccessException) { return;
    } catch (IOException) { return; }
    foreach (string f in files) if (Named(Path.GetFileName(f))) found.Add(f);
    foreach (string f in folders) {
      if (Named(Path.GetFileName(f))) found.Add(f);
      else if ((File.GetAttributes(f) & FileAttributes.ReparsePoint) == 0) Files(f, found);
    }
  }

  // Every file and folder in the user's own folders with HushMic in its name.
  public static string[] InFolders(string[] roots) {
    var found = new List<string>();
    foreach (string root in roots) Files(root, found);
    return found.ToArray();
  }
}
'@

# What of HushMic is on this computer, for this user, one line each.
function Get-Traces {
  $roots = $env:APPDATA, $env:LOCALAPPDATA,
    [Environment]::GetFolderPath('Desktop'), [Environment]::GetFolderPath('MyMusic')
  @([HushMicTraces]::InRegistry()) + @([HushMicTraces]::InFolders($roots) |
      Where-Object { $_ -notmatch '\\(Recent|CrashDumps|WER|Explorer|INetCache|D3DSCache)\\' })
}
