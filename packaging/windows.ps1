# Builds target/dist/CircuitCraft-<version>-windows-x86_64.zip. It is not signed, so Windows warns at the first start.
$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..")
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"')[0].Matches[0].Groups[1].Value
cargo build --release --locked -p circuitcraft -p circuitcraft-cli
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$name = "CircuitCraft-$version-windows-x86_64"
$dir = "target/dist/$name"
if (Test-Path $dir) { Remove-Item -Recurse $dir }
New-Item -ItemType Directory -Force $dir | Out-Null
Copy-Item target/release/circuitcraft.exe, target/release/circuitcraft-cli.exe, LICENSE-MIT, LICENSE-APACHE, packaging/icon/circuitcraft.ico $dir
python packaging/licences.py --texts "$dir/THIRD-PARTY.txt"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
if (-not (Test-Path target/ngspice)) { throw "First run packaging/ngspice.sh in the UCRT64 shell of MSYS2" }
Copy-Item -Recurse target/ngspice "$dir/ngspice"
Compress-Archive -Force -Path $dir -DestinationPath "target/dist/$name.zip"
Write-Output "target/dist/$name.zip"
