; Zapret UI — чистый NSIS-установщик без Microsoft Edge / WebView2
Unicode True
SetCompressor /SOLID lzma

!include "MUI2.nsh"
!include "x64.nsh"
!include "FileFunc.nsh"

!ifndef APP_VERSION
  !define APP_VERSION "0.7.1"
!endif
!ifndef OUT_FILE
  !define OUT_FILE "..\target\release\bundle\nsis\Zapret UI_${APP_VERSION}_x64-setup.exe"
!endif
!ifndef BIN_PATH
  !define BIN_PATH "..\target\release\zapret-ui.exe"
!endif
!ifndef BUNDLE_DIR
  !define BUNDLE_DIR "..\resources\zapret\zapret-discord-youtube-2.0.0"
!endif
!ifndef ICON_PATH
  !define ICON_PATH "..\icons\icon.ico"
!endif

!define APP_NAME "Zapret UI"
!define APP_EXE "zapret-ui.exe"
!define APP_PUBLISHER "cani2223322-ux"
!define APP_URL "https://github.com/cani2223322-ux/zapret-ui"
!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\ZapretUI"

Name "${APP_NAME} ${APP_VERSION}"
OutFile "${OUT_FILE}"
InstallDir "$PROGRAMFILES64\${APP_NAME}"
InstallDirRegKey HKLM "${UNINST_KEY}" "InstallLocation"
RequestExecutionLevel admin
ManifestDPIAware true

VIProductVersion "${APP_VERSION}.0"
VIAddVersionKey "ProductName" "${APP_NAME}"
VIAddVersionKey "CompanyName" "${APP_PUBLISHER}"
VIAddVersionKey "FileDescription" "Установщик ${APP_NAME}"
VIAddVersionKey "FileVersion" "${APP_VERSION}.0"
VIAddVersionKey "ProductVersion" "${APP_VERSION}"
VIAddVersionKey "LegalCopyright" "${APP_PUBLISHER}"

!define MUI_ICON "${ICON_PATH}"
!define MUI_UNICON "${ICON_PATH}"
!define MUI_ABORTWARNING

!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_TEXT "Запустить ${APP_NAME}"
!define MUI_FINISHPAGE_RUN_FUNCTION "LaunchApp"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "Russian"
!insertmacro MUI_LANGUAGE "English"

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_OK|MB_ICONSTOP "Для работы ${APP_NAME} требуется 64-битная версия Windows (x64)."
    Abort
  ${EndIf}
  SetRegView 64
FunctionEnd

Function un.onInit
  SetRegView 64
FunctionEnd

Function LaunchApp
  SetOutPath "$INSTDIR"
  ExecShell "open" "$INSTDIR\${APP_EXE}" "" SW_SHOWNORMAL
FunctionEnd

