#!/bin/bash
# Builds dist/Talky.app: scripts/app.sh [Release|Debug|Trial]
# Trial is as fast as Release but can be driven by scripts/trial.sh, like Debug.
# Signed with $TALKY_IDENTITY, or ad hoc. An ad hoc app is normally known to macOS by its exact bytes, and loses
# its permissions on every rebuild; the requirement below makes it known by its identifier instead.
set -euo pipefail
cd "$(dirname "$0")/.."
configuration="${1:-Release}"
if [[ "$configuration" == Trial ]]; then
    configuration=Release
    export TALKY_TRIAL_BUILD=1
fi
binary="$(scripts/build.sh Talky "$configuration")"
products="$(dirname "$binary")" app="dist/Talky.app"

if [[ ! -f build/Talky.icns || scripts/icon.swift -nt build/Talky.icns ]]; then
    swift scripts/icon.swift build/Talky.iconset
    iconutil -c icns build/Talky.iconset -o build/Talky.icns
fi

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$products/Talky" "$app/Contents/MacOS/"
# MLX's shaders, and whatever else the packages carry.
cp -R "$products"/*.bundle "$app/Contents/Resources/"
cp Resources/Info.plist "$app/Contents/"
cp -R Resources/*.lproj "$app/Contents/Resources/"
cp build/Talky.icns "$app/Contents/Resources/"
requirement=()
[[ -n "${TALKY_IDENTITY:-}" ]] || requirement=(-r='designated => identifier "com.amikolabs.talky"')
codesign --force --options runtime ${requirement[@]+"${requirement[@]}"} --entitlements Resources/Talky.entitlements \
    --sign "${TALKY_IDENTITY:--}" "$app" 2>/dev/null
codesign --verify --strict "$app"
echo "$app ($(du -sh "$app" | cut -f1 | tr -d ' '))"
