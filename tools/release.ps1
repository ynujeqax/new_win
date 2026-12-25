# Builds the release twice in new folders and writes it to $Out only when both
# files are the same, need no Visual C++ runtime and name no folder of the user.
param([Parameter(Mandatory)][string]$Out, [ValidateSet('new_win', 'setup')][string]$Bin = 'new_win')
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$Out = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)
if (Test-Path $Out) { throw "$Out is already there" }
# The program holds the name of the commit.
if (git -C $root status --porcelain) { throw 'Commit the changes first' }

$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$HOME\.cargo" }
# Cargo adds these to the flags in .cargo/config.toml. The last match wins.
$flags = "'--remap-path-prefix=$HOME=/user'", "'--remap-path-prefix=$cargoHome=/cargo'",
    "'--remap-path-prefix=$root=/project'"
$config = "target.x86_64-pc-windows-msvc.rustflags=[$($flags -join ',')]"
$work = Join-Path ([IO.Path]::GetTempPath()) "new_win-release-$PID"
$kept = 'RUSTFLAGS', 'CARGO_ENCODED_RUSTFLAGS', 'CARGO_TARGET_DIR' |
    ForEach-Object { @{ Name = $_; Value = [Environment]::GetEnvironmentVariable($_) } }
Push-Location $root  # Cargo looks for .cargo/config.toml from here.
try {
    # Any of these would replace the flags of the file.
    $env:RUSTFLAGS = $env:CARGO_ENCODED_RUSTFLAGS = $env:CARGO_TARGET_DIR = $null
    $sums = foreach ($n in 1, 2) {
        cargo build --release --bin $Bin --locked --offline --config $config `
            --target-dir "$work\$n" | Out-Host
        if ($LASTEXITCODE) { throw "Build $n failed" }
        (Get-FileHash "$work\$n\release\$Bin.exe").Hash.ToLower()
    }
    if ($sums[0] -ne $sums[1]) { throw "The two builds differ: $sums" }

    $exe = "$work\1\release\$Bin.exe"
    $bytes = [IO.File]::ReadAllBytes($exe)
    $user = [regex]::Escape((Split-Path $HOME -Leaf))
    # Windows keeps texts in both forms.
    foreach ($text in [Text.Encoding]::GetEncoding(28591).GetString($bytes),
        [Text.Encoding]::Unicode.GetString($bytes)) {
        if ($text -match "(?i)Users[\\/]+$user") { throw 'The file names a folder of the user' }
        if ($text -match '(?i)(vcruntime|msvcp)\d+') { throw "The file needs $($Matches[0])" }
    }
    Copy-Item $exe $Out
    "$($sums[0])  $($bytes.Length) bytes  $(git -C $root rev-parse --short HEAD)"
} finally {
    Pop-Location
    $kept | ForEach-Object { [Environment]::SetEnvironmentVariable($_.Name, $_.Value) }
    if (Test-Path $work) { Remove-Item $work -Recurse -Force }
}
