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

[Tasks]
Name: "desktopicon"; Description: "Desktop shortcut"; Flags: unchecked

[InstallDelete]
; The switch was turned off for an update.
Type: files; Name: "{autodesktop}\{#AppName}.lnk"; Tasks: not desktopicon

[Files]
Source: "{#Stage}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"; AppUserModelID: "{#AppId}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; AppUserModelID: "{#AppId}"; Tasks: desktopicon

#include "window.iss"