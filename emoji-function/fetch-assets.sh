#!/usr/bin/env bash
# Downloads the model the package ships in assets/ but the repository doesn't
# keep, and Subako mounts at /package: u2netp, the small U²-Net, as rembg
# converted it to ONNX.
set -euo pipefail
cd "$(dirname "$0")"

rembg="https://github.com/danielgatis/rembg/releases/download/v0.0.0"
files=(
    "$rembg/u2netp.onnx u2netp.onnx 309c8469258dda742793dce0ebea8e6dd393174f89934733ecc8b14c76f4ddd8"
)
mkdir -p assets
for entry in "${files[@]}"; do
    read -r url file sha256 <<<"$entry"
    [ -f "assets/$file" ] && continue
    curl -fsSL -o "assets/$file.partial" "$url"
    echo "$sha256  assets/$file.partial" | shasum -a 256 -c --quiet
    mv "assets/$file.partial" "assets/$file"
    echo "fetched $file"
done
