[Setup]
#ifdef UpgradeSmoke
AppId=AURIX-UpgradeSmoke
Uninstallable=no
UsePreviousAppDir=no
CloseApplications=no
Compression=none
#else
AppId={{B575D0A8-FB25-4D7A-BEF6-C8A73E251C98}
ChangesAssociations=yes
CloseApplications=force
CloseApplicationsFilter=aurix.exe,xl-tools.exe,python.exe,pythonw.exe,tesseract.exe
Compression=lzma2
#endif
AppName=AURIX
AppVersion={#AppVersion}
DefaultDirName={localappdata}\Programs\AURIX
DefaultGroupName=AURIX
UsePreviousGroup=no
DisableProgramGroupPage=yes
UninstallDisplayIcon={app}\aurix.exe
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputBaseFilename=AURIX-{#AppVersion}-x64-Setup
SetupIconFile=..\assets\setup-icon.ico
SolidCompression=yes
WizardStyle=modern

[Files]
Source: "{#PayloadDir}\aurix.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#PayloadDir}\webview2\*"; DestDir: "{app}\webview2"; Flags: ignoreversion
Source: "{#PayloadDir}\python\*"; DestDir: "{app}\python"; Flags: ignoreversion recursesubdirs
Source: "{#PayloadDir}\plugins\*"; DestDir: "{app}\plugins"; Flags: ignoreversion recursesubdirs
Source: "{#PayloadDir}\ocr\*"; DestDir: "{app}\ocr"; Flags: ignoreversion recursesubdirs

#ifndef UpgradeSmoke
[Registry]
Root: HKCU; Subkey: "Software\Classes\.aurix\OpenWithProgids"; ValueType: string; ValueName: "AURIX.Plugin"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\.aurix"; ValueType: string; ValueData: "AURIX.Plugin"; Flags: createvalueifdoesntexist
Root: HKCU; Subkey: "Software\Classes\AURIX.Plugin"; ValueType: string; ValueData: "AURIX 插件包"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\AURIX.Plugin\shell\open\command"; ValueType: string; ValueData: """{app}\aurix.exe"" ""%1"""

[Icons]
Name: "{group}\AURIX"; Filename: "{app}\aurix.exe"; WorkingDir: "{app}"

[Run]
Filename: "{app}\aurix.exe"; Flags: nowait skipifnotsilent; Check: IsUpdate
Filename: "{app}\aurix.exe"; WorkingDir: "{app}"; Description: "{cm:LaunchProgram,AURIX}"; Flags: nowait postinstall skipifsilent
#else
[Run]
Filename: "{app}\python\python.exe"; Parameters: "-B -c ""import pathlib; pathlib.Path('restart.ok').touch()"""; WorkingDir: "{app}"; Flags: runhidden waituntilterminated skipifnotsilent; Check: IsUpdate
#endif

[InstallDelete]
Type: files; Name: "{app}\xl-tools.exe"
#ifndef UpgradeSmoke
Type: files; Name: "{userprograms}\XL Tools\XL Tools.lnk"
Type: dirifempty; Name: "{userprograms}\XL Tools"
#endif
Type: files; Name: "{app}\plugins\image-tools\plugin.json"
Type: files; Name: "{app}\plugins\image-tools\main.py"
Type: dirifempty; Name: "{app}\plugins\image-tools"
Type: files; Name: "{app}\plugins\pdf-tools\plugin.json"
Type: files; Name: "{app}\plugins\pdf-tools\main.py"
Type: dirifempty; Name: "{app}\plugins\pdf-tools"
Type: files; Name: "{app}\plugins\utilities\plugin.json"
Type: files; Name: "{app}\plugins\utilities\main.py"
Type: dirifempty; Name: "{app}\plugins\utilities"

[Code]
function IsUpdate: Boolean;
begin
  Result := ExpandConstant('{param:AURIXUPDATE|0}') = '1';
end;

#ifndef UpgradeSmoke
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Owner: String;
begin
  if CurUninstallStep = usUninstall then
    if RegQueryStringValue(HKCU, 'Software\Classes\.aurix', '', Owner) then
      if Owner = 'AURIX.Plugin' then
        RegDeleteValue(HKCU, 'Software\Classes\.aurix', '');
end;
#endif
