; Windows installer for the VoxDen client. Built by build-installer.sh:
;   makensis -DVERSION=0.4.1 -DSOURCE=dist/windows -DOUTFILE=... installer/voxden.nsi
; It installs for the current user, without administrator rights, so that the client can
; update itself in its folder; or, with /ALLUSERS and administrator rights, for everyone in
; Program Files. For that the setup asks its questions as the user and, at "Install", runs
; itself again with administrator rights: /S /ALLUSERS /DESKTOP=0|1 /TS3=0|1 /D=folder.
; A VoxDen for everyone updates with this setup: /S /ALLUSERS /UPDATE /D=its folder.

Unicode true
!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "Sections.nsh"
!include "FileFunc.nsh"
!include "nsDialogs.nsh"
!include "StrFunc.nsh"
${StrStr}

!ifndef VERSION
  !error "VERSION is missing"
!endif

!define APP "VoxDen"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\VoxDen"

!define LINK_KEY "Software\Classes\voxden"

; Removes the entry for links under ROOT, unless it belongs to a VoxDen in another folder.
!macro RemoveLinks ROOT FOLDER
  ReadRegStr $R9 ${ROOT} "${LINK_KEY}\shell\open\command" ""
  ${If} $R9 == '"${FOLDER}\voxden.exe" "%1"'
    DeleteRegKey ${ROOT} "${LINK_KEY}"
  ${EndIf}
!macroend

Name "${APP}"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\Programs\${APP}"
InstallDirRegKey HKCU "${UNINSTALL_KEY}" "InstallLocation"
RequestExecutionLevel user
SetCompressor /SOLID lzma
BrandingText "${APP} ${VERSION}"

; 0 = for this user. 1 = for everyone, done by this setup with administrator rights: HKLM,
; Program Files, the common start menu. 2 = for everyone, chosen by the user: this setup
; runs itself again with administrator rights at "Install".
Var AllUsers
; 1 = an update started by VoxDen: the desktop shortcut is written anew, the TeamSpeak marker
; stays.
Var Update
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
  Call CloseRunning
  ${If} $AllUsers == 2
    Call InstallForEveryone
    Return
  ${EndIf}
  SetOutPath "$INSTDIR"
  SetOverwrite on
  ; A running program can be renamed but not overwritten, as at an update for everyone.
  ; The old one goes at the next start (for you only) or with the next setup.
  Delete "$INSTDIR\voxden.exe.old"
  ${If} ${FileExists} "$INSTDIR\voxden.exe"
    Rename "$INSTDIR\voxden.exe" "$INSTDIR\voxden.exe.old"
  ${EndIf}
  ; Written again below if it is still wanted.
  ${If} $Update == 0
    Delete "$INSTDIR\take-over-ts3"
  ${EndIf}
  File "${SOURCE}/voxden.exe"
  File "${SOURCE}/LICENSE.txt"
  File "${SOURCE}/THIRD-PARTY.txt"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  CreateShortCut "$SMPROGRAMS\${APP}.lnk" "$INSTDIR\voxden.exe"
  ${If} $Update == 1
    Call RenewDesktopShortcuts
  ${EndIf}

  WriteRegStr SHCTX "${UNINSTALL_KEY}" "DisplayName" "${APP}"
  WriteRegStr SHCTX "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr SHCTX "${UNINSTALL_KEY}" "Publisher" "${APP}"
  WriteRegStr SHCTX "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\voxden.exe"
  WriteRegStr SHCTX "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr SHCTX "${UNINSTALL_KEY}" "URLInfoAbout" "https://github.com/TacAM-DEV/voxden"
  ${If} $AllUsers == 1
    WriteRegStr SHCTX "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe" /ALLUSERS'
    WriteRegStr SHCTX "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /ALLUSERS /S'
  ${Else}
    WriteRegStr SHCTX "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
    WriteRegStr SHCTX "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  ${EndIf}
  WriteRegDWORD SHCTX "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD SHCTX "${UNINSTALL_KEY}" "NoRepair" 1

  ; voxden:// links open VoxDen. The client writes the same in crates/client/src/scheme.rs.
  WriteRegStr SHCTX "${LINK_KEY}" "" "URL:${APP}"
  WriteRegStr SHCTX "${LINK_KEY}" "URL Protocol" ""
  WriteRegStr SHCTX "${LINK_KEY}\DefaultIcon" "" '"$INSTDIR\voxden.exe",0'
  WriteRegStr SHCTX "${LINK_KEY}\shell\open\command" "" '"$INSTDIR\voxden.exe" "%1"'
SectionEnd

Section "Desktop shortcut" SecDesktop
  ${If} $AllUsers == 2
    Return
  ${EndIf}
  ; Written anew, so it shows the icon of this version.
  Delete "$DESKTOP\${APP}.lnk"
  CreateShortCut "$DESKTOP\${APP}.lnk" "$INSTDIR\voxden.exe"
