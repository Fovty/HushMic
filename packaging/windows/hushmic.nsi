; SPDX-License-Identifier: MIT OR Apache-2.0
; Copyright (c) 2026 hushmic

; HushMic's setup for Windows, and its uninstaller. packaging\windows\build.ps1
; puts the program folder together, writes files.nsh (what is in it), texts.nsh
; (our own texts) and a picture, and runs makensis on this file.
;
; It installs for one user and needs no administrator rights. What Windows
; must know of HushMic beyond its list of programs (Start menu,
; notifications, "Open with", the terminal) is written and removed by
; `hushmic.exe shell-integration`. It installs no driver: HushMic does that
; when the user asks for it.
;
;   hushmic-<version>-windows-x64-setup.exe [/S] [/D=folder]
;     /S  asks nothing and shows nothing
;     /D  where to, for the first install; the last switch, without quotes
;   uninstall.exe [/S] [/PURGE] [/DRIVERS]
;     /PURGE    the settings too
;     /DRIVERS  the drivers that HushMic installed too
;
; Exit codes: 0 done, 1 cancelled, 2 not for this PC, user or folder, no room
; for it (or it failed), 3 installed, but the program does not run, 5 HushMic
; is in use, 3010 done, and Windows wants a restart (a driver was removed).
; Nobody sees the uninstaller's: it goes on in a copy of itself, and returns 0
; at once.

Unicode true
!include MUI2.nsh
!include LogicLib.nsh
!include WinVer.nsh
!include x64.nsh
!include FileFunc.nsh
!include Win\RestartManager.nsh
; what this version ships (DELETE_SHIPPED, SKIP_SHIPPED)
!include "${WORK}\files.nsh"

!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\HushMic"
; What it installed, for the next one: a name that nobody else's file has. The
; folder may be one where the user keeps other things.
!define LIST "hushmic-files.txt"

Name "HushMic"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\HushMic"
RequestExecutionLevel user
ManifestSupportedOS Win10
ManifestDPIAware true
ManifestLongPathAware true
SetCompressor /SOLID lzma
; no half installed program: a file that cannot be written ends the setup
AllowSkipFiles off
SetFont "Segoe UI" 9
BrandingText "HushMic ${VERSION} (beta)"

; (these two take numbers only: 1.2.0-rc.1 is 1.2.0.0 there)
!searchparse "${VERSION}-" "" NUMBERS "-"
VIProductVersion "${NUMBERS}.0"
VIFileVersion "${NUMBERS}.0"
!macro VERSION_TEXT NAME TEXT
  VIAddVersionKey /LANG=0 "${NAME}" "${TEXT}"
!macroend
!insertmacro VERSION_TEXT "ProductName" "HushMic"
!insertmacro VERSION_TEXT "FileDescription" "HushMic Setup"
!insertmacro VERSION_TEXT "FileVersion" "${VERSION}"
!insertmacro VERSION_TEXT "ProductVersion" "${VERSION}"
!insertmacro VERSION_TEXT "CompanyName" "HushMic"
!insertmacro VERSION_TEXT "LegalCopyright" "Copyright (c) 2026 hushmic"

!ifdef SIGN
  ; NSIS' own libraries, signed (build.ps1)
  !addplugindir /x86-unicode "${WORK}\plugins"
  ; the uninstaller before it is packed, and the finished setup
  !uninstfinalize '${SIGN} "%1"' = 0
  !finalize '${SIGN} "%1"' = 0
!endif

; variables that our texts name (texts.nsh)
Var installed ; the version that is there already, or nothing
Var version
Var folder
Var user
Var me

Var closed ; "1": HushMic ran, and is closed for this
Var mode ; what it comes back with: "mute", "bypass", or nothing
Var free ; "1": nothing uses hushmic.exe any more
Var ready ; "1": the first page has checked the folder and asked HushMic to quit

; ---------------------------------------------------------------------------
; Pages
; ---------------------------------------------------------------------------

!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_WELCOMEFINISHPAGE_BITMAP "${WORK}\side.bmp"
!define MUI_UNWELCOMEFINISHPAGE_BITMAP "${WORK}\side.bmp"

!define MUI_PAGE_CUSTOMFUNCTION_SHOW FolderShow
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE FolderLeave
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_NOREBOOTSUPPORT
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_TEXT "$(setup_start)"
!define MUI_FINISHPAGE_RUN_FUNCTION OpenHushMic
!define MUI_PAGE_CUSTOMFUNCTION_SHOW DrawSide
!insertmacro MUI_PAGE_FINISH

; its texts are MUI's for the page that asks before removing
!define MUI_UNCONFIRMPAGE
UninstPage custom un.Options un.OptionsLeave
!insertmacro MUI_UNPAGE_INSTFILES
; asks for a restart when a driver's removal wants one
!define MUI_PAGE_CUSTOMFUNCTION_SHOW un.DrawSide
!insertmacro MUI_UNPAGE_FINISH

!include "${WORK}\texts.nsh"

; ---------------------------------------------------------------------------
; Both: the last page's picture
; ---------------------------------------------------------------------------

!macro DRAW_SIDE UN

; NSIS stretches the picture to the side of the page, and that has another
; shape at every scale of Windows. So this draws it anew: the icon as wide as
; it is high, in the middle, on the color in its corner.
Function ${UN}DrawSide
  System::Store S
  System::Call '*(i, i, i, i) p .r9'
  System::Call 'user32::GetClientRect(p $mui.FinishPage.Image, p r9)'
  System::Call '*$9(i, i, i .r1, i .r2)' ; the side's width and height
  System::Free $9
  IntOp $3 $1 * 5
  IntOp $3 $3 / 8 ; the icon
  IntOp $4 $1 - $3
  IntOp $4 $4 / 2
  IntOp $5 $2 - $3
  IntOp $5 $5 / 2
  ; 0x2010: LR_LOADFROMFILE and LR_CREATEDIBSECTION
  System::Call 'user32::LoadImageW(p 0, w "$PLUGINSDIR\modern-wizard.bmp", i 0, i 0, i 0, i 0x2010) p .r6'
  System::Call '*(i 40, i r1, i r2, &i2 1, &i2 24, i 0, i 0, i 0, i 0, i 0, i 0) p .r9'
  System::Call 'gdi32::CreateDIBSection(p 0, p r9, i 0, *p .n, p 0, i 0) p .r7'
  System::Free $9
  ${If} $6 P<> 0
  ${AndIf} $7 P<> 0
    System::Call 'gdi32::CreateCompatibleDC(p 0) p .R1'
    System::Call 'gdi32::CreateCompatibleDC(p 0) p .R2'
    System::Call 'gdi32::SelectObject(p R1, p r6) p .R3'
    System::Call 'gdi32::SelectObject(p R2, p r7) p .R4'
    System::Call 'gdi32::StretchBlt(p R2, i 0, i 0, i r1, i r2, p R1, i 0, i 0, i 1, i 1, i 0xCC0020)'
    System::Call 'gdi32::SetStretchBltMode(p R2, i 4)' ; HALFTONE
    System::Call 'gdi32::SetBrushOrgEx(p R2, i 0, i 0, p 0)'
    System::Call 'gdi32::StretchBlt(p R2, i r4, i r5, i r3, i r3, p R1, i 0, i 0, i ${SIDE_ICON}, i ${SIDE_ICON}, i 0xCC0020)'
    System::Call 'gdi32::SelectObject(p R1, p R3)'
    System::Call 'gdi32::SelectObject(p R2, p R4)'
    System::Call 'gdi32::DeleteDC(p R1)'
    System::Call 'gdi32::DeleteDC(p R2)'
    SendMessage $mui.FinishPage.Image ${STM_SETIMAGE} ${IMAGE_BITMAP} $7
    ${NSD_FreeImage} $mui.FinishPage.Image.Bitmap
    StrCpy $mui.FinishPage.Image.Bitmap $7
  ${EndIf}
  ${NSD_FreeImage} $6
  System::Store L
FunctionEnd

!macroend
!insertmacro DRAW_SIDE ""
!insertmacro DRAW_SIDE "un."

; ---------------------------------------------------------------------------
; Both: closing HushMic, and starting it again
; ---------------------------------------------------------------------------

; NSIS wants every function twice, once for the uninstaller.
!macro CLOSE_AND_START UN

; Sets $free: waits up to $0 eighths of a second until no process runs
; hushmic.exe any more. A running program can't be opened for writing.
Function ${UN}WaitUntilFree
  Push $1
  ${Do}
    StrCpy $free 1
    ${IfNot} ${FileExists} "$INSTDIR\hushmic.exe"
      ${ExitDo}
    ${EndIf}
    ClearErrors
    FileOpen $1 "$INSTDIR\hushmic.exe" a
    ${IfNot} ${Errors}
      FileClose $1
      ${ExitDo}
    ${EndIf}
    StrCpy $free 0
    ${If} $0 = 0
      ${ExitDo}
    ${EndIf}
    IntOp $0 $0 - 1
    Sleep 125
  ${Loop}
  Pop $1
FunctionEnd

; Notes the mode HushMic is in, right before it closes: who is muted in a call
; must not be heard when it comes back.
Function ${UN}NoteMode
  Push $1
  Push $2
  nsExec::ExecToStack /MBCS /TIMEOUT=5000 '"$INSTDIR\hushmic.exe" mode'
  Pop $1
  Pop $2
  ${If} $1 == 0
    StrCpy $mode ""
    StrCpy $1 $2 4
    ${If} $1 == "mute"
      StrCpy $mode "mute"
    ${EndIf}
    StrCpy $1 $2 6
    ${If} $1 == "bypass"
      StrCpy $mode "bypass"
    ${EndIf}
  ${EndIf}
  Pop $2
  Pop $1
FunctionEnd

; Asks HushMic to quit: $1 is the command's exit code, $2 what it says.
Function ${UN}Quit
  Call ${UN}NoteMode
  ; (it answers when it has closed, which takes a second or two)
  nsExec::ExecToStack /MBCS /TIMEOUT=20000 '"$INSTDIR\hushmic.exe" quit'
  Pop $1
  Pop $2
  ${If} $1 == 0
    StrCpy $closed 1
  ${EndIf}
FunctionEnd

; Asks the HushMic of this folder to quit, if it runs. It refuses while files
; are being cleaned or wait to be saved: then the user decides, and the error
; flag says no.
Function ${UN}AskToQuit
  StrCpy $0 0
  Call ${UN}WaitUntilFree
  ${If} $free = 1
    ClearErrors
    Return
  ${EndIf}
  Call ${UN}Quit
  ${If} $1 == 1
    ; only the refusal names the switch that helps
    StrCpy $0 0
    ${Do}
      StrCpy $3 $2 7 $0
      IntOp $0 $0 + 1
      ${If} $3 == "--force"
        ${ExitDo}
      ${EndIf}
    ${LoopUntil} $3 == ""
    ${If} $3 == "--force"
      ${If} ${Cmd} `MessageBox MB_YESNO|MB_ICONEXCLAMATION|MB_DEFBUTTON2 "$(setup_files)" /SD IDNO IDNO`
        SetErrors
        Return
      ${EndIf}
      Call ${UN}NoteMode
      nsExec::Exec /TIMEOUT=60000 '"$INSTDIR\hushmic.exe" quit --force'
      Pop $1
      ${If} $1 == 0
        StrCpy $closed 1
      ${EndIf}
    ${EndIf}
  ${EndIf}
  ClearErrors
FunctionEnd

