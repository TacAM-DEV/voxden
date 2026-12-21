; Windows installer for the VoxDen client. Built by build-installer.sh:
;   makensis -DVERSION=0.4.1 -DSOURCE=dist/windows -DOUTFILE=... installer/voxden.nsi
; It installs for the current user, without administrator rights, so that the client can
; update itself in its folder; or, with /ALLUSERS and administrator rights, for everyone in
; Program Files. The page "Who uses VoxDen?" starts itself again with /ALLUSERS for that.
; A VoxDen for everyone updates with this setup: /S /ALLUSERS /D=its folder.

Unicode true
!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "Sections.nsh"
!include "FileFunc.nsh"
!include "nsDialogs.nsh"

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

; 1 = for everyone: HKLM, Program Files, the common start menu.
Var AllUsers
Var OnlyMe
Var Everyone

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

!define MUI_WELCOMEPAGE_TEXT "This installs ${APP} ${VERSION}, voice chat for small groups.$\r$\n$\r$\nYou can install it for you only, without administrator rights, or for everyone on this PC.$\r$\n$\r$\nIf ${APP} is running, close it first."
; Shown once: the setup that runs for everyone has started again.
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipForEveryone
!insertmacro MUI_PAGE_WELCOME
!define MUI_LICENSEPAGE_BUTTON "&Next >"
!define MUI_LICENSEPAGE_TEXT_BOTTOM "${APP} is free software. You do not have to accept anything to use it."
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipForEveryone
!insertmacro MUI_PAGE_LICENSE "${SOURCE}/LICENSE.txt"
Page custom ModePage ModeLeave
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_TEXT "Start ${APP}"
!define MUI_FINISHPAGE_RUN_FUNCTION StartApp
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

Section "${APP}" SecApp
  SectionIn RO
  SetOutPath "$INSTDIR"
  SetOverwrite on
  ; A running program can be renamed but not overwritten, as at an update for everyone.
  ; The old one goes at the next start (for you only) or with the next setup.
  Delete "$INSTDIR\voxden.exe.old"
  ${If} ${FileExists} "$INSTDIR\voxden.exe"
    Rename "$INSTDIR\voxden.exe" "$INSTDIR\voxden.exe.old"
  ${EndIf}
  ; Written again below if it is still wanted.
  Delete "$INSTDIR\take-over-ts3"
  File "${SOURCE}/voxden.exe"
  File "${SOURCE}/LICENSE.txt"
  File "${SOURCE}/THIRD-PARTY.txt"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  CreateShortCut "$SMPROGRAMS\${APP}.lnk" "$INSTDIR\voxden.exe"

  WriteRegStr SHCTX "${UNINSTALL_KEY}" "DisplayName" "${APP}"
  WriteRegStr SHCTX "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr SHCTX "${UNINSTALL_KEY}" "Publisher" "${APP}"
  WriteRegStr SHCTX "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\voxden.exe"
  WriteRegStr SHCTX "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr SHCTX "${UNINSTALL_KEY}" "URLInfoAbout" "https://github.com/zGLados/voxden"
  ${If} $AllUsers == 1
    WriteRegStr SHCTX "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe" /ALLUSERS'
    WriteRegStr SHCTX "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /ALLUSERS /S'
  ${Else}
    WriteRegStr SHCTX "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
    WriteRegStr SHCTX "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  ${EndIf}
  WriteRegDWORD SHCTX "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD SHCTX "${UNINSTALL_KEY}" "NoRepair" 1
SectionEnd

Section "Desktop shortcut" SecDesktop
  CreateShortCut "$DESKTOP\${APP}.lnk" "$INSTDIR\voxden.exe"
SectionEnd

