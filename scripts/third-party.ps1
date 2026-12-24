# Writes THIRD-PARTY.md: about.md, every crate with its licence texts, then the licences of the kit and of the fonts.
#   scripts\third-party.ps1 [-Check]     -Check fails when the file in the repo is out of date (the release does).
# Needs: cargo install cargo-about --locked --version 0.9.3 --features cli
#
# cargo-about only says which crates ship and under which licence. Its texts are not used: it passes over files named
# like `license-mit` and files that hold several licences, and then puts a blank template where a name belongs.
#
# A crate's texts are those its own package carries. Where it carries none, scripts\crate-licences has one file for
# that crate and version, `<name>-<version>.txt`: lines that say where the text is from, the first of them
# `Source: <address>`, an empty line, and the text. Cargo's authors are not always the copyright holders, so they stand
# in for nothing.
param([switch]$Check)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 3
$root = Split-Path $PSScriptRoot
$out = Join-Path $root 'THIRD-PARTY.md'
$tmp = [IO.Path]::GetTempFileName()

# The name of a file that holds a licence or a notice.
$licenceName = '^(licen[cs]es?|copying|copyright|notice|unlicense)([.-].*)?$'
# What a file's name says it is, to leave out the licences that are not taken.
$marks = @{ apache = 'Apache'; '0bsd' = '0BSD'; bsd = 'BSD'; mit = 'MIT'; zlib = 'Zlib'; unlicense = 'Unlicense'
    cc0 = 'CC0'; unicode = 'Unicode' }
# The line of a licence text that nobody has filled in.
$blank = '(?m)^[ \t]*Copyright \(c\) <year> <copyright holders>[ \t]*\r?\n(\r?\n)?'

function Read-Text([string]$File) { [IO.File]::ReadAllText($File).Replace("`r`n", "`n").Trim("`n").TrimEnd() }

function Format-Block([string]$Text) {
    $fence = if ($Text -match '(?m)^```') { '````' } else { '```' }
    "${fence}text`n$Text`n$fence`n"
}

# Sorted the same on every machine, whatever its language.
function Get-Sorted([string[]]$Strings) {
    [Array]::Sort($Strings, [StringComparer]::Ordinal)
    $Strings
}

# The licence and notice files of a package, without those of licences that are not taken.
function Get-LicenceFiles([string]$Folder, [string[]]$Taken) {
    foreach ($path in Get-Sorted ([string[]][IO.Directory]::GetFiles($Folder, '*', 'AllDirectories'))) {
        $name = [IO.Path]::GetFileName($path)
        $inside = $path.Substring($Folder.Length + 1)
        if ($inside -match '^(tests|examples|benches)\\' -or $name.EndsWith('.rs')) { continue }
        # A folder LICENSES names each file after its licence.
        if ([IO.Path]::GetFileName([IO.Path]::GetDirectoryName($path)) -eq 'LICENSES') {
            if ($Taken -contains [IO.Path]::GetFileNameWithoutExtension($name)) { $path }
            continue
        }
        if ($name -notmatch $licenceName) { continue }
        $said = @($marks.Keys | Where-Object { $name -match "(?<![a-z0-9])$_" } | ForEach-Object { $marks[$_] })
        if ($said -and -not ($said | Where-Object { $mark = $_; $Taken | Where-Object { $_.StartsWith($mark) } })) {
            continue
        }
        $path
    }
}

