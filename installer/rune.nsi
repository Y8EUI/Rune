; Rune's setup: per user, no administrator. Built by tools/dist.sh (makensis -DVERSION=... -DDIST=... -DOUT=...).
; /S installs silently (updates); it starts Rune again when it was running, and with /OPEN its window too.
; The new version is laid out whole in "$INSTDIR\.new" and started there once (--check) before anything of the old one is touched; then the
; two change places by renaming. The old one stays in ".old" until the new recorder runs, and comes back when it does not. A PC that
; goes off between the renames runs this setup again at the next sign-in (RunOnce).
; -DTARGET=amd64-unicode makes a 64-bit setup, for a Wine that runs nothing else.
!ifdef TARGET
  Target ${TARGET}
!endif
Unicode true
!include MUI2.nsh
!include LogicLib.nsh
!include FileFunc.nsh
!include Sections.nsh
!include x64.nsh
!include WinVer.nsh

Name "Rune"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\Rune"
InstallDirRegKey HKCU "Software\RuneRecorder" "Folder"
RequestExecutionLevel user
SetCompressor /SOLID lzma
ManifestDPIAware true
ShowInstDetails nevershow
ShowUninstDetails nevershow
BrandingText "Rune ${VERSION}"
VIProductVersion "${VERSION}.0"
VIAddVersionKey ProductName "Rune"
VIAddVersionKey FileDescription "Rune Setup"
VIAddVersionKey FileVersion "${VERSION}"
VIAddVersionKey ProductVersion "${VERSION}"
VIAddVersionKey CompanyName "Rune"
VIAddVersionKey OriginalFilename "Rune-Setup.exe"
VIAddVersionKey Comments "Free and open source: https://github.com/Y8EUI/Rune"
VIAddVersionKey LegalCopyright "GPL-2.0-or-later"

!define UNINST "Software\Microsoft\Windows\CurrentVersion\Uninstall\RuneRecorder"
!define MUI_ICON "..\assets\app.ico"
!define MUI_UNICON "..\assets\app.ico"
!define MUI_WELCOMEFINISHPAGE_BITMAP "wizard.bmp"
!define MUI_UNWELCOMEFINISHPAGE_BITMAP "wizard.bmp"
!define MUI_HEADERIMAGE
!define MUI_HEADERIMAGE_BITMAP "header.bmp"
!define MUI_HEADERIMAGE_RIGHT
!define MUI_ABORTWARNING
!define MUI_COMPONENTSPAGE_NODESC
!define MUI_FINISHPAGE_RUN "$INSTDIR\RuneStudio.exe"
!define MUI_LANGDLL_REGISTRY_ROOT HKCU
!define MUI_LANGDLL_REGISTRY_KEY "Software\RuneRecorder"
!define MUI_LANGDLL_REGISTRY_VALUENAME "SetupLanguage"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!include languages.nsh
!insertmacro MUI_RESERVEFILE_LANGDLL


Var WasRunning
Var Update
Var Bad
!define ONCE "Software\Microsoft\Windows\CurrentVersion\RunOnce"

; What the folder holds, one by one: a folder of the user's own beside it is never moved.
!macro EachThing STEP
  !insertmacro ${STEP} "RuneRecorder.exe"
  !insertmacro ${STEP} "RuneStudio.exe"
  !insertmacro ${STEP} "assets"
  !insertmacro ${STEP} "licenses"
  !insertmacro ${STEP} "LICENSE.txt"
  !insertmacro ${STEP} "THIRD-PARTY-NOTICES.md"
  !insertmacro ${STEP} "uninstall.exe"
!macroend
; An antivirus may hold what was just written: some patience for each.
!macro Move FROM TO
  StrCpy $2 0
  ${Do}
    ${IfNot} ${FileExists} "${FROM}"
      ${ExitDo}
    ${EndIf}
    ClearErrors
    Rename "${FROM}" "${TO}"
    ${IfNot} ${Errors}
      ${ExitDo}
    ${EndIf}
    Sleep 250
    IntOp $2 $2 + 1
  ${LoopUntil} $2 >= 40
  ${If} $2 >= 40
    StrCpy $Bad 1
  ${EndIf}
!macroend
!macro SwapIn THING
  ${If} $Bad = 0
    !insertmacro Move "$INSTDIR\${THING}" "$INSTDIR\.old\${THING}"
  ${EndIf}
  ${If} $Bad = 0
    !insertmacro Move "$INSTDIR\.new\${THING}" "$INSTDIR\${THING}"
  ${EndIf}
