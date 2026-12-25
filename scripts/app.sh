#!/bin/bash
# Builds dist/Natter.app: scripts/app.sh [Release|Debug|Trial]
# Trial is as fast as Release but can be driven by scripts/trial.sh, like Debug.
# Signed with $NATTER_IDENTITY, or ad hoc. An ad hoc app is normally known to macOS by its exact bytes, and loses
# its permissions on every rebuild; the requirement below makes it known by its identifier instead.
set -euo pipefail
cd "$(dirname "$0")/.."
configuration="${1:-Release}"
if [[ "$configuration" == Trial ]]; then
    configuration=Release
    export NATTER_TRIAL_BUILD=1
fi
binary="$(scripts/build.sh Natter "$configuration")"
products="$(dirname "$binary")" app="dist/Natter.app"

if [[ ! -f build/Natter.icns || scripts/icon.swift -nt build/Natter.icns ]]; then
    swift scripts/icon.swift build/Natter.iconset
    iconutil -c icns build/Natter.iconset -o build/Natter.icns
fi

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$products/Natter" "$app/Contents/MacOS/"
# MLX's shaders, and whatever else the packages carry.
cp -R "$products"/*.bundle "$app/Contents/Resources/"
cp Resources/Info.plist "$app/Contents/"
cp build/Natter.icns "$app/Contents/Resources/"
requirement=()
[[ -n "${NATTER_IDENTITY:-}" ]] || requirement=(-r='designated => identifier "com.amikolabs.natter"')
codesign --force --options runtime ${requirement[@]+"${requirement[@]}"} --entitlements Resources/Natter.entitlements \
    --sign "${NATTER_IDENTITY:--}" "$app" 2>/dev/null
codesign --verify --strict "$app"
echo "$app ($(du -sh "$app" | cut -f1 | tr -d ' '))"
