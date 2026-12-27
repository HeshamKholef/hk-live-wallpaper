; HK Live Wallpaper 2.0.0 - Windows Setup (NSIS / Modern UI 2)
; Per-user install (no admin) to %LOCALAPPDATA%\HKLiveWallpaper by default.
; Clean-replaces the old app in the install folder; never touches the
; video library (E:\HKMedia\LiveWallpaper) and preserves
; %APPDATA%\HKLiveWallpaper\config.txt across install/upgrade/uninstall.
;
; Build (Linux or Windows):
;   makensis -DPAYLOAD_DIR=<dir with HKLiveWallpaper.exe + HKLiveWallpaper.ico> \
;            -DTEXT_DIR=<dir with LICENSE.txt + README.txt> \
;            -DOUTFILE=<path to HKLiveWallpaper-Setup-2.0.0.exe> \
;            HKLiveWallpaper.nsi
; Silent install:  HKLiveWallpaper-Setup-2.0.0.exe /S  [/D=C:\Folder]  (/D last)
;
; Made with ❤️ by HotShells WSP · Website: https://www.hotshells.net

Unicode True
RequestExecutionLevel user
ManifestDPIAware True
SetCompressor /SOLID lzma
SetCompressorDictSize 64

!ifndef PAYLOAD_DIR
  !define PAYLOAD_DIR "payload"
!endif
!ifndef TEXT_DIR
  !define TEXT_DIR "."
!endif
!ifndef OUTFILE
  !define OUTFILE "HKLiveWallpaper-Setup-2.0.0.exe"
!endif

!define APP_NAME "HK Live Wallpaper"
!define APP_VERSION "2.0.0"
!define APP_PUBLISHER "HotShells WSP"
!define APP_URL "https://www.hotshells.net"
!define APP_EXE "HKLiveWallpaper.exe"
!define APP_ICON "HKLiveWallpaper-2.0.0.ico"
!define FOOTER "Made with ❤️ by HotShells WSP · Website: https://www.hotshells.net"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\HKLiveWallpaper"
!define APP_KEY "Software\HKLiveWallpaper"
!define RUN_KEY "Software\Microsoft\Windows\CurrentVersion\Run"

Name "${APP_NAME} ${APP_VERSION}"
Caption "${APP_NAME} ${APP_VERSION} Setup"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\HKLiveWallpaper"
InstallDirRegKey HKCU "${APP_KEY}" "InstallDir"
BrandingText "${FOOTER}"
ShowInstDetails show
ShowUnInstDetails show

VIProductVersion "2.0.0.0"
VIAddVersionKey /LANG=1033 "ProductName" "${APP_NAME}"
VIAddVersionKey /LANG=1033 "CompanyName" "${APP_PUBLISHER}"
VIAddVersionKey /LANG=1033 "FileDescription" "${APP_NAME} ${APP_VERSION} Setup"
VIAddVersionKey /LANG=1033 "FileVersion" "${APP_VERSION}"
VIAddVersionKey /LANG=1033 "ProductVersion" "${APP_VERSION}"
VIAddVersionKey /LANG=1033 "LegalCopyright" "Copyright (c) 2026 ${APP_PUBLISHER}"
VIAddVersionKey /LANG=1033 "OriginalFilename" "HKLiveWallpaper-Setup-2.0.0.exe"

!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "x64.nsh"

;--------------------------------
; Interface

!define MUI_ABORTWARNING
!define MUI_ICON "${PAYLOAD_DIR}/HKLiveWallpaper.ico"
!define MUI_UNICON "${PAYLOAD_DIR}/HKLiveWallpaper.ico"

;--------------------------------
; Pages - Welcome, License (agree checkbox), Readme, Location,
; Progress, Finish (launch option). Back/Next on every page.

!define MUI_WELCOMEPAGE_TITLE "Welcome to the ${APP_NAME} ${APP_VERSION} Setup Wizard"
!define MUI_WELCOMEPAGE_TEXT "This wizard will install ${APP_NAME} ${APP_VERSION} on your computer.$\r$\n$\r$\nIt is a per-user install: no administrator rights are needed, and Desktop + Start Menu shortcuts are created for your account only.$\r$\n$\r$\nUpgrading clean-replaces the old app files. Your video library (E:\HKMedia\LiveWallpaper) and your settings are kept.$\r$\n$\r$\nIt is recommended that you close ${APP_NAME} before continuing; Setup will close it for you if it is running.$\r$\n$\r$\nClick Next to continue.$\r$\n$\r$\n${FOOTER}"
!insertmacro MUI_PAGE_WELCOME