!ifdef CUT
  ; A test's power cut, half way.
  !if "${THING}" == "RuneStudio.exe"
    SetErrorLevel 9
    Quit
  !endif
!endif
!macroend
!macro SwapBack THING
  ${If} ${FileExists} "$INSTDIR\.old\${THING}"
    RMDir /r "$INSTDIR\${THING}"
    Delete "$INSTDIR\${THING}"
    !insertmacro Move "$INSTDIR\.old\${THING}" "$INSTDIR\${THING}"
  ${EndIf}
!macroend

; The version before is there and runs again; its window says why.
Function Back
  CreateDirectory "$LOCALAPPDATA\RuneRecorder"
  FileOpen $0 "$LOCALAPPDATA\RuneRecorder\update-back.txt" w
  FileWrite $0 "${VERSION}"
  FileClose $0
  RMDir /r "$INSTDIR\.new"
  RMDir /r "$INSTDIR\.old"
  DeleteRegValue HKCU "${ONCE}" "RuneSetup"
  ${If} $WasRunning = 1
    Exec '"$INSTDIR\RuneRecorder.exe" --background'
  ${EndIf}
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/OPEN" $1
  ${IfNot} ${Errors}
    Exec '"$INSTDIR\RuneStudio.exe"'
  ${EndIf}
  SetErrorLevel 3
FunctionEnd

; Asks a running Rune to end by itself (a recording is finished properly), then waits for its files.
!macro StopRune un
Function ${un}StopRune
  StrCpy $WasRunning 0
  ; The window first, politely (it writes what is unsaved as a draft), then for certain.
  nsExec::Exec 'taskkill /IM RuneStudio.exe'
  Pop $0
  ${If} $0 = 0
    Sleep 1500
    nsExec::Exec 'taskkill /IM RuneStudio.exe /F'
    Pop $0
  ${EndIf}
  System::Call 'kernel32::OpenMutexW(i 0x100000, i 0, w "Local\RuneRecorder.Engine") p .r0'
  ${If} $0 <> 0
    System::Call 'kernel32::CloseHandle(p r0)'
    StrCpy $WasRunning 1
    ${If} ${FileExists} "$INSTDIR\RuneRecorder.exe"
      nsExec::Exec '"$INSTDIR\RuneRecorder.exe" --exit'
      Pop $0
    ${EndIf}
  ${EndIf}
  StrCpy $1 0
  ${Do}
    ClearErrors
    ${IfNot} ${FileExists} "$INSTDIR\RuneRecorder.exe"
      ${ExitDo}
    ${EndIf}
    FileOpen $0 "$INSTDIR\RuneRecorder.exe" a
    ${IfNot} ${Errors}
      FileClose $0
      ${ExitDo}
    ${EndIf}
    Sleep 250
    IntOp $1 $1 + 1
  ${LoopUntil} $1 >= 80
FunctionEnd
!macroend
!insertmacro StopRune ""
!insertmacro StopRune "un."

Function .onInit
  ${WinVerGetBuild} $0
  ${IfNot} ${RunningX64}
  ${OrIf} $0 < 19041
    MessageBox MB_OK|MB_ICONSTOP "$(Need64)" /SD IDOK
    Abort
  ${EndIf}
  !insertmacro MUI_LANGDLL_DISPLAY
  StrCpy $Update 0
  ReadRegStr $0 HKCU "Software\RuneRecorder" "Folder"
  ${If} $0 != ""
    StrCpy $Update 1
  ${EndIf}
  Call Boxes
FunctionEnd

; A folder with other things in it is not Rune's to clear: it takes one of its own inside.
Function OwnFolder
  ${IfNot} ${FileExists} "$INSTDIR\RuneStudio.exe"
  ${AndIfNot} ${FileExists} "$INSTDIR\RuneRecorder.exe"
    ${DirState} "$INSTDIR" $0
    ${If} $0 = 1
      StrCpy $INSTDIR "$INSTDIR\Rune"
    ${EndIf}
  ${EndIf}
FunctionEnd

