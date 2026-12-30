#!/usr/bin/env bash
set -euo pipefail

export PATH="$HOME/.cargo/bin:$PATH"
ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
APP_DIR="$ROOT_DIR/target/release/Termite.app"
CONTENTS_DIR="$APP_DIR/Contents"
MACOS_DIR="$CONTENTS_DIR/MacOS"
RESOURCES_DIR="$CONTENTS_DIR/Resources"

cd "$ROOT_DIR"

# Precompile Metal shaders using full Xcode if available for fastest launch.
if [ -d "/Applications/Xcode.app/Contents/Developer" ]; then
  DEVELOPER_DIR="/Applications/Xcode.app/Contents/Developer" cargo build --release --no-default-features
else
  cargo build --release
fi

# Remove old .app first so macOS never caches a stale code signature on the inode.
rm -rf "$APP_DIR"
mkdir -p "$MACOS_DIR" "$RESOURCES_DIR"
cp "$ROOT_DIR/target/release/termite" "$MACOS_DIR/termite"
chmod +x "$MACOS_DIR/termite"
cp "$ROOT_DIR/assets/Termite.icns" "$RESOURCES_DIR/Termite.icns"

cat > "$CONTENTS_DIR/Info.plist" << 'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleExecutable</key>
    <string>termite</string>
    <key>CFBundleIconFile</key>
    <string>Termite</string>
    <key>CFBundleIdentifier</key>
    <string>dev.termite.terminal</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>Termite</string>
    <key>CFBundleDisplayName</key>
    <string>Termite</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>0.1.0</string>
    <key>CFBundleVersion</key>
    <string>1</string>
    <key>LSApplicationCategoryType</key>
    <string>public.app-category.developer-tools</string>
    <key>LSMinimumSystemVersion</key>
    <string>12.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
</dict>
</plist>
PLIST

SIGN_IDENTITY="${TERMITE_SIGN_IDENTITY:-}"
if [ -z "$SIGN_IDENTITY" ]; then
  VALID_IDENTITIES="$(security find-identity -v -p codesigning 2>/dev/null || true)"
  SIGN_IDENTITY="$(printf '%s\n' "$VALID_IDENTITIES" | awk '/^[[:space:]]*[0-9]+\).*Rafi Adityawarman/ {print $2; exit}')"
  if [ -z "$SIGN_IDENTITY" ]; then
    SIGN_IDENTITY="$(printf '%s\n' "$VALID_IDENTITIES" | awk '/^[[:space:]]*[0-9]+\)/ {print $2; exit}')"
  fi
fi
if [ -z "$SIGN_IDENTITY" ]; then
  SIGN_IDENTITY="-"
  echo "Warning: no trusted code-signing identity found; using ad-hoc signature (-)." >&2
fi

codesign --force --sign "$SIGN_IDENTITY" "$APP_DIR"
codesign --verify --deep --strict "$APP_DIR"
echo "Bundled & signed ($SIGN_IDENTITY): $APP_DIR"