Section "Основная программа" SecMain
  SectionIn RO
  SetRegView 64

  ; Закрываем запущенные копии Zapret UI и процессы winws перед обновлением файлов
  nsExec::ExecToLog 'taskkill /F /IM zapret-ui.exe'
  Pop $0
  nsExec::ExecToLog 'taskkill /F /IM winws2.exe'
  Pop $0
  nsExec::ExecToLog 'taskkill /F /IM winws.exe'
  Pop $0
  nsExec::ExecToLog 'sc stop WinDivert'
  Pop $0
  nsExec::ExecToLog 'sc delete WinDivert'
  Pop $0
  nsExec::ExecToLog 'sc stop WinDivert14'
  Pop $0
  nsExec::ExecToLog 'sc delete WinDivert14'
  Pop $0
  Sleep 350

  ; Мягкая очистка старой per-user установки Tauri (v0.1–v0.4), НЕ трогая com.zapretui.app
  SetShellVarContext current
  Delete "$DESKTOP\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\Удалить ${APP_NAME}.lnk"
  RMDir "$SMPROGRAMS\${APP_NAME}"
  IfFileExists "$LOCALAPPDATA\${APP_NAME}\uninstall.exe" +2 0
    IfFileExists "$LOCALAPPDATA\${APP_NAME}\${APP_EXE}" 0 +2
      RMDir /r "$LOCALAPPDATA\${APP_NAME}"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_NAME}"

  SetShellVarContext all

  SetOutPath "$INSTDIR"
  File "${BIN_PATH}"
  File "/oname=icon.ico" "${ICON_PATH}"

  ; Встроенный пакет стратегий Flowseal zapret-discord-youtube
  RMDir /r "$INSTDIR\zapret-bundle"
  SetOutPath "$INSTDIR\zapret-bundle"
  File "${BUNDLE_DIR}\general*.bat"
  File "${BUNDLE_DIR}\service.bat"

  SetOutPath "$INSTDIR\zapret-bundle\bin"
  File "${BUNDLE_DIR}\bin\*"

  SetOutPath "$INSTDIR\zapret-bundle\lists"
  File "${BUNDLE_DIR}\lists\*"

  SetOutPath "$INSTDIR\zapret-bundle\lua"
  File "${BUNDLE_DIR}\lua\*"

  SetOutPath "$INSTDIR\zapret-bundle\utils"
  File "${BUNDLE_DIR}\utils\*"

  SetOutPath "$INSTDIR"

  ; Ярлыки в меню «Пуск» и на Рабочем столе
  CreateDirectory "$SMPROGRAMS\${APP_NAME}"
  CreateShortCut "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\icon.ico"
  CreateShortCut "$SMPROGRAMS\${APP_NAME}\Удалить ${APP_NAME}.lnk" "$INSTDIR\uninstall.exe"
  CreateShortCut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\icon.ico"

  ; Деинсталлятор и регистрация в «Установка и удаление программ»
  WriteUninstaller "$INSTDIR\uninstall.exe"

  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0

  WriteRegStr HKLM "${UNINST_KEY}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKLM "${UNINST_KEY}" "DisplayVersion" "${APP_VERSION}"
  WriteRegStr HKLM "${UNINST_KEY}" "Publisher" "${APP_PUBLISHER}"
  WriteRegStr HKLM "${UNINST_KEY}" "URLInfoAbout" "${APP_URL}"
  WriteRegStr HKLM "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKLM "${UNINST_KEY}" "DisplayIcon" "$INSTDIR\${APP_EXE},0"
  WriteRegStr HKLM "${UNINST_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKLM "${UNINST_KEY}" "NoModify" 1
  WriteRegDWORD HKLM "${UNINST_KEY}" "NoRepair" 1
  WriteRegDWORD HKLM "${UNINST_KEY}" "EstimatedSize" "$0"
SectionEnd

Section "Uninstall"
  SetShellVarContext all
  SetRegView 64

  nsExec::ExecToLog 'taskkill /F /IM zapret-ui.exe'
  Pop $0
  nsExec::ExecToLog 'taskkill /F /IM winws2.exe'
  Pop $0
  nsExec::ExecToLog 'taskkill /F /IM winws.exe'
  Pop $0
  nsExec::ExecToLog 'sc stop WinDivert'
  Pop $0
  nsExec::ExecToLog 'sc delete WinDivert'
  Pop $0
  nsExec::ExecToLog 'sc stop WinDivert14'
  Pop $0
  nsExec::ExecToLog 'sc delete WinDivert14'
  Pop $0
  nsExec::ExecToLog 'schtasks /Delete /TN ZapretUI_AutoStart /F'
  Pop $0
  Sleep 350

  Delete "$DESKTOP\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\Удалить ${APP_NAME}.lnk"
  RMDir "$SMPROGRAMS\${APP_NAME}"

  RMDir /r "$INSTDIR\zapret-bundle"
  Delete "$INSTDIR\${APP_EXE}"
  Delete "$INSTDIR\icon.ico"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"

  DeleteRegKey HKLM "${UNINST_KEY}"
SectionEnd
