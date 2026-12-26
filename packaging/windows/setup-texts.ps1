# SPDX-License-Identifier: MIT OR Apache-2.0
# Copyright (c) 2026 hushmic

<#
.SYNOPSIS
  Writes the setup's own texts for makensis, from the app's catalogs.
.DESCRIPTION
  The setup has the app's languages (crates/hushmic/i18n). Every text whose
  key starts with "setup-" becomes a LangString: `setup-old-windows` is
  $(setup_old_windows) in hushmic.nsi, and a variable { $folder } in it is the
  script's variable $folder.

  NSIS brings the other words of these windows in every language, so a language
  that lacks one of our texts is left out: half of a window would be English.
  Who has such a Windows gets the whole setup in English.

  tests/setup_texts.rs checks that the texts are as plain as this reads them.
#>
param([Parameter(Mandatory)] [string]$Path)
. (Join-Path $PSScriptRoot 'common.ps1')

# The app's languages by the names NSIS has for them. The first one is for
# everybody else.
$languages = [ordered]@{
  'en' = 'English'; 'ca' = 'Catalan'; 'de' = 'German'; 'es' = 'Spanish'; 'et' = 'Estonian'
  'it' = 'Italian'; 'pt-BR' = 'PortugueseBR'; 'sv' = 'Swedish'; 'tr' = 'Turkish'; 'uk' = 'Ukrainian'
}
# Where NSIS has the same text in every language.
$others = @{ 'setup-start' = '$(MUI_TEXT_FINISH_RUN)' }

$catalogs = Join-Path $Root 'crates\hushmic\i18n'
$missing = Get-ChildItem $catalogs -Directory | Where-Object { -not $languages.Contains($_.Name) }
if ($missing) { throw "setup-texts.ps1 does not know the language $($missing.Name -join ', ')" }

# The texts of one language: key and text as it stands there.
function Read-Texts([string]$Language) {
  $texts = @{}
  $key = $null
  foreach ($line in [IO.File]::ReadAllLines((Join-Path $catalogs "$Language\hushmic.ftl"))) {
    if ($line -match '^(setup-[a-z0-9-]+)\s*=\s*(.*)$') {
      $key = $Matches[1]
      $texts[$key] = $Matches[2].TrimEnd()
    } elseif ($key -and $line -match '^\s+(\S.*)$') {
      # a text that goes on in the next line
      $texts[$key] = ($texts[$key] + "`n" + $Matches[1].TrimEnd()).TrimStart("`n")
    } elseif ($line.Trim()) {
      $key = $null
    }
  }
  $texts
}

function ConvertTo-Nsis([string]$Text) {
  $Text = $Text.Replace('$', '$$')
  $Text = [regex]::Replace($Text, '\{\s*\$\$([a-z]+)\s*\}', '$$$1')
  if ($Text -match '[{}]') { throw "more than plain text and variables: $Text" }
  $Text.Replace('"', '$\"').Replace("`n", '$\r$\n')
}

$english = Read-Texts 'en'
if (-not $english.Count) { throw 'the English catalog has no setup texts' }
$out = foreach ($language in $languages.Keys) {
  $own = Read-Texts $language
  $missing = $english.Keys | Where-Object { -not $own.ContainsKey($_) -and -not $others.ContainsKey($_) }
  if ($missing) {
    Write-Host "  the setup in $($languages[$language]): no, $(@($missing).Count) texts are missing"
    continue
  }
  $id = '${LANG_' + $languages[$language].ToUpperInvariant() + '}'
  '!insertmacro MUI_LANGUAGE "{0}"' -f $languages[$language]
  foreach ($key in $english.Keys | Sort-Object) {
    $text = if ($own.ContainsKey($key)) { ConvertTo-Nsis $own[$key] } else { $others[$key] }
    'LangString {0} {1} "{2}"' -f $key.Replace('-', '_'), $id, $text
  }
}
# with the mark at its start makensis reads it as UTF-8
[IO.File]::WriteAllLines($Path, [string[]]$out, (New-Object Text.UTF8Encoding $true))