Section "Take over TeamSpeak 3 settings" SecTs3
  ; Only fills settings that VoxDen does not have yet; never changes TeamSpeak.
  ${If} $AllUsers == 1
    ; This setup runs as an administrator, who may be somebody else: VoxDen does it for
    ; each user at their first start.
    FileOpen $1 "$INSTDIR\take-over-ts3" w
    FileWrite $1 "VoxDen takes over the TeamSpeak 3 settings of each user at their first start.$\r$\n"
    FileClose $1
    DetailPrint "Each user gets their TeamSpeak 3 settings at the first start of ${APP}."
    Return
  ${EndIf}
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
  SetRegView 64
  StrCpy $AllUsers 0
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "/ALLUSERS" $R1
  ${If} ${Errors}
    ; Without TeamSpeak 3 there is nothing to take over. For everyone it is up to each user.
    ${IfNot} ${FileExists} "$APPDATA\TS3Client\settings.db"
      !insertmacro UnselectSection ${SecTs3}
      !insertmacro SetSectionFlag ${SecTs3} ${SF_RO}
    ${EndIf}
    Return
  ${EndIf}
  UserInfo::GetAccountType
  Pop $0
  ${If} $0 != "Admin"
    ${IfNot} ${Silent}
      MessageBox MB_ICONSTOP "Installing ${APP} for everyone needs administrator rights."
    ${EndIf}
    ; ERROR_ELEVATION_REQUIRED
    SetErrorLevel 740
    Quit
  ${EndIf}
  StrCpy $AllUsers 1
  SetShellVarContext all
  ; An update names the folder with /D=; otherwise where it is, or Program Files.
  ClearErrors
  ${GetOptions} $R0 "/D=" $R1
  ${If} ${Errors}
    ReadRegStr $0 HKLM "${UNINSTALL_KEY}" "InstallLocation"
    ${If} $0 != ""
      StrCpy $INSTDIR $0
    ${Else}
      StrCpy $INSTDIR "$PROGRAMFILES64\${APP}"
    ${EndIf}
  ${EndIf}
FunctionEnd

Function SkipForEveryone
  ${If} $AllUsers == 1
    Abort
  ${EndIf}
FunctionEnd

Function ModePage
  ${If} $AllUsers == 1
    Abort
  ${EndIf}
  !insertmacro MUI_HEADER_TEXT "Who uses ${APP}?" "For you only, or for everyone on this PC."
  nsDialogs::Create 1018
  Pop $0
  ${NSD_CreateRadioButton} 0 0 100% 12u "&Only for me (recommended)"
  Pop $OnlyMe
  ${NSD_CreateLabel} 12u 14u -12u 20u "No administrator rights needed. ${APP} updates itself without asking."
  Pop $0
  ${NSD_CreateRadioButton} 0 44u 100% 12u "For &everyone on this PC"
  Pop $Everyone
  ${NSD_CreateLabel} 12u 58u -12u 30u "In Program Files. Windows asks for administrator rights now and at every update. Each user keeps their own settings and identity."
  Pop $0
  ${NSD_Check} $OnlyMe
  nsDialogs::Show
FunctionEnd

Function ModeLeave
  ${NSD_GetState} $Everyone $0
  ${If} $0 == ${BST_CHECKED}
    ; Starts again with administrator rights, which Windows asks for.
    ClearErrors
    ExecShell "runas" '"$EXEPATH"' "/ALLUSERS"
    ${If} ${Errors}
      MessageBox MB_ICONEXCLAMATION "Without administrator rights ${APP} can be installed for you only."
      Abort
    ${EndIf}
    Quit
  ${EndIf}
FunctionEnd

Function StartApp
  ${If} $AllUsers == 1
    ; Not with the rights of the administrator: Explorer starts it as the user signed in.
    Exec '"$WINDIR\explorer.exe" "$INSTDIR\voxden.exe"'
  ${Else}
    Exec '"$INSTDIR\voxden.exe"'
  ${EndIf}
FunctionEnd

Function un.onInit
  SetRegView 64
  StrCpy $AllUsers 0
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "/ALLUSERS" $R1
  ${If} ${Errors}
    Return
  ${EndIf}
  UserInfo::GetAccountType
  Pop $0
  ${If} $0 != "Admin"
    ${If} ${Silent}
      SetErrorLevel 740
      Quit
    ${EndIf}
    ; Starts again with administrator rights; this copy runs from the temporary folder.
    ExecShell "runas" '"$EXEPATH"' '/ALLUSERS _?=$INSTDIR'
    Quit
  ${EndIf}
  StrCpy $AllUsers 1
  SetShellVarContext all
FunctionEnd

Section "Uninstall"
  Delete "$INSTDIR\voxden.exe"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\THIRD-PARTY.txt"
  ; Left behind by a self-update.
  Delete "$INSTDIR\voxden.exe.old"
  Delete "$INSTDIR\voxden.exe.new"
  Delete "$INSTDIR\take-over-ts3"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${APP}.lnk"
  Delete "$DESKTOP\${APP}.lnk"
  DeleteRegKey SHCTX "${UNINSTALL_KEY}"
  ; Settings and the identity stay in %APPDATA%\VoxDen: without the identity the user
  ; would lose their rights on every server.
SectionEnd
