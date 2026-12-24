; Everything the installer knows about Glyph. Inno Setup reads this file, and so does build.rs for the window, which
; is why each line is a plain `#define Name "text"`.

#define AppName "Glyph"
; build.ps1 -Version and -Icon come before these two.
#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif
#ifndef AppIcon
  #define AppIcon "..\app\assets\icon.ico"
#endif
; The line under the name, and the publisher in the settings of Windows.
#define AppPublisher "NoxLoveYa"
; Never change it: a new one would install beside the old version.
#define AppId "NoxLoveYa.Glyph"
#define AppExe "glyph.exe"

; Where the program goes, and the folder it writes to itself.
#define AppDir "{localappdata}\Programs\Glyph"
#define DataDir "{userappdata}\Glyph"

; Its own files in DataDir: "Delete my data" removes no others. Beside the two it saves it also leaves <name>.bak,
; <name>.<number>.bak and <name>.<number>.part (or .<number>-<number>.part).
#define DataFile1 "settings.json"
#define DataFile2 "looks.json"
#define LockFile "lock"

; Glyph has no argument that ends it: people are asked to close it.
#define QuitArgument ""

#define Switch1 "desktopicon | off | Desktop shortcut"
#define Switch2 ""

; Only shown while an app with a QuitArgument ends.
#define WaitText ""
; After the installation.
#define DoneText "You'll find it in the Start menu."
; The two choices when it is removed.
#define KeepText "Your looks and settings stay, for when you install it again."
#define DeleteText "Your looks and settings are deleted. This can't be undone."