; Ends what else runs from this folder: a command in a terminal, a HushMic
; that does not answer. The error flag says that something still does.
Function ${UN}EndTheRest
  ; HushMic's hidden window (crates/hushmic/src/win/shell.rs): one that hangs
  ; has it too, a command has none
  StrCpy $5 0
  ${If} $free <> 1 ; something ran when it was asked to quit
    FindWindow $5 "org.hushmic.HushMic"
  ${EndIf}
  ; one that has only just been started does not answer yet: for ten seconds
  System::Call 'kernel32::GetTickCount() i .r3'
  ${Do}
    StrCpy $0 4
    Call ${UN}WaitUntilFree
    ${If} $free = 1
      ${ExitDo}
    ${EndIf}
    Call ${UN}Quit
    System::Call 'kernel32::GetTickCount() i .r4'
    IntOp $4 $4 - $3
  ${LoopUntil} $4 > 10000
  ${DoUntil} $free = 1
    ; Asks for the right to delete it (0x10000): a file that runs gives it, one
    ; that another program has open does not. What comes further down ends
    ; every program with the file, and must not get to that one.
    System::Call 'kernel32::CreateFileW(w "$INSTDIR\hushmic.exe", i 0x10000, i 7, p 0, i 3, i 0, p 0) p .r1'
    ${If} $1 P= -1
      ${If} ${Cmd} `MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(setup_in_use)" /SD IDCANCEL IDCANCEL`
        ${ExitDo}
      ${EndIf}
      StrCpy $0 8
    ${Else}
      System::Call 'kernel32::CloseHandle(p r1)'
      ${If} ${Cmd} `MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION "$(setup_running)" /SD IDCANCEL IDCANCEL`
        ${ExitDo}
      ${EndIf}
      ; asks first, and ends what does not listen
      !insertmacro RestartManager_ShutdownFile "$INSTDIR\hushmic.exe" $1
      ; That sends Ctrl+C from the console of what it ends, and leaves Setup
      ; there: no program started from a console that is gone gets to run.
      System::Call 'kernel32::FreeConsole()'
      StrCpy $0 40
    ${EndIf}
    Call ${UN}WaitUntilFree
  ${Loop}
  ${If} $5 P<> 0
    System::Call 'user32::IsWindow(p r5) i .r0'
    ${If} $0 = 0 ; it closed too late for an answer, or was ended
      StrCpy $closed 1
    ${EndIf}
  ${EndIf}
  ClearErrors
  ${If} $free <> 1
    SetErrors
  ${EndIf}
FunctionEnd

; What ran before runs again, in the tray and in the mode it was in.
Function ${UN}StartAgain
  ${If} $closed = 1
    StrCpy $closed 0
    StrCpy $0 "--tray"
    ${If} $mode != ""
      StrCpy $0 "--tray $mode"
    ${EndIf}
    Call ${UN}Launch
  ${EndIf}
FunctionEnd

; Starts HushMic with the switches $0 and the rights of the user who is
; signed in: when this program has administrator rights, Windows' desktop
; starts it, from a shortcut. (A session without a desktop, as a remote
; command has it, knows only one kind of rights.)
Function ${UN}Launch
  UserInfo::GetAccountType
  Pop $1
  System::Call 'user32::GetShellWindow() p .r2'
  ${If} $1 != "Admin"
  ${OrIf} $2 P= 0
    ; HushMic runs on after Setup and gets none of its standard handles: who
    ; captures Setup's output would wait for HushMic's end, and what is left
    ; of a console that is gone are numbers that may mean other files now.
    System::Call 'kernel32::SetStdHandle(i -10, p 0)'
    System::Call 'kernel32::SetStdHandle(i -11, p 0)'
    System::Call 'kernel32::SetStdHandle(i -12, p 0)'
    Exec '"$INSTDIR\hushmic.exe" $0'
    Return
  ${EndIf}
  GetTempFileName $1
  Delete "$1"
  CreateShortcut "$1.lnk" "$INSTDIR\hushmic.exe" "$0"
  Exec '"$WINDIR\explorer.exe" "$1.lnk"'
  ; the shortcut has to stay until HushMic answers
  ${For} $2 1 40
    Sleep 250
    nsExec::Exec /TIMEOUT=10000 '"$INSTDIR\hushmic.exe" status'
    Pop $0
    ${If} $0 == 0
      ${ExitFor}
    ${EndIf}
  ${Next}
  Delete "$1.lnk"
FunctionEnd

; One setup or uninstaller at a time: a double click too many brings the
; first one to the front.
Function ${UN}OnlyOne
  System::Call 'kernel32::CreateMutexW(p 0, i 0, w "Local\HushMicSetup") p .r0 ?e'
  Pop $0
  ${If} $0 = 183 ; ERROR_ALREADY_EXISTS
    ; the title as the pages make it
    FindWindow $0 "#32770" "$(^SetupCaption) "
    ${If} $0 P= 0
      FindWindow $0 "#32770" "$(^UninstallCaption)"
    ${EndIf}
    ${If} $0 P<> 0
      System::Call 'user32::SetForegroundWindow(p r0)'
    ${EndIf}
    SetErrorLevel 5
    Quit
  ${EndIf}
FunctionEnd

!macroend
!insertmacro CLOSE_AND_START ""
!insertmacro CLOSE_AND_START "un."

; ---------------------------------------------------------------------------
; Setup
; ---------------------------------------------------------------------------

