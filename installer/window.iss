; Joins an Inno Setup script to the window of the kit. Include it at the end of the script, after app.iss. It
; - installs the window without a package as {app}\uninstall.exe, which the settings of Windows start,
; - closes the running app, and stops before anything is changed when a file of it can't be replaced,
; - removes a link that stands where a folder of the app goes, before a file is touched: the script that includes this
;   one has Folders, those folders, each ended with |,
; - tells the window what happens,
; - deletes the app's files in its data folder for /DELETEDATA.
; It uses event attributes, so the script can have the same event functions; they run after these. Theirs to use:
; - SayWhy('A sentence.') before a failure of their own: the window shows it.
; - DeletesData, in uninstall events: set it to False and the data stays.

[Files]
Source: "{#Remover}"; DestDir: "{app}"; DestName: "uninstall.exe"; Flags: ignoreversion

[Code]
const
  UninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{#AppId}_is1';
  SharingViolation = 32;
  InvalidHandle = $FFFFFFFF;
  InvalidAttributes = $FFFFFFFF;
  ReparsePoint = $400;
  FileNotFound = 2;
  PathNotFound = 3;

type
  TThere = (ThereNothing, ThereFolder, ThereLink, ThereFile, ThereUnknown);

var
  DeletesData: Boolean;
  ToldProgress: Integer;

function CreateFile(Name: String; Access, Share, Security, Creation, Flags, Template: Cardinal): THandle;
external 'CreateFileW@kernel32.dll stdcall';
function CloseHandle(Handle: THandle): Boolean;
external 'CloseHandle@kernel32.dll stdcall';
function FileAttributes(Name: String): Cardinal;
external 'GetFileAttributesW@kernel32.dll stdcall';

{ Adds a line to the file the window made for it (/WINDOWFILE=) and reads. Without one, nobody listens. }
procedure TellWindow(const Line: String);
var
  Stream: TFileStream;
  Bytes: AnsiString;
begin
  if ExpandConstant('{param:WINDOWFILE}') = '' then
    Exit;
  Bytes := Utf8Encode(Line) + #10;
  try
    Stream := TFileStream.Create(ExpandConstant('{param:WINDOWFILE}'), fmOpenWrite or fmShareDenyNone);
    try
      Stream.Seek(0, soFromEnd);
      Stream.WriteBuffer(Bytes, Length(Bytes));
    finally
      Stream.Free;
    end;
  except
    Log('The window was not told: ' + GetExceptionMessage);
  end;
end;

procedure SayWhy(const Sentence: String);
begin
  TellWindow('say ' + Sentence);
end;

{ What stands at a path, the link itself and not what it leads to. FindFirst would not do: it needs to list the folder
  above, and failing to look must not pass for a plain folder. }
function Look(const Path: String): TThere;
var
  Attributes: Cardinal;
  Error: Longint;
begin
  Attributes := FileAttributes(Path);
  if Attributes = InvalidAttributes then
  begin
    Error := DLLGetLastError;
    if (Error = FileNotFound) or (Error = PathNotFound) then
      Result := ThereNothing
    else
    begin
      Log('Not looked at: ' + Path + ': ' + SysErrorMessage(Error));
      Result := ThereUnknown;
    end;
  end
  else if Attributes and ReparsePoint <> 0 then
    Result := ThereLink
  else if Attributes and FILE_ATTRIBUTE_DIRECTORY <> 0 then
    Result := ThereFolder
  else
    Result := ThereFile;
end;

{ Inno Setup would replace and delete files through a folder of the app that is a link, wherever it leads. The link goes,
  what is behind it stays. Not the folder of the app itself: people move programs to another drive that way,
  though Inno Setup follows only a junction an administrator made (RedirectionGuard). }
function UnlinkFolders: Boolean;
var
  Rest, Path: String;
begin
  Result := True;
  Rest := '{#Folders}';
  while Result and (Pos('|', Rest) > 0) do
  begin
    Path := ExpandConstant('{app}\') + Copy(Rest, 1, Pos('|', Rest) - 1);
    Delete(Rest, 1, Pos('|', Rest));
    case Look(Path) of
      ThereLink:
        begin
          Result := RemoveDir(Path);
          if Result then
            Log('Removed the link ' + Path)
          else
            SayWhy(Path + ' is a link that can''t be removed. Delete it, then try again.');
        end;
      ThereFile:
        begin
          Result := False;
          SayWhy(Path + ' is a file where a folder belongs. Delete it, then try again.');
        end;
      ThereUnknown:
        begin
          Result := False;
          SayWhy('Windows won''t let setup check ' + Path + '. Fix its permissions or delete it, then try again.');
        end;
    end;
  end;
end;

{ A program that runs, or a file another program holds: Windows would not let it be replaced. }
function InUse(const Path: String): Boolean;
var
  Handle: THandle;
begin
  { To write and to delete, sharing everything, only if it exists. }
  Handle := CreateFile(Path, $10002, 7, 0, 3, 0, 0);
  if Handle <> InvalidHandle then
  begin
    Result := False;
    CloseHandle(Handle);
  end
  else
    Result := DLLGetLastError = SharingViolation;
end;

{ The first file in use in a folder and those below it, or ''. }
function FirstInUse(const Folder: String): String;
var
  Found: TFindRec;
  Path: String;
begin
  Result := '';
  if FindFirst(Folder + '\*', Found) then
    try
      repeat
        Path := Folder + '\' + Found.Name;
        if Found.Attributes and FILE_ATTRIBUTE_DIRECTORY = 0 then
        begin
          { The uninstaller itself runs when the app is removed. }
          if (Pos('unins0', Found.Name) <> 1) and InUse(Path) then
            Result := Path;
        end
        else if (Found.Name <> '.') and (Found.Name <> '..') and (Found.Attributes and ReparsePoint = 0) then
          Result := FirstInUse(Path);
      until (Result <> '') or not FindNext(Found);
    finally
      FindClose(Found);
    end;
end;

{ Ends the app that runs from this folder and waits until its files are free, or says why not. }
function CloseApp: Boolean;
var
  Exe, Held: String;
  Code, Tries: Integer;
begin
  Exe := ExpandConstant('{app}\{#AppExe}');
  Tries := 0;
  if InUse(Exe) and ('{#QuitArgument}' <> '') then
  begin
    TellWindow('step wait');
    if Exec(Exe, '{#QuitArgument}', '', SW_HIDE, ewNoWait, Code) then
      { 50 seconds. }
      while InUse(Exe) and (Tries < 250) do
      begin
        Sleep(200);
        Tries := Tries + 1;
      end
    else
      Log('{#AppExe} {#QuitArgument} did not start: ' + SysErrorMessage(Code));
  end;
  if InUse(Exe) then
  begin
    Log('{#AppName} is still running.');
    TellWindow('open');
    Result := False;
    Exit;
  end;
  { What the app started may end a moment after it, and a virus scanner lets go again. }
  Tries := 0;
  Held := FirstInUse(ExpandConstant('{app}'));
  while (Held <> '') and (Tries < 25) do
  begin
    Sleep(200);
    Tries := Tries + 1;
    Held := FirstInUse(ExpandConstant('{app}'));
  end;
  Result := Held = '';
  if not Result then
  begin
    Log('In use: ' + Held);
    TellWindow('held ' + Held);
  end;
end;

<event('PrepareToInstall')>
function WindowPrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if not CloseApp then
    Result := '{#AppName} is still in use. Close it, then try again.'
  else if not UnlinkFolders then
    Result := 'A folder of {#AppName} can''t be checked, or is in the way.';
end;

<event('CurInstallProgressChanged')>
procedure WindowInstallProgressChanged(CurProgress, MaxProgress: Integer);
var
  Progress: Integer;
begin
  if MaxProgress <= 0 then
    Exit;
  { The factor comes first: Pascal Script divides two integers without a remainder. }
  Progress := Round(CurProgress * 1000.0 / MaxProgress);
  if Progress > ToldProgress then
  begin
    ToldProgress := Progress;
    TellWindow(Format('progress %d', [Progress]));
  end;
end;

<event('CurStepChanged')>
procedure WindowStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssInstall then
    TellWindow('step copy')
  else if CurStep = ssPostInstall then
  begin
    TellWindow('step finish');
    { Inno Setup has just written both, for its own uninstaller. }
    RegWriteStringValue(HKA, UninstallKey, 'UninstallString', ExpandConstant('"{app}\uninstall.exe" /REMOVE'));
    RegWriteStringValue(HKA, UninstallKey, 'QuietUninstallString',
      ExpandConstant('"{uninstallexe}" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART'));
  end;
end;

<event('InitializeUninstall')>
function WindowInitializeUninstall: Boolean;
var
  I: Integer;
begin
  for I := 1 to ParamCount do
    if CompareText(ParamStr(I), '/DELETEDATA') = 0 then
      DeletesData := True;
  Result := True;
end;

function IsNumber(const Text: String): Boolean;
var
  I: Integer;
begin
  Result := Text <> '';
  for I := 1 to Length(Text) do
    if (Text[I] < '0') or (Text[I] > '9') then
      Result := False;
end;

{ The file the app saves, or what it leaves beside it: see app.iss. }
function IsSaved(const Name, Saved: String): Boolean;
var
  Rest, Id: String;
  Dash: Integer;
begin
  Result := CompareText(Name, Saved) = 0;
  if Result or (CompareText(Copy(Name, 1, Length(Saved) + 1), Saved + '.') <> 0) then
    Exit;
  Rest := Lowercase(Copy(Name, Length(Saved) + 2, Length(Name)));
  if Rest = 'bak' then
    Result := True
  else if Copy(Rest, Length(Rest) - 3, 4) = '.bak' then
    Result := IsNumber(Copy(Rest, 1, Length(Rest) - 4))
  else if Copy(Rest, Length(Rest) - 4, 5) = '.part' then
  begin
    Id := Copy(Rest, 1, Length(Rest) - 5);
    Dash := Pos('-', Id);
    if Dash = 0 then
      Result := IsNumber(Id)
    else
      Result := IsNumber(Copy(Id, 1, Dash - 1)) and IsNumber(Copy(Id, Dash + 1, Length(Id)));
  end;
end;

{ installed.rs has the same rule: keep them alike. }
function IsOwnFile(const Name: String): Boolean;
begin
  Result := (CompareText(Name, '{#LockFile}') = 0) or IsSaved(Name, '{#DataFile1}') or IsSaved(Name, '{#DataFile2}');
end;

{ Only the app's own files go, then the folder if that left it empty: somebody may have saved a picture there. A folder
  inside is not entered. A data folder that is a link, or that can't be looked at, stays, with what is behind it. }
procedure DeleteData(const Data: String);
var
  Found: TFindRec;
  Kept: Boolean;
begin
  Kept := Look(Data) <> ThereFolder;
  if not Kept and FindFirst(Data + '\*', Found) then
    try
      repeat
        if (Found.Attributes and FILE_ATTRIBUTE_DIRECTORY = 0) and IsOwnFile(Found.Name) then
          if not DeleteFile(Data + '\' + Found.Name) then
          begin
            Log('Not deleted: ' + Data + '\' + Found.Name);
            Kept := True;
          end;
      until not FindNext(Found);
    finally
      FindClose(Found);
    end;
  if Kept then
    TellWindow('kept ' + Data)
  else
    RemoveDir(Data);
end;

<event('CurUninstallStepChanged')>
procedure WindowUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Data: String;
begin
  if CurUninstallStep = usUninstall then
  begin
    if not CloseApp then
      Abort;
    if not UnlinkFolders then
      Abort;
    TellWindow('step remove');
  end
  else if (CurUninstallStep = usPostUninstall) and DeletesData and ('{#DataDir}' <> '') then
  begin
    Data := ExpandConstant('{#DataDir}');
    if DirExists(Data) then
    begin
      TellWindow('step data');
      DeleteData(Data);
    end;
  end;
end;