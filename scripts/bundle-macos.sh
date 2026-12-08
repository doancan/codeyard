#!/usr/bin/env bash
# Build target/release/Codeyard.app and Codeyard.dmg, with the .icns generated from the SVG icon.
#   scripts/bundle-macos.sh
# macOS only (sips, iconutil, codesign, hdiutil). Apple silicon only; Intel is not a target.
# Signing is ad-hoc by default: no Apple Developer account needed, but the app only opens
# cleanly on the machine that built it. With a Developer ID:
#   SIGN_IDENTITY="Developer ID Application: Name (TEAMID)" scripts/bundle-macos.sh
# Other machines also need notarization (scripts/notarize-macos.sh); Gatekeeper blocks an
# unsigned download until the user picks right-click > Open.
# AGENTS_DIR=<dir>: the codeyard-agent-<triple> files whose SHA-256 the app records (crates/app/build.rs). The agents are
# not put into the bundle: a server downloads them from the release of this version (or the app does and copies them over
# ssh), so a release must publish these same files (release.yml, publish job).
# PREBUILT=1: use the app, helpers and database-driver notices from target/release.
# The database companion requires macOS 13 or newer. The rest of the app retains its deployment target.
# Licence texts (scripts/licenses.sh) go into Contents/Resources/licenses/ and the DMG's Licenses/ folder.
# Icon source: crates/app/assets/macos/codeyard.svg (1024x1024, transparent corners).
# BETA=1: build "Codeyard Beta.app" (own bundle id com.codeyard.app.beta, black tile, white logo, BETA badge from
# codeyard-beta.svg, own DMG, own settings and state under codeyard-beta) so it never collides with the release Codeyard.app in the Dock, Launchpad or Launch Services.
set -euo pipefail
cd "$(dirname "$0")/.."
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-11.0}"
release_dir="${CARGO_TARGET_DIR:-target}/release"
scripts/licenses.sh
if [ "${PREBUILT:-0}" = 1 ]; then
  for f in codeyard cyx codeyard-exthost codeyard-database-driver; do
    [ -x "$release_dir/$f" ] || { echo "bundle-macos: PREBUILT=1 but target/release/$f is missing" >&2; exit 1; }
  done
  [ -s "$release_dir/database-driver-licenses.txt" ] || {
    echo "bundle-macos: PREBUILT=1 but database-driver notices are missing" >&2; exit 1;
  }
else
  cargo build --release -q -p app -p cyx -p ext-host
  if [ "${BETA:-0}" = 1 ] && ! command -v go >/dev/null; then
    # A beta for the developer's own Mac does not need Go: Database Manager's companion is left out (and says so when used).
    NO_DB_DRIVER=1
    echo "bundle-macos: BETA=1 and Go is not installed: building without the database companion" >&2
  else
    scripts/build-database-driver.sh "$release_dir"
    python3 scripts/database-driver-licenses.py "$release_dir/database-driver-licenses.txt"
  fi
fi
runtime_dir="$release_dir/runtime-build"
scripts/build-macos-runtime.sh "$runtime_dir"
BIN="$release_dir/codeyard"
VERSION=$(cargo metadata --no-deps --format-version 1 | python3 -c \
  'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="app"))')
if [ "${BETA:-0}" = 1 ]; then
  APP_NAME="Codeyard Beta"; BUNDLE_ID="com.codeyard.app.beta"; ICON_SVG="crates/app/assets/macos/codeyard-beta.svg"; URL_TYPES=""   # the codeyard:// scheme stays with the release app
  # Own settings and state, so a beta never touches the release app's state.db or settings (LaunchServices passes this to the app;
  # the paths are the builder's, which is who a beta build is for).
  LS_ENV="  <key>LSEnvironment</key>
  <dict>
    <key>CODEYARD_STATE_DIR</key><string>$HOME/Library/Application Support/codeyard-beta</string>
    <key>CODEYARD_CONFIG_DIR</key><string>$HOME/.config/codeyard-beta</string>
  </dict>"
else
  APP_NAME="Codeyard"; BUNDLE_ID="com.codeyard.app"; ICON_SVG="crates/app/assets/macos/codeyard.svg"
  LS_ENV=""
  URL_TYPES="  <key>CFBundleURLTypes</key>
  <array>
    <dict>
      <key>CFBundleURLName</key><string>$BUNDLE_ID</string>
      <key>CFBundleURLSchemes</key><array><string>codeyard</string></array>
    </dict>
  </array>"
fi
APP="$release_dir/$APP_NAME.app"
TMP=$(mktemp -d "${TMPDIR:-/tmp}/codeyard-bundle.XXXXXX")
trap 'rm -rf "$TMP"' EXIT

