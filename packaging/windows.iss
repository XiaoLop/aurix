[Setup]
AppId={{B575D0A8-FB25-4D7A-BEF6-C8A73E251C98}
AppName=XL Tools
AppVersion={#AppVersion}
DefaultDirName={localappdata}\Programs\XL Tools
DefaultGroupName=XL Tools
DisableProgramGroupPage=yes
UninstallDisplayIcon={app}\xl-tools.exe
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputBaseFilename=XL-Tools-{#AppVersion}-x64-Setup
SetupIconFile=..\assets\setup-icon.ico
Compression=lzma2
SolidCompression=yes
WizardStyle=modern

[Files]
Source: "{#PayloadDir}\xl-tools.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#PayloadDir}\.env"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "{#PayloadDir}\python\*"; DestDir: "{app}\python"; Flags: ignoreversion recursesubdirs
Source: "{#PayloadDir}\plugins\*"; DestDir: "{app}\plugins"; Flags: ignoreversion recursesubdirs
Source: "{#PayloadDir}\ocr\*"; DestDir: "{app}\ocr"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{group}\XL Tools"; Filename: "{app}\xl-tools.exe"; WorkingDir: "{app}"
