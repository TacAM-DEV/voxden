; Windows installer for the VoxDen client. Built by build-installer.sh:
;   makensis -DVERSION=0.4.1 -DSOURCE=dist/windows -DOUTFILE=... installer/voxden.nsi
; It installs for the current user only: no administrator needed, and the client can
; update itself in its folder.

Unicode true
!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "Sections.nsh"

!ifndef VERSION
  !error "VERSION is missing"
!endif

!define APP "VoxDen"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\VoxDen"

Name "${APP}"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\Programs\${APP}"
InstallDirRegKey HKCU "${UNINSTALL_KEY}" "InstallLocation"
RequestExecutionLevel user
SetCompressor /SOLID lzma
BrandingText "${APP} ${VERSION}"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${APP}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "FileDescription" "${APP} setup"
VIAddVersionKey "LegalCopyright" "GNU General Public License, version 3"

!define MUI_ICON "assets/logo.ico"
!define MUI_UNICON "assets/logo.ico"
!define MUI_ABORTWARNING
!define MUI_COMPONENTSPAGE_SMALLDESC

!define MUI_WELCOMEPAGE_TEXT "This installs ${APP} ${VERSION}, voice chat for small groups.$\r$\n$\r$\nNo administrator rights are needed: ${APP} is installed for you only, and it can update itself later.$\r$\n$\r$\nIf ${APP} is running, close it first."
!insertmacro MUI_PAGE_WELCOME
!define MUI_LICENSEPAGE_BUTTON "&Next >"
!define MUI_LICENSEPAGE_TEXT_BOTTOM "${APP} is free software. You do not have to accept anything to use it."
!insertmacro MUI_PAGE_LICENSE "${SOURCE}/LICENSE.txt"
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\voxden.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Start ${APP}"
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

Section "${APP}" SecApp
  SectionIn RO
  SetOutPath "$INSTDIR"
  ; Windows asks to retry while the old program is still running.
  SetOverwrite on
  File "${SOURCE}/voxden.exe"
  File "${SOURCE}/LICENSE.txt"
  File "${SOURCE}/THIRD-PARTY.txt"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  CreateShortCut "$SMPROGRAMS\${APP}.lnk" "$INSTDIR\voxden.exe"

  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${APP}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "${APP}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\voxden.exe"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "URLInfoAbout" "https://github.com/zGLados/voxden"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
SectionEnd

Section "Desktop shortcut" SecDesktop
  CreateShortCut "$DESKTOP\${APP}.lnk" "$INSTDIR\voxden.exe"
SectionEnd

Section "Take over TeamSpeak 3 settings" SecTs3
  ; Only fills settings that VoxDen does not have yet; never changes TeamSpeak.
  DetailPrint "Taking over the settings of TeamSpeak 3..."
  ExecWait '"$INSTDIR\voxden.exe" --take-over-ts3' $0
  ${If} ${FileExists} "$APPDATA\${APP}\ts3-settings.txt"
    FileOpen $1 "$APPDATA\${APP}\ts3-settings.txt" r
    ${Do}
      ; The client writes it as UTF-16 on Windows, for names with umlauts.
      FileReadUTF16LE $1 $2
      ${If} ${Errors}
        ${Break}
      ${EndIf}
      ; Without the line end.
      StrCpy $3 $2 2 -2
      ${If} $3 == "$\r$\n"
        StrCpy $2 $2 -2
      ${EndIf}
      DetailPrint "  $2"
    ${Loop}
    FileClose $1
  ${EndIf}
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SecApp} "The ${APP} program."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecDesktop} "A shortcut on the desktop."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecTs3} "Nickname, microphone, speakers, push to talk or voice activation, noise suppression and volumes from TeamSpeak 3. Only if ${APP} has no settings yet; TeamSpeak stays as it is."
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Function .onInit
  ; Without TeamSpeak 3 there is nothing to take over.
  ${IfNot} ${FileExists} "$APPDATA\TS3Client\settings.db"
    !insertmacro UnselectSection ${SecTs3}
    !insertmacro SetSectionFlag ${SecTs3} ${SF_RO}
  ${EndIf}
FunctionEnd

Section "Uninstall"
  Delete "$INSTDIR\voxden.exe"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\THIRD-PARTY.txt"
  ; Left behind by a self-update.
  Delete "$INSTDIR\voxden.exe.old"
  Delete "$INSTDIR\voxden.exe.new"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${APP}.lnk"
  Delete "$DESKTOP\${APP}.lnk"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  ; Settings and the identity stay in %APPDATA%\VoxDen: without the identity the user
  ; would lose their rights on every server.
SectionEnd
