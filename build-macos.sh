#!/usr/bin/env bash
set -euo pipefail

# Build & package Hush (Blood Edition) for macOS Apple Silicon (arm64):
#   - Hush.app bundle with Hush.icns icon, Metal transcribe.cpp v0.6.0, Silero VAD v6.2
#   - Guided Apple Installer: dist/Hush-Installer-<version>-macos-arm64.pkg
#   - Drag-to-Applications:   dist/Hush-<version>-macos-arm64.dmg

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$SCRIPT_DIR"

TARGET_ARCH="arm64"
SIGN_APP_ID="${APPLE_SIGN_APP_IDENTITY:--}"
SIGN_PKG_ID="${APPLE_SIGN_PKG_IDENTITY:-}"

while [[ $# -gt 0 ]]; do
    case "$1" in
        --arch) TARGET_ARCH="$2"; shift 2 ;;
        --sign-app) SIGN_APP_ID="$2"; shift 2 ;;
        --sign-pkg) SIGN_PKG_ID="$2"; shift 2 ;;
        *) echo "Unknown option: $1" >&2; exit 1 ;;
    esac
done

APP_VERSION="$(sed -nE 's/^[[:space:]]*version[[:space:]]*:[[:space:]]*"([^"]+)"/\1/p' package.blood | head -n 1)"
APP_VERSION="${APP_VERSION:-0.2.8}"
echo "==> Building Hush v${APP_VERSION} (Blood Edition) for macOS (${TARGET_ARCH})"

# 1. Stage Silero VAD v6.2 GGUF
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
    echo "Silero VAD v6.2 SHA-256 verification failed!" >&2
    exit 1
fi

# 2. Download & stage transcribe.cpp v0.6.0 macOS arm64 Metal dylibs
TRANSCRIBE_LIB_DIR="third_party/transcribe/transcribe/lib"
TRANSCRIBE_BUNDLE_DIR="third_party/transcribe/transcribe/lib-bundle"
ABS_TRANSCRIBE_LIB="${SCRIPT_DIR}/${TRANSCRIBE_LIB_DIR}"
if [[ ! -f "${TRANSCRIBE_BUNDLE_DIR}/libtranscribe.dylib" ]]; then
    mkdir -p "$TRANSCRIBE_LIB_DIR" "$TRANSCRIBE_BUNDLE_DIR"
    TAR_PATH="/tmp/transcribe-native-0.6.0-macos-arm64-metal.tar.gz"
    if [[ ! -f "$TAR_PATH" ]]; then
        echo "==> Downloading transcribe.cpp v0.6.0 (macOS arm64 Metal)..."
        curl -fsSL "https://github.com/handy-computer/transcribe.cpp/releases/download/v0.6.0/transcribe-native-0.6.0-macos-arm64-metal.tar.gz" -o "$TAR_PATH"
    fi
    RAW_DIR="/tmp/transcribe-macos-extract"
    rm -rf "$RAW_DIR"
    mkdir -p "$RAW_DIR"
    tar -xzf "$TAR_PATH" -C "$RAW_DIR"
    DYLIB_SRC="$(find "$RAW_DIR" -maxdepth 2 -name 'libtranscribe.dylib' -exec dirname {} \; | head -n 1)"
    cp -a "${DYLIB_SRC}"/*.dylib "$TRANSCRIBE_BUNDLE_DIR/"
    cp -a "${DYLIB_SRC}"/*.dylib "$TRANSCRIBE_LIB_DIR/"

    # Rewrite build-time dylib install names to absolute paths so sanitized `blood test` subprocesses load them cleanly
    for dylib in "${ABS_TRANSCRIBE_LIB}"/*.dylib; do
        [[ -f "$dylib" && ! -L "$dylib" ]] || continue
        base="$(basename "$dylib")"
        install_name_tool -id "${ABS_TRANSCRIBE_LIB}/${base}" "$dylib"
        while IFS= read -r dep; do
            dep_name="${dep#@rpath/}"
            if [[ -e "${ABS_TRANSCRIBE_LIB}/${dep_name}" ]]; then
                install_name_tool -change "$dep" "${ABS_TRANSCRIBE_LIB}/${dep_name}" "$dylib"
            fi
        done < <(otool -L "$dylib" | awk 'NR>1 && $1 ~ /^@rpath\// {print $1}')
        codesign --force --sign - "$dylib"
    done
fi

# 2b. Build DPDFNet capture engine & stage verified offline noise suppression assets
NOISE_CACHE="target/dpdf-assets"
NOISE_STAGE="target/dpdf-stage-macos"
mkdir -p "$NOISE_CACHE" "$NOISE_STAGE"
get_noise_asset() {
    local name="$1" url="$2" sha="$3"
    local path="${NOISE_CACHE}/${name}"
    if [[ ! -f "$path" ]] || [[ "$(shasum -a 256 "$path" | awk '{print $1}')" != "$sha" ]]; then
        echo "==> Downloading DPDFNet asset: ${name}..."
        curl -fsSL --retry 3 "$url" -o "${path}.part"
        if [[ "$(shasum -a 256 "${path}.part" | awk '{print $1}')" != "$sha" ]]; then
            rm -f "${path}.part"
            echo "SHA-256 verification failed for ${name}" >&2
            exit 1
        fi
        mv -f "${path}.part" "$path"
    fi
}
DPDF_BASE="https://huggingface.co/Ceva-IP/DPDFNet/resolve/main/onnx"
get_noise_asset "dpdfnet2.onnx" "${DPDF_BASE}/dpdfnet2.onnx" "4f0ee28935b4a32abecc717d745416976565834d839601acf43031094b4dc94c"
get_noise_asset "dpdfnet8.onnx" "${DPDF_BASE}/dpdfnet8.onnx" "899d4f23f3ff86edbffa8c537e4bcbdc49da1b4e84e0ef390611e0604a3b26cb"
get_noise_asset "ort.zip" "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/1.22.0/microsoft.ml.onnxruntime.1.22.0.nupkg" "d571e63a2329baacb713f441e65ad75284de354db6e1ac435fe4bebbb417986a"

ORT_MAC_ARCH="arm64"
if [[ "$TARGET_ARCH" == "x86_64" ]]; then ORT_MAC_ARCH="x64"; fi
unzip -o -j "${NOISE_CACHE}/ort.zip" "runtimes/osx-${ORT_MAC_ARCH}/native/libonnxruntime.dylib" -d "$NOISE_STAGE" >/dev/null
unzip -o -j "${NOISE_CACHE}/ort.zip" "LICENSE" -d "$NOISE_STAGE" >/dev/null
mv -f "${NOISE_STAGE}/LICENSE" "${NOISE_STAGE}/ONNX-LICENSE"
unzip -o -j "${NOISE_CACHE}/ort.zip" "ThirdPartyNotices.txt" -d "$NOISE_STAGE" >/dev/null
cp -f "${NOISE_CACHE}/dpdfnet2.onnx" "${NOISE_CACHE}/dpdfnet8.onnx" "third_party/dpdfnet/LICENSE" "third_party/dpdfnet/NOTICE" "$NOISE_STAGE/"

echo "==> Building DPDFNet noise suppression library (macOS ${TARGET_ARCH})..."
cargo build --manifest-path third_party/dpdfnet/Cargo.toml --target-dir third_party/dpdfnet/target --locked --release --lib -p engine
cp -f "third_party/dpdfnet/target/release/libengine.dylib" "${NOISE_STAGE}/libengine.dylib"
echo "==> Testing DPDFNet capture models on macOS..."
HUSH_TEST_NOISE="${SCRIPT_DIR}/${NOISE_STAGE}" cargo test --manifest-path third_party/dpdfnet/Cargo.toml --target-dir third_party/dpdfnet/target --locked --release --lib -p engine

# 3. Run Blood tests & build release binary
echo "==> Running Blood tests..."
blood test hush

mkdir -p dist
BIN_OUT="dist/hush-macos-${TARGET_ARCH}"
echo "==> Building Hush binary with Blood..."
blood build hush.main.main --release -o "$BIN_OUT"

# 4. Assemble Hush.app bundle
APP_BUNDLE="dist/Hush.app"
rm -rf "$APP_BUNDLE"
mkdir -p \
    "${APP_BUNDLE}/Contents/MacOS/lib" \
    "${APP_BUNDLE}/Contents/Resources/assets"

cp -f "$BIN_OUT" "${APP_BUNDLE}/Contents/MacOS/hush"
chmod 0755 "${APP_BUNDLE}/Contents/MacOS/hush"
cp -a "${TRANSCRIBE_BUNDLE_DIR}"/*.dylib "${APP_BUNDLE}/Contents/MacOS/lib/"

# Point the bundled binary at the bundled dylibs via @executable_path/lib
while IFS= read -r dep; do
    dep_base="$(basename "$dep")"
    install_name_tool -change "$dep" "@executable_path/lib/${dep_base}" "${APP_BUNDLE}/Contents/MacOS/hush"
done < <(otool -L "${APP_BUNDLE}/Contents/MacOS/hush" | awk -v pfx="${ABS_TRANSCRIBE_LIB}/" 'NR>1 && index($1, pfx) == 1 {print $1}')
install_name_tool -add_rpath "@executable_path/lib" "${APP_BUNDLE}/Contents/MacOS/hush" 2>/dev/null || true
install_name_tool -add_rpath "@loader_path/lib" "${APP_BUNDLE}/Contents/MacOS/hush" 2>/dev/null || true
echo "==> Linked libraries in Hush.app:"
otool -L "${APP_BUNDLE}/Contents/MacOS/hush"
cp -a assets/. "${APP_BUNDLE}/Contents/Resources/assets/"
rm -f "${APP_BUNDLE}/Contents/Resources/assets/hush.rc"
mkdir -p "${APP_BUNDLE}/Contents/Resources/noise"
cp -a "${NOISE_STAGE}/." "${APP_BUNDLE}/Contents/Resources/noise/"
codesign --force --sign "$SIGN_APP_ID" "${APP_BUNDLE}/Contents/Resources/noise/libonnxruntime.dylib"
codesign --force --sign "$SIGN_APP_ID" "${APP_BUNDLE}/Contents/Resources/noise/libengine.dylib"
cp -f installer/macos/uninstall.sh "${APP_BUNDLE}/Contents/Resources/uninstall.sh"
chmod 0755 "${APP_BUNDLE}/Contents/Resources/uninstall.sh"
cp -f LICENSE "${APP_BUNDLE}/Contents/Resources/LICENSE"

# Generate Hush.icns from assets/hush-256.png
ICONSET_DIR="dist/Hush.iconset"
rm -rf "$ICONSET_DIR"
mkdir -p "$ICONSET_DIR"
for sz in 16 32 64 128 256; do
    sips -z "$sz" "$sz" assets/hush-256.png --out "${ICONSET_DIR}/icon_${sz}x${sz}.png" >/dev/null
done
cp -f "${ICONSET_DIR}/icon_32x32.png"   "${ICONSET_DIR}/icon_16x16@2x.png"
cp -f "${ICONSET_DIR}/icon_64x64.png"   "${ICONSET_DIR}/icon_32x32@2x.png"
cp -f "${ICONSET_DIR}/icon_256x256.png" "${ICONSET_DIR}/icon_128x128@2x.png"
sips -z 512 512 assets/hush-256.png --out "${ICONSET_DIR}/icon_256x256@2x.png" >/dev/null
sips -z 512 512 assets/hush-256.png --out "${ICONSET_DIR}/icon_512x512.png" >/dev/null
iconutil -c icns "$ICONSET_DIR" -o "${APP_BUNDLE}/Contents/Resources/Hush.icns"
rm -rf "$ICONSET_DIR"

# Render Info.plist
sed "s/@VERSION@/${APP_VERSION}/g" installer/macos/Info.plist.in > "${APP_BUNDLE}/Contents/Info.plist"
printf 'APPL????' > "${APP_BUNDLE}/Contents/PkgInfo"

# Code-sign bundle (ad-hoc by default)
codesign --force --deep --sign "$SIGN_APP_ID" "$APP_BUNDLE"

# 5. Build guided Apple Installer (.pkg)
PKG_WORK="dist/pkg-work"
rm -rf "$PKG_WORK"
mkdir -p "${PKG_WORK}/root/Applications" "${PKG_WORK}/scripts" "${PKG_WORK}/resources"
cp -R "$APP_BUNDLE" "${PKG_WORK}/root/Applications/Hush.app"
cp -f installer/macos/scripts/preinstall "${PKG_WORK}/scripts/preinstall"
cp -f installer/macos/scripts/postinstall "${PKG_WORK}/scripts/postinstall"
chmod 0755 "${PKG_WORK}/scripts/preinstall" "${PKG_WORK}/scripts/postinstall"
cp -a installer/macos/resources/. "${PKG_WORK}/resources/"

COMPONENT_PKG="${PKG_WORK}/Hush-Component.pkg"
pkgbuild \
    --root "${PKG_WORK}/root" \
    --scripts "${PKG_WORK}/scripts" \
    --identifier "com.hush.dictation.pkg" \
    --version "${APP_VERSION}" \
    --install-location "/" \
    "$COMPONENT_PKG"

sed -e "s/@VERSION@/${APP_VERSION}/g" -e "s/@HOST_ARCH@/${TARGET_ARCH}/g" \
    installer/macos/distribution.xml.in > "${PKG_WORK}/distribution.xml"

PKG_OUT="dist/Hush-Installer-${APP_VERSION}-macos-${TARGET_ARCH}.pkg"
if [[ -n "$SIGN_PKG_ID" ]]; then
    productbuild \
        --distribution "${PKG_WORK}/distribution.xml" \
        --resources "${PKG_WORK}/resources" \
        --package-path "${PKG_WORK}" \
        --sign "$SIGN_PKG_ID" \
        "$PKG_OUT"
else
    productbuild \
        --distribution "${PKG_WORK}/distribution.xml" \
        --resources "${PKG_WORK}/resources" \
        --package-path "${PKG_WORK}" \
        "$PKG_OUT"
fi
rm -rf "$PKG_WORK"
echo "==> Created ${PKG_OUT}"

# 6. Build drag-to-Applications .dmg
DMG_OUT="dist/Hush-${APP_VERSION}-macos-${TARGET_ARCH}.dmg"
rm -f "$DMG_OUT"
DMG_STAGE="dist/dmg-stage"
rm -rf "$DMG_STAGE"
mkdir -p "$DMG_STAGE"
cp -R "$APP_BUNDLE" "${DMG_STAGE}/Hush.app"
ln -s /Applications "${DMG_STAGE}/Applications"
hdiutil create -volname "Hush ${APP_VERSION}" -srcfolder "$DMG_STAGE" -ov -format UDZO "$DMG_OUT"
rm -rf "$DMG_STAGE"
echo "==> Created ${DMG_OUT}"
