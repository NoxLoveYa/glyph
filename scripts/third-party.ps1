# Writes THIRD-PARTY.md from about.toml, about.hbs and the licences of Slint and of the fonts.
#   scripts\third-party.ps1 [-Check]     -Check fails when the file in the repo is out of date (the release does).
# Needs: cargo install cargo-about --locked --version 0.9.3 --features cli
param([switch]$Check)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$out = Join-Path $root 'THIRD-PARTY.md'
$tmp = [IO.Path]::GetTempFileName()
# cargo writes UTF-8, which Windows PowerShell would read as something else.
$encoding = [Console]::OutputEncoding
[Console]::OutputEncoding = [Text.Encoding]::UTF8
Push-Location $root
try {
    # cargo writes what it does to stderr, which is no error.
    $ErrorActionPreference = 'Continue'
    cargo fetch --locked
    if ($LASTEXITCODE -ne 0) { throw "cargo fetch failed with exit code $LASTEXITCODE" }
    # --frozen: the texts come from the crates, never from a web service, so every machine writes the same file.
    cargo about generate --workspace --frozen --fail -c about.toml -o $tmp about.hbs
    if ($LASTEXITCODE -ne 0) { throw "cargo about failed with exit code $LASTEXITCODE" }
    $meta = cargo metadata --frozen --format-version 1 --filter-platform x86_64-pc-windows-msvc | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0) { throw "cargo metadata failed with exit code $LASTEXITCODE" }
    $ErrorActionPreference = 'Stop'

    function Get-Folder($crate) { Split-Path ($meta.packages | Where-Object { $_.name -eq $crate }).manifest_path }
    $ffmpeg = (Select-String 'ci\ffmpeg\versions.env' -Pattern '^FFMPEG_VERSION=(.+)$').Matches[0].Groups[1].Value
    $text = [IO.File]::ReadAllText($tmp).Replace('@FFMPEG@', $ffmpeg)
    # cargo-about lists crates, and finds no licence file for the licence of Slint we take.
    $parts = @(
        , @('Slint licence', (Join-Path (Get-Folder 'slint') 'LICENSES\LicenseRef-Slint-Royalty-free-2.0.md'))
        foreach ($font in 'IBMPlexMono', 'JetBrainsMono', 'PressStart2P', 'SpaceMono', 'VT323') {
            , @("Font licence: $font", "engine\fonts\$font-OFL.txt")
        }
        , @('Font licence: Hanken Grotesk', (Join-Path (Get-Folder 'nuk') 'ui\fonts\OFL.txt'))
    )
    foreach ($part in $parts) {
        $licence = [IO.File]::ReadAllText((Resolve-Path $part[1]).Path).TrimEnd()
        $text = $text.TrimEnd() + "`n`n## $($part[0])`n`n" + '```text' + "`n" + $licence + "`n" + '```' + "`n"
    }
    $text = $text.Replace("`r`n", "`n")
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
