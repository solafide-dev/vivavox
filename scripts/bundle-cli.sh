#!/usr/bin/env bash
# Builds the command-line program and puts it where Tauri expects a sidecar
# (crates/vivavox-app/binaries/vivavox-<target>[.exe]), so every installer
# carries both the desktop app and the command-line program.
#
#   scripts/bundle-cli.sh <target-triple>
set -euo pipefail
target="${1:?usage: bundle-cli.sh <target-triple>}"
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
cargo build --release -p vivavox --target "$target"
ext=""; case "$target" in *windows*) ext=".exe" ;; esac
bin="target/$target/release/vivavox$ext"
[ -f "$bin" ] || bin="target/release/vivavox$ext"
cp "$bin" "crates/vivavox-app/binaries/vivavox-$target$ext"
ls -la crates/vivavox-app/binaries
