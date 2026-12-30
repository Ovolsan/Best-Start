; Установщик Best Start (NSIS, собирается и на Linux). Ставит для текущего пользователя, без прав
; администратора: программа и её настройки — в одной папке %LOCALAPPDATA%\Programs\Best Start.
; makensis -DVERSION=20261230 -DEXE=путь\BestStart.exe installer/BestStart.nsi
Unicode true
!ifndef VERSION
  !define VERSION "0"
!endif
!ifndef EXE
  !define EXE "..\target\release\BestStart.exe"
!endif
!ifndef OUTDIR
  !define OUTDIR "..\dist"
!endif

!include "MUI2.nsh"

Name "Best Start"
OutFile "${OUTDIR}\BestStart-Setup-${VERSION}.exe"
InstallDir "$LOCALAPPDATA\Programs\Best Start"
InstallDirRegKey HKCU "Software\Best Start" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma
BrandingText "Best Start ${VERSION}"

!define MUI_ICON "..\assets\best-start.ico"
!define MUI_UNICON "..\assets\best-start.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\BestStart.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Запустить Best Start"

!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Russian"

VIProductVersion "1.0.0.0"
VIAddVersionKey /LANG=${LANG_RUSSIAN} "ProductName" "Best Start"
VIAddVersionKey /LANG=${LANG_RUSSIAN} "FileDescription" "Установщик Best Start"
VIAddVersionKey /LANG=${LANG_RUSSIAN} "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=${LANG_RUSSIAN} "CompanyName" "Ovolsan"
VIAddVersionKey /LANG=${LANG_RUSSIAN} "LegalCopyright" "GPL-3.0"

!define UNINST "Software\Microsoft\Windows\CurrentVersion\Uninstall\BestStart"
!define RUNKEY "Software\Microsoft\Windows\CurrentVersion\Run"

Section "Best Start" SecMain
  SectionIn RO
  ; Перед обновлением закрываем запущенную копию, иначе файл программы занят. Раскладка в config остаётся.
  nsExec::Exec '"$SYSDIR\taskkill.exe" /f /im BestStart.exe'
  Sleep 500
  SetOutPath "$INSTDIR"
  File "${EXE}"
  File "..\README.md"
  SetOutPath "$INSTDIR\windhawk-mod"
  File "..\windhawk-mod\best-start-hook.wh.cpp"
  SetOutPath "$INSTDIR\StartButtons"
  File "..\assets\StartButtons\*.png"
  SetOutPath "$INSTDIR"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortCut "$SMPROGRAMS\Best Start.lnk" "$INSTDIR\BestStart.exe"
  CreateShortCut "$SMPROGRAMS\Best Start — правка раскладки.lnk" "$INSTDIR\BestStart.exe" "--edit"
  WriteRegStr HKCU "Software\Best Start" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "${UNINST}" "DisplayName" "Best Start"
  WriteRegStr HKCU "${UNINST}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINST}" "Publisher" "Ovolsan"
  WriteRegStr HKCU "${UNINST}" "DisplayIcon" "$INSTDIR\BestStart.exe"
  WriteRegStr HKCU "${UNINST}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "${UNINST}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST}" "NoRepair" 1
SectionEnd

Section "Запускать вместе с Windows" SecAuto
  WriteRegStr HKCU "${RUNKEY}" "Best Start" '"$INSTDIR\BestStart.exe"'
SectionEnd

Section /o "Ярлык на рабочем столе" SecDesktop
  CreateShortCut "$DESKTOP\Best Start.lnk" "$INSTDIR\BestStart.exe"
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SecMain} "Программа, описание и мод для Windhawk."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecAuto} "Best Start запускается при входе в Windows (с правами администратора — без лишних вопросов)."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecDesktop} "Ярлык Best Start на рабочем столе."
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Section "Uninstall"
  nsExec::Exec '"$SYSDIR\taskkill.exe" /f /im BestStart.exe'
  ; Задачу планировщика создала сама программа с правами администратора; без них удалить её может не выйти.
  nsExec::Exec '"$SYSDIR\schtasks.exe" /Delete /F /TN "Best Start"'
  Sleep 500
  Delete "$INSTDIR\BestStart.exe"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\windhawk-mod\best-start-hook.wh.cpp"
  RMDir "$INSTDIR\windhawk-mod"
  Delete "$INSTDIR\StartButtons\Best-*.png"
  RMDir "$INSTDIR\StartButtons"
  Delete "$INSTDIR\Uninstall.exe"
  ; Папку config с раскладкой не трогаем: она пригодится при новой установке.
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Best Start.lnk"
  Delete "$SMPROGRAMS\Best Start — правка раскладки.lnk"
  Delete "$DESKTOP\Best Start.lnk"
  DeleteRegValue HKCU "${RUNKEY}" "Best Start"
  DeleteRegKey HKCU "${UNINST}"
  DeleteRegKey HKCU "Software\Best Start"
SectionEnd