!define MUI_PAGE_HEADER_TEXT "License Agreement"
!define MUI_PAGE_HEADER_SUBTEXT "Please review the license and copyright terms before installing ${APP_NAME}."
!define MUI_LICENSEPAGE_TEXT_TOP "Please read the following license and copyright terms carefully. If you accept them, tick the agreement box below and click Next."
!define MUI_LICENSEPAGE_TEXT_BOTTOM "${FOOTER}"
!define MUI_LICENSEPAGE_CHECKBOX
!define MUI_LICENSEPAGE_CHECKBOX_TEXT "I agree to the license terms and copyright notices above"
!insertmacro MUI_PAGE_LICENSE "${TEXT_DIR}/LICENSE.txt"

!define MUI_PAGE_HEADER_TEXT "Readme"
!define MUI_PAGE_HEADER_SUBTEXT "Please read this information before continuing."
!define MUI_LICENSEPAGE_TEXT_TOP "What ${APP_NAME} does, where it installs, what it keeps, and how to uninstall it:"
!define MUI_LICENSEPAGE_TEXT_BOTTOM "${FOOTER}"
!insertmacro MUI_PAGE_LICENSE "${TEXT_DIR}/README.txt"

!define MUI_PAGE_HEADER_TEXT "Choose Install Location"
!define MUI_PAGE_HEADER_SUBTEXT "Choose the folder in which to install ${APP_NAME}."
!define MUI_DIRECTORYPAGE_TEXT_TOP "Setup will install ${APP_NAME} in the following folder. The default is per-user (%LOCALAPPDATA%\HKLiveWallpaper) and needs no administrator rights. Upgrading clean-replaces the old app files in this folder, so do not store your own files there. Your video library (E:\HKMedia\LiveWallpaper) and settings (%APPDATA%\HKLiveWallpaper\config.txt) are kept either way.$\r$\n$\r$\nTo install in a different folder, click Browse and select another folder. Click Next to continue."
!define MUI_DIRECTORYPAGE_TEXT_DESTINATION "Destination Folder"
!insertmacro MUI_PAGE_DIRECTORY

!define MUI_PAGE_HEADER_TEXT "Installing"
!define MUI_PAGE_HEADER_SUBTEXT "Please wait while ${APP_NAME} ${APP_VERSION} is being installed."
!insertmacro MUI_PAGE_INSTFILES

!define MUI_FINISHPAGE_TITLE "Completing the ${APP_NAME} ${APP_VERSION} Setup Wizard"
!define MUI_FINISHPAGE_TEXT "${APP_NAME} ${APP_VERSION} has been installed on your computer.$\r$\n$\r$\nDesktop and Start Menu shortcuts have been created, and the app is registered in Windows Settings > Apps, where it can be uninstalled. Your video library and settings were kept.$\r$\n$\r$\nClick Finish to close this wizard.$\r$\n$\r$\n${FOOTER}"
!define MUI_FINISHPAGE_RUN "$INSTDIR\${APP_EXE}"
!define MUI_FINISHPAGE_RUN_PARAMETERS "--app"
!define MUI_FINISHPAGE_RUN_TEXT "Launch ${APP_NAME} now"
!define MUI_FINISHPAGE_SHOWREADME "$INSTDIR\README.txt"
!define MUI_FINISHPAGE_SHOWREADME_TEXT "View the Readme"
!define MUI_FINISHPAGE_LINK "${APP_URL}"
!define MUI_FINISHPAGE_LINK_LOCATION "${APP_URL}"
!define MUI_FINISHPAGE_NOREBOOTSUPPORT
!insertmacro MUI_PAGE_FINISH

; Uninstaller pages: confirm, progress, finish.
!define MUI_UNWELCOMEPAGE_TITLE "Welcome to the ${APP_NAME} Uninstall Wizard"
!define MUI_UNWELCOMEPAGE_TEXT "This wizard will uninstall ${APP_NAME} from your computer.$\r$\n$\r$\nYour video library (E:\HKMedia\LiveWallpaper) and your settings (%APPDATA%\HKLiveWallpaper\config.txt) will be kept.$\r$\n$\r$\nClick Next to continue.$\r$\n$\r$\n${FOOTER}"
!insertmacro MUI_UNPAGE_WELCOME
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!define MUI_UNFINISHPAGE_TITLE "Completing the ${APP_NAME} Uninstall Wizard"
!define MUI_UNFINISHPAGE_TEXT "${APP_NAME} has been uninstalled from your computer.$\r$\n$\r$\nYour video library (E:\HKMedia\LiveWallpaper) and your settings (%APPDATA%\HKLiveWallpaper\config.txt) were kept.$\r$\n$\r$\n${FOOTER}"
!insertmacro MUI_UNPAGE_FINISH

