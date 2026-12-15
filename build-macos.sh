#!/usr/bin/env bash
set -euo pipefail

# Build & package Hush for macOS:
#   - Hush.app bundle (with .icns icon, Silero VAD v6.2, Metal/CPU transcribe.cpp)
#   - Guided Apple Installer .pkg (pkgbuild + productbuild — macOS equivalent to Inno Setup)
#   - Drag-to-Applications .dmg (create-dmg with hdiutil fallback)
#
# Usage:
#   ./build-macos.sh [--arch arm64|x86_64] [--check] [--skip-dmg] [--sign-app ID] [--sign-pkg ID]

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$SCRIPT_DIR"

HOST_ARCH="$(uname -m)"
TARGET_ARCH="$HOST_ARCH"
CHECK_ONLY=false
SKIP_DMG=false
SIGN_APP_ID="${APPLE_SIGN_APP_IDENTITY:--}"
SIGN_PKG_ID="${APPLE_SIGN_PKG_IDENTITY:-}"

while [[ $# -gt 0 ]]; do
    case "$1" in
        --arch)
            TARGET_ARCH="$2"
            shift 2
            ;;
        --check)
            CHECK_ONLY=true
            shift
            ;;
        --skip-dmg)
            SKIP_DMG=true
            shift
            ;;
        --sign-app)
            SIGN_APP_ID="$2"
            shift 2
            ;;
        --sign-pkg)
            SIGN_PKG_ID="$2"
            shift 2
            ;;
        *)
            echo "Unknown option: $1" >&2
            exit 1
            ;;
    esac
done

case "$TARGET_ARCH" in
    arm64|aarch64)
        TARGET_ARCH="arm64"
        RUST_TARGET="aarch64-apple-darwin"
        CARGO_FEATURES="metal"
        ;;
    x86_64|amd64)
        TARGET_ARCH="x86_64"
        RUST_TARGET="x86_64-apple-darwin"
        CARGO_FEATURES=""
        ;;
    *)
        echo "Unsupported macOS arch: $TARGET_ARCH (expected arm64 or x86_64)" >&2
        exit 1
        ;;
esac