!macro REFUSE TEXT
  MessageBox MB_OK|MB_ICONSTOP "${TEXT}" /SD IDOK
  SetErrorLevel 2
  Quit
!macroend

Function .onInit
  ${IfNot} ${IsNativeAMD64}
    !insertmacro REFUSE "$(setup_other_processor)"
  ${EndIf}
  ; 24H2: the first one that opens no console window for a program that asks
  ; for none in its manifest
  ${IfNot} ${AtLeastBuild} 26100
    !insertmacro REFUSE "$(setup_old_windows)"
  ${EndIf}
  System::Call 'kernel32::IsProcessorFeaturePresent(i 40) i .r0' ; AVX2
  ${If} $0 = 0
    !insertmacro REFUSE "$(setup_old_processor)"
  ${EndIf}
  Call CheckUser
  Call OnlyOne

  StrCpy $version "${VERSION}"
  ; an installed HushMic is updated where it is
  ReadRegStr $0 HKCU "${UNINSTALL_KEY}" "InstallLocation"
  ${If} $0 != ""
  ${AndIf} ${FileExists} "$0\hushmic.exe"
    StrCpy $INSTDIR $0
    ReadRegStr $installed HKCU "${UNINSTALL_KEY}" "DisplayVersion"
  ${EndIf}
FunctionEnd

; Everything goes to the user this setup runs as. That is the wrong one when
; a user without administrator rights typed an administrator's password, and
; nobody for a service that rolls programs out.
Function CheckUser
  System::Call 'advapi32::GetUserNameW(w .r0, *i 257)'
  StrCpy $user $0
  ; the name of the user who is signed in here (5: WTSUserName)
  System::Call 'wtsapi32::WTSQuerySessionInformationW(p 0, i -1, i 5, *p .r1, *i) i .r0'
  ${If} $0 <> 0
    System::Call 'kernel32::lstrcpynW(w .r0, p r1, i 257)'
    System::Call 'wtsapi32::WTSFreeMemory(p r1)'
    StrCpy $me $0
    ${If} $me != ""
    ${AndIf} $me != $user
      !insertmacro REFUSE "$(setup_other_user)"
    ${EndIf}
  ${EndIf}
  ; a service's profile lies in Windows' own folder
  StrLen $0 "$WINDIR\"
  StrCpy $0 $PROFILE $0
  ${If} $0 == "$WINDIR\"
    SetErrorLevel 2
    Quit
  ${EndIf}
FunctionEnd

; Refuses FOLDER and what lies in it: HushMic has its settings or its log
; there, and the uninstaller deletes it whole.
!macro NOT_IN FOLDER
  StrLen $0 "${FOLDER}\"
  StrCpy $0 "$INSTDIR\" $0
  ${If} $0 == "${FOLDER}\"
    StrCpy $folder "${FOLDER}"
    MessageBox MB_OK|MB_ICONSTOP "$(setup_own_folder)" /SD IDOK
    SetErrors
    Return
  ${EndIf}
!macroend

; Sets the error flag, and says why, when HushMic can't be in $INSTDIR.
Function CheckFolder
  !insertmacro NOT_IN "$LOCALAPPDATA\HushMic"
  !insertmacro NOT_IN "$APPDATA\HushMic"
  StrCpy $1 0
  ${IfNot} ${FileExists} "$INSTDIR\*.*"
    StrCpy $1 1
  ${EndIf}
  ClearErrors
  CreateDirectory "$INSTDIR"
  GetTempFileName $0 "$INSTDIR"
  ${If} ${Errors}
    StrCpy $folder $INSTDIR
    MessageBox MB_OK|MB_ICONSTOP "$(setup_folder)" /SD IDOK
    SetErrors
    Return
  ${EndIf}
  Delete "$0"
  ; A silent setup has no page that looks for room. One that finds none while
  ; it writes leaves half a program, and HushMic was closed for it.
  StrCpy $2 1
  ${If} ${Silent}
    SectionGetSize 0 $0 ; in KB
    System::Call 'kernel32::GetDiskFreeSpaceExW(w "$INSTDIR", *l .r3, p 0, p 0) i .r4'
    System::Int64Op $3 / 1024
    Pop $3
    ${If} $4 <> 0
    ${AndIf} $3 L< $0
      StrCpy $2 0
    ${EndIf}
  ${EndIf}
  ${If} $1 = 1
    RMDir "$INSTDIR"
  ${EndIf}
  ClearErrors
  ${If} $2 = 0
    SetErrors
  ${EndIf}
