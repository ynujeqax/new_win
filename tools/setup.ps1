# Makes the installer: its own code, then the finished program, then the
# licences. `Load` in src/native/setup.rs reads them back. With -Stub it takes
# an installer that is built already and also a program for tests.
param([Parameter(Mandatory)][string]$Program, [string]$Out, [string]$Stub)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$path = $ExecutionContext.SessionState.Path
if (!$Out) { $Out = "$root\dist\new_win-setup-x64.exe" }
$Out = $path.GetUnresolvedProviderPathFromPSPath($Out)
if (Test-Path $Out) { throw "$Out is already there" }
$bytes = [IO.File]::ReadAllBytes((Resolve-Path $Program))
$text = [Text.Encoding]::GetEncoding(28591).GetString($bytes)
if (!$text.StartsWith('MZ')) { throw "$Program is not a program" }
if (!$Stub -and $text.Contains('new_win-test-profile')) { throw "$Program is a build for tests" }

$notices = @(
    "Inter`n", [IO.File]::ReadAllText("$root\assets\fonts\OFL.txt")
    "Lucide`n", [IO.File]::ReadAllText("$root\assets\icons\Lucide-LICENSE.txt")
)
$meta = cargo metadata --format-version 1 --filter-platform x86_64-pc-windows-msvc `
    --locked --offline --manifest-path "$root\Cargo.toml"
if ($LASTEXITCODE) { throw 'cargo metadata failed' }
foreach ($package in ($meta | ConvertFrom-Json).packages | Sort-Object name) {
    if ($package.name -eq 'new_win') { continue }
    if ($package.license -notmatch 'MIT') { throw "Review the license of $($package.name)" }
    $folder = Split-Path $package.manifest_path
    $notices += "$($package.name) $($package.version), $($package.license)`n"
    $notices += [IO.File]::ReadAllText("$folder\LICENSE-MIT")
    if ($package.license -match 'Unicode-3.0') {
        $notices += [IO.File]::ReadAllText("$folder\LICENSE-UNICODE")
    }
}
$notices = ($notices -join "`n") -replace "`r?`n", "`r`n"
$notices = [Text.Encoding]::UTF8.GetBytes($notices)

$work = Join-Path ([IO.Path]::GetTempPath()) "new_win-setup-$PID"
[void](New-Item $work -ItemType Directory)
try {
    if (!$Stub) {
        $Stub = "$work\stub.exe"
        & "$PSScriptRoot\release.ps1" -Bin setup -Out $Stub | Out-Host
    }
    $all = [IO.MemoryStream]::new()
    foreach ($part in [IO.File]::ReadAllBytes((Resolve-Path $Stub)), $bytes, $notices,
        [BitConverter]::GetBytes([uint64]$bytes.Length),
        [BitConverter]::GetBytes([uint64]$notices.Length)) { $all.Write($part, 0, $part.Length) }
    $hash = [Security.Cryptography.SHA256]::Create().ComputeHash($all.ToArray())
    $all.Write($hash, 0, 32)
    $all.Write([Text.Encoding]::ASCII.GetBytes('new_win payload1'), 0, 16)
    [void](New-Item (Split-Path $Out) -ItemType Directory -Force)
    [IO.File]::WriteAllBytes($Out, $all.ToArray())
} finally {
    Remove-Item $work -Recurse -Force
}
$sum = (Get-FileHash $Out).Hash.ToLower()
[IO.File]::WriteAllText("$Out.sha256", "$sum  $(Split-Path $Out -Leaf)`n")
"$sum  $($all.Length) bytes  $Out"