# cargo writes UTF-8, which Windows PowerShell would read as something else.
$encoding = [Console]::OutputEncoding
[Console]::OutputEncoding = [Text.Encoding]::UTF8
Push-Location $root
try {
    # cargo writes what it does to stderr, which is no error.
    $ErrorActionPreference = 'Continue'
    cargo fetch --locked
    if ($LASTEXITCODE -ne 0) { throw "cargo fetch failed with exit code $LASTEXITCODE" }
    # --frozen: from the crates on disk, never from a web service, so every machine writes the same file.
    cargo about generate --workspace --frozen --fail -c about.toml --format json -o $tmp
    if ($LASTEXITCODE -ne 0) { throw "cargo about failed with exit code $LASTEXITCODE" }
    $meta = cargo metadata --frozen --format-version 1 --filter-platform x86_64-pc-windows-msvc | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0) { throw "cargo metadata failed with exit code $LASTEXITCODE" }
    $ErrorActionPreference = 'Stop'
    $about = [IO.File]::ReadAllText($tmp) | ConvertFrom-Json

    # The licences taken, by crate.
    $taken = @{}
    foreach ($licence in $about.licenses) {
        foreach ($use in $licence.used_by) { $taken["$($use.crate.name) $($use.crate.version)"] += @($licence.id) }
    }

    $groups = @{}
    $missing = @()
    foreach ($entry in $about.crates) {
        $crate = $entry.package
        $id = "$($crate.name) $($crate.version)"
        # cargo-about leaves Slint's crates out of its licences, as it finds no file for the one we take.
        $ids = if ($taken[$id]) { @(Get-Sorted ([string[]]@($taken[$id] | Select-Object -Unique))) }
        elseif ($entry.license -match 'LicenseRef-Slint-Royalty-free-2\.0') { @('LicenseRef-Slint-Royalty-free-2.0') }
        else { throw "No licence is taken for $id" }
        $heading = ($ids -replace '^LicenseRef-') -join ' and '

        $files = @(Get-LicenceFiles (Split-Path $crate.manifest_path) $ids)
        $texts = @(foreach ($file in $files) {
                $text = Read-Text $file
                # A blank template names nobody, so it is no notice.
                if ($text -notmatch $blank) { @{ name = [IO.Path]::GetFileName($file); text = $text } }
            })
        if (-not $texts) {
            $kept = "scripts\crate-licences\$($crate.name)-$($crate.version).txt"
            if (-not (Test-Path "$root\$kept")) {
                $missing += "$kept (from $($crate.repository))"
                continue
            }
            # Without its first lines the notice itself would be taken for them.
            if ((Read-Text "$root\$kept") -notmatch '(?s)^(?=Source: https://).+?\n\n(.+)$') {
                throw "$kept must start with lines that say where its text is from (Source: https://...), then an empty line"
            }
            $texts = @(@{ name = 'LICENSE'; text = $Matches[1].Trim("`n") })
        }
        # One group for the crates whose texts are the same but for their line breaks.
        $key = $heading + ($texts | ForEach-Object { ($_.text -replace '\s+', ' ') })
        if (-not $groups[$key]) { $groups[$key] = @{ heading = $heading; texts = $texts; crates = @() } }
        $groups[$key].crates += $id
    }
    if ($missing) {
        throw ("These crates have no licence text in their package, and none is kept for their version. Take the " +
            "licence file of the source repository at the commit in the package's .cargo_vcs_info.json, check who it " +
            "names (also the headers of the sources), and keep it as said at the top of this script:`n" +
            ($missing -join "`n"))
    }

    $rust = [Text.StringBuilder]::new()
    foreach ($group in $groups.Values) {
        $group.crates = @(Get-Sorted ([string[]]$group.crates))
        $group.order = "$($group.heading)`n$($group.crates[0])"
    }
    $byOrder = @{}
    foreach ($group in $groups.Values) { $byOrder[$group.order] = $group }
    foreach ($order in Get-Sorted ([string[]]@($byOrder.Keys))) {
        $group = $byOrder[$order]
        [void]$rust.Append("`n### $($group.heading)`n`n")
        foreach ($id in $group.crates) { [void]$rust.Append("- $id`n") }
        foreach ($text in $group.texts) {
            if ($group.texts.Count -gt 1) { [void]$rust.Append("`n$($text.name):`n") }
            [void]$rust.Append("`n$(Format-Block $text.text)")
        }
    }

    function Get-Folder($crate) { Split-Path ($meta.packages | Where-Object { $_.name -eq $crate }).manifest_path }
    $ffmpeg = (Select-String 'ci\ffmpeg\versions.env' -Pattern '^FFMPEG_VERSION=(.+)$').Matches[0].Groups[1].Value
    $text = (Read-Text "$root\about.md").Replace('@FFMPEG@', $ffmpeg) + "`n" + $rust
    $parts = @(
        # Its code is in the programs, and its installer window is copied into installer/.
        , @('Licence of native-ui-kit', (Join-Path (Get-Folder 'nuk') '..\..\LICENSE-MIT'))
        foreach ($font in 'IBMPlexMono', 'JetBrainsMono', 'PressStart2P', 'SpaceMono', 'VT323') {
            , @("Font licence: $font", "engine\fonts\$font-OFL.txt")
        }
        , @('Font licence: Hanken Grotesk', (Join-Path (Get-Folder 'nuk') 'ui\fonts\OFL.txt'))
    )
    foreach ($part in $parts) {
        $licence = Read-Text (Resolve-Path $part[1]).Path
        $text = $text.TrimEnd() + "`n`n## $($part[0])`n`n" + (Format-Block $licence)
    }
    $text = $text.Replace("`r`n", "`n")

    # A notice with a blank in it names nobody. The appendix of Apache's text is how to write one, not a notice.
    $notices = $text -replace '(?s)APPENDIX: How to apply the Apache License.*?limitations under the License\.'
    $left = [regex]::Match($notices, '(?i)<year>|<owner>|<copyright holders?>|<name of author>|\[yyyy\]|\[year\]|\[fullname\]|\[name of copyright owner\]|\{yyyy\}|\{name of copyright owner\}')
    if ($left.Success) {
        $at = [Math]::Max(0, $left.Index - 200)
        throw "A licence text holds an unfilled $($left.Value): $($notices.Substring($at, $left.Index - $at + 40))"
    }

    if (-not $Check) {
        [IO.File]::WriteAllText($out, $text)
    } elseif (-not (Test-Path $out) -or [IO.File]::ReadAllText($out).Replace("`r`n", "`n") -cne $text) {
        throw 'THIRD-PARTY.md is out of date: run scripts\third-party.ps1'
    }
} finally {
    [Console]::OutputEncoding = $encoding
    Pop-Location
    Remove-Item $tmp
}