FunctionEnd

; An update stays where HushMic is.
Function FolderShow
  ${If} $installed != ""
    SendMessage $mui.Header.Text ${WM_SETTEXT} 0 "STR:HushMic $version"
    SendMessage $mui.Header.SubText ${WM_SETTEXT} 0 "STR:"
    SendMessage $mui.DirectoryPage.Text ${WM_SETTEXT} 0 "STR:$(setup_update)"
    SendMessage $mui.DirectoryPage.Directory ${EM_SETREADONLY} 1 0
    EnableWindow $mui.DirectoryPage.BrowseButton 0
  ${EndIf}
FunctionEnd

; Whatever is in the way: the user can put it right and choose Install again.
Function FolderLeave
  Call CheckFolder
  ${If} ${Errors}
    Abort
  ${EndIf}
  Call AskToQuit
  ${If} ${Errors}
    Abort
  ${EndIf}
  StrCpy $ready 1
FunctionEnd

Section
  ; all of it goes through a temporary file, which needs as much again
  AddSize ${SHIPPED_KB}
  ${If} $ready <> 1
    Call CheckFolder
    ${If} ${Errors}
      SetErrorLevel 2
      Abort
    ${EndIf}
    Call AskToQuit
    ${If} ${Errors}
      SetErrorLevel 5
      Abort
    ${EndIf}
  ${EndIf}
  Call EndTheRest
  ${If} ${Errors}
    Call StartAgain
    SetErrorLevel 5
    Abort
  ${EndIf}

  Call RemoveLeftOver
  SetOutPath "$INSTDIR"
  File /r "${STAGE}\*.*"
  File "/oname=${LIST}" "${WORK}\files.txt"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "HushMic"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\hushmic.exe"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "HushMic"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "URLInfoAbout" "https://hushmic.org"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "URLUpdateInfo" "https://github.com/Fovty/HushMic/releases"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "HelpLink" "https://github.com/Fovty/HushMic/issues"
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "EstimatedSize" $0

  nsExec::ExecToLog /TIMEOUT=60000 '"$INSTDIR\hushmic.exe" shell-integration install'
  Pop $0
  ${If} $0 == "error"
    MessageBox MB_OK|MB_ICONEXCLAMATION "$(setup_blocked)" /SD IDOK
    SetErrorLevel 3
    StrCpy $closed 0
  ${ElseIf} $0 != 0
    ; HushMic runs, only Windows did not take all it was told: at least the
    ; entry in the Start menu
    CreateShortcut "$SMPROGRAMS\HushMic.lnk" "$INSTDIR\hushmic.exe"
  ${EndIf}

  ${If} $installed == ""
  ${AndIf} $0 != "error"
    ; a portable copy that runs makes room for the installed one
    Call NoteMode
    nsExec::Exec /TIMEOUT=60000 '"$INSTDIR\hushmic.exe" quit'
    Pop $0
    ${If} $0 == 0
      StrCpy $closed 1
    ${EndIf}
  ${EndIf}
  Call StartAgain
SectionEnd

; A setup that did not get to its end: HushMic was there before.
Function .onInstFailed
  Call StartAgain
FunctionEnd

Function OpenHushMic
  StrCpy $0 ""
  Call Launch
FunctionEnd

; Deletes the files that the version before installed and this one does not
; have any more. LIST names what a setup installed, one per line.
Function RemoveLeftOver
  ClearErrors
  FileOpen $0 "$INSTDIR\${LIST}" r
  ${If} ${Errors}
    Return
  ${EndIf}
  ${Do}
    FileRead $0 $1
    ${If} ${Errors}
      ${ExitDo}
    ${EndIf}
    ; without the end of the line
    ${Do}
      StrCpy $2 $1 1 -1
      ${If} $2 != "$\r"
      ${AndIf} $2 != "$\n"
        ${ExitDo}
      ${EndIf}
      StrCpy $1 $1 -1
    ${Loop}
    ; only what lies in our folder, whatever the list says
    StrCpy $3 0
    ${Do}
      StrCpy $2 $1 2 $3
      IntOp $3 $3 + 1
      ${If} $2 == ".."
        ${ExitDo}
      ${EndIf}
    ${LoopUntil} $2 == ""
    ${If} $2 == ""
    ${AndIf} $1 != ""
      !insertmacro SKIP_SHIPPED $1 kept
      Delete "$INSTDIR\$1"
      ${GetParent} "$INSTDIR\$1" $2
      RMDir "$2"
      kept:
      ClearErrors
    ${EndIf}
  ${Loop}
  FileClose $0
