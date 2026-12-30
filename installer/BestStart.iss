; Установщик Best Start (Inno Setup 6). Ставит для текущего пользователя, без прав администратора:
; программа и её настройки — в одной папке %LOCALAPPDATA%\Programs\Best Start.
#ifndef Version
  #define Version "0"
#endif

[Setup]
AppId={{6F2B7C3E-6A5D-4F1B-9C8E-2D4A7B1E5F90}
AppName=Best Start
AppVersion={#Version}
AppPublisher=Ovolsan
AppPublisherURL=https://github.com/Ovolsan/Best-Start
DefaultDirName={localappdata}\Programs\Best Start
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=..\dist
OutputBaseFilename=BestStart-Setup-{#Version}
SetupIconFile=..\assets\best-start.ico
UninstallDisplayIcon={app}\BestStart.exe
UninstallDisplayName=Best Start
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible

[Languages]
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"

[Tasks]
Name: "autostart"; Description: "Запускать вместе с Windows"
Name: "desktopicon"; Description: "Ярлык на рабочем столе"; Flags: unchecked

[Files]
Source: "..\target\release\BestStart.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\windhawk-mod\best-start-hook.wh.cpp"; DestDir: "{app}\windhawk-mod"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\Best Start"; Filename: "{app}\BestStart.exe"
Name: "{userprograms}\Best Start — правка раскладки"; Filename: "{app}\BestStart.exe"; Parameters: "--edit"
Name: "{userdesktop}\Best Start"; Filename: "{app}\BestStart.exe"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Best Start"; ValueData: """{app}\BestStart.exe"""; Tasks: autostart; Flags: uninsdeletevalue

[Run]
Filename: "{app}\BestStart.exe"; Description: "Запустить Best Start"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{sys}\taskkill.exe"; Parameters: "/im BestStart.exe /f"; Flags: runhidden; RunOnceId: "StopBestStart"
Filename: "{sys}\schtasks.exe"; Parameters: "/Delete /F /TN ""Best Start"""; Flags: runhidden; RunOnceId: "DeleteBestStartTask"

[Code]
// Перед обновлением закрываем запущенную копию, иначе файл программы занят.
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Code: Integer;
begin
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/im BestStart.exe /f', '', SW_HIDE, ewWaitUntilTerminated, Code);
  Result := '';
end;
