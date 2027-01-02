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
SetupIconFile=..\images\Harbor.ico
UninstallDisplayName=Harbor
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

[UninstallDelete]
; A previous uninstall may have left the directory in place before setup ran.
Type: dirifempty; Name: "{app}"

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

function InUse(Path: String): Boolean;
var
  Stream: TFileStream;
begin
  Result := False;
  if not FileExists(Path) then Exit;
  { Windows denies write access while an executable is mapped into a process. }
  try
    Stream := TFileStream.Create(Path, fmOpenWrite or fmShareDenyNone);
    Stream.Free;
  except
    Result := True;
  end;
end;

procedure WaitForHarbor;
var
  Desktop, CLI: String;
  I, ExitCode: Integer;
begin
  Desktop := ExpandConstant('{app}\Harbor.exe');
  CLI := ExpandConstant('{app}\harborctl.exe');
  repeat
    if InUse(Desktop) then begin
      { Quit through the tray command so active jobs retain their confirmation. }
      for I := 1 to 100 do begin
        if not InUse(Desktop) then Break;
        if (I = 1) or ((I mod 10 = 0) and (ExitCode <> 0)) then begin
          if not Exec(Desktop, '--quit-for-uninstall', ExpandConstant('{app}'),
                      SW_HIDE, ewWaitUntilTerminated, ExitCode) then
            ExitCode := 1;
        end;
        Sleep(100);
      end;
    end;
    if not InUse(Desktop) and not InUse(CLI) then Exit;
    if SuppressibleMsgBox('Harbor files are still in use. Finish active jobs, choose Quit Harbor in the tray menu and close any running harborctl commands. Then select Retry.',
                          mbError, MB_RETRYCANCEL, IDCANCEL) <> IDRETRY then
      Abort;
  until False;
end;

#include "uninstall-profile.iss"
#include "uninstall-vss.iss"

procedure CurUninstallStepChanged(Step: TUninstallStep);
begin
  if Step = usUninstall then begin
    ChooseProfileData;
    WaitForHarbor;
    RemoveVssTask;
    if FileExists(ExpandConstant('{app}\Harbor.exe')) then
      UpdateStartup('--unregister-startup');
  end;
  if Step = usPostUninstall then
    RemoveProfileData;
end;
