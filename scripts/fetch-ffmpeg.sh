#!/usr/bin/env bash
# Downloads a static ffmpeg build for one target and puts it where Tauri expects a
# sidecar (crates/vivavox-app/binaries/ffmpeg-<target>[.exe]), plus its license text
# in third_party/.
#
#   scripts/fetch-ffmpeg.sh <target-triple>
#
# Windows and Linux: BtbN/FFmpeg-Builds LGPL builds of the 8.1 release branch.
# macOS: static builds from ffmpeg.martin-riedl.de (GPL builds).
set -euo pipefail

target="${1:?usage: fetch-ffmpeg.sh <target-triple>}"
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$root/crates/vivavox-app/binaries"
lic="$root/third_party"
mkdir -p "$out" "$lic"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

btbn="https://github.com/BtbN/FFmpeg-Builds/releases/download/latest"

case "$target" in
  x86_64-pc-windows-msvc)
    curl -fsSL -o "$tmp/ff.zip" "$btbn/ffmpeg-n8.1-latest-win64-lgpl-8.1.zip"
    if command -v unzip >/dev/null; then unzip -q "$tmp/ff.zip" -d "$tmp"; else 7z x -y -o"$tmp" "$tmp/ff.zip" >/dev/null; fi
    cp "$tmp"/*/bin/ffmpeg.exe "$out/vivavox-ffmpeg-$target.exe"
    cp "$tmp"/*/LICENSE.txt "$lic/FFMPEG-LICENSE-windows-linux.txt"
    ;;
  x86_64-unknown-linux-gnu)
    curl -fsSL -o "$tmp/ff.tar.xz" "$btbn/ffmpeg-n8.1-latest-linux64-lgpl-8.1.tar.xz"
    tar -xf "$tmp/ff.tar.xz" -C "$tmp"
    cp "$tmp"/*/bin/ffmpeg "$out/vivavox-ffmpeg-$target"
    cp "$tmp"/*/LICENSE.txt "$lic/FFMPEG-LICENSE-windows-linux.txt"
    ;;
  aarch64-apple-darwin|x86_64-apple-darwin)
    arch=arm64; [ "$target" = x86_64-apple-darwin ] && arch=amd64
    path="$(curl -fsSL https://ffmpeg.martin-riedl.de/ | grep -oE "/download/macos/$arch/[^/]+/" | head -1)"
    [ -n "$path" ] || { echo "could not find a macOS $arch build" >&2; exit 1; }
    curl -fsSL -o "$tmp/ff.zip" "https://ffmpeg.martin-riedl.de${path}ffmpeg.zip"
    want="$(curl -fsSL "https://ffmpeg.martin-riedl.de${path}ffmpeg.zip.sha256" | awk '{print $1}')"
    got="$( (sha256sum "$tmp/ff.zip" 2>/dev/null || shasum -a 256 "$tmp/ff.zip") | awk '{print $1}')"
    [ "$want" = "$got" ] || { echo "checksum mismatch for macOS ffmpeg" >&2; exit 1; }
    if command -v unzip >/dev/null; then unzip -q "$tmp/ff.zip" -d "$tmp"; else 7z x -y -o"$tmp" "$tmp/ff.zip" >/dev/null; fi
    cp "$tmp/ffmpeg" "$out/vivavox-ffmpeg-$target"
    echo "macOS $arch build: https://ffmpeg.martin-riedl.de${path}ffmpeg.zip" > "$lic/FFMPEG-MACOS-BUILD.txt"
    ;;
  *)
    echo "unsupported target $target" >&2; exit 1 ;;
esac
chmod +x "$out"/vivavox-ffmpeg-* 2>/dev/null || true
ls -la "$out"
