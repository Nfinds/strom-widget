# Builds the release exe with no local paths (user name, folder) inside the binary
# and puts Strom-Widget.exe next to this script.
$ErrorActionPreference = 'Stop'
$here = (Resolve-Path $PSScriptRoot).Path
$remaps = @(
    "--remap-path-prefix=$env:USERPROFILE=~",
    "--remap-path-prefix=$here=src"
)
if ($env:CARGO_HOME) {
    $remaps += "--remap-path-prefix=$env:CARGO_HOME=~cargo"
}
$env:RUSTFLAGS = ($remaps -join ' ')
cargo build --release --locked
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
Copy-Item target\release\strom-widget.exe .\Strom-Widget.exe -Force