!insertmacro MUI_LANGUAGE "English"

;--------------------------------
; Helpers

Var ConfigBackup
Var HadAutostart
Var HadOldInstall

; Sets $0 to "bad" if $INSTDIR is a place Setup must never clean-replace.
Function CheckInstDir
  StrCpy $0 "ok"
  StrLen $1 $INSTDIR
  ${If} $1 <= 3
    StrCpy $0 "bad" ; drive root or empty
  ${EndIf}
  ${If} $INSTDIR == $WINDIR
  ${OrIf} $INSTDIR == $SYSDIR
  ${OrIf} $INSTDIR == $PROGRAMFILES
  ${OrIf} $INSTDIR == $PROGRAMFILES64
  ${OrIf} $INSTDIR == $LOCALAPPDATA
  ${OrIf} $INSTDIR == $APPDATA
  ${OrIf} $INSTDIR == $PROFILE
  ${OrIf} $INSTDIR == $DESKTOP
  ${OrIf} $INSTDIR == $DOCUMENTS
  ${OrIf} $INSTDIR == "E:\HKMedia"
    StrCpy $0 "bad"
  ${EndIf}
  ; Never install into (or under) the video library folder.
  StrCpy $1 $INSTDIR 24
  ${If} $1 == "E:\HKMedia\LiveWallpaper"
    StrCpy $0 "bad"
  ${EndIf}
FunctionEnd

Function un.CheckInstDir
  StrCpy $0 "ok"
  StrLen $1 $INSTDIR
  ${If} $1 <= 3
    StrCpy $0 "bad"
  ${EndIf}
  ${If} $INSTDIR == $WINDIR
  ${OrIf} $INSTDIR == $SYSDIR
  ${OrIf} $INSTDIR == $PROGRAMFILES
  ${OrIf} $INSTDIR == $PROGRAMFILES64
  ${OrIf} $INSTDIR == $LOCALAPPDATA
  ${OrIf} $INSTDIR == $APPDATA
  ${OrIf} $INSTDIR == $PROFILE
  ${OrIf} $INSTDIR == $DESKTOP
  ${OrIf} $INSTDIR == $DOCUMENTS
  ${OrIf} $INSTDIR == "E:\HKMedia"
    StrCpy $0 "bad"
  ${EndIf}
  StrCpy $1 $INSTDIR 24
  ${If} $1 == "E:\HKMedia\LiveWallpaper"
    StrCpy $0 "bad"
  ${EndIf}
FunctionEnd

Function .onInit
  SetShellVarContext current
  ${IfNot} ${RunningX64}
    MessageBox MB_OK|MB_ICONSTOP "${APP_NAME} ${APP_VERSION} requires 64-bit Windows."
    Abort
  ${EndIf}
FunctionEnd

Function .onVerifyInstDir
  Call CheckInstDir
  ${If} $0 == "bad"
    Abort
  ${EndIf}
FunctionEnd

Function un.onInit
  SetShellVarContext current
FunctionEnd

;--------------------------------
; Install