; This program's first name was Kairos (KairosRust in the registry): one that is there makes room, its settings come along by
; themselves at the first start. The original Kairos is another program and stays.
Function FirstName
  ReadRegStr $R0 HKCU "Software\KairosRust" "Folder"
  ${If} $R0 == ""
    Return
  ${EndIf}
  nsExec::Exec 'taskkill /IM KairosStudio.exe /FI "WINDOWTITLE eq Kairos*"'
  Pop $0
  System::Call 'kernel32::OpenMutexW(i 0x100000, i 0, w "Local\KairosRust.Engine") p .r0'
  ${If} $0 <> 0
    System::Call 'kernel32::CloseHandle(p r0)'
    StrCpy $WasRunning 1
    nsExec::Exec '"$R0\Kairos.exe" --exit'
    Pop $0
  ${EndIf}
  StrCpy $1 0
  ${Do}
    ClearErrors
    Delete "$R0\Kairos.exe"
    Delete "$R0\KairosStudio.exe"
    ${IfNot} ${Errors}
      ${ExitDo}
    ${EndIf}
    Sleep 250
    IntOp $1 $1 + 1
  ${LoopUntil} $1 >= 80
  ; Still finishing a long recording: it stays, and the window says that both run.
  ${If} ${FileExists} "$R0\Kairos.exe"
    Return
  ${EndIf}
  RMDir /r "$R0\assets"
  RMDir /r "$R0\licenses"
  Delete "$R0\LICENSE.txt"
  Delete "$R0\THIRD-PARTY-NOTICES.md"
  Delete "$R0\uninstall.exe"
  RMDir "$R0"
  Delete "$SMPROGRAMS\Kairos.lnk"
  Delete "$DESKTOP\Kairos.lnk"
  ReadRegStr $0 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Kairos"
  ${If} $0 == '"$R0\Kairos.exe" --background'
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Kairos"
  ${EndIf}
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\KairosRust"
  DeleteRegKey HKCU "Software\KairosRust"
FunctionEnd

Section "$(SecMain)" Main
  SectionIn RO
  Call OwnFolder
  StrCpy $Bad 0
  StrCpy $WasRunning 0
  RMDir /r "$INSTDIR\.new"
  ClearErrors
  SetOutPath "$INSTDIR\.new"
  File /r "${DIST}\*.*"
  WriteUninstaller "$INSTDIR\.new\uninstall.exe"
  ${If} ${Errors}
    StrCpy $Bad 1
  ${EndIf}
  SetOutPath "$INSTDIR"
  ; Does it start on this PC at all?
  ${If} $Bad = 0
    nsExec::Exec /TIMEOUT=60000 '"$INSTDIR\.new\RuneRecorder.exe" --check'
    Pop $0
    ${If} $0 <> 0
      StrCpy $Bad 1
    ${EndIf}
  ${EndIf}
  ${If} $Bad = 0
    nsExec::Exec /TIMEOUT=60000 '"$INSTDIR\.new\RuneStudio.exe" --check'
    Pop $0
    ${If} $0 <> 0
      StrCpy $Bad 1
    ${EndIf}
  ${EndIf}
  ${If} $Bad = 1
    ; Nothing was touched: the version that is there goes on.
    Call Back
    Abort
  ${EndIf}
  Call StopRune
  ; Still running (a long recording being finished): nothing is touched rather than half of it.
  ${If} $1 >= 80
    RMDir /r "$INSTDIR\.new"
    SetErrorLevel 2
    Abort
  ${EndIf}
  Call FirstName
  ; /RUN: the recorder ran, and is to run again.
  ${If} $WasRunning = 1
    WriteRegStr HKCU "${ONCE}" "RuneSetup" '"$EXEPATH" /S /RUN'
  ${Else}
    WriteRegStr HKCU "${ONCE}" "RuneSetup" '"$EXEPATH" /S'
  ${EndIf}
  RMDir /r "$INSTDIR\.old"
  CreateDirectory "$INSTDIR\.old"
  !insertmacro EachThing SwapIn
  ${If} $Bad = 1
    !insertmacro EachThing SwapBack
    Call Back
    Abort
  ${EndIf}
  WriteRegStr HKCU "Software\RuneRecorder" "Folder" "$INSTDIR"
  WriteRegStr HKCU "${UNINST}" "DisplayName" "Rune"
  ReadRegStr $0 HKCU "${UNINST}" "DisplayVersion"
  WriteRegStr HKCU "${UNINST}" "DisplayVersionBefore" $0
  WriteRegStr HKCU "${UNINST}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINST}" "DisplayIcon" "$INSTDIR\RuneStudio.exe"
  WriteRegStr HKCU "${UNINST}" "Publisher" "Rune"
  WriteRegStr HKCU "${UNINST}" "URLInfoAbout" "https://github.com/Y8EUI/Rune"
  WriteRegStr HKCU "${UNINST}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINST}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINST}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST}" "NoRepair" 1
  RMDir "$INSTDIR\.new"
  ${GetSize} "$INSTDIR\assets" "/S=0K" $0 $1 $2
  ${GetSize} "$INSTDIR" "/S=0K /G=0" $3 $1 $2
  IntOp $0 $0 + $3
  WriteRegDWORD HKCU "${UNINST}" "EstimatedSize" $0
  CreateShortcut "$SMPROGRAMS\Rune.lnk" "$INSTDIR\RuneStudio.exe"
SectionEnd

Section "$(SecDesk)" Desk
  CreateShortcut "$DESKTOP\Rune.lnk" "$INSTDIR\RuneStudio.exe"
SectionEnd

Section "$(SecAuto)" Auto
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Rune" '"$INSTDIR\RuneRecorder.exe" --background'
SectionEnd

Section -After
  ${If} ${Silent}
    ${GetParameters} $0
    ClearErrors
    ${GetOptions} $0 "/RUN" $1
    ${IfNot} ${Errors}
      StrCpy $WasRunning 1
    ${EndIf}
    ${If} $WasRunning = 1
      Exec '"$INSTDIR\RuneRecorder.exe" --background'
      ; It holds its lock as soon as it runs. One that does not in half a minute, or is gone again, gives way to the one before.
      StrCpy $3 0
      StrCpy $4 0
      ${Do}
        Sleep 500
        System::Call 'kernel32::OpenMutexW(i 0x100000, i 0, w "Local\RuneRecorder.Engine") p .r0'
        ${If} $0 <> 0
          System::Call 'kernel32::CloseHandle(p r0)'
          IntOp $4 $4 + 1
        ${Else}
          StrCpy $4 0
        ${EndIf}
        IntOp $3 $3 + 1
        ${If} $4 >= 8
        ${OrIf} $3 >= 60
          ${ExitDo}
        ${EndIf}
      ${Loop}
      ${If} $4 < 8
        nsExec::Exec 'taskkill /IM RuneRecorder.exe /F'
        Pop $0
        StrCpy $Bad 0
        !insertmacro EachThing SwapBack
        ReadRegStr $0 HKCU "${UNINST}" "DisplayVersionBefore"
        ${If} $0 != ""
          WriteRegStr HKCU "${UNINST}" "DisplayVersion" $0
        ${EndIf}
        Call Back
        Quit
      ${EndIf}
    ${EndIf}
    ; An update asked for in the window brings it back.
    ${GetParameters} $0
    ClearErrors
    ${GetOptions} $0 "/OPEN" $1
    ${IfNot} ${Errors}
      Exec '"$INSTDIR\RuneStudio.exe"'
    ${EndIf}
  ${ElseIf} ${SectionIsSelected} ${Auto}
    ; The recorder keeps the choice in its settings.
    Exec '"$INSTDIR\RuneRecorder.exe" --background --autostart-on'
  ${Else}
    Exec '"$INSTDIR\RuneRecorder.exe" --background --autostart-off'
  ${EndIf}
  RMDir /r "$INSTDIR\.new"
  RMDir /r "$INSTDIR\.old"
  DeleteRegValue HKCU "${UNINST}" "DisplayVersionBefore"
  DeleteRegValue HKCU "${ONCE}" "RuneSetup"
SectionEnd

; Over an installed one the boxes show what is there; a silent update leaves both alone.
Function Boxes
  ${If} $Update = 1
    ${If} ${Silent}
    ${OrIfNot} ${FileExists} "$DESKTOP\Rune.lnk"
      !insertmacro UnselectSection ${Desk}
    ${EndIf}
    ReadRegStr $0 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Rune"
    ${If} ${Silent}
    ${OrIf} $0 == ""
      !insertmacro UnselectSection ${Auto}
    ${EndIf}
  ${EndIf}
FunctionEnd

Function un.onInit
  !insertmacro MUI_UNGETLANGUAGE
FunctionEnd

; Clips, settings and drafts stay (the clean-up says what goes).
Section "Uninstall"
  Call un.StopRune
  nsExec::Exec '"$INSTDIR\RuneStudio.exe" --uninstall-cleanup'
  Pop $0
  RMDir /r "$INSTDIR\.new"
  RMDir /r "$INSTDIR\.old"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\RunOnce" "RuneSetup"
  RMDir /r "$INSTDIR\assets"
  RMDir /r "$INSTDIR\licenses"
  Delete "$INSTDIR\RuneRecorder.exe"
  Delete "$INSTDIR\RuneStudio.exe"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\THIRD-PARTY-NOTICES.md"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Rune.lnk"
  Delete "$DESKTOP\Rune.lnk"
  ReadRegStr $0 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Rune"
  ${If} $0 == '"$INSTDIR\RuneRecorder.exe" --background'
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Rune"
  ${EndIf}
  DeleteRegKey HKCU "${UNINST}"
  DeleteRegKey HKCU "Software\RuneRecorder"
SectionEnd
