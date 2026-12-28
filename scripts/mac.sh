#!/bin/bash
# Builds dist/mac/Outloud.app: scripts/mac.sh [trial]
# A trial build can be driven by scripts/try.sh.
# Signed with $OUTLOUD_IDENTITY, or ad hoc. An ad hoc app is normally known to macOS by its exact bytes, and loses
# its permissions on every rebuild; the requirement below makes it known by its identifier instead.
set -euo pipefail
cd "$(dirname "$0")/.."
options=()
[[ "${1:-}" == trial ]] && options=(--features trial)
cargo build --release -p outloud-tiny
cargo build --release -p outloud ${options[@]+"${options[@]}"}
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
app=dist/mac/Outloud.app

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/outloud "$app/Contents/MacOS/Outloud"
cp target/release/outloud-tiny "$app/Contents/MacOS/"
strip -x "$app/Contents/MacOS/"{Outloud,outloud-tiny}
cp crates/tiny/LICENSE "$app/Contents/Resources/outloud-tiny-license.txt"
# MLX's shaders. The build leaves them in ~/.mlx and remembers that place, but looks beside the program first.
shaders="$(strings target/release/outloud | grep '/\.mlx/lib/.*/mlx\.metallib$' | sort -u)"
cp "$shaders" "$app/Contents/Resources/mlx.metallib"
ln -s ../Resources/mlx.metallib "$app/Contents/MacOS/mlx.metallib"
sed "s/@VERSION@/$version/g" crates/app/assets/Info.plist > "$app/Contents/Info.plist"
cp crates/app/assets/Outloud.icns "$app/Contents/Resources/"
# So that the system's own panels speak the user's language.
mkdir "$app/Contents/Resources/en.lproj"
for strings in crates/app/assets/mac/*.strings; do
    language="$(basename "$strings" .strings)"
    case "$language" in zh) language=zh-Hans ;; pt) language=pt-BR ;; esac
    mkdir "$app/Contents/Resources/$language.lproj"
    cp "$strings" "$app/Contents/Resources/$language.lproj/InfoPlist.strings"
done

requirement=()
[[ -n "${OUTLOUD_IDENTITY:-}" ]] || requirement=(-r='designated => identifier "com.amikolabs.outloud"')
# Programs inside come first.
codesign --force --options runtime --sign "${OUTLOUD_IDENTITY:--}" "$app/Contents/MacOS/outloud-tiny"
codesign --force --options runtime ${requirement[@]+"${requirement[@]}"} --entitlements crates/app/assets/Outloud.entitlements \
    --sign "${OUTLOUD_IDENTITY:--}" "$app"
codesign --verify --strict "$app"
# What the app downloads to update itself, from the release on GitHub.
zip="dist/Outloud-$version-mac.zip"
if [[ "${1:-}" != trial ]]; then
    rm -f "$zip"
    ditto -c -k --keepParent "$app" "$zip"
fi
echo "$app $version ($(du -sh "$app" | cut -f1 | tr -d ' '))"
