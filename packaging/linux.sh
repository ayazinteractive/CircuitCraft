#!/bin/sh
# Builds target/dist/CircuitCraft-<version>-linux-<machine>.tar.gz; `install.sh` inside puts it in the user's menus.
set -eu
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
cargo build --release --locked -p circuitcraft -p circuitcraft-cli
name=CircuitCraft-$version-linux-$(uname -m)
dir=target/dist/$name
rm -rf "$dir"
mkdir -p "$dir/bin" "$dir/share/applications" "$dir/share/mime/packages"
for b in circuitcraft circuitcraft-cli; do
  strip -o "$dir/bin/$b" "target/release/$b"
done
for s in 16 32 48 64 128 256 512; do
  icons=$dir/share/icons/hicolor/${s}x$s
  mkdir -p "$icons/apps" "$icons/mimetypes"
  cp "packaging/icon/$s.png" "$icons/apps/circuitcraft.png"
  cp "packaging/icon/$s.png" "$icons/mimetypes/application-x-circuitcraft.png"
done
cp packaging/linux/circuitcraft.desktop "$dir/share/applications/"
cp packaging/linux/circuitcraft.xml "$dir/share/mime/packages/"
cp packaging/linux/install.sh LICENSE-MIT LICENSE-APACHE "$dir/"
python3 packaging/licences.py --texts "$dir/THIRD-PARTY.txt"
[ -d target/ngspice ] || packaging/ngspice.sh
mkdir -p "$dir/lib/circuitcraft"
cp -R target/ngspice "$dir/lib/circuitcraft/ngspice"
tar -C target/dist -czf "target/dist/$name.tar.gz" "$name"
echo "target/dist/$name.tar.gz"