SectionEnd

Section "Take over TeamSpeak settings" SecTs3
  ; Only fills settings that VoxDen does not have yet; never changes TeamSpeak.
  ${If} $AllUsers == 2
    Return
  ${EndIf}
  ${If} $AllUsers == 1
    ; This setup runs as an administrator, who may be somebody else: VoxDen does it for
    ; each user at their first start.
    FileOpen $1 "$INSTDIR\take-over-ts3" w
    FileWrite $1 "VoxDen takes over the TeamSpeak settings of each user at their first start.$\r$\n"
    FileClose $1
    DetailPrint "Each user gets their TeamSpeak settings at the first start of ${APP}."
    Return
  ${EndIf}
  DetailPrint "Taking over the settings of TeamSpeak..."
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
  !insertmacro MUI_DESCRIPTION_TEXT ${SecTs3} "Nickname, microphone, speakers, push to talk or voice activation, noise suppression, volumes and hotkeys from TeamSpeak 3, or the hotkeys from TeamSpeak 6. Only if ${APP} has no settings yet; TeamSpeak stays as it is."
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Function .onInit
  SetRegView 64
  StrCpy $AllUsers 0
  StrCpy $Update 0
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "/ALLUSERS" $R1
  ${If} ${Errors}
    ; Without TeamSpeak there is nothing to take over. For everyone it is up to each user.
    ${IfNot} ${FileExists} "$APPDATA\TS3Client\settings.db"
    ${AndIfNot} ${FileExists} "$APPDATA\TeamSpeak\Default\settings.db"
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
  StrCpy $Update 0
  ClearErrors
  ${GetOptions} $R0 "/UPDATE" $R1
  ${IfNot} ${Errors}
    StrCpy $Update 1
    !insertmacro UnselectSection ${SecDesktop}
    !insertmacro UnselectSection ${SecTs3}
  ${EndIf}
  ; What the user chose in the setup that started this one.
  ClearErrors
  ${GetOptions} $R0 "/DESKTOP=" $R1
  ${If} $R1 == "0"
    !insertmacro UnselectSection ${SecDesktop}
  ${EndIf}
  ClearErrors
  ${GetOptions} $R0 "/TS3=" $R1
  ${If} $R1 == "0"
    !insertmacro UnselectSection ${SecTs3}
  ${EndIf}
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

; Windows keeps the icons of shortcuts in a cache, so a new icon only showed after a restart.
; ie4uinit renews it (SHChangeNotify did not, checked in Windows Sandbox). This installer is
; 32-bit: Sysnative is the real System32.
Function .onInstSuccess
  ${If} ${FileExists} "$WINDIR\Sysnative\ie4uinit.exe"
    nsExec::Exec '"$WINDIR\Sysnative\ie4uinit.exe" -show'
  ${Else}
    nsExec::Exec '"$SYSDIR\ie4uinit.exe" -show'
  ${EndIf}
FunctionEnd

; An update always writes the desktop shortcut anew, so it shows the icon of the new version
; (Windows kept the old one), the owner's choice. One on the desktop of the user who runs the
; update is written there; otherwise, or if there is one too, on the common desktop.
Function RenewDesktopShortcuts
  StrCpy $0 0
  SetShellVarContext current
  ${If} ${FileExists} "$DESKTOP\${APP}.lnk"
    Call WriteDesktopShortcut
    StrCpy $0 1
  ${EndIf}
  SetShellVarContext all
  ${If} $0 == 0
  ${OrIf} ${FileExists} "$DESKTOP\${APP}.lnk"
    Call WriteDesktopShortcut
  ${EndIf}
FunctionEnd

Function WriteDesktopShortcut
  Delete "$DESKTOP\${APP}.lnk"
  CreateShortCut "$DESKTOP\${APP}.lnk" "$INSTDIR\voxden.exe"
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
  ${NSD_CreateLabel} 12u 58u -12u 30u "In Program Files. Windows asks for administrator rights when installing and at every update. Each user keeps their own settings and identity."
  Pop $0
  ; As it is installed now, else for this user.
  ReadRegStr $0 HKLM "${UNINSTALL_KEY}" "InstallLocation"
  ${If} $AllUsers == 2
  ${OrIf} $0 != ""
    ${NSD_Check} $Everyone
  ${Else}
    ${NSD_Check} $OnlyMe
  ${EndIf}
  nsDialogs::Show
FunctionEnd

