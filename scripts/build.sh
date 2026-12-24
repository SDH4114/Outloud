#!/bin/bash
# Builds a product: scripts/build.sh <Natter|natter-cli> [Release|Debug]
# MLX compiles Metal shaders, which `swift build` can't do, hence xcodebuild.
set -euo pipefail
cd "$(dirname "$0")/.."
product="${1:-Natter}" configuration="${2:-Release}" log="build/$1.log"
mkdir -p build
if ! xcodebuild -scheme "$product" -destination 'platform=macOS,arch=arm64' -configuration "$configuration" \
    -derivedDataPath build -skipMacroValidation -skipPackagePluginValidation -quiet build >"$log" 2>&1; then
    grep -E '\.swift:[0-9]+:[0-9]+: error|^error' "$log" | sort -u | head -40 >&2
    echo "Build failed, full log: $log" >&2
    exit 1
fi
echo "build/Build/Products/$configuration/$product"
