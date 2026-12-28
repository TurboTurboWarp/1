#!/bin/sh
# dist/ttw.wasm と dist/svg.js を作る
set -e
cd "$(dirname "$0")"
cargo build --release
mkdir -p dist
cp target/wasm32-unknown-unknown/release/ttw.wasm dist/ttw.wasm
[ dist/svg.js -nt tools/build-svg.mjs ] || node tools/build-svg.mjs
