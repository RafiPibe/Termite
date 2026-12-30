#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT_DIR"

DO_INSTALL=0
DO_DEB=0
for arg in "$@"; do
  case "$arg" in
    --install) DO_INSTALL=1 ;;
    --deb) DO_DEB=1 ;;
    *)
      echo "Usage: $0 [--install] [--deb]" >&2
      exit 1
      ;;
  esac
done

VERSION="$(awk -F'"' '/^version = / { print $2; exit }' "$ROOT_DIR/Cargo.toml")"
ARCH="$(uname -m)"
STAGE_NAME="termite-linux-${ARCH}"
STAGE_DIR="$ROOT_DIR/target/release/${STAGE_NAME}"
TARBALL="$ROOT_DIR/target/release/${STAGE_NAME}.tar.gz"

cargo build --release

rm -rf "$STAGE_DIR"
mkdir -p \
  "$STAGE_DIR/bin" \
  "$STAGE_DIR/share/applications" \
  "$STAGE_DIR/share/icons/hicolor/256x256/apps" \
  "$STAGE_DIR/share/icons/hicolor/scalable/apps"

cp "$ROOT_DIR/target/release/termite" "$STAGE_DIR/bin/termite"
chmod 755 "$STAGE_DIR/bin/termite"
cp "$ROOT_DIR/assets/dev.termite.terminal.desktop" "$STAGE_DIR/share/applications/dev.termite.terminal.desktop"
cp "$ROOT_DIR/assets/termite-icon-256.png" "$STAGE_DIR/share/icons/hicolor/256x256/apps/dev.termite.terminal.png"
cp "$ROOT_DIR/assets/termite-icon.svg" "$STAGE_DIR/share/icons/hicolor/scalable/apps/dev.termite.terminal.svg"

cat > "$STAGE_DIR/install.sh" << 'EOF'
#!/usr/bin/env bash
set -euo pipefail

SRC_DIR="$(cd "$(dirname "$0")" && pwd)"
PREFIX="${HOME}/.local"

mkdir -p \
  "$PREFIX/bin" \
  "$PREFIX/share/applications" \
  "$PREFIX/share/icons/hicolor/256x256/apps" \
  "$PREFIX/share/icons/hicolor/scalable/apps"

install -m 755 "$SRC_DIR/bin/termite" "$PREFIX/bin/termite"
install -m 644 "$SRC_DIR/share/applications/dev.termite.terminal.desktop" "$PREFIX/share/applications/dev.termite.terminal.desktop"
install -m 644 "$SRC_DIR/share/icons/hicolor/256x256/apps/dev.termite.terminal.png" "$PREFIX/share/icons/hicolor/256x256/apps/dev.termite.terminal.png"
install -m 644 "$SRC_DIR/share/icons/hicolor/scalable/apps/dev.termite.terminal.svg" "$PREFIX/share/icons/hicolor/scalable/apps/dev.termite.terminal.svg"

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$PREFIX/share/applications" >/dev/null 2>&1 || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t "$PREFIX/share/icons/hicolor" >/dev/null 2>&1 || true
fi

echo "Installed Termite to $PREFIX"
echo "Make sure $PREFIX/bin is in your PATH."
EOF
chmod 755 "$STAGE_DIR/install.sh"

rm -f "$TARBALL"
tar -C "$ROOT_DIR/target/release" -czf "$TARBALL" "$STAGE_NAME"
echo "Packaged tarball: $TARBALL"

if [ "$DO_INSTALL" -eq 1 ]; then
  bash "$STAGE_DIR/install.sh"
fi

if [ "$DO_DEB" -eq 1 ]; then
  if command -v dpkg-deb >/dev/null 2>&1; then
    case "$ARCH" in
      x86_64) DPKG_ARCH="amd64" ;;
      aarch64|arm64) DPKG_ARCH="arm64" ;;
      *) DPKG_ARCH="$ARCH" ;;
    esac
    DEB_DIR="$ROOT_DIR/target/release/deb-pkg"
    DEB_FILE="$ROOT_DIR/target/release/termite_${VERSION}_${DPKG_ARCH}.deb"
    rm -rf "$DEB_DIR" "$DEB_FILE"
    mkdir -p \
      "$DEB_DIR/DEBIAN" \
      "$DEB_DIR/usr/bin" \
      "$DEB_DIR/usr/share/applications" \
      "$DEB_DIR/usr/share/icons/hicolor/256x256/apps" \
      "$DEB_DIR/usr/share/icons/hicolor/scalable/apps"

    install -m 755 "$ROOT_DIR/target/release/termite" "$DEB_DIR/usr/bin/termite"
    install -m 644 "$ROOT_DIR/assets/dev.termite.terminal.desktop" "$DEB_DIR/usr/share/applications/dev.termite.terminal.desktop"
    install -m 644 "$ROOT_DIR/assets/termite-icon-256.png" "$DEB_DIR/usr/share/icons/hicolor/256x256/apps/dev.termite.terminal.png"
    install -m 644 "$ROOT_DIR/assets/termite-icon.svg" "$DEB_DIR/usr/share/icons/hicolor/scalable/apps/dev.termite.terminal.svg"

    cat > "$DEB_DIR/DEBIAN/control" << EOF
Package: termite-terminal
Version: ${VERSION}
Section: utils
Priority: optional
Architecture: ${DPKG_ARCH}
Depends: libc6, libfontconfig1, libxkbcommon0, libxkbcommon-x11-0, libxcb1, libwayland-client0, libvulkan1
Maintainer: Termite Contributors
Description: Fast GPU-accelerated terminal with command blocks
 Termite groups each command and its output into a block, gives you an
 editor-like prompt, and renders through GPUI on Vulkan.
EOF

    dpkg-deb --build "$DEB_DIR" "$DEB_FILE"
    echo "Packaged deb: $DEB_FILE"
  else
    echo "Warning: dpkg-deb not found; skipping .deb package." >&2
  fi
fi
