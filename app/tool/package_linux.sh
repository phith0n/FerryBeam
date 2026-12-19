#!/usr/bin/env bash
# Makes the Linux packages of FerryBeam from the release bundle
# (app/build/linux/x64/release/bundle: the program ferrybeam, lib/, data/):
#
#   FerryBeam-X.Y.Z-linux-x64.deb     Ubuntu, Debian, Mint ...: the bundle in
#                                     /opt/ferrybeam, the desktop file
#                                     app.ferrybeam.desktop and the icons
#   FerryBeam-X.Y.Z-linux-x64.rpm     Fedora, openSUSE ...: the same files
#   FerryBeam-X.Y.Z-linux-x64.tar.gz  everything else: one folder FerryBeam/
#                                     with the bundle, a desktop file and the
#                                     icon; nothing to install
#
#   bash app/tool/package_linux.sh [-v X.Y.Z] [-o DIR]
#
#   -v  the version; default X.Y.Z of app/pubspec.yaml. It must be the one
#       the bundle was built with (the release workflow builds with its own).
#   -o  where the packages go (packages of that version there are replaced);
#       default app/build/linux/packages
#
# Needs dpkg-deb and rpmbuild, which the image of app/tool/linux/Dockerfile
# has:
#   app/tool/linux_docker.sh 'cd app && flutter build linux --release && cd .. && bash app/tool/package_linux.sh'
#
# The package sources are in app/linux/packaging/. Each package leaves the
# file `package` next to the program, saying how that copy was installed
# (deb, rpm or tar): the app offers the same kind of package as its update.
# Nothing runs at install or removal, and the user's data
# (~/.local/share/app.ferrybeam) is never part of a package. A bundle built
# with test hooks is refused.
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
bundle=$root/app/build/linux/x64/release/bundle
src=$root/app/linux/packaging
icons=$root/app/macos/Runner/Assets.xcassets/AppIcon.appiconset
out=$root/app/build/linux/packages
version=
while getopts "v:o:" opt; do
  case "$opt" in
    v) version=$OPTARG ;;
    o) out=$OPTARG ;;
    *) exit 2 ;;
  esac
done

fail() { echo "package_linux.sh: $*" >&2; exit 1; }

[ -n "$version" ] ||
  version=$(tr -d '\r' < "$root/app/pubspec.yaml" | sed -n 's/^version: *\([0-9.]*\)+[0-9]*$/\1/p')
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail "version must be X.Y.Z, got '$version'"
for tool in dpkg-deb rpmbuild; do
  command -v "$tool" > /dev/null || fail "$tool is missing (run this in the image of app/tool/linux/Dockerfile)"
done

# --- the bundle -----------------------------------------------------------

[ -x "$bundle/ferrybeam" ] || fail "no release bundle at $bundle (flutter build linux --release)"
[ -f "$bundle/lib/libapp.so" ] || fail "$bundle has no lib/libapp.so: not a release build"
# A test-hook build is a separate app, app.ferrybeam.dev (app/linux/CMakeLists.txt).
if [ -e "$bundle/data/icons/app.ferrybeam.dev.png" ] || grep -aqF app.ferrybeam.dev "$bundle/ferrybeam"; then
  fail "the bundle is a test-hook build (app.ferrybeam.dev)"
fi
[ -f "$bundle/data/icons/app.ferrybeam.png" ] || fail "the bundle has no data/icons/app.ferrybeam.png"
# Strings only test-hook code contains (docs/development/testing.md,
# "Checking that hooks are gone").
for s in FB_TEST auto-accept send-generated ticket-out test-log TestHooks FakeBackend; do
  if grep -aqF -- "$s" "$bundle/lib/libapp.so"; then fail "hook string '$s' in lib/libapp.so"; fi
done
built=$(sed -n 's/.*"version":"\([^"]*\)".*/\1/p' "$bundle/data/flutter_assets/version.json")
[ "$built" = "$version" ] || fail "the bundle was built as version '$built', not $version"

# --- staging --------------------------------------------------------------

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# app <dir> <deb|rpm|tar>: the bundle as <dir>, with the file `package`.
app() {
  cp -a "$bundle" "$1"
  printf '%s\n' "$2" > "$1/package"
}

# system <root>: the desktop file and every size of the icon under <root>/usr.
system() {
  install -D -m 644 "$src/app.ferrybeam.desktop" "$1/usr/share/applications/app.ferrybeam.desktop"
  local png n
  for png in "$icons"/app_icon_*.png; do
    n=${png##*_}
    n=${n%.png}
    file "$png" | grep -qF "PNG image data, $n x $n," || fail "$png is not $n x $n pixels"
    install -D -m 644 "$png" "$1/usr/share/icons/hicolor/${n}x$n/apps/app.ferrybeam.png"
  done
}

# Readable by everyone, writable by the owner only; the program and the
# libraries keep their execute bits.
tidy() { chmod -R u+rwX,go+rX,go-w "$1"; }

name=FerryBeam-$version-linux-x64
mkdir -p "$out"
rm -f "$out/$name.deb" "$out/$name.rpm" "$out/$name.tar.gz"

# --- .deb -----------------------------------------------------------------

deb=$work/deb
mkdir -p "$deb/opt" "$deb/DEBIAN"
app "$deb/opt/ferrybeam" deb
system "$deb"
tidy "$deb"
size=$(du -sk --exclude=DEBIAN "$deb" | cut -f1)
grep -v '^#' "$src/control" |
  sed -e "s/@VERSION@/$version/" -e "s/@INSTALLED_SIZE@/$size/" > "$deb/DEBIAN/control"
chmod 644 "$deb/DEBIAN/control"
# xz rather than Ubuntu's default zstd: Debian's dpkg reads zstd only since
# Debian 12.
dpkg-deb --root-owner-group -Zxz --build "$deb" "$out/$name.deb" > /dev/null

# --- .rpm -----------------------------------------------------------------

rpmroot=$work/rpm
mkdir -p "$rpmroot/opt"
app "$rpmroot/opt/ferrybeam" rpm
system "$rpmroot"
tidy "$rpmroot"
rpmbuild -bb --quiet \
  --define "_topdir $work/rpmbuild" \
  --define "_binary_payload w6.xzdio" \
  --define "fb_version $version" \
  --define "fb_root $rpmroot" \
  "$src/ferrybeam.spec"
mv "$work/rpmbuild/RPMS/x86_64/ferrybeam-$version-1.x86_64.rpm" "$out/$name.rpm"

# --- .tar.gz --------------------------------------------------------------

# The desktop file here is a convenience: its Exec is relative.
tarroot=$work/tar
mkdir -p "$tarroot"
app "$tarroot/FerryBeam" tar
sed 's|^Exec=.*|Exec=./ferrybeam|' "$src/app.ferrybeam.desktop" > "$tarroot/FerryBeam/app.ferrybeam.desktop"
cp "$icons/app_icon_256.png" "$tarroot/FerryBeam/app.ferrybeam.png"
tidy "$tarroot"
tar --sort=name --owner=0 --group=0 --numeric-owner -czf "$out/$name.tar.gz" -C "$tarroot" FerryBeam

ls -l "$out"
