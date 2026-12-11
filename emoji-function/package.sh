#!/usr/bin/env bash
# Builds the package into ../functions/emoji, where main.tf picks it up:
# module.wasm, the subako-package.json the program prints, and assets/, which
# holds the U²-Net model that removes backgrounds.
set -euo pipefail
cd "$(dirname "$0")"

name=$(cargo metadata --no-deps --format-version 1 | grep -o '"name":"[^"]*"' | head -1 | cut -d'"' -f4)
out=../functions/emoji

./fetch-assets.sh
cargo build --release --target wasm32-wasip1
rm -rf "$out"
mkdir -p "$out"
cp "target/wasm32-wasip1/release/$name.wasm" "$out/module.wasm"
# The same crate built for this machine prints the manifest.
cargo run --quiet -- --subako-manifest >"$out/subako-package.json"
cp -R assets "$out/assets"
echo "$out"
