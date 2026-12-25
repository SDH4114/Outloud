#!/bin/bash
# Builds a product: scripts/build.sh <Talky|talky-cli> [Release|Debug]
# MLX compiles Metal shaders, which `swift build` can't do, hence xcodebuild.
set -euo pipefail
cd "$(dirname "$0")/.."
product="${1:-Talky}" configuration="${2:-Release}" log="build/$1.log"
mkdir -p build
# Xcode remembers what Package.swift said for a folder, so a trial build needs one of its own.
derived="${TALKY_TRIAL_BUILD:+build/trial}" derived="${derived:-build}"
if ! xcodebuild -scheme "$product" -destination 'platform=macOS,arch=arm64' -configuration "$configuration" \
    -derivedDataPath "$derived" -skipMacroValidation -skipPackagePluginValidation -quiet ${TALKY_BUILD_SETTINGS:-} build >"$log" 2>&1; then
    grep -E '\.swift:[0-9]+:[0-9]+: error|^error' "$log" | sort -u | head -40 >&2
    echo "Build failed, full log: $log" >&2
    exit 1
fi
echo "$derived/Build/Products/$configuration/$product"
