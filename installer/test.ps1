<#
.SYNOPSIS
Installs and removes a copy of Glyph's setup for real, silently, and checks what it does with files that are not Glyph's.

The copy has an AppId and a name of its own, and folders in a new temporary folder stand for the program, the data, the
desktop and the Start menu: of this PC it writes only its entry in the list of installed programs. No window opens. The
program itself is not needed: a file that is called glyph.exe stands for it.

.EXAMPLE
.\installer\test.ps1
#>
param([int]$Jobs)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 3

$id = 'NoxLoveYa.Glyph.SetupTest'
$name = 'Glyph Setup Test'
$entry = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\${id}_is1"
# The long path: Windows writes it like that into a shortcut.
$root = "$env:LOCALAPPDATA\Temp\glyph-setup-test-$PID"
# A letter outside the code page of Windows: the shortcut must still be recognised.
$app = "$root\app $([char]0x3A9)"
$data = "$root\data"
$desktop = "$root\desktop"
$link = "$desktop\$name.lnk"
$url = "$desktop\$name.url"
if (Test-Path $entry) { throw "$name is installed already: remove it first." }
New-Item -ItemType Directory $root, $desktop, "$root\programs", "$root\stage" | Out-Null

$script:wrong = 0
function Check([bool]$Ok, [string]$What) {
    if ($Ok) { Write-Host "  ok     $What" } else { Write-Host "  WRONG  $What"; $script:wrong++ }
}
# The setup without its window. Not Start-Process -Wait: that waits for all it starts, and would hide a window that
# returns too early.
function Invoke-Setup([string]$Arguments) {
    $process = Start-Process $setup "/SILENT $Arguments" -PassThru
    $null = $process.Handle # Without it there is no exit code.
    if (-not $process.WaitForExit(120000)) {
        taskkill /T /F /PID $process.Id | Out-Null
        throw "$Arguments did not end"
    }
    $process.ExitCode
}
function Install([string]$Tasks) { Check ((Invoke-Setup "/TASKS=$Tasks") -eq 0) "installed, switches: $Tasks" }
function Uninstall([string]$Arguments, [int]$Code = 0) {
    $ended = Invoke-Setup "/REMOVE $Arguments"
    Check ($ended -eq $Code -and -not (Test-Path $app) -and -not (Test-Path $entry)) "removed $Arguments, exit $ended"
}

function New-Foreign {
    $shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut($link)
    $shortcut.TargetPath = "$env:SystemRoot\notepad.exe"
    $shortcut.Save()
}
function Get-Target {
    if (-not (Test-Path $link)) { return '' }
    (New-Object -ComObject Shell.Application).NameSpace($desktop).ParseName("$name.lnk").GetLink.Path
}
function Get-Bytes([string]$File) { if (Test-Path $File) { [Convert]::ToBase64String([IO.File]::ReadAllBytes($File)) } }

function New-Data([string[]]$Files) {
    if (Test-Path $data) { Remove-Item $data -Recurse -Force }
    foreach ($file in $Files) { New-Item -ItemType File -Force "$data\$file" | Out-Null }
}
function Get-Data([string[]]$Files) {
    if ($null -eq $Files) {
        if (-not (Test-Path $data)) { return '' }
        $Files = Get-ChildItem $data -Recurse -File -Force | ForEach-Object { $_.FullName.Substring($data.Length + 1) }
    }
    ($Files | Sort-Object) -join ', '
}

