#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."

target_dir="${CARGO_TARGET_DIR:-target}"
cargo +stable build --release --locked --target-dir "$target_dir" \
  --target aarch64-apple-darwin --target x86_64-apple-darwin

package_id="$(cargo +stable pkgid --locked -p claude-profile-switcher)"
version="${package_id##*#}"
version="${version##*@}"
version="${version%%[-+]*}"

staging="$(mktemp -d "${TMPDIR:-/tmp}/claude-profile-switcher.XXXXXX")"
trap 'rm -rf "$staging"' EXIT
app="$staging/Claude Profile Switcher.app"
executable="$app/Contents/MacOS/claude-profile-switcher"
mkdir -p "$app/Contents/MacOS" dist

lipo -create \
  "$target_dir/aarch64-apple-darwin/release/claude-profile-switcher" \
  "$target_dir/x86_64-apple-darwin/release/claude-profile-switcher" \
  -output "$executable"
lipo "$executable" -verify_arch arm64
lipo "$executable" -verify_arch x86_64

cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key>
  <string>claude-profile-switcher</string>
  <key>CFBundleIdentifier</key>
  <string>io.github.yutigi.claude-profile-switcher</string>
  <key>CFBundleName</key>
  <string>Claude Profile Switcher</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>$version</string>
  <key>CFBundleVersion</key>
  <string>$version</string>
</dict>
</plist>
EOF

plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
ln -s /Applications "$staging/Applications"

hdiutil create -ov -format UDZO -fs HFS+ -volname "Claude Profile Switcher" \
  -srcfolder "$staging" dist/claude-profile-switcher-macos-universal.dmg
