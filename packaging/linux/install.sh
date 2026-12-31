#!/bin/sh
# Installs CircuitCraft for this user in ~/.local, or in another place: ./install.sh /usr/local
set -eu
cd "$(dirname "$0")"
to=${1:-$HOME/.local}
mkdir -p "$to"
rm -rf "$to/lib/circuitcraft"
cp -R bin lib share "$to/"
# Menus do not always have ~/.local/bin in their PATH. A path with special characters needs the quotes.
sed -i "s|^Exec=circuitcraft|Exec=\"$to/bin/circuitcraft\"|" "$to/share/applications/circuitcraft.desktop"
for c in "update-mime-database $to/share/mime" "update-desktop-database $to/share/applications"; do
  if command -v "${c%% *}" > /dev/null; then "${c%% *}" "${c#* }"; fi
done
echo "Installed: $to/bin/circuitcraft"