$held = $null
try {
    # ---- The same setup, under a test name and with test folders ----
    $utf8 = [Text.UTF8Encoding]::new($true)
    $iss = [IO.File]::ReadAllText("$PSScriptRoot\app.iss")
    foreach ($pair in @(('AppName', $name), ('AppId', $id), ('AppDir', $app), ('DataDir', $data))) {
        $iss = $iss -replace "(?m)^#define $($pair[0]) `".*`"", "#define $($pair[0]) `"$($pair[1])`""
    }
    [IO.File]::WriteAllText("$root\app.iss", $iss, $utf8)
    $iss = [IO.File]::ReadAllText("$PSScriptRoot\setup.iss").Replace('{autodesktop}', $desktop).
        Replace('{autoprograms}', "$root\programs").Replace('"window.iss"', "`"$PSScriptRoot\window.iss`"")
    [IO.File]::WriteAllText("$root\setup.iss", $iss, $utf8)
    Set-Content "$root\stage\glyph.exe" 'stands for the program'
    & "$PSScriptRoot\build.ps1" -App "$root\app.iss" -Script "$root\setup.iss" -Stage "$root\stage" `
        -Icon "$PSScriptRoot\..\app\assets\icon.ico" -Out "$root\out" -Jobs $Jobs
    $setup = (Get-Item "$root\out\*.exe").FullName

    Write-Host 'The desktop'
    New-Foreign
    $theirs = Get-Bytes $link
    Install ''
    Check ((Get-Bytes $link) -ceq $theirs) 'a first installation leaves a shortcut that leads elsewhere'
    Install 'desktopicon'
    Check ((Get-Bytes $link) -ceq $theirs) 'the switch does not overwrite it'
    Uninstall
    Check ((Get-Bytes $link) -ceq $theirs) 'removing leaves it'
    Remove-Item $link -ErrorAction SilentlyContinue

    Install 'desktopicon'
    Check ((Get-Target) -eq "$app\glyph.exe") 'the switch makes the shortcut'
    Install 'desktopicon'
    Check ((Get-Target) -eq "$app\glyph.exe") 'an update keeps it'
    Install ''
    Check (-not (Test-Path $link)) 'an update with the switch off removes it'
    Install 'desktopicon'
    Uninstall
    Check (-not (Test-Path $link)) 'removing removes it'

    Install 'desktopicon'
    New-Foreign
    $theirs = Get-Bytes $link
    Install ''
    Check ((Get-Bytes $link) -ceq $theirs) 'one that took its place stays when the switch goes off'
    Uninstall
    Check ((Get-Bytes $link) -ceq $theirs) 'and when Glyph is removed'
    Remove-Item $link -ErrorAction SilentlyContinue

    Set-Content $url "[InternetShortcut]`r`nURL=https://example.com/"
    $theirs = Get-Bytes $url
    Install 'desktopicon'
    Check ((Get-Bytes $url) -ceq $theirs -and -not (Test-Path $link)) 'an internet shortcut of the name stays, alone'
    Uninstall
    Check ((Get-Bytes $url) -ceq $theirs) 'also when Glyph is removed'
    Remove-Item $url -ErrorAction SilentlyContinue

    Write-Host 'The data'
    $own = 'settings.json', 'looks.json', 'lock', 'settings.json.bak', 'settings.json.1.bak', 'looks.json.12.bak',
        'settings.json.4321.part', 'looks.json.4321-7.part'
    $others = 'settings.json.old.bak', 'my looks.json', 'looks.json.part', 'looks.json..bak', 'looks.json.1-2.bak',
        'settings.json.1-.part', 'settings.json.-2.part', 'settings.json.1-2-3.part', 'settings.json.1a.part', 'lock.bak',
        'picture.png', 'sub\settings.json', 'looks.json.7.bak\settings.json'
    New-Data ($own + $others)
    Install ''
    Uninstall
    Check ((Get-Data) -eq (Get-Data ($own + $others))) 'kept: all of it stays'
    Install ''
    Uninstall '/DELETEDATA'
    Check ((Get-Data) -eq (Get-Data $others)) "deleted: only what Glyph writes. Left: $(Get-Data)"
    New-Data $own
    Install ''
    Uninstall '/DELETEDATA'
    Check (-not (Test-Path $data)) 'the folder goes when nothing else was in it'
    New-Data $own
    Install ''
    $held = [IO.File]::Open("$data\settings.json.1.bak", 'Open', 'Read', 'ReadWrite')
    Uninstall '/DELETEDATA' 4
    Check ((Get-Data) -eq 'settings.json.1.bak') 'a file that is held stays, and the exit code says so'
    $held.Close()
    Remove-Item $data -Recurse -Force -ErrorAction SilentlyContinue
    New-Item -ItemType File -Force "$root\elsewhere\settings.json" | Out-Null
    New-Item -ItemType Junction $data -Target "$root\elsewhere" | Out-Null
    Install ''
    Uninstall '/DELETEDATA' 4
    Check (Test-Path "$root\elsewhere\settings.json") 'a data folder that is a link stays, with what is behind it'
    [IO.Directory]::Delete($data)
}
finally {
    if ($held) { $held.Close() }
    # Only what this run wrote.
    Remove-Item $entry -Recurse -ErrorAction SilentlyContinue
    Remove-Item $root -Recurse -Force -ErrorAction SilentlyContinue
    if (Test-Path $root) { Write-Warning "$root is still there." }
}
if ($script:wrong) { Write-Host "$script:wrong checks are wrong."; exit 1 }
Write-Host 'All of it works.'
