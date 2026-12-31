#!/bin/sh
# Builds the ngspice that goes into every package: packaging/ngspice.sh [archive with the source], result in target/ngspice.
#
# CircuitCraft starts it as a program of its own. Left out are the parts under the GPL (the code model "table", FFTW) and
# what CircuitCraft does not use: windows, line editing, OSDI and the bridges to Verilog and VHDL.
# On Windows it runs in the UCRT64 shell of MSYS2.
set -eu
cd "$(dirname "$0")/.."
version=47
sum=894e649651f1838a14095e5a5439e7d3aa63e87ede14d283173fda4fcdef675f
root=$PWD
work=$root/target/ngspice-build
out=$root/target/ngspice
rm -rf "$work" "$out"
mkdir -p "$work/build"
source=$root/target/ngspice-$version.tar.gz
if [ $# -gt 0 ]; then cp "$1" "$source"; fi
if [ ! -f "$source" ]; then
  curl -fsSL --retry 5 --retry-all-errors -o "$source" \
    "https://sourceforge.net/projects/ngspice/files/ng-spice-rework/$version/ngspice-$version.tar.gz/download"
fi
if command -v sha256sum > /dev/null; then found=$(sha256sum "$source"); else found=$(shasum -a 256 "$source"); fi
[ "${found%% *}" = "$sum" ] || { echo "$source is not the source that was checked" >&2; exit 1; }
tar -C "$work" -xzf "$source"

flags=-O2
link=
case $(uname -s) in
  Darwin)
    export MACOSX_DEPLOYMENT_TARGET=11.0
    link="-arch arm64 -arch x86_64"
    flags="$flags $link"
    ;;
  Linux) export CC="gcc -static-libgcc" CXX="g++ -static-libgcc" ;;
  *)
    # As a part of the compiler's name: libtool keeps a -static in LDFLAGS for itself.
    export CC="gcc -static" CXX="g++ -static"
    ;;
esac
if [ -n "${CXX:-}" ]; then
  # libtool names these itself, so the linker finds them here first, where only the static ones are.
  mkdir "$work/static"
  names="stdc++ gcc_eh"
  if [ "$(uname -s)" != Linux ]; then names="$names winpthread pthread"; fi
  for l in $names; do
    file=$(g++ -print-file-name="lib$l.a")
    if [ -f "$file" ]; then cp "$file" "$work/static/"; fi
  done
  link="-L$work/static"
fi
cd "$work/build"
"$work/ngspice-$version/configure" --without-x --with-readline=no --with-editline=no \
  --with-fftw3=no --disable-openmp --disable-debug --disable-osdi --disable-shared --disable-dependency-tracking \
  CFLAGS="$flags" CXXFLAGS="$flags" LDFLAGS="$link" > configure.log 2>&1 || { tail -40 configure.log; exit 1; }
sed 's/^CMDIRS = .*/CMDIRS = spice2poly digital analog xtradev xtraevt/' src/xspice/icm/GNUmakefile > x
cat x > src/xspice/icm/GNUmakefile
sed 's/^\(SUBDIRS = .*\) verilog vhdl/\1/' src/xspice/Makefile > x
cat x > src/xspice/Makefile
make -j"$(getconf _NPROCESSORS_ONLN 2> /dev/null || echo 4)" > make.log 2>&1 || { grep -n -B5 'Error' make.log | tail -60; exit 1; }

# On Windows it looks for the rest beside its own folder, wherever that is. Elsewhere CircuitCraft shows it the way.
mkdir -p "$out/bin"
if [ -f src/ngspice.exe ]; then
  strip -o "$out/bin/ngspice.exe" src/ngspice.exe
  models=$out/lib/ngspice
  mkdir -p "$models" "$out/share/ngspice/scripts"
  start=$out/share/ngspice/scripts/spinit
  echo "* Loads the code models." > "$start"
else
  strip -o "$out/bin/ngspice" src/ngspice
  models=$out/code-models
  mkdir "$models"
  start=
fi
for m in spice2poly analog digital xtradev xtraevt; do
  strip -x -o "$models/$m.cm" "src/xspice/icm/$m/$m.cm"
  if [ -n "$start" ]; then echo "codemodel ../lib/ngspice/$m.cm" >> "$start"; fi
done
{
  echo "This is ngspice $version, a program of its own that CircuitCraft starts to simulate a circuit."
  echo "It was built from the unchanged source, which is at https://ngspice.sourceforge.io and beside every release of"
  echo "CircuitCraft, with packaging/ngspice.sh of CircuitCraft. You may replace it with a build of your own."
  echo
  cat "$work/ngspice-$version/COPYING"
} > "$out/LICENSE.txt"
# Every library it needs must be part of the system.
case $(uname -s) in
  Darwin) needs=$(otool -L "$out/bin/ngspice" "$models"/*.cm | grep '^	' | grep -vE '^	/(usr/lib|System)/' || true) ;;
  Linux) needs=$(ldd "$out/bin/ngspice" "$models"/*.cm | grep '=>' | grep -vE 'lib(c|m|dl|pthread|rt)\.so' || true) ;;
  *)
    needs=$(objdump -p "$out/bin/ngspice.exe" "$models"/*.cm | sed -n 's/.*DLL Name: //p' | sort -u |
      grep -viE '^(api-ms-win-|kernel32|user32|shlwapi|shell32|advapi32|psapi|ws2_32|msvcrt|ucrtbase|gdi32|ngspice)' || true)
    ;;
esac
if [ -n "$needs" ]; then
  echo "ngspice needs more than the system has: $needs" >&2
  grep -E 'o (ngspice|analog)[a-z.]* ' "$work/build/make.log" | tail -3 | cut -c1-3000 >&2
  if command -v objdump > /dev/null; then
    for f in "$out"/bin/* "$models"/*.cm; do echo "$f: $(objdump -p "$f" | grep -ciE 'pthread|stdc')" >&2; done
  fi
  exit 1
fi
cd "$root"
rm -r "$work"
du -sh "$out"
