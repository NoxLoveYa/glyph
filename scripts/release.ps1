<#
.SYNOPSIS
Makes the files of a release in one folder: the setup, the zip, FFmpeg's sources and SHA256SUMS. Publishes nothing.

.EXAMPLE
gh run download <run of the ffmpeg workflow> -n ffmpeg -D ..\ffmpeg
scripts\release.ps1 -Ffmpeg ..\ffmpeg

.NOTES
Needs Rust, Inno Setup 6, cargo-about 0.9.3 and a checkout without changes.
#>
param(
    # The artifact `ffmpeg` of .github/workflows/ffmpeg.yml.
    [Parameter(Mandatory)][string]$Ffmpeg,
    # Of the setup.
    [string]$Icon = "$PSScriptRoot\..\app\assets\icon.ico",
    # A folder that is empty or not there yet. Without it: target\dist\<version>.
    [string]$Out
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 3
$root = (Resolve-Path "$PSScriptRoot\..").Path
$triple = 'x86_64-pc-windows-msvc'
# Windows' own tar: the one of Git takes "C:" for another machine.
$tar = "$env:SystemRoot\System32\tar.exe"

function Invoke-Checked([string]$Program, [string[]]$Arguments) {
    # cargo writes to stderr, which is no error in Windows PowerShell only without 'Stop'.
    $ErrorActionPreference = 'Continue'
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Program ended with $LASTEXITCODE" }
}

function Get-Sha256([string]$File) { (Get-FileHash $File -Algorithm SHA256).Hash.ToLower() }

# Throws if a file holds one of these folders, written with either slash, as UTF-8 or as UTF-16.
function Assert-NoPaths([string[]]$Files, [string[]]$Folders) {
    # One character for each byte, so that text can be searched in anything.
    $bytes = [Text.Encoding]::GetEncoding(28591)
    $needles = foreach ($folder in $Folders) {
        foreach ($written in $folder, $folder.Replace('\', '/')) {
            $bytes.GetString([Text.Encoding]::UTF8.GetBytes($written))
            $bytes.GetString([Text.Encoding]::Unicode.GetBytes($written))
        }
    }
    foreach ($file in $Files) {
        $held = $bytes.GetString([IO.File]::ReadAllBytes($file))
        foreach ($needle in $needles) {
            $at = $held.IndexOf($needle, [StringComparison]::OrdinalIgnoreCase)
            if ($at -ge 0) {
                $around = $held.Substring($at, [Math]::Min(200, $held.Length - $at)) -replace '[^ -~]', ''
                throw "$file holds a path of this PC at byte $at`: $around"
            }
        }
    }
}

$Ffmpeg = (Resolve-Path $Ffmpeg).Path
if (-not (Test-Path $Icon)) { throw "There is no icon at $Icon" }
$Icon = (Resolve-Path $Icon).Path
Push-Location $root
try {
    $changes = git status --porcelain
    if ($LASTEXITCODE -ne 0) { throw 'git status failed' }
    if ($changes) { throw "The checkout has changes:`n$($changes -join "`n")" }
    $commit = git rev-parse HEAD

    $meta = cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0) { throw 'cargo metadata failed' }
    $version = ($meta.packages | Where-Object { $_.name -eq 'glyph' }).version
    $target = $meta.target_directory
    if (-not $Out) { $Out = "$target\dist\$version" }
    if ((Test-Path $Out) -and (Get-ChildItem $Out -Force)) { throw "$Out is not empty" }

    # ---- FFmpeg: the artifact is whole, and made by the build scripts of this checkout ----
    $ffmpegVersion = (Select-String 'ci\ffmpeg\versions.env' -Pattern '^FFMPEG_VERSION=(.+)$').Matches[0].Groups[1].Value
    $sources = "ffmpeg-sources-$ffmpegVersion.tar.xz"
    foreach ($file in 'ffmpeg.exe', 'BUILD-INFO.txt', 'licenses', $sources) {
        if (-not (Test-Path "$Ffmpeg\$file")) { throw "$Ffmpeg has no $file" }
    }
    $ffmpegHash = Get-Sha256 "$Ffmpeg\ffmpeg.exe"
    if (-not (Select-String -Path "$Ffmpeg\BUILD-INFO.txt" -SimpleMatch -Pattern "ffmpeg.exe sha256: $ffmpegHash")) {
        throw 'ffmpeg.exe is not the one BUILD-INFO.txt tells of'
    }
    $work = "$target\release-work"
    if (Test-Path $work) { Remove-Item $work -Recurse -Force }
    New-Item -ItemType Directory -Force "$work\sources", "$work\files\ffmpeg-licences" | Out-Null
    Invoke-Checked $tar @('-xf', "$Ffmpeg\$sources", '-C', "$work\sources", "ffmpeg-sources-$ffmpegVersion/build-scripts")
    foreach ($script in 'build.sh', 'versions.env') {
        $built = "$work\sources\ffmpeg-sources-$ffmpegVersion\build-scripts\$script"
        if ((Get-Sha256 $built) -ne (Get-Sha256 "ci\ffmpeg\$script")) {
            throw "The FFmpeg artifact was built with another ci\ffmpeg\$script than this checkout has"
        }
    }

    & "$PSScriptRoot\third-party.ps1" -Check

    # ---- Build, with no folder of this PC in what comes out ----
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE\.cargo" }
    # The last one that fits counts, so the innermost folder comes last.
    $flags = @(
        '-C', 'target-feature=+crt-static',
        "--remap-path-prefix=$env:USERPROFILE=~",
        "--remap-path-prefix=$cargoHome=cargo",
        "--remap-path-prefix=$root=glyph"
    )
    $flagsBefore = $env:CARGO_ENCODED_RUSTFLAGS
    # For the app and for the setup: it replaces every other setting of the flags.
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f
    try {
        Invoke-Checked cargo @('build', '--release', '--locked', '--target', $triple, '-p', 'glyph')

        $files = "$work\files"
        Copy-Item "$target\$triple\release\glyph.exe", "$Ffmpeg\ffmpeg.exe", 'THIRD-PARTY.md' $files
        Copy-Item 'LICENSE-MIT' "$files\LICENSE-MIT.txt"
        Copy-Item 'LICENSE-APACHE' "$files\LICENSE-APACHE.txt"
        Copy-Item "$Ffmpeg\licenses\*" "$files\ffmpeg-licences"
        $note = @"
The ffmpeg.exe beside this file is FFmpeg $ffmpegVersion, built for Glyph and licensed under the GNU GPL version 3
(folder ffmpeg-licences). Its exact sources and build scripts are in $sources, on the page where this
version of Glyph is downloaded:

https://github.com/NoxLoveYa/glyph/releases/tag/v$version

ffmpeg.exe sha256: $ffmpegHash
"@
        [IO.File]::WriteAllText("$files\FFMPEG-SOURCES.txt", $note.Replace("`r`n", "`n").Replace("`n", "`r`n") + "`r`n")

        & "$root\installer\build.ps1" -Stage $files -Version $version -Icon $Icon -Out "$work\setup"
    }
    finally {
        $env:CARGO_ENCODED_RUSTFLAGS = $flagsBefore
    }

    # The setup holds its files compressed, so each of them is checked too.
    $programs = "$files\glyph.exe", "$files\ffmpeg.exe", "$work\setup\Glyph-Setup-$version.exe", "$target\setup-work\uninstall.exe"
    Assert-NoPaths $programs ($env:USERPROFILE, $cargoHome, $root)

    # ---- The folder of the release ----
    New-Item -ItemType Directory -Force $Out | Out-Null
    $Out = (Resolve-Path $Out).Path
    $setup = "glyph-$version-windows-x64-setup.exe"
    $zip = "glyph-$version-windows-x64.zip"
    Copy-Item "$work\setup\Glyph-Setup-$version.exe" "$Out\$setup"
    Copy-Item "$Ffmpeg\$sources" $Out
    # By hand: Compress-Archive of Windows PowerShell writes folders with a backslash, which is wrong in a zip.
    Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
    $archive = [IO.Compression.ZipFile]::Open("$Out\$zip", 'Create')
    try {
        foreach ($file in Get-ChildItem $files -Recurse -File) {
            $name = $file.FullName.Substring((Resolve-Path $files).Path.Length + 1).Replace('\', '/')
            [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive, $file.FullName, $name, 'Optimal') | Out-Null
        }
    }
    finally {
        $archive.Dispose()
    }
    $sums = foreach ($file in $setup, $zip, $sources) { "$(Get-Sha256 "$Out\$file")  $file" }
    [IO.File]::WriteAllText("$Out\SHA256SUMS", ($sums -join "`n") + "`n")

    Write-Host "Glyph $version from $commit, in $Out`:"
    Get-ChildItem $Out | ForEach-Object { Write-Host ("  {0,-42} {1,12:n0} bytes" -f $_.Name, $_.Length) }
}
finally {
    Pop-Location
}
