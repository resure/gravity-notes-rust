#!/usr/bin/env bash
# Build a double-clickable "Gravity Notes.app" bundle from the release binary.
#
# The GPUI binary runs fine on its own (`cargo run -p gravity-notes`), but macOS only gives a
# process its real app identity (menu-bar title, Dock icon, app switcher name, activation
# behaviour) when it is launched from a bundle. The bundle is self-contained: the icon lives in
# the repo, and the executable inside is the normal release build.
#
# Usage: scripts/bundle-app.sh [--debug]     (default: release build)
set -euo pipefail
cd "$(dirname "$0")/.."

PROFILE="release"
CARGO_FLAGS="--release"
if [ "${1:-}" = "--debug" ]; then
  PROFILE="debug"
  CARGO_FLAGS=""
fi

cargo build -p gravity-notes ${CARGO_FLAGS}

APP="dist/Gravity Notes.app"
BIN="target/$PROFILE/gravity-notes"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/Gravity Notes"
cp assets/app-icon.icns "$APP/Contents/Resources/icon.icns"

VERSION=$(sed -nE 's/^version = "([^"]+)"/\1/p' Cargo.toml | head -1)
VERSION=${VERSION:-0.14.0}

cat > "$APP/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>Gravity Notes</string>
    <key>CFBundleDisplayName</key><string>Gravity Notes</string>
    <key>CFBundleIdentifier</key><string>com.gravitynotes.desktop</string>
    <key>CFBundleVersion</key><string>${VERSION}</string>
    <key>CFBundleShortVersionString</key><string>${VERSION}</string>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleExecutable</key><string>Gravity Notes</string>
    <key>CFBundleIconFile</key><string>icon.icns</string>
    <key>LSMinimumSystemVersion</key><string>11.0</string>
    <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
</dict>
</plist>
EOF

# Ad-hoc sign so Gatekeeper/local launch behaves and the app gets a stable identity.
codesign --force --deep --sign - "$APP" >/dev/null 2>&1 || true
echo "built $APP (${PROFILE})"