Section "Install" SecInstall
  SetShellVarContext current
  SetOverwrite on

  Call CheckInstDir
  ${If} $0 == "bad"
    MessageBox MB_OK|MB_ICONSTOP "Setup cannot install into $INSTDIR.$\r$\n$\r$\nPlease choose the default folder (%LOCALAPPDATA%\HKLiveWallpaper) or another normal folder. The video library folder (E:\HKMedia\LiveWallpaper) is never used as the install folder."
    Abort "Invalid install folder: $INSTDIR"
  ${EndIf}

  DetailPrint "Installing ${APP_NAME} ${APP_VERSION} to $INSTDIR"
  DetailPrint "Your video library (E:\HKMedia\LiveWallpaper) will not be touched."

  ; Close the old app if it is running.
  DetailPrint "Closing ${APP_NAME} if it is running..."
  nsExec::Exec 'taskkill /IM HKLiveWallpaper.exe /F'
  Pop $0
  nsExec::Exec 'taskkill /IM hk-daemon.exe /F'
  Pop $0
  Sleep 1000

  ; Preserve settings: back up config.txt before any clean-replace.
  StrCpy $ConfigBackup ""
  ${If} ${FileExists} "$APPDATA\HKLiveWallpaper\config.txt"
    CopyFiles /SILENT "$APPDATA\HKLiveWallpaper\config.txt" "$TEMP\HKLiveWallpaper-config-backup-2.0.0.txt"
    ${If} ${FileExists} "$TEMP\HKLiveWallpaper-config-backup-2.0.0.txt"
      StrCpy $ConfigBackup "$TEMP\HKLiveWallpaper-config-backup-2.0.0.txt"
      DetailPrint "Settings backed up (config.txt will be restored)."
    ${EndIf}
  ${ElseIf} ${FileExists} "$INSTDIR\config.txt"
    CopyFiles /SILENT "$INSTDIR\config.txt" "$TEMP\HKLiveWallpaper-config-backup-2.0.0.txt"
    ${If} ${FileExists} "$TEMP\HKLiveWallpaper-config-backup-2.0.0.txt"
      StrCpy $ConfigBackup "$TEMP\HKLiveWallpaper-config-backup-2.0.0.txt"
      DetailPrint "Settings backed up (config.txt will be restored)."
    ${EndIf}
  ${EndIf}

  ; Remember "Start with Windows" so an upgrade keeps the user's choice.
  StrCpy $HadAutostart "0"
  ReadRegStr $0 HKCU "${RUN_KEY}" "HKLiveWallpaper"
  ${If} $0 != ""
    StrCpy $HadAutostart "1"
  ${EndIf}

  ; Remove old shortcuts (recreated below with the new icon file).
  DetailPrint "Removing old shortcuts..."
  Delete "$DESKTOP\HK Live Wallpaper.lnk"
  Delete "$SMPROGRAMS\HK Live Wallpaper.lnk"
  Delete "$PROFILE\Desktop\HK Live Wallpaper.lnk"
  Delete "$APPDATA\Microsoft\Windows\Start Menu\Programs\HK Live Wallpaper.lnk"
  ReadEnvStr $0 "OneDrive"
  ${If} $0 != ""
    Delete "$0\Desktop\HK Live Wallpaper.lnk"
  ${EndIf}

  ; Clean-replace the old install. Full folder wipe only for the
  ; default folder or a folder that clearly holds an old install;
  ; for any other custom folder, remove only known app files.
  StrCpy $HadOldInstall "0"
  ${If} ${FileExists} "$INSTDIR\${APP_EXE}"
  ${OrIf} ${FileExists} "$INSTDIR\Uninstall.exe"
  ${OrIf} ${FileExists} "$INSTDIR\HKLiveWallpaper.ico"
    StrCpy $HadOldInstall "1"
  ${EndIf}
  ${If} $INSTDIR == "$LOCALAPPDATA\HKLiveWallpaper"
  ${OrIf} $HadOldInstall == "1"
    DetailPrint "Clean-replacing the old install in $INSTDIR ..."
    RMDir /r "$INSTDIR"
  ${Else}
    Delete "$INSTDIR\${APP_EXE}"
    Delete "$INSTDIR\hk-daemon.exe"
    Delete "$INSTDIR\HKLiveWallpaper.ico"
    Delete "$INSTDIR\HKLiveWallpaper-v8.ico"
    Delete "$INSTDIR\${APP_ICON}"
    Delete "$INSTDIR\README.txt"
    Delete "$INSTDIR\LICENSE.txt"
    Delete "$INSTDIR\Install-HKLiveWallpaper.bat"
    Delete "$INSTDIR\Uninstall-HKLiveWallpaper.bat"
    Delete "$INSTDIR\Uninstall.exe"
  ${EndIf}

  ; Install the app files.
  DetailPrint "Copying ${APP_NAME} files..."
  SetOutPath "$INSTDIR"
  File "${PAYLOAD_DIR}/HKLiveWallpaper.exe"
  File "${PAYLOAD_DIR}/HKLiveWallpaper.ico"
  ; Versioned icon name busts the Windows icon cache on upgrade,
  ; so shortcuts always show the current transparent H icon.
  File "/oname=${APP_ICON}" "${PAYLOAD_DIR}/HKLiveWallpaper.ico"
  File "${TEXT_DIR}/README.txt"
  File "${TEXT_DIR}/LICENSE.txt"

  ; Restore preserved settings.
  ${If} $ConfigBackup != ""
    CreateDirectory "$APPDATA\HKLiveWallpaper"
    CopyFiles /SILENT "$ConfigBackup" "$APPDATA\HKLiveWallpaper\config.txt"
    Delete "$ConfigBackup"
    DetailPrint "Settings restored - your library folder and options were kept."
  ${EndIf}

  ; Desktop + Start Menu shortcuts (per-user, transparent H icon).
  DetailPrint "Creating Desktop and Start Menu shortcuts..."
  CreateShortCut "$DESKTOP\HK Live Wallpaper.lnk" "$INSTDIR\${APP_EXE}" "--app" "$INSTDIR\${APP_ICON}" 0 SW_SHOWNORMAL "" "${APP_NAME}"
  CreateShortCut "$SMPROGRAMS\HK Live Wallpaper.lnk" "$INSTDIR\${APP_EXE}" "--app" "$INSTDIR\${APP_ICON}" 0 SW_SHOWNORMAL "" "${APP_NAME}"

  ; Keep "Start with Windows" if it was on, pointed at this install.
  ${If} $HadAutostart == "1"
    WriteRegStr HKCU "${RUN_KEY}" "HKLiveWallpaper" '"$INSTDIR\${APP_EXE}" --app --autostart-play'
    DetailPrint "'Start with Windows' kept on and updated to this install."
  ${EndIf}

  ; Register in Windows Settings > Apps (per-user, HKCU).
  DetailPrint "Registering ${APP_NAME} in Windows Apps..."
  WriteRegStr HKCU "${APP_KEY}" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "${APP_KEY}" "Version" "${APP_VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${APP_VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "${APP_PUBLISHER}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\${APP_ICON}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "URLInfoAbout" "${APP_URL}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "HelpLink" "${APP_URL}"
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "EstimatedSize" 6800
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
  WriteUninstaller "$INSTDIR\Uninstall.exe"

  ; Refresh the shell icon cache so the H icon shows immediately.
  nsExec::Exec 'ie4uinit.exe -show'
  Pop $0

  DetailPrint "${APP_NAME} ${APP_VERSION} installed to $INSTDIR"
  DetailPrint "${FOOTER}"
