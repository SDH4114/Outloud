#!/bin/bash
# Builds dist/mac/Talky.app: scripts/mac.sh [trial]
# A trial build can be driven by scripts/try.sh.
# Signed with $TALKY_IDENTITY, or ad hoc. An ad hoc app is normally known to macOS by its exact bytes, and loses
# its permissions on every rebuild; the requirement below makes it known by its identifier instead.
set -euo pipefail
cd "$(dirname "$0")/.."
options=()
[[ "${1:-}" == trial ]] && options=(--features trial)
cargo build --release -p talky ${options[@]+"${options[@]}"}
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
app=dist/mac/Talky.app

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/talky "$app/Contents/MacOS/Talky"
strip -x "$app/Contents/MacOS/Talky"
# MLX's shaders. The build leaves them in ~/.mlx and remembers that place, but looks beside the program first.
shaders="$(strings target/release/talky | grep '/\.mlx/lib/.*/mlx\.metallib$' | sort -u)"
cp "$shaders" "$app/Contents/Resources/mlx.metallib"
ln -s ../Resources/mlx.metallib "$app/Contents/MacOS/mlx.metallib"
sed "s/@VERSION@/$version/g" crates/app/assets/Info.plist > "$app/Contents/Info.plist"
cp crates/app/assets/Talky.icns "$app/Contents/Resources/"
# So that the system's own panels speak the user's language.
mkdir "$app/Contents/Resources/en.lproj"
for strings in crates/app/assets/mac/*.strings; do
    language="$(basename "$strings" .strings)"
    case "$language" in zh) language=zh-Hans ;; pt) language=pt-BR ;; esac
    mkdir "$app/Contents/Resources/$language.lproj"
    cp "$strings" "$app/Contents/Resources/$language.lproj/InfoPlist.strings"
done

requirement=()
[[ -n "${TALKY_IDENTITY:-}" ]] || requirement=(-r='designated => identifier "com.amikolabs.talky"')
codesign --force --options runtime ${requirement[@]+"${requirement[@]}"} --entitlements crates/app/assets/Talky.entitlements \
    --sign "${TALKY_IDENTITY:--}" "$app"
codesign --verify --strict "$app"
# What the app downloads to update itself, from the release on GitHub.
zip="dist/Talky-$version-mac.zip"
rm -f "$zip"
[[ "${1:-}" == trial ]] || ditto -c -k --keepParent "$app" "$zip"
echo "$app $version ($(du -sh "$app" | cut -f1 | tr -d ' '))"
