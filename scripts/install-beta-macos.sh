#!/usr/bin/env bash
# Build "Codeyard Beta.app" from the current checkout and install it into /Applications (or INSTALL_DIR).
#   scripts/install-beta-macos.sh
# It is the day-to-day way to run develop next to the release Codeyard.app: own bundle id (com.codeyard.app.beta), own icon
# (black tile, white logo, BETA badge), no codeyard:// links, no self-update.
# macOS remembers folder and file permissions by the app's code signature. An ad-hoc signature changes with every build, so
# the permission questions would come back each time. Sign with a stable identity to keep the answers:
#   SIGN_IDENTITY="Developer ID Application: Name (TEAMID)" scripts/install-beta-macos.sh
# Without SIGN_IDENTITY the first valid "Developer ID Application" or "Apple Development" identity of the login keychain is used,
# and only when there is none the build is ad-hoc signed.
set -euo pipefail
cd "$(dirname "$0")/.."
dest="${INSTALL_DIR:-/Applications}"
if [ -z "${SIGN_IDENTITY:-}" ]; then
  # The SHA-1 of the identity, not its name: a name with non-ASCII letters does not always survive the shell.
  ids=$(security find-identity -v -p codesigning)
  SIGN_IDENTITY=$(printf '%s\n' "$ids" | sed -n 's/^ *[0-9]*) \([0-9A-F]\{40\}\) "Developer ID Application:.*/\1/p' | head -1)
  [ -n "$SIGN_IDENTITY" ] || SIGN_IDENTITY=$(printf '%s\n' "$ids" | sed -n 's/^ *[0-9]*) \([0-9A-F]\{40\}\) "Apple Development:.*/\1/p' | head -1)
fi
if [ -n "$SIGN_IDENTITY" ]; then
  echo "install-beta: signing with $SIGN_IDENTITY"
else
  echo "install-beta: no signing identity found, ad-hoc signature (permission questions will repeat after each build)" >&2
fi
BETA=1 SIGN_IDENTITY="$SIGN_IDENTITY" scripts/bundle-macos.sh >/dev/null
app="${CARGO_TARGET_DIR:-target}/release/Codeyard Beta.app"
[ -d "$app" ] || { echo "install-beta: $app was not built" >&2; exit 1; }
# Quit a running beta first so the bundle is not replaced under it.
osascript -e 'tell application id "com.codeyard.app.beta" to quit' >/dev/null 2>&1 || true
for _ in 1 2 3 4 5 6 7 8 9 10; do pgrep -f "Codeyard Beta.app/Contents/MacOS/codeyard" >/dev/null || break; sleep 1; done
# First install: start from the release app's settings (the beta keeps its own copy from then on).
beta_config="$HOME/.config/codeyard-beta"
if [ ! -e "$beta_config" ] && [ -d "$HOME/.config/codeyard" ]; then
  mkdir -p "$beta_config"
  for f in settings.jsonc keybindings.jsonc snippets themes; do
    [ -e "$HOME/.config/codeyard/$f" ] && cp -R "$HOME/.config/codeyard/$f" "$beta_config/"
  done
fi
rm -rf "$dest/Codeyard Beta.app"
ditto "$app" "$dest/Codeyard Beta.app"
codesign --verify --deep --strict "$dest/Codeyard Beta.app"
echo "installed: $dest/Codeyard Beta.app"
[ "${OPEN:-1}" = 0 ] || open "$dest/Codeyard Beta.app"