SectionEnd

;--------------------------------
; Uninstall

Section "Uninstall"
  SetShellVarContext current

  Call un.CheckInstDir
  ${If} $0 == "bad"
    MessageBox MB_OK|MB_ICONSTOP "Uninstall cannot run from $INSTDIR."
    Abort "Invalid install folder: $INSTDIR"
  ${EndIf}

  DetailPrint "Uninstalling ${APP_NAME} from $INSTDIR"
  DetailPrint "Your video library (E:\HKMedia\LiveWallpaper) and settings will be kept."

  StrCpy $HadOldInstall "0"
  ${If} ${FileExists} "$INSTDIR\${APP_EXE}"
    StrCpy $HadOldInstall "1"
  ${EndIf}

  DetailPrint "Closing ${APP_NAME} if it is running..."
  nsExec::Exec 'taskkill /IM HKLiveWallpaper.exe /F'
  Pop $0
  nsExec::Exec 'taskkill /IM hk-daemon.exe /F'
  Pop $0
  Sleep 1000

  DeleteRegValue HKCU "${RUN_KEY}" "HKLiveWallpaper"

  DetailPrint "Removing Desktop and Start Menu shortcuts..."
  Delete "$DESKTOP\HK Live Wallpaper.lnk"
  Delete "$SMPROGRAMS\HK Live Wallpaper.lnk"
  Delete "$PROFILE\Desktop\HK Live Wallpaper.lnk"
  Delete "$APPDATA\Microsoft\Windows\Start Menu\Programs\HK Live Wallpaper.lnk"
  ReadEnvStr $0 "OneDrive"
  ${If} $0 != ""
    Delete "$0\Desktop\HK Live Wallpaper.lnk"
  ${EndIf}

  DetailPrint "Removing ${APP_NAME} files..."
  Delete "$INSTDIR\${APP_EXE}"
  Delete "$INSTDIR\hk-daemon.exe"
  Delete "$INSTDIR\HKLiveWallpaper.ico"
  Delete "$INSTDIR\HKLiveWallpaper-v8.ico"
  Delete "$INSTDIR\${APP_ICON}"
  Delete "$INSTDIR\README.txt"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\Install-HKLiveWallpaper.bat"
  Delete "$INSTDIR\Uninstall-HKLiveWallpaper.bat"
  Delete "$INSTDIR\Uninstall.exe"
  ${If} $HadOldInstall == "1"
    RMDir /r "$INSTDIR"
  ${Else}
    RMDir "$INSTDIR"
  ${EndIf}

  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  DeleteRegKey HKCU "${APP_KEY}"

  nsExec::Exec 'ie4uinit.exe -show'
  Pop $0

  DetailPrint "${APP_NAME} uninstalled. Library and settings kept."
  DetailPrint "${FOOTER}"
SectionEnd