FunctionEnd

; ---------------------------------------------------------------------------
; Uninstaller
; ---------------------------------------------------------------------------

; "1": it goes too
Var settings
Var usb
Var cable
Var stays ; "1": a driver stays, because hushmic.exe can't be started
; the boxes; 0 when there is nothing to remove
Var settings_box
Var usb_box
Var cable_box

Function un.onInit
  Call un.OnlyOne
  StrCpy $version "${VERSION}"
  ${GetParameters} $1
  ClearErrors
  ${GetOptions} $1 "/PURGE" $2
  ${IfNot} ${Errors}
    StrCpy $settings 1
  ${EndIf}
  ClearErrors
  ${GetOptions} $1 "/DRIVERS" $2
  ${IfNot} ${Errors}
    Call un.FindDrivers
  ${EndIf}
FunctionEnd

; The note that VB-CABLE is one HushMic installed (hushmic-live, win/cable.rs)
!define CABLE_NOTE "vb-cable.json"

; Sets $usb and $cable: which drivers HushMic installed. It prints their
; names, one per line.
Function un.FindDrivers
  StrCpy $usb 0
  StrCpy $cable 0
  StrCpy $stays 0
  ; (/MBCS: else nsExec guesses whether this is UTF-16, and with both names
  ; it guesses wrong)
  nsExec::ExecToStack /MBCS /TIMEOUT=60000 '"$INSTDIR\hushmic.exe" driver installed'
  Pop $1
  Pop $2
  ${If} $1 == 0
    StrCpy $0 0
    ${Do}
      StrCpy $1 $2 7 $0
      ${If} $1 == "usb-mic"
        StrCpy $usb 1
      ${EndIf}
      StrCpy $3 $2 8 $0
      ${If} $3 == "vb-cable"
        StrCpy $cable 1
      ${EndIf}
      IntOp $0 $0 + 1
    ${LoopUntil} $1 == ""
  ${ElseIf} ${FileExists} "$LOCALAPPDATA\HushMic\${CABLE_NOTE}"
  ${OrIf} ${FileExists} "$WINDIR\Sysnative\drivers\HushMicUsbipFilter-*.sys"
    ; hushmic.exe is missing or something blocks it, and only it can remove
    ; them. (The second file is the USB microphone's.)
    StrCpy $stays 1
  ${EndIf}
FunctionEnd

Function un.Options
  !insertmacro MUI_HEADER_TEXT "$(MUI_UNTEXT_CONFIRM_TITLE)" "$(MUI_UNTEXT_CONFIRM_SUBTITLE)"
  Call un.FindDrivers
  nsDialogs::Create 1018
  Pop $0
  ${If} $0 == error
    Abort
  ${EndIf}
  ${NSD_CreateLabel} 0 0 100% 20u "$(^UninstallingText)"
  Pop $0
  ${NSD_CreateText} 0 24u 100% 12u "$INSTDIR"
  Pop $0
  ${NSD_Edit_SetReadOnly} $0 1

  ${NSD_CreateCheckbox} 0 50u 100% 12u "$(setup_remove_settings)"
  Pop $settings_box
  ${If} $settings = 1
    ${NSD_Check} $settings_box
  ${EndIf}
  StrCpy $1 66 ; the next one's place
  ; Nothing else needs the USB driver HushMic installed. VB-CABLE may be in
  ; use elsewhere: the user decides.
  StrCpy $usb_box 0
  ${If} $usb = 1
    ${NSD_CreateCheckbox} 0 $1u 100% 12u "$(setup_remove_usb)"
    Pop $usb_box
    ${NSD_Check} $usb_box
    IntOp $1 $1 + 16
  ${EndIf}
  StrCpy $cable_box 0
  ${If} $cable = 1
    ${NSD_CreateCheckbox} 0 $1u 100% 12u "$(setup_remove_cable)"
    Pop $cable_box
    IntOp $1 $1 + 16
  ${EndIf}
  ${If} $1 > 66
    IntOp $1 $1 + 2
    ${NSD_CreateLabel} 0 $1u 100% 12u "$(setup_remove_rights)"
    Pop $0
  ${ElseIf} $stays = 1
    ${NSD_CreateLabel} 0 68u 100% 24u "$(setup_drivers_stay)"
    Pop $0
  ${EndIf}
  SendMessage $mui.Button.Next ${WM_SETTEXT} 0 "STR:$(^UninstallBtn)"
  nsDialogs::Show
FunctionEnd

Function un.OptionsLeave
  ${NSD_GetState} $settings_box $settings
  ${If} $usb_box <> 0
    ${NSD_GetState} $usb_box $usb
  ${EndIf}
  ${If} $cable_box <> 0
    ${NSD_GetState} $cable_box $cable
  ${EndIf}
  Call un.AskToQuit
  ${If} ${Errors}
    Abort
  ${EndIf}
  StrCpy $ready 1
FunctionEnd

; Runs until the driver is gone or the user lets it stay. Windows asks for
; the rights it takes.
!macro REMOVE_DRIVER NAME STAYS
  ${Do}
    nsExec::ExecToLog '"$INSTDIR\hushmic.exe" driver remove ${NAME}'
    Pop $0
    ${If} $0 == 10 ; gone after a restart
      SetRebootFlag true
    ${EndIf}
    ${If} $0 == 0
    ${OrIf} $0 == 10
      ${ExitDo}
    ${EndIf}
  ${LoopWhile} ${Cmd} `MessageBox MB_YESNO|MB_ICONEXCLAMATION "${STAYS}" /SD IDNO IDYES`
!macroend

; Deletes what HushMic wrote down: the log, the window's size, copies of files
; that were cleaned. While VB-CABLE stays, so does the note that HushMic
; installed it: with that the next HushMic can still remove it.
Function un.RemoveState
  Call un.FindDrivers
  ${If} $cable = 1
  ${OrIf} $stays = 1
    Rename "$LOCALAPPDATA\HushMic\${CABLE_NOTE}" "$PLUGINSDIR\${CABLE_NOTE}"
  ${EndIf}
  RMDir /r "$LOCALAPPDATA\HushMic"
  ${If} ${FileExists} "$PLUGINSDIR\${CABLE_NOTE}"
    CreateDirectory "$LOCALAPPDATA\HushMic"
    Rename "$PLUGINSDIR\${CABLE_NOTE}" "$LOCALAPPDATA\HushMic\${CABLE_NOTE}"
  ${EndIf}
FunctionEnd

Section "Uninstall"
  ${If} $ready <> 1
    Call un.AskToQuit
    ${If} ${Errors}
      SetErrorLevel 5
      Abort
    ${EndIf}
  ${EndIf}
  Call un.EndTheRest
  ${If} ${Errors}
    Call un.StartAgain
    SetErrorLevel 5
    Abort
  ${EndIf}
  ; a folder that is some process's current one can't be removed
  SetOutPath "$TEMP"

  ${If} $usb = 1
    !insertmacro REMOVE_DRIVER "usb-mic" "$(setup_usb_stays)"
  ${EndIf}
  ${If} $cable = 1
    !insertmacro REMOVE_DRIVER "vb-cable" "$(setup_cable_stays)"
  ${EndIf}

  nsExec::ExecToLog /TIMEOUT=60000 '"$INSTDIR\hushmic.exe" shell-integration remove'
  Pop $0
  ${If} $0 != 0
    ; it can't run any more: what the user would stumble over
    Delete "$SMPROGRAMS\HushMic.lnk"
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "HushMic"
  ${EndIf}
  Call un.RemoveState

  ; never a whole folder: the user chose it, and may have put things there
  !insertmacro DELETE_SHIPPED
  Delete "$INSTDIR\${LIST}"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"

  ${If} $settings = 1
    RMDir /r "$APPDATA\HushMic"
  ${EndIf}
  DeleteRegKey HKCU "${UNINSTALL_KEY}"

  ${If} ${RebootFlag}
    SetErrorLevel 3010
  ${EndIf}
SectionEnd
