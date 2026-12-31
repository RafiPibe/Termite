#!/usr/bin/env bash
set -euo pipefail

export PATH="$HOME/.cargo/bin:$PATH"
ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
APP_DIR="$ROOT_DIR/target/release/Termite.app"
CONTENTS_DIR="$APP_DIR/Contents"
MACOS_DIR="$CONTENTS_DIR/MacOS"
RESOURCES_DIR="$CONTENTS_DIR/Resources"

DO_INSTALL=0
for arg in "$@"; do
  case "$arg" in
    --install) DO_INSTALL=1 ;;
    *)
      echo "Usage: $0 [--install]" >&2
      exit 1
      ;;
  esac
done

cd "$ROOT_DIR"

VERSION="$(awk -F'"' '/^version = / { print $2; exit }' "$ROOT_DIR/Cargo.toml")"

# Precompile Metal shaders using full Xcode if available for fastest launch.
if [ -d "/Applications/Xcode.app/Contents/Developer" ] && DEVELOPER_DIR="/Applications/Xcode.app/Contents/Developer" xcrun -f metal >/dev/null 2>&1; then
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

cat > "$CONTENTS_DIR/Info.plist" << PLIST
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
    <string>${VERSION}</string>
    <key>CFBundleVersion</key>
    <string>${VERSION}</string>
    <key>LSApplicationCategoryType</key>
    <string>public.app-category.developer-tools</string>
    <key>LSMinimumSystemVersion</key>
    <string>12.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>CFBundleDocumentTypes</key>
    <array>
        <dict>
            <key>CFBundleTypeName</key>
            <string>Folder</string>
            <key>CFBundleTypeRole</key>
            <string>Viewer</string>
            <key>LSHandlerRank</key>
            <string>Alternate</string>
            <key>LSItemContentTypes</key>
            <array>
                <string>public.folder</string>
            </array>
        </dict>
        <dict>
            <key>CFBundleTypeName</key>
            <string>Shell Script</string>
            <key>CFBundleTypeRole</key>
            <string>Shell</string>
            <key>LSHandlerRank</key>
            <string>Alternate</string>
            <key>CFBundleTypeExtensions</key>
            <array>
                <string>command</string>
                <string>sh</string>
                <string>zsh</string>
                <string>bash</string>
                <string>fish</string>
                <string>tool</string>
            </array>
            <key>LSItemContentTypes</key>
            <array>
                <string>com.apple.terminal.shell-script</string>
                <string>public.shell-script</string>
                <string>public.unix-executable</string>
            </array>
        </dict>
    </array>
</dict>
</plist>
PLIST

SIGN_IDENTITY="${TERMITE_SIGN_IDENTITY:-}"
if [ -z "$SIGN_IDENTITY" ]; then
  VALID_IDENTITIES="$(security find-identity -v -p codesigning 2>/dev/null || true)"
  SIGN_IDENTITY="$(printf '%s\n' "$VALID_IDENTITIES" | awk '/^[[:space:]]*[0-9]+\)/ {print $2; exit}')"
fi
if [ -z "$SIGN_IDENTITY" ]; then
  SIGN_IDENTITY="-"
  echo "Warning: no trusted code-signing identity found; using ad-hoc signature (-)." >&2
fi

codesign --force --sign "$SIGN_IDENTITY" "$APP_DIR"
codesign --verify --deep --strict "$APP_DIR"
echo "Bundled & signed ($SIGN_IDENTITY): $APP_DIR"

if [ "$DO_INSTALL" -eq 1 ]; then
  DEST_APP="/Applications/Termite.app"
  rm -rf "$DEST_APP"
  cp -R "$APP_DIR" "$DEST_APP"
  /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$DEST_APP" || true
  mkdir -p "$HOME/.local/bin"
  ln -sf "$DEST_APP/Contents/MacOS/termite" "$HOME/.local/bin/termite"
  echo "Installed: $DEST_APP and $HOME/.local/bin/termite"
fi