# SVG -> 1024 px PNG (sips keeps the transparency), then the iconset sizes.
sips -s format png "$ICON_SVG" --out "$TMP/icon.png" >/dev/null
SET="$TMP/Codeyard.iconset"
mkdir "$SET"
for s in 16 32 128 256 512; do
  sips -z $s $s "$TMP/icon.png" --out "$SET/icon_${s}x${s}.png" >/dev/null
  sips -z $((s * 2)) $((s * 2)) "$TMP/icon.png" --out "$SET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$SET" -o "$TMP/Codeyard.icns"

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/codeyard"
cp "$runtime_dir/docker-buildx" "$runtime_dir/docker" "$runtime_dir/codeyard-compose" "$runtime_dir/codeyard-runtime-engine" "$runtime_dir/codeyard-runtime" "$APP/Contents/MacOS/"
menu="$APP/Contents/Helpers/Codeyard Runtime.app"
mkdir -p "$menu/Contents/MacOS"
cp runtime/menubar/Info.plist "$menu/Contents/"
xcrun swiftc -O -target arm64-apple-macos11 -framework AppKit runtime/menubar/main.swift -o "$menu/Contents/MacOS/codeyard-runtime-menu"
cp -R "$runtime_dir/guest" "$APP/Contents/Resources/runtime"
cp -R "$runtime_dir/agents" "$APP/Contents/Resources/agents"
# `cyx`, the extension authors' tool: beside the app so it finds it, and linked into PATH by
# "Extensions: Install cyx Command in PATH".
cp "$release_dir/cyx" "$APP/Contents/MacOS/cyx"
# `codeyard-exthost`, which runs code extensions: the only binary with wasmtime, and the only one with a
# hardened-runtime exception (crates/ext-host/exthost.entitlements).
cp "$release_dir/codeyard-exthost" "$APP/Contents/MacOS/codeyard-exthost"
[ "${NO_DB_DRIVER:-0}" = 1 ] || cp "$release_dir/codeyard-database-driver" "$APP/Contents/MacOS/codeyard-database-driver"
cp "$TMP/Codeyard.icns" "$APP/Contents/Resources/Codeyard.icns"
# Licence texts: inside the bundle (before signing, so the seal covers them) and again at the DMG root.
scripts/licenses.sh copy "$APP/Contents/Resources/licenses"
[ "${NO_DB_DRIVER:-0}" = 1 ] || cp "$release_dir/database-driver-licenses.txt" "$APP/Contents/Resources/licenses/"
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>$APP_NAME</string>
  <key>CFBundleDisplayName</key><string>$APP_NAME</string>
  <key>CFBundleIdentifier</key><string>$BUNDLE_ID</string>
  <key>CFBundleExecutable</key><string>codeyard</string>
  <key>CFBundleIconFile</key><string>Codeyard</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHumanReadableCopyright</key><string>Copyright © 2026 Codeyard contributors. MIT OR Apache-2.0.</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSPrincipalClass</key><string>NSApplication</string>
$URL_TYPES
$LS_ENV
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key><string>Text and source files</string>
      <key>CFBundleTypeRole</key><string>Editor</string>
      <key>LSHandlerRank</key><string>Alternate</string>
      <key>LSItemContentTypes</key>
      <array>
        <string>public.plain-text</string>
        <string>public.source-code</string>
        <string>public.json</string>
        <string>public.xml</string>
        <string>public.shell-script</string>
        <string>net.daringfireball.markdown</string>
        <string>public.data</string>
      </array>
    </dict>
    <dict>
      <key>CFBundleTypeName</key><string>Folder</string>
      <key>CFBundleTypeRole</key><string>Viewer</string>
      <key>LSHandlerRank</key><string>Alternate</string>
      <key>LSItemContentTypes</key><array><string>public.folder</string></array>
    </dict>
  </array>
  <key>NSDesktopFolderUsageDescription</key><string>Codeyard opens and edits the files in folders you choose, including your Desktop.</string>
  <key>NSDocumentsFolderUsageDescription</key><string>Codeyard opens and edits the files in folders you choose, including your Documents.</string>
  <key>NSDownloadsFolderUsageDescription</key><string>Codeyard opens and edits the files in folders you choose, including your Downloads.</string>
  <key>NSRemovableVolumesUsageDescription</key><string>Codeyard opens and edits the files in folders you choose on external drives.</string>
  <key>NSNetworkVolumesUsageDescription</key><string>Codeyard opens and edits the files in folders you choose on network volumes.</string>
</dict>
</plist>
PLIST
plutil -lint "$APP/Contents/Info.plist" >/dev/null

# Sign inside out: the nested executables, then the app.
# --options runtime is required for notarization and harmless for an ad-hoc signature.
sign_args=(--force --options runtime --sign "${SIGN_IDENTITY:--}")
if [ -n "${SIGN_IDENTITY:-}" ]; then sign_args+=(--timestamp); fi
# A nested executable is signed on its own before the bundle seal (notarization checks each one).
codesign "${sign_args[@]}" "$menu"
codesign "${sign_args[@]}" "$APP/Contents/MacOS/docker-buildx"
codesign "${sign_args[@]}" "$APP/Contents/MacOS/docker"
codesign "${sign_args[@]}" "$APP/Contents/MacOS/codeyard-compose"
codesign "${sign_args[@]}" "$APP/Contents/MacOS/codeyard-runtime-engine"
codesign "${sign_args[@]}" --entitlements runtime/macos/virtualization.entitlements "$APP/Contents/MacOS/codeyard-runtime"
codesign "${sign_args[@]}" "$APP/Contents/MacOS/cyx"
codesign "${sign_args[@]}" --entitlements crates/ext-host/exthost.entitlements "$APP/Contents/MacOS/codeyard-exthost"
[ "${NO_DB_DRIVER:-0}" = 1 ] || codesign "${sign_args[@]}" --identifier com.codeyard.database-driver "$APP/Contents/MacOS/codeyard-database-driver"
codesign "${sign_args[@]}" "$APP"
codesign --verify --deep --strict "$APP"

# DMG: the app plus an Applications link for drag-and-drop install.
DMG="$release_dir/${APP_NAME// /-}.dmg"
STAGE="$TMP/dmg"
mkdir "$STAGE"
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
scripts/licenses.sh copy "$STAGE/Licenses"
[ "${NO_DB_DRIVER:-0}" = 1 ] || cp "$release_dir/database-driver-licenses.txt" "$STAGE/Licenses/"
rm -f "$DMG"
hdiutil create -quiet -volname "$APP_NAME" -srcfolder "$STAGE" -ov -format UDZO "$DMG"
[ -n "${SIGN_IDENTITY:-}" ] && codesign --timestamp --sign "$SIGN_IDENTITY" "$DMG"
echo "$APP"
echo "$DMG"
