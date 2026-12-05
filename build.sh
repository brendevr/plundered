#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")"

LINUX_TARGET=x86_64-unknown-linux-gnu
WINDOWS_TARGET=x86_64-pc-windows-gnu
OUTPUT_DIRECTORY=dist

for required in cargo rustup x86_64-w64-mingw32-gcc x86_64-w64-mingw32-windres; do
    if ! command -v "$required" >/dev/null; then
        echo "Missing $required" >&2
        exit 1
    fi
done

rustup target add "$LINUX_TARGET" "$WINDOWS_TARGET"

echo "Building for Linux..."
cargo build --release --target "$LINUX_TARGET"

echo "Building for Windows..."
cargo build --release --target "$WINDOWS_TARGET"

mkdir -p "$OUTPUT_DIRECTORY"
cp "target/$LINUX_TARGET/release/plundered" "$OUTPUT_DIRECTORY/plundered-linux-x86_64"
cp "target/$WINDOWS_TARGET/release/plundered.exe" "$OUTPUT_DIRECTORY/plundered-windows-x86_64.exe"

echo "Done:"
ls -lh "$OUTPUT_DIRECTORY"