Function ModeLeave
  ${NSD_GetState} $Everyone $0
  ${If} $0 == ${BST_CHECKED}
    StrCpy $AllUsers 2
    ReadRegStr $0 HKLM "${UNINSTALL_KEY}" "InstallLocation"
    ${If} $0 == ""
      StrCpy $0 "$PROGRAMFILES64\${APP}"
    ${EndIf}
    ; Other users may have TeamSpeak even if this one has not.
    !insertmacro ClearSectionFlag ${SecTs3} ${SF_RO}
    !insertmacro SelectSection ${SecTs3}
  ${Else}
    StrCpy $AllUsers 0
    ReadRegStr $0 HKCU "${UNINSTALL_KEY}" "InstallLocation"
    ${If} $0 == ""
      StrCpy $0 "$LOCALAPPDATA\Programs\${APP}"
    ${EndIf}
    ${IfNot} ${FileExists} "$APPDATA\TS3Client\settings.db"
    ${AndIfNot} ${FileExists} "$APPDATA\TeamSpeak\Default\settings.db"
      !insertmacro UnselectSection ${SecTs3}
      !insertmacro SetSectionFlag ${SecTs3} ${SF_RO}
    ${EndIf}
  ${EndIf}
  StrCpy $INSTDIR $0
FunctionEnd

; At "Install" for everyone: the same setup again, with administrator rights and the choices
; of this one. Then the VoxDen of this user only goes, so that there is one.
Function InstallForEveryone
  StrCpy $1 0
  ${If} ${SectionIsSelected} ${SecDesktop}
    StrCpy $1 1
  ${EndIf}
  StrCpy $2 0
  ${If} ${SectionIsSelected} ${SecTs3}
    StrCpy $2 1
  ${EndIf}
  DetailPrint "Windows asks for administrator rights..."
  ClearErrors
  ; /D= comes last and without quotes.
  ExecShellWait "runas" "$EXEPATH" "/S /ALLUSERS /DESKTOP=$1 /TS3=$2 /D=$INSTDIR"
  ${If} ${Errors}
    MessageBox MB_ICONEXCLAMATION "Without administrator rights ${APP} cannot be installed for everyone. Go back and choose $\"Only for me$\"."
    Abort "Not installed: no administrator rights."
  ${EndIf}
  ReadRegStr $0 HKLM "${UNINSTALL_KEY}" "InstallLocation"
  ${IfNot} ${FileExists} "$INSTDIR\voxden.exe"
  ${OrIf} $0 == ""
    Abort "Not installed: the setup with administrator rights did not finish."
  ${EndIf}
  DetailPrint "Installed for everyone in $INSTDIR."
  ReadRegStr $0 HKCU "${UNINSTALL_KEY}" "InstallLocation"
  ${If} $0 != ""
  ${AndIf} ${FileExists} "$0\uninstall.exe"
    DetailPrint "Removing the ${APP} that was installed for you only. Settings and identity stay."
    ; In place, so that the setup waits for it; then it removes itself.
    ExecWait '"$0\uninstall.exe" /S _?=$0'
    Delete "$0\uninstall.exe"
    RMDir "$0"
    ; An uninstaller from before 0.11 leaves it, and it would win over the one for everyone.
    !insertmacro RemoveLinks HKCU "$0"
  ${EndIf}
FunctionEnd

; A running VoxDen of this user cannot be replaced. Settings are saved at every change,
; so ending it loses nothing. Updates started by VoxDen are silent and leave it alone.
Function CloseRunning
  ${If} ${Silent}
    Return
  ${EndIf}
  ReadEnvStr $1 USERNAME
  nsExec::ExecToStack 'tasklist /NH /FI "IMAGENAME eq voxden.exe" /FI "USERNAME eq $1"'
  Pop $0
  Pop $2
  ${StrStr} $3 $2 "voxden.exe"
  ${If} $3 == ""
    Return
  ${EndIf}
  MessageBox MB_OKCANCEL|MB_ICONINFORMATION "${APP} is running. It is closed now, so that it can be replaced." IDOK close
  Abort "Not installed: ${APP} is still running."
  close:
  DetailPrint "Closing ${APP}..."
  nsExec::Exec 'taskkill /F /IM voxden.exe /FI "USERNAME eq $1"'
  Pop $0
  Sleep 1000
FunctionEnd

Function StartApp
  ; Only a setup run by hand with /ALLUSERS has administrator rights here.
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
  ; An update for everyone may have written one on the desktop of the user who ran it.
  SetShellVarContext current
  Delete "$DESKTOP\${APP}.lnk"
  ${If} $AllUsers == 1
    SetShellVarContext all
  ${EndIf}
  DeleteRegKey SHCTX "${UNINSTALL_KEY}"
  !insertmacro RemoveLinks SHCTX "$INSTDIR"
  ; Settings and the identity stay in %APPDATA%\VoxDen: without the identity the user
  ; would lose their rights on every server.
SectionEnd
