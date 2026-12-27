#ifndef AppVersion
#define AppVersion "0.5.1"
#endif

[Setup]
AppId=AllyFrameGenNext
AppName=Ally FrameGen Next
AppVersion={#AppVersion}
AppPublisher=Ally FrameGen Next contributors
AppPublisherURL=https://github.com/Rage212/ally-fg
AppSupportURL=https://github.com/Rage212/ally-fg/issues
DefaultDirName={localappdata}\Programs\Ally FrameGen Next
DefaultGroupName=Ally FrameGen Next
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
MinVersion=10.0.22000
AppMutex=Local\AllyFG_SingleInstance_v1
CloseApplications=no
RestartApplications=no
WizardStyle=modern
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\ally_fg.exe
OutputDir=..\installer-dist
OutputBaseFilename=Ally-FrameGen-Next-{#AppVersion}-Setup-x64
Compression=lzma2
SolidCompression=yes
DisableStartupPrompt=yes

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Additional shortcuts:"; Flags: unchecked

[Files]
Source: "..\installer-stage\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\Ally FrameGen Next"; Filename: "{app}\ally_fg.exe"; Parameters: "--start-hidden"; WorkingDir: "{app}"
Name: "{group}\Uninstall Ally FrameGen Next"; Filename: "{uninstallexe}"
Name: "{userdesktop}\Ally FrameGen Next"; Filename: "{app}\ally_fg.exe"; Parameters: "--start-hidden"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{app}\ally_fg.exe"; Parameters: "--start-hidden"; WorkingDir: "{app}"; Description: "Launch Ally FrameGen Next (frame generation off)"; Flags: nowait postinstall skipifsilent unchecked

[Code]
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
    RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', 'Ally_FG_Next');
end;
