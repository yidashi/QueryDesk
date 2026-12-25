Unicode true
RequestExecutionLevel user
SetCompressor /SOLID lzma
!include "MUI2.nsh"
!include "x64.nsh"

!define ARP "Software\Microsoft\Windows\CurrentVersion\Uninstall\QueryDesk"
Name "QueryDesk"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\Programs\QueryDesk"
BrandingText "QueryDesk ${VERSION}  |  Windows x64"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "QueryDesk"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "FileDescription" "QueryDesk Setup (x64)"
VIAddVersionKey "LegalCopyright" "Copyright 2026 yidashi"

!define MUI_ICON "${APPICON}"
!define MUI_UNICON "${APPICON}"
!define MUI_ABORTWARNING
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\QueryDesk.exe"
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_UNPAGE_FINISH
!insertmacro MUI_LANGUAGE "SimpChinese"
!insertmacro MUI_LANGUAGE "English"

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "QueryDesk requires 64-bit Windows." /SD IDOK
    Abort
  ${EndIf}
  SetRegView 64
  SetShellVarContext current
FunctionEnd

Section "QueryDesk"
  SetOutPath "$INSTDIR"
  File "${PAYLOAD}/QueryDesk.exe"
  File "${PAYLOAD}/LICENSE"
  File "${PAYLOAD}/NOTICE"
  File "${PAYLOAD}/THIRD-PARTY-NOTICES.txt"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\QueryDesk.lnk" "$INSTDIR\QueryDesk.exe"
  CreateShortcut "$SMPROGRAMS\QueryDesk (软件渲染).lnk" "$INSTDIR\QueryDesk.exe" "--software"
  WriteRegStr HKCU "${ARP}" "DisplayName" "QueryDesk"
  WriteRegStr HKCU "${ARP}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${ARP}" "Publisher" "yidashi"
  WriteRegStr HKCU "${ARP}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${ARP}" "DisplayIcon" "$INSTDIR\QueryDesk.exe"
  WriteRegStr HKCU "${ARP}" "URLInfoAbout" "https://github.com/yidashi/QueryDesk"
  WriteRegStr HKCU "${ARP}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${ARP}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${ARP}" "NoModify" 1
  WriteRegDWORD HKCU "${ARP}" "NoRepair" 1
SectionEnd

Section "Uninstall"
  SetRegView 64
  SetShellVarContext current
  ; Only remove installed files. Leave connection settings and credentials alone.
  ClearErrors
  Delete "$INSTDIR\QueryDesk.exe"
  ${If} ${Errors}
    MessageBox MB_ICONSTOP "Close QueryDesk and try again." /SD IDOK
    Abort
  ${EndIf}
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\NOTICE"
  Delete "$INSTDIR\THIRD-PARTY-NOTICES.txt"
  Delete "$SMPROGRAMS\QueryDesk.lnk"
  Delete "$SMPROGRAMS\QueryDesk (软件渲染).lnk"
  DeleteRegKey HKCU "${ARP}"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
