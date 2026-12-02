#!/bin/sh
set -eu

usage() {
    cat <<'EOF'
usage: swift/Scripts/build.sh

Build Swift bindings and the aarch64-apple-darwin XCFramework, run the
Swift package tests, and run the cancellation check.
EOF
}

if [ "$#" -eq 1 ] && { [ "$1" = "-h" ] || [ "$1" = "--help" ]; }; then
    usage
    exit 0
fi
if [ "$#" -ne 0 ]; then
    usage >&2
    exit 1
fi

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
TARGET="$ROOT/target"
TRIPLE="aarch64-apple-darwin"
RELEASE="$TARGET/$TRIPLE/release"
GENERATED="$TARGET/swift-generated"
HEADERS="$TARGET/swift-headers"
ARTIFACTS="$ROOT/swift/Artifacts"
XCFRAMEWORK="$ARTIFACTS/AvdkitFFI.xcframework"
LIBRARY="$RELEASE/libavdkit_ffi.a"
DYLIB="$RELEASE/libavdkit_ffi.dylib"
GENERATOR="$TARGET/release/swift-bindgen"

# shellcheck source=_xcode.sh
. "$ROOT/swift/Scripts/_xcode.sh"

cd "$ROOT"
export CARGO_TARGET_DIR="$TARGET"
cargo build --manifest-path "$ROOT/swift/Bindgen/Cargo.toml" --release --locked
cargo build -p avdkit-ffi --release --target "$TRIPLE" --lib --locked

rm -rf "$GENERATED" "$HEADERS" "$XCFRAMEWORK"
mkdir -p "$GENERATED" "$HEADERS" "$ARTIFACTS"

CARGO_NET_OFFLINE=true "$GENERATOR" generate \
    --library \
    --metadata-no-deps \
    --crate avdkit_ffi \
    --language swift \
    --config "$ROOT/crates/ffi/uniffi.toml" \
    --out-dir "$GENERATED" \
    "$DYLIB"

cp "$GENERATED/AvdkitBindings.swift" \
    "$ROOT/swift/Sources/Avdkit/Generated.swift"
cp "$GENERATED/AvdkitFFI.h" "$HEADERS/"
cp "$GENERATED/AvdkitFFI.modulemap" "$HEADERS/module.modulemap"

xcrun strip -S -x "$LIBRARY"
xcodebuild -create-xcframework \
    -library "$LIBRARY" \
    -headers "$HEADERS" \
    -output "$XCFRAMEWORK"

ARCHS=$(xcrun lipo -archs "$LIBRARY")
if [ "$ARCHS" != "arm64" ]; then
    echo "expected arm64-only library, found: $ARCHS" >&2
    exit 1
fi

swift test --package-path "$ROOT/swift"

xcrun swiftc \
    -swift-version 6 \
    -strict-concurrency=complete \
    -warnings-as-errors \
    -parse-as-library \
    "$GENERATED/AvdkitBindings.swift" \
    "$ROOT/swift/Sources/Avdkit/Operation+AsyncSequence.swift" \
    "$ROOT/swift/Validation/CancellationValidation.swift" \
    -Xcc "-fmodule-map-file=$GENERATED/AvdkitFFI.modulemap" \
    -I "$GENERATED" \
    "$LIBRARY" \
    -Xlinker -dead_strip \
    -o "$TARGET/avdkit-cancellation-validation"

"$TARGET/avdkit-cancellation-validation"
