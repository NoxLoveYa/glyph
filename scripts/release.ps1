<#
.SYNOPSIS
Makes the files of a release in one folder: the setup, the zip, FFmpeg's sources and SHA256SUMS. Publishes nothing.

.EXAMPLE
scripts\release.ps1
scripts\release.ps1 -Run 51602685253

.NOTES
Needs Rust, Inno Setup 6, cargo-about 0.9.3, gh logged in and a checkout without changes. FFmpeg comes from a run of
the workflow `ffmpeg` on GitHub, with the same ci/ffmpeg and workflow as the checkout: push those first and let it run.
#>
param(
    # The run to take FFmpeg from. Without it: the newest that fits the checkout.
    [long]$Run,
    # Of the setup.
    [string]$Icon = "$PSScriptRoot\..\app\assets\icon.ico",
    # A folder that is empty or not there yet. Without it: target\dist\<version>.
    [string]$Out
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 3
$root = (Resolve-Path "$PSScriptRoot\..").Path
$triple = 'x86_64-pc-windows-msvc'
$repo = 'NoxLoveYa/glyph'
$workflow = '.github/workflows/ffmpeg.yml'
# Windows' own tar: the one of Git takes "C:" for another machine.
$tar = "$env:SystemRoot\System32\tar.exe"

function Invoke-Checked([string]$Program, [string[]]$Arguments) {
    # cargo writes to stderr, which is no error in Windows PowerShell only without 'Stop'.
    $ErrorActionPreference = 'Continue'
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Program ended with $LASTEXITCODE" }
}

function Get-Sha256([string]$File) { (Get-FileHash $File -Algorithm SHA256).Hash.ToLower() }

function Get-Pinned([string]$Name) { (Select-String 'ci\ffmpeg\versions.env' -Pattern "^$Name=(.+)`$").Matches[0].Groups[1].Value }

function Get-Api([string]$Path) {
    $json = gh api "repos/$repo/$Path"
    if ($LASTEXITCODE -ne 0) { throw "gh api $Path failed" }
    $json | ConvertFrom-Json
}

# What makes ffmpeg.exe at a commit, as git names it.
function Get-Recipe([string]$Commit) { "$(git rev-parse "${Commit}:ci/ffmpeg" "${Commit}:$workflow")" }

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

    # ---- FFmpeg: from a run that built it as this checkout would ----
    $recipe = Get-Recipe 'HEAD'
    $runs = if ($Run) { Get-Api "actions/runs/$Run" }
    else { (Get-Api 'actions/workflows/ffmpeg.yml/runs?status=success&per_page=100').workflow_runs }
    $fit = $null
    foreach ($candidate in $runs) {
        if ($candidate.path -ne $workflow -or $candidate.conclusion -ne 'success') { continue }
        if ($candidate.head_repository.full_name -ne $repo) { continue }
        git rev-parse -q --verify "$($candidate.head_sha)^{commit}" | Out-Null
        if ($LASTEXITCODE -ne 0) { git fetch -q --no-tags origin $candidate.head_sha }
        if ((Get-Recipe $candidate.head_sha) -eq $recipe) { $fit = $candidate; break }
    }
    if (-not $fit) {
        $none = if ($Run) { "Run $Run is not" } else { 'There is no' }
        throw "$none a successful run of the workflow ffmpeg with this checkout's ci/ffmpeg and workflow"
    }
    $work = "$target\release-work"
    if (Test-Path $work) { Remove-Item $work -Recurse -Force }
    New-Item -ItemType Directory -Force "$work\sources", "$work\files\ffmpeg-licences" | Out-Null
    $ffmpeg = "$work\ffmpeg"
    Write-Host "FFmpeg of run $($fit.id)"
    Invoke-Checked gh @('run', 'download', "$($fit.id)", '--repo', $repo, '--name', 'ffmpeg', '--dir', $ffmpeg)

    # ---- The artifact is whole ----
    $ffmpegVersion = Get-Pinned 'FFMPEG_VERSION'
    $sources = "ffmpeg-sources-$ffmpegVersion.tar.xz"
    $texts = 'ffmpeg-GPL-3.0.txt', 'ffmpeg-LICENSE.md', 'x264-GPL-2.0.txt', 'dav1d-BSD-2-Clause.txt', 'zlib.txt',
        'mingw-w64-runtime.txt'
    foreach ($file in @('ffmpeg.exe', 'BUILD-INFO.txt', $sources) + @($texts | ForEach-Object { "licenses\$_" })) {
        if (-not (Test-Path "$ffmpeg\$file") -or -not (Get-Item "$ffmpeg\$file").Length) {
            throw "The FFmpeg artifact has no $file, or an empty one"
        }
    }
    $ffmpegHash = Get-Sha256 "$ffmpeg\ffmpeg.exe"
    if (-not (Select-String -Path "$ffmpeg\BUILD-INFO.txt" -SimpleMatch -Pattern "ffmpeg.exe sha256: $ffmpegHash")) {
        throw 'ffmpeg.exe is not the one BUILD-INFO.txt tells of'
    }
    $top = "ffmpeg-sources-$ffmpegVersion"
    $held = & $tar -tf "$ffmpeg\$sources"
    if ($LASTEXITCODE -ne 0) { throw "$sources cannot be read" }
    # One file of each source tree.
    $trees = "ffmpeg-$ffmpegVersion/configure", "x264-$((Get-Pinned 'X264_COMMIT').Substring(0, 12))/configure",
        "dav1d-$(Get-Pinned 'DAV1D_VERSION')/meson.build", "zlib-$(Get-Pinned 'ZLIB_VERSION')/configure"
    foreach ($file in $trees) {
        if ($held -cnotcontains "$top/sources/$file") { throw "$sources has no sources/$file" }
    }
    Invoke-Checked $tar @('-xf', "$ffmpeg\$sources", '-C', "$work\sources", "$top/BUILD-INFO.txt", "$top/build-scripts")
    if ((Get-Sha256 "$work\sources\$top\BUILD-INFO.txt") -ne (Get-Sha256 "$ffmpeg\BUILD-INFO.txt")) {
        throw "$sources is of another build: its BUILD-INFO.txt is not the one beside ffmpeg.exe"
    }
    foreach ($script in 'build.sh', 'versions.env') {
        $built = "$work\sources\$top\build-scripts\$script"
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
        Copy-Item "$target\$triple\release\glyph.exe", "$ffmpeg\ffmpeg.exe", 'THIRD-PARTY.md' $files
        Copy-Item 'LICENSE-MIT' "$files\LICENSE-MIT.txt"
        Copy-Item 'LICENSE-APACHE' "$files\LICENSE-APACHE.txt"
        Copy-Item "$ffmpeg\licenses\*" "$files\ffmpeg-licences"
        $note = @"
The ffmpeg.exe beside this file is FFmpeg $ffmpegVersion, built for Glyph and licensed under the GNU GPL version 3
(folder ffmpeg-licences). Its exact sources and build scripts are in $sources, on the page where this
version of Glyph is downloaded:

https://github.com/$repo/releases/tag/v$version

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
    Copy-Item "$ffmpeg\$sources" $Out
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
