#!/bin/sh
# Builds CircuitCraft.app and a .dmg in target/dist. For both kinds of Mac (needs `rustup target add` for the other one):
#   TARGETS="aarch64-apple-darwin x86_64-apple-darwin" packaging/macos.sh
#
# The result is signed "ad hoc": it runs, but macOS asks before it opens a downloaded copy (System Settings, Privacy &
# Security, Open Anyway). To give it away without that question you need a paid Apple Developer account and then:
#   1. a "Developer ID Application" certificate in the keychain: SIGN="Developer ID Application: …" packaging/macos.sh
#   2. xcrun notarytool submit target/dist/<file>.dmg --keychain-profile <profile> --wait
#   3. xcrun stapler staple target/dist/<file>.dmg
set -eu
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
targets=${TARGETS:-$(rustc -vV | sed -n 's/^host: //p')}
sign=${SIGN:--}
export MACOSX_DEPLOYMENT_TARGET=11.0
dist=target/dist
app=$dist/CircuitCraft.app
rm -rf "$app" "$dist/dmg" "$dist/circuitcraft.iconset"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$dist/circuitcraft.iconset"

for t in $targets; do
  cargo build --release --locked --target "$t" -p circuitcraft -p circuitcraft-cli
done
for name in circuitcraft circuitcraft-cli; do
  set --
  for t in $targets; do set -- "$@" "target/$t/release/$name"; done
  lipo -create "$@" -output "$app/Contents/MacOS/$name"
  strip -x "$app/Contents/MacOS/$name"
done

for s in 16 32 128 256 512; do
  cp "packaging/icon/$s.png" "$dist/circuitcraft.iconset/icon_${s}x$s.png"
  cp "packaging/icon/$((s * 2)).png" "$dist/circuitcraft.iconset/icon_${s}x$s@2x.png"
done
iconutil -c icns "$dist/circuitcraft.iconset" -o "$app/Contents/Resources/circuitcraft.icns"
rm -r "$dist/circuitcraft.iconset"
python3 packaging/licences.py --texts "$app/Contents/Resources/THIRD-PARTY.txt"
cp LICENSE-MIT LICENSE-APACHE "$app/Contents/Resources/"
[ -d target/ngspice ] || packaging/ngspice.sh
cp -R target/ngspice "$app/Contents/Resources/ngspice"

# PATH: Finder starts programs without the folders of Homebrew, so the agents would not be found.
# No document types: opening a file from Finder arrives as an event that the program cannot receive yet.
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>io.github.ayazinteractive.circuitcraft</string>
  <key>CFBundleName</key><string>CircuitCraft</string>
  <key>CFBundleDisplayName</key><string>CircuitCraft</string>
  <key>CFBundleExecutable</key><string>circuitcraft</string>
  <key>CFBundleIconFile</key><string>circuitcraft</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSHumanReadableCopyright</key><string>MIT or Apache-2.0</string>
  <key>LSEnvironment</key>
  <dict>
    <key>PATH</key><string>/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin</string>
  </dict>
</dict>
</plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
if [ "$sign" = - ]; then
  codesign --force --sign - "$app/Contents/Resources/ngspice/bin/ngspice" "$app/Contents/Resources/ngspice/code-models/"*.cm \
    "$app/Contents/MacOS/circuitcraft-cli"
  codesign --force --sign - "$app"
else
  codesign --force --options runtime --timestamp --sign "$sign" "$app/Contents/Resources/ngspice/bin/ngspice" \
    "$app/Contents/Resources/ngspice/code-models/"*.cm "$app/Contents/MacOS/circuitcraft-cli"
  codesign --force --options runtime --timestamp --sign "$sign" "$app"
fi
codesign --verify --strict "$app"

case $targets in
  *\ *) kind=universal ;;
  *) kind=${targets%%-*} ;;
esac
dmg=$dist/CircuitCraft-$version-macos-$kind.dmg
mkdir "$dist/dmg"
cp -R "$app" "$dist/dmg/"
ln -s /Applications "$dist/dmg/Applications"
hdiutil create -quiet -ov -volname CircuitCraft -srcfolder "$dist/dmg" -format UDZO "$dmg"
rm -r "$dist/dmg"
echo "$app"
echo "$dmg"
