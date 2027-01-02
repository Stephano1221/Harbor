#ifndef Version
  #error Supply /DVersion with the Harbor version
#endif

[Setup]
AppId=HarborBackup
AppName=Harbor
AppVersion={#Version}
DefaultDirName={localappdata}\Programs\Harbor
DisableDirPage=no
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
WizardStyle=modern
UninstallDisplayIcon={app}\Harbor.exe
OutputDir=..\dist
OutputBaseFilename=HarborSetup-v{#Version}-windows-x64
SolidCompression=yes
RestartApplications=no

[Tasks]
Name: "startmenu"; Description: "Add a Start menu shortcut"
Name: "desktop"; Description: "Add a desktop shortcut"; Flags: unchecked
Name: "startup"; Description: "Launch Harbor when I sign in to Windows"; Flags: unchecked checkedonce

[Files]
Source: "..\target\release\Harbor.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\release\harborctl.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\Harbor"; Filename: "{app}\Harbor.exe"; WorkingDir: "{app}"; Tasks: startmenu
Name: "{userdesktop}\Harbor"; Filename: "{app}\Harbor.exe"; WorkingDir: "{app}"; Tasks: desktop

[Run]
Filename: "{app}\Harbor.exe"; WorkingDir: "{app}"; Description: "Launch Harbor now"; Flags: postinstall nowait skipifsilent

[Code]
procedure UpdateStartup(Argument: String);
var
  ExitCode: Integer;
begin
  if not Exec(ExpandConstant('{app}\Harbor.exe'), Argument, ExpandConstant('{app}'),
              SW_HIDE, ewWaitUntilTerminated, ExitCode) or (ExitCode <> 0) then
    SuppressibleMsgBox('Could not update Windows startup. Check the sign-in setting in Harbor Preferences.',
                       mbError, MB_OK, IDOK);
end;

procedure CurStepChanged(Step: TSetupStep);
begin
  if (Step = ssPostInstall) and WizardIsTaskSelected('startup') then
    UpdateStartup('--register-startup');
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
begin
  if (Step = usUninstall) and FileExists(ExpandConstant('{app}\Harbor.exe')) then
    UpdateStartup('--unregister-startup');
end;
