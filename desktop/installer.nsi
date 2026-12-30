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
  Exec '"$INSTDIR\${PROGRAM}"'
FunctionEnd

; Files of a running app can't be replaced. Up to version 0.2 the app ran as python\pythonw.exe.
!macro CheckFile FILE
  IfFileExists "${FILE}" 0 +6
  ClearErrors
  FileOpen $0 "${FILE}" a
  IfErrors 0 +2
  StrCpy $1 "open"
  FileClose $0
!macroend
!macro CheckClosed UN
Function ${UN}CheckClosed
  again:
  StrCpy $1 ""
  !insertmacro CheckFile "$INSTDIR\${PROGRAM}"
  !insertmacro CheckFile "$INSTDIR\python\pythonw.exe"
  StrCmp $1 "" done
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Close ${NAME}, wait half a minute, and press Retry." /SD IDCANCEL IDRETRY again
  Abort
  done:
FunctionEnd
!macroend
; What the app's versions put there, and nothing else.
!macro RemoveApp
  RMDir /r "$INSTDIR\python"
  RMDir /r "$INSTDIR\core"
  RMDir /r "$INSTDIR\desktop"
  RMDir /r "$INSTDIR\model"
  Delete "$INSTDIR\${PROGRAM}"
  Delete "$INSTDIR\onnxruntime.dll"
  Delete "$INSTDIR\pdfium.dll"
  Delete "$INSTDIR\msvcp140.dll"
  Delete "$INSTDIR\msvcp140_1.dll"
  Delete "$INSTDIR\vcruntime140.dll"
  Delete "$INSTDIR\vcruntime140_1.dll"
  Delete "$INSTDIR\recognise.onnx"
  Delete "$INSTDIR\licenses.txt"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\THIRD-PARTY.md"
!macroend
!insertmacro CheckClosed ""
!insertmacro CheckClosed "un."

Section
  Call CheckClosed
  !insertmacro RemoveApp
  SetOutPath "$INSTDIR"
  File /r "${FROM}\*"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\${NAME}.lnk" "$INSTDIR\${PROGRAM}"
  CreateShortcut "$DESKTOP\${NAME}.lnk" "$INSTDIR\${PROGRAM}"
  WriteRegStr HKCU "${KEY}" "DisplayName" "${NAME}"
  WriteRegStr HKCU "${KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${KEY}" "DisplayIcon" "$INSTDIR\${PROGRAM}"
  WriteRegStr HKCU "${KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${KEY}" "EstimatedSize" ${SIZE}
  WriteRegDWORD HKCU "${KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${KEY}" "NoRepair" 1
SectionEnd

Section "Uninstall"
  Call un.CheckClosed
  ; Only the app's own files. What it remembers stays, in case it is installed again.
  !insertmacro RemoveApp
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${NAME}.lnk"
  Delete "$DESKTOP\${NAME}.lnk"
  DeleteRegKey HKCU "${KEY}"
SectionEnd
