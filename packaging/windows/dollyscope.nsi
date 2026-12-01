; Dollyscope installer (NSIS 3, per-user: no administrator rights needed).
; Built by scripts/package/windows.sh, which passes VERSION, SRCDIR, OUTFILE and generates
; uninstall-files.nsh (the exact files installed, so uninstall never deletes anything else).

Unicode true
ManifestDPIAware true
!include "MUI2.nsh"
!include "FileFunc.nsh"

!ifndef VERSION
  !error "pass -DVERSION=x.y.z"
!endif
!ifndef NUMVERSION
  !define NUMVERSION "${VERSION}"
!endif
!ifndef SRCDIR
  !error "pass -DSRCDIR=<staged app folder>"
!endif
!ifndef OUTFILE
  !error "pass -DOUTFILE=<installer path>"
!endif

!define APP "Dollyscope"
!define UNINST "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP}"

Name "${APP}"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\Programs\${APP}"
InstallDirRegKey HKCU "Software\${APP}" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma
BrandingText "${APP} ${VERSION}"

VIProductVersion "${NUMVERSION}.0"
VIAddVersionKey "ProductName" "${APP}"
VIAddVersionKey "FileDescription" "${APP} installer"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "© ${APP}"

!define MUI_ICON "..\icons\windows\dollyscope.ico"
!define MUI_UNICON "..\icons\windows\dollyscope.ico"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\dollyscope.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Open ${APP}"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "${SRCDIR}\licenses\EULA.txt"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Section "Install"
  SetOutPath "$INSTDIR"
  File /r "${SRCDIR}\*.*"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\${APP}.lnk" "$INSTDIR\dollyscope.exe"

  ; dollyscope:// links (license activation from the purchase page).
  WriteRegStr HKCU "Software\Classes\dollyscope" "" "URL:${APP}"
  WriteRegStr HKCU "Software\Classes\dollyscope" "URL Protocol" ""
  WriteRegStr HKCU "Software\Classes\dollyscope\DefaultIcon" "" "$INSTDIR\dollyscope.exe,0"
  WriteRegStr HKCU "Software\Classes\dollyscope\shell\open\command" "" '"$INSTDIR\dollyscope.exe" "%1"'

  ; Apps & features entry.
  WriteRegStr HKCU "${UNINST}" "DisplayName" "${APP}"
  WriteRegStr HKCU "${UNINST}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINST}" "Publisher" "${APP}"
  WriteRegStr HKCU "${UNINST}" "DisplayIcon" "$INSTDIR\dollyscope.exe"
  WriteRegStr HKCU "${UNINST}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${UNINST}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegStr HKCU "${UNINST}" "URLInfoAbout" "https://nearbycoder.github.io/dollyscope-site/"
  WriteRegDWORD HKCU "${UNINST}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINST}" "EstimatedSize" "$0"
  WriteRegStr HKCU "Software\${APP}" "InstallDir" "$INSTDIR"
SectionEnd

Section "Uninstall"
  Delete "$SMPROGRAMS\${APP}.lnk"
  !include "uninstall-files.nsh"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  ; Recordings, settings and the license stay: they live in the user's folders, not here.
  DeleteRegKey HKCU "Software\Classes\dollyscope"
  DeleteRegKey HKCU "${UNINST}"
  DeleteRegKey HKCU "Software\${APP}"
SectionEnd
