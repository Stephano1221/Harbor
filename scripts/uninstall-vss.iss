{ Embed the cleanup code so uninstall also works with missing app files. }
function TryRemoveVssTask: String;
var
  Command, PowerShell, Sid: String;
  ExitCode, I: Integer;
  Output: TExecOutput;
begin
  PowerShell := ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe');
  Command := '-NoProfile -NonInteractive -Command "' +
#define Handle FileOpen(SourcePath + "uninstall-vss.ps1")
#define Line ""
#sub EmitLine
  #expr Line = FileRead(Handle)
  #emit "'" + StringChange(Line, "'", "''") + "' + #13#10 +"
#endsub
#for {Line = ''; !FileEof(Handle); 0} EmitLine
#expr FileClose(Handle)
    'Remove-HarborTask';
  Result := '';
  { Resolve the account before UAC, which may use another administrator. }
  if not ExecAndCaptureOutput(PowerShell, Command + '"', ExpandConstant('{sys}'),
                              SW_HIDE, ewWaitUntilTerminated, ExitCode, Output) then
    Result := 'Could not start PowerShell. ' + SysErrorMessage(ExitCode)
  else if (ExitCode <> 0) or Output.Error then begin
    Result := 'Could not check Task Scheduler. PowerShell exit code ' + IntToStr(ExitCode) + '.';
    if GetArrayLength(Output.StdErr) > 0 then Result := Result + #13#10 + Output.StdErr[0];
  end else begin
    if GetArrayLength(Output.StdOut) = 0 then Exit;
    Sid := Trim(Output.StdOut[0]);
    Result := 'Could not identify the Windows account for the Harbor task.';
    if (GetArrayLength(Output.StdOut) <> 1) or (Copy(Sid, 1, 4) <> 'S-1-') then Exit;
    for I := 5 to Length(Sid) do
      if Pos(Sid[I], '0123456789-') = 0 then Exit;

    if not ShellExec('runas', PowerShell, Command + ' ''' + Sid + '''"', ExpandConstant('{sys}'),
                     SW_HIDE, ewWaitUntilTerminated, ExitCode) then
      Result := 'Administrator approval failed. ' + SysErrorMessage(ExitCode)
    else if ExitCode <> 0 then
      Result := 'Could not verify or delete Harbor-VSS-v1-' + Sid + '. PowerShell exit code ' + IntToStr(ExitCode) + '.'
    else
      Result := '';
  end;
end;

procedure RemoveVssTask;
var
  Failure: String;
  Choice: Integer;
begin
  repeat
    try
      Failure := TryRemoveVssTask;
    except
      Failure := GetExceptionMessage;
    end;
    if Failure = '' then Exit;
    Log(Failure);
    Choice := SuppressibleTaskDialogMsgBox(
      'Harbor could not remove its scheduled task.',
      Failure + #13#10#13#10 +
      'If you continue, some Harbor components may be left behind, including the VSS task in Windows Task Scheduler.',
      mbError, MB_YESNOCANCEL, ['&Retry task removal', 'Continue &anyway', '&Cancel uninstall'], IDYES, IDCANCEL);
    if Choice = IDNO then begin
      Log('Continuing uninstall without removing the Harbor VSS task.');
      Exit;
    end;
    if Choice <> IDYES then Abort;
  until False;
end;
