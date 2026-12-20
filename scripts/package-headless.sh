#!/usr/bin/env bash
# Packs the headless/command-line vivavox with ffmpeg beside it.
#
#   scripts/package-headless.sh <target-triple> <version>
#
# Writes dist/vivavox-<version>-<os>-<arch>-headless.zip (Windows) or .tar.gz.
set -euo pipefail

target="${1:?target triple}"
version="${2:?version}"
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
bin_dir="target/$target/release"
[ -d "$bin_dir" ] || bin_dir="target/release"
stage="$root/dist/stage"
mkdir -p "$root/dist"

case "$target" in
  x86_64-pc-windows-msvc)
    name="vivavox-$version-windows-x64-headless"; exe=.exe; lic=third_party/FFMPEG-LICENSE-windows-linux.txt ;;
  x86_64-unknown-linux-gnu)
    name="vivavox-$version-linux-x64-headless"; exe=; lic=third_party/FFMPEG-LICENSE-windows-linux.txt ;;
  aarch64-apple-darwin)
    name="vivavox-$version-macos-apple-silicon-headless"; exe=; lic= ;;
  x86_64-apple-darwin)
    name="vivavox-$version-macos-intel-headless"; exe=; lic= ;;
  *) echo "unsupported target $target" >&2; exit 1 ;;
esac

rm -rf "$stage/$name"
mkdir -p "$stage/$name"
cp "$bin_dir/vivavox$exe" "$stage/$name/"
cp "crates/vivavox-app/binaries/vivavox-ffmpeg-$target$exe" "$stage/$name/ffmpeg$exe"
cp LICENSE README.md "$stage/$name/"
if [ -n "$lic" ] && [ -f "$lic" ]; then
  cp "$lic" "$stage/$name/FFMPEG-LICENSE.txt"
else
  cp third_party/FFMPEG-MACOS-BUILD.txt "$stage/$name/FFMPEG-BUILD.txt" 2>/dev/null || true
  curl -fsSL -o "$stage/$name/FFMPEG-LICENSE.txt" https://www.gnu.org/licenses/gpl-3.0.txt || true
fi

cd "$stage"
if [ -n "$exe" ]; then
  rm -f "$root/dist/$name.zip"
  if command -v zip >/dev/null; then zip -qr "$root/dist/$name.zip" "$name"; else 7z a -tzip "$root/dist/$name.zip" "$name" >/dev/null; fi
  echo "dist/$name.zip"
else
  tar -czf "$root/dist/$name.tar.gz" "$name"
  echo "dist/$name.tar.gz"
fi