APP_VERSION="$(sed -nE 's/^version[[:space:]]*=[[:space:]]*"([^"]+)"/\1/p' Cargo.toml | head -n 1)"
APP_VERSION="${APP_VERSION:-0.2.3}"

echo "==> Building Hush v${APP_VERSION} for macOS (${TARGET_ARCH} / ${RUST_TARGET})"

# 1. Build Coss UI frontend
echo "==> Building frontend..."
(
    cd frontend
    if [[ ! -d node_modules ]]; then
        npm ci --no-audit --no-fund 2>/dev/null || npm install --no-audit --no-fund
    fi
    npm run build
)

# 2. Download & verify Silero VAD v6.2 GGUF
VAD_DIR="assets/models"
VAD_PATH="${VAD_DIR}/silero-vad-v6.2-F32.gguf"
VAD_SHA="0d871a800c420fdd5d1b17a3aea4296d1c39608f0ff4a9295eb76457eb1c88e6"
mkdir -p "$VAD_DIR"
if [[ ! -f "$VAD_PATH" ]]; then
    echo "==> Downloading Silero VAD v6.2 GGUF..."
    curl -fsSL "https://huggingface.co/handy-computer/silero-vad-v6.2-gguf/resolve/main/silero-vad-v6.2-F32.gguf" -o "$VAD_PATH"
fi
ACTUAL_VAD_SHA="$(shasum -a 256 "$VAD_PATH" | awk '{print $1}')"
if [[ "$ACTUAL_VAD_SHA" != "$VAD_SHA" ]]; then
    rm -f "$VAD_PATH"
    echo "Silero VAD v6.2 SHA-256 verification failed! Expected ${VAD_SHA}, got ${ACTUAL_VAD_SHA}" >&2
    exit 1
fi

# 3. Build Rust binary (statically links transcribe.cpp + Metal shaders on arm64)
CARGO_ARGS=(--target "$RUST_TARGET")
if [[ -n "$CARGO_FEATURES" ]]; then
    CARGO_ARGS+=(--features "$CARGO_FEATURES")
fi

if [[ "$CHECK_ONLY" == "true" ]]; then
    cargo check "${CARGO_ARGS[@]}"
    echo "Check completed cleanly."
    exit 0
fi

echo "==> Compiling stripped hush-cleanup worker (${TARGET_ARCH})..."
LLAMA_COMMIT="4c1a0af40d88c7fbb3b15c85bf2e8016d1d5b64c"
LLAMA_DIR="target/native"
LLAMA_TAR="${LLAMA_DIR}/llama-${LLAMA_COMMIT}.tar.gz"
LLAMA_SRC="${LLAMA_DIR}/llama.cpp-${LLAMA_COMMIT}"
mkdir -p "$LLAMA_DIR"
if [[ ! -d "$LLAMA_SRC" ]]; then
    if [[ ! -f "$LLAMA_TAR" ]]; then
        curl -fsSL "https://github.com/ggml-org/llama.cpp/archive/${LLAMA_COMMIT}.tar.gz" -o "$LLAMA_TAR"
    fi
    tar -xzf "$LLAMA_TAR" -C "$LLAMA_DIR"
fi
CLEANUP_BUILD="target/native/cleanup-macos-${TARGET_ARCH}"
cmake -S native/hush-cleanup -B "$CLEANUP_BUILD" \
    -DCMAKE_BUILD_TYPE=Release \
    "-DCMAKE_OSX_ARCHITECTURES=${TARGET_ARCH}" \
    "-DLLAMA_SRC_DIR=${SCRIPT_DIR}/${LLAMA_SRC}"
cmake --build "$CLEANUP_BUILD" --parallel "$(sysctl -n hw.ncpu 2>/dev/null || echo 4)"
CLEANUP_BIN="${CLEANUP_BUILD}/hush-cleanup"

echo "==> Compiling Rust release binary (${RUST_TARGET})..."
cargo build --release "${CARGO_ARGS[@]}" -p hush
BIN_PATH="target/${RUST_TARGET}/release/hush"
if [[ ! -f "$BIN_PATH" ]]; then
    echo "Expected compiled binary not found: $BIN_PATH" >&2
    exit 1
fi

# 4. Generate macOS Hush.icns icon from assets/hush-256.png
ICON_WORK="target/macos-icon"
ICONSET_DIR="${ICON_WORK}/Hush.iconset"
ICNS_PATH="${ICON_WORK}/Hush.icns"
rm -rf "$ICON_WORK"
mkdir -p "$ICONSET_DIR"

SRC_PNG="assets/hush-256.png"
for SIZE in 16 32 128 256; do
    sips -z "$SIZE" "$SIZE" "$SRC_PNG" --out "${ICONSET_DIR}/icon_${SIZE}x${SIZE}.png" >/dev/null
    RETINA=$((SIZE * 2))
    sips -z "$RETINA" "$RETINA" "$SRC_PNG" --out "${ICONSET_DIR}/icon_${SIZE}x${SIZE}@2x.png" >/dev/null
done
sips -z 512 512 "$SRC_PNG" --out "${ICONSET_DIR}/icon_512x512.png" >/dev/null
sips -z 1024 1024 "$SRC_PNG" --out "${ICONSET_DIR}/icon_512x512@2x.png" >/dev/null
iconutil -c icns "$ICONSET_DIR" -o "$ICNS_PATH"

# 5. Assemble Hush.app bundle
DIST_DIR="dist"
APP_BUNDLE="${DIST_DIR}/Hush.app"
rm -rf "$APP_BUNDLE"
mkdir -p \
    "${APP_BUNDLE}/Contents/MacOS" \
    "${APP_BUNDLE}/Contents/Resources/models" \
    "${APP_BUNDLE}/Contents/Frameworks"

cp "$BIN_PATH" "${APP_BUNDLE}/Contents/MacOS/hush"
chmod +x "${APP_BUNDLE}/Contents/MacOS/hush"
cp "$CLEANUP_BIN" "${APP_BUNDLE}/Contents/Resources/hush-cleanup"
chmod +x "${APP_BUNDLE}/Contents/Resources/hush-cleanup"
cp "$ICNS_PATH" "${APP_BUNDLE}/Contents/Resources/Hush.icns"
cp "$VAD_PATH" "${APP_BUNDLE}/Contents/Resources/models/silero-vad-v6.2-F32.gguf"
cp "installer/macos/uninstall.sh" "${APP_BUNDLE}/Contents/Resources/uninstall.sh"
chmod +x "${APP_BUNDLE}/Contents/Resources/uninstall.sh"
cp "LICENSE" "${APP_BUNDLE}/Contents/Resources/LICENSE.txt"

sed -e "s|@VERSION@|${APP_VERSION}|g" \
    "installer/macos/Info.plist.in" > "${APP_BUNDLE}/Contents/Info.plist"

# Sign .app bundle (ad-hoc by default, or Developer ID if --sign-app was supplied)
echo "==> Signing Hush.app (${SIGN_APP_ID})..."
codesign --force --deep --sign "$SIGN_APP_ID" "${APP_BUNDLE}"

# 6. Build Apple Installer .pkg via pkgbuild + productbuild (guided wizard)
PKG_WORK="target/macos-pkg"
rm -rf "$PKG_WORK"
mkdir -p "${PKG_WORK}/root/Applications" "${PKG_WORK}/scripts" "${PKG_WORK}/resources"

cp -R "${APP_BUNDLE}" "${PKG_WORK}/root/Applications/Hush.app"
cp "installer/macos/scripts/preinstall" "${PKG_WORK}/scripts/preinstall"
cp "installer/macos/scripts/postinstall" "${PKG_WORK}/scripts/postinstall"
chmod +x "${PKG_WORK}/scripts/preinstall" "${PKG_WORK}/scripts/postinstall"
cp -R installer/macos/resources/* "${PKG_WORK}/resources/"

COMPONENT_PKG="${PKG_WORK}/Hush-Component.pkg"
echo "==> Building component package (pkgbuild)..."
pkgbuild \
    --root "${PKG_WORK}/root" \
    --scripts "${PKG_WORK}/scripts" \
    --identifier "com.hush.dictation.pkg" \
    --version "${APP_VERSION}" \
    --install-location "/" \
    "${COMPONENT_PKG}"

DIST_XML="${PKG_WORK}/distribution.xml"
sed -e "s|@VERSION@|${APP_VERSION}|g" \
    -e "s|@HOST_ARCH@|${TARGET_ARCH}|g" \
    "installer/macos/distribution.xml.in" > "${DIST_XML}"

FINAL_PKG="${DIST_DIR}/Hush-Installer-${APP_VERSION}-macos-${TARGET_ARCH}.pkg"
rm -f "${FINAL_PKG}"

echo "==> Building guided installer package (productbuild)..."
PRODUCTBUILD_ARGS=(
    --distribution "${DIST_XML}"
    --package-path "${PKG_WORK}"
    --resources "${PKG_WORK}/resources"
)
if [[ -n "${SIGN_PKG_ID}" ]]; then
    PRODUCTBUILD_ARGS+=(--sign "${SIGN_PKG_ID}")
fi
productbuild "${PRODUCTBUILD_ARGS[@]}" "${FINAL_PKG}"

# 7. Build drag-to-Applications .dmg (industry norm for consumer macOS distribution)
FINAL_DMG="${DIST_DIR}/Hush-${APP_VERSION}-macos-${TARGET_ARCH}.dmg"
if [[ "$SKIP_DMG" != "true" ]]; then
    rm -f "${FINAL_DMG}"
    if command -v create-dmg >/dev/null 2>&1; then
        echo "==> Building styled DMG (create-dmg)..."
        create-dmg \
            --volname "Hush ${APP_VERSION}" \
            --volicon "${ICNS_PATH}" \
            --window-pos 200 120 \
            --window-size 600 400 \
            --icon-size 100 \
            --icon "Hush.app" 160 190 \
            --hide-extension "Hush.app" \
            --app-drop-link 440 190 \
            --no-internet-enable \
            "${FINAL_DMG}" \
            "${APP_BUNDLE}" || true
    fi
    if [[ ! -f "${FINAL_DMG}" ]]; then
        echo "==> Building DMG (hdiutil fallback)..."
        DMG_STAGE="${PKG_WORK}/dmg-stage"
        rm -rf "${DMG_STAGE}"
        mkdir -p "${DMG_STAGE}"
        cp -R "${APP_BUNDLE}" "${DMG_STAGE}/Hush.app"
        ln -s /Applications "${DMG_STAGE}/Applications"
        hdiutil create -volname "Hush ${APP_VERSION}" -srcfolder "${DMG_STAGE}" -ov -format UDZO "${FINAL_DMG}"
    fi
fi

echo ""
echo "macOS build complete:"
echo "  App Bundle : ${APP_BUNDLE}"
echo "  Installer  : ${FINAL_PKG}"
if [[ -f "${FINAL_DMG}" ]]; then
    echo "  Disk Image : ${FINAL_DMG}"
fi
