; What Inno Setup installs: the part of the app. build.ps1 compiles it and passes:
;   /DApp=<app.iss>  /DStage=<folder with exactly the files to install>  /DRemover=<the window without a package>
; People never see its pages: the window runs it silently.

#if !Defined(App) || !Defined(Stage) || !Defined(Remover)
  #error Compile with build.ps1
#endif

#include App

[Setup]
AppId={#StringChange(AppId, "{", "{{")}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
DefaultDirName={#AppDir}
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; Windows 10 1809.
MinVersion=10.0.17763
DisableProgramGroupPage=yes
SetupIconFile={#AppIcon}
UninstallDisplayIcon={app}\{#AppExe}
OutputBaseFilename=package
Compression=lzma2/max
SolidCompression=yes
; window.iss closes the app.
CloseApplications=no

[Code]
{ Whether the desktop shortcut of this name leads to this installation. Only such a one is replaced or removed: another
  may lead to a portable copy or to another program. }
function IsOurShortcut: Boolean;
var
  Shell, Folder: Variant;
begin
  Result := False;
  if not FileExists(ExpandConstant('{autodesktop}\{#AppName}.lnk')) then
    Exit;
  try
    { Not WScript.Shell, which garbles letters outside the code page of Windows. }
    Shell := CreateOleObject('Shell.Application');
    Folder := Shell.NameSpace(ExpandConstant('{autodesktop}'));
    Result := CompareText(Folder.ParseName('{#AppName}.lnk').GetLink.Path, ExpandConstant('{app}\{#AppExe}')) = 0;
  except
    Log('The desktop shortcut was not read, so it stays: ' + GetExceptionMessage);
  end;
end;

{ Nothing of somebody else's has the name. Before it makes a shortcut, Inno Setup also deletes a .url and a .pif. }
function IsShortcutFree: Boolean;
var
  Name: String;
begin
  Name := ExpandConstant('{autodesktop}\{#AppName}');
  Result := not FileExists(Name + '.url') and not FileExists(Name + '.pif')
    and (not FileExists(Name + '.lnk') or IsOurShortcut);
end;

<event('CurUninstallStepChanged')>
procedure RemoveShortcut(CurUninstallStep: TUninstallStep);
begin
  if (CurUninstallStep = usPostUninstall) and IsOurShortcut then
    DeleteFile(ExpandConstant('{autodesktop}\{#AppName}.lnk'));
end;

[Tasks]
Name: "desktopicon"; Description: "Desktop shortcut"; Flags: unchecked

[InstallDelete]
; The switch was turned off for an update.
Type: files; Name: "{autodesktop}\{#AppName}.lnk"; Tasks: not desktopicon; Check: IsOurShortcut

[Files]
Source: "{#Stage}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"; AppUserModelID: "{#AppId}"
; Removed by the code below: Inno Setup would remove whatever has the name by then.
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; AppUserModelID: "{#AppId}"; Tasks: desktopicon; \
  Check: IsShortcutFree; Flags: uninsneveruninstall

#include "window.iss"