; Installs for the current user only, so Windows asks for no administrator password.
Unicode true
!include "MUI2.nsh"
!define NAME "Analog to Digital Highlighter"
!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\AnalogToDigitalHighlighter"
Name "${NAME}"
OutFile "${TO}"
InstallDir "$LOCALAPPDATA\Programs\Analog to Digital Highlighter"
RequestExecutionLevel user
SetCompressor /SOLID lzma
BrandingText " "
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${NAME}"
VIAddVersionKey "FileDescription" "${NAME} Setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" ""

!define MUI_ICON "icon.ico"
!define MUI_UNICON "icon.ico"
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_FUNCTION Open
!define MUI_FINISHPAGE_RUN_TEXT "Open ${NAME}"
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Function Open
  Exec '"$INSTDIR\python\pythonw.exe" "$INSTDIR\desktop\main.py"'
FunctionEnd

; Files of a running app can't be replaced.
!macro CheckClosed UN
Function ${UN}CheckClosed
  again:
  IfFileExists "$INSTDIR\python\pythonw.exe" 0 done
  ClearErrors
  FileOpen $0 "$INSTDIR\python\pythonw.exe" a
  IfErrors 0 closed
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Close ${NAME}, wait half a minute, and press Retry." /SD IDCANCEL IDRETRY again
  Abort
  closed:
  FileClose $0
  done:
FunctionEnd
!macroend
!insertmacro CheckClosed ""
!insertmacro CheckClosed "un."

Section
  Call CheckClosed
  RMDir /r "$INSTDIR\python"
  RMDir /r "$INSTDIR\core"
  RMDir /r "$INSTDIR\desktop"
  RMDir /r "$INSTDIR\model"
  SetOutPath "$INSTDIR"
  File /r "${FROM}\*"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  SetOutPath "$INSTDIR\desktop"
  CreateShortcut "$SMPROGRAMS\${NAME}.lnk" "$INSTDIR\python\pythonw.exe" '"$INSTDIR\desktop\main.py"' "$INSTDIR\desktop\icon.ico"
  CreateShortcut "$DESKTOP\${NAME}.lnk" "$INSTDIR\python\pythonw.exe" '"$INSTDIR\desktop\main.py"' "$INSTDIR\desktop\icon.ico"
  WriteRegStr HKCU "${KEY}" "DisplayName" "${NAME}"
  WriteRegStr HKCU "${KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${KEY}" "DisplayIcon" "$INSTDIR\desktop\icon.ico"
  WriteRegStr HKCU "${KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${KEY}" "EstimatedSize" ${SIZE}
  WriteRegDWORD HKCU "${KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${KEY}" "NoRepair" 1
SectionEnd

Section "Uninstall"
  Call un.CheckClosed
  ; Only the app's own folders. What it remembers stays, in case it is installed again.
  RMDir /r "$INSTDIR\python"
  RMDir /r "$INSTDIR\core"
  RMDir /r "$INSTDIR\desktop"
  RMDir /r "$INSTDIR\model"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\THIRD-PARTY.md"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${NAME}.lnk"
  Delete "$DESKTOP\${NAME}.lnk"
  DeleteRegKey HKCU "${KEY}"
SectionEnd
