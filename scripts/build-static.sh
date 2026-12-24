#!/usr/bin/env bash
# Baut ein vollständig statisch gelinktes Release-Binary (glibc static, crt-static).
# Aufruf innerhalb von nix-shell. Ergebnis: dist/mkv2hevc
set -euo pipefail
cd "$(dirname "$0")/.."
TARGET=x86_64-unknown-linux-gnu
# --target sorgt dafür, dass RUSTFLAGS nicht für Build-Skripte/Proc-Macros gelten
: "${GLIBC_STATIC_LIB:?bitte innerhalb von nix-shell aufrufen}"
RUSTFLAGS="-C target-feature=+crt-static -L native=$GLIBC_STATIC_LIB" cargo build --release --target "$TARGET"
mkdir -p dist
cp "target/$TARGET/release/mkv2hevc" dist/mkv2hevc
strip dist/mkv2hevc
file dist/mkv2hevc
