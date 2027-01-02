var
  Profile: String;
  RemoveSettings, RemoveIndexes, RemoveHistory: Boolean;
  Settings, Indexes: TNewCheckBox;
  IndexesOnly: Boolean;

{ Only offer cleanup for the default local profile. Never follow a junction
  into another profile, a portable installation or a backup destination. }
function LocalDirectory(Path: String): Boolean;
var
  Entry: TFindRec;
begin
  Result := FindFirst(Path, Entry);
  if Result then begin
    Result := (Entry.Attributes and (FILE_ATTRIBUTE_DIRECTORY or FILE_ATTRIBUTE_REPARSE_POINT)) = FILE_ATTRIBUTE_DIRECTORY;
    FindClose(Entry);
  end;
end;

function IndexBytes(Path: String): Int64;
var
  Entry: TFindRec;
begin
  Result := 0;
  if not LocalDirectory(Path) then Exit;
  if FindFirst(Path + '\*', Entry) then
    try
      repeat
        if (Entry.Name <> '.') and (Entry.Name <> '..') and
           (Entry.Attributes and FILE_ATTRIBUTE_REPARSE_POINT = 0) then begin
          if Entry.Attributes and FILE_ATTRIBUTE_DIRECTORY <> 0 then
            Result := Result + IndexBytes(Path + '\' + Entry.Name)
          else
            Result := Result + (Int64(Entry.SizeHigh) shl 32) + Entry.SizeLow;
        end;
      until not FindNext(Entry);
    finally
      FindClose(Entry);
    end;
end;

function SizeInUnits(Bytes, UnitBytes: Int64; Suffix: String): String;
var
  Hundredths: Int64;
  Fraction: String;
begin
  Hundredths := (Bytes div UnitBytes) * 100 +
    ((Bytes mod UnitBytes) * 100 + UnitBytes div 2) div UnitBytes;
  Fraction := IntToStr(Hundredths mod 100);
  if Length(Fraction) = 1 then Fraction := '0' + Fraction;
  Result := IntToStr(Hundredths div 100) + '.' + Fraction + ' ' + Suffix;
end;

function IndexSize: String;
var
  Bytes: Int64;
begin
  Bytes := IndexBytes(Profile + '\index');
  if Bytes >= 1073741824 then Result := SizeInUnits(Bytes, 1073741824, 'GiB')
  else if Bytes >= 1048576 then Result := SizeInUnits(Bytes, 1048576, 'MiB')
  else if Bytes >= 1024 then Result := SizeInUnits(Bytes, 1024, 'KiB')
  else Result := IntToStr(Bytes) + ' bytes';
end;

procedure AddText(Form: TSetupForm; Left, Top: Integer; Text: String);
var
  LabelText: TNewStaticText;
begin
  LabelText := TNewStaticText.Create(Form);
  LabelText.Parent := Form;
  LabelText.AutoSize := False;
  LabelText.WordWrap := True;
  LabelText.ShowAccelChar := False;
  LabelText.SetBounds(ScaleX(Left), ScaleY(Top), Form.ClientWidth - ScaleX(Left + 20), ScaleY(44));
  LabelText.Caption := Text;
end;

function AddChoice(Form: TSetupForm; Top: Integer; Title, Detail: String): TNewCheckBox;
begin
  Result := TNewCheckBox.Create(Form);
  Result.Parent := Form;
  Result.SetBounds(ScaleX(20), ScaleY(Top), Form.ClientWidth - ScaleX(40), ScaleY(20));
  Result.Caption := Title;
  Result.Font.Style := [fsBold];
  AddText(Form, 40, Top + 23, Detail);
end;

procedure SettingsChanged(Sender: TObject);
begin
  if Settings.Checked then begin
    IndexesOnly := Indexes.Checked;
    Indexes.Checked := True;
  end else
    Indexes.Checked := IndexesOnly;
  Indexes.Enabled := not Settings.Checked;
end;

procedure ChooseProfileData;
var
  Form: TSetupForm;
  History: TNewCheckBox;
  Proceed, Cancel: TNewButton;
begin
  if UninstallSilent then Exit;
  Profile := ExpandConstant('{localappdata}\Harbor');
  if not LocalDirectory(Profile) then Exit;
  Form := CreateCustomForm(540, 382, True, True);
  try
    Form.Caption := 'Uninstall Harbor';
    AddText(Form, 20, 16, 'Which local data should Harbor permanently delete? Leave all boxes clear to keep your data for a future installation.');
    AddText(Form, 20, 56, Profile);
    Settings := AddChoice(Form, 94, 'Settings and backup jobs',
      'Remove job definitions, schedules, preferences and all job indexes. You will need to recreate or import your jobs if you reinstall Harbor.');
    Indexes := AddChoice(Form, 158, 'Job indexes (' + IndexSize + ' total)',
      'Forget cached hashes, saved plans and file ownership records. The next backup must rescan files and establish a new verification baseline.');
    Settings.OnClick := @SettingsChanged;
    History := AddChoice(Form, 222, 'Run history and logs',
      'Erase past run reports, errors and activity records for all jobs in this profile.');
    AddText(Form, 20, 288, 'Selecting all three deletes the entire folder above, including caches and any other files in it. Files outside this folder are unaffected.');
    Proceed := TNewButton.Create(Form);
    Proceed.Parent := Form;
    Proceed.SetBounds(ScaleX(312), ScaleY(338), ScaleX(100), ScaleY(28));
    Proceed.Caption := 'Uninstall';
    Proceed.ModalResult := mrOk;
    Proceed.Default := True;
    Cancel := TNewButton.Create(Form);
    Cancel.Parent := Form;
    Cancel.SetBounds(ScaleX(420), ScaleY(338), ScaleX(100), ScaleY(28));
    Cancel.Caption := 'Cancel';
    Cancel.ModalResult := mrCancel;
    Cancel.Cancel := True;
    repeat
      if Form.ShowModal <> mrOk then Abort;
      RemoveSettings := Settings.Checked;
      RemoveIndexes := RemoveSettings or Indexes.Checked;
      RemoveHistory := History.Checked;
      if not (RemoveSettings and RemoveIndexes and RemoveHistory) then Break;
    until MsgBox('Permanently delete this entire folder and everything in it?' + #13#10#13#10 +
                 Profile, mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES;
  finally
    Form.Free;
  end;
end;

function DeleteProfileFile(Name: String): Boolean;
begin
  Result := not FileExists(Profile + '\' + Name) or DeleteFile(Profile + '\' + Name);
end;

procedure RemoveProfileData;
var
  Success: Boolean;
begin
  if not (RemoveSettings or RemoveIndexes or RemoveHistory) then Exit;
  if not LocalDirectory(Profile) then Exit;
  if RemoveSettings and RemoveIndexes and RemoveHistory then
    Success := DelTree(Profile, True, True, True)
  else begin
    Success := True;
    if RemoveSettings then begin
      Success := DeleteProfileFile('config.toml');
      Success := DeleteProfileFile('preferences.toml') and Success;
    end;
    if RemoveIndexes and DirExists(Profile + '\index') then
      if LocalDirectory(Profile + '\index') then
        Success := DelTree(Profile + '\index', True, True, True) and Success
      else
        Success := False;
    if RemoveHistory then begin
      Success := DeleteProfileFile('history.sqlite3') and Success;
      Success := DeleteProfileFile('history.sqlite3-wal') and Success;
      Success := DeleteProfileFile('history.sqlite3-shm') and Success;
      Success := DeleteProfileFile('history.sqlite3-journal') and Success;
    end;
  end;
  if not Success then
    MsgBox('Some selected data could not be removed. Close any remaining Harbor processes and check this folder.' + #13#10 +
           Profile, mbError, MB_OK);
end;
