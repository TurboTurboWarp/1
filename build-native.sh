#!/bin/sh
# デスクトップ用の native 版を dist/native/<platform>-<arch>/ に作る。要るもの: Rust (wasm32-unknown-unknown), cmake, ninja, C++20 のコンパイラ
# 初回は LLVM の取得とビルドに数分かかる (target/llvm に残り、次からは要らない)。LLVM_DIR に、自分で用意した LLVM の
# lib/cmake/llvm を渡せば省ける。実行部は web 版 (dist/ttw.wasm) とは別に、native 版だけの速い道 (src/fast.rs) と
# 生成器に渡す表 (src/native.rs) を足して作る。src/ を変えたら、./build.sh と合わせて必ずやり直すこと
set -e
cd "$(dirname "$0")"
case $(uname -s) in Darwin) os=darwin;; Linux) os=linux;; *) os=win32;; esac
case $(uname -m) in arm64|aarch64) arch=arm64;; *) arch=x64;; esac
out=dist/native/$os-$arch
if [ -z "$LLVM_DIR" ]; then native/build-llvm.sh "$PWD/target/llvm"; LLVM_DIR=$PWD/target/llvm/build/lib/cmake/llvm; fi
cargo build --release --features native --target-dir target/native-wasm
wasm=$PWD/target/native-wasm/wasm32-unknown-unknown/release/ttw.wasm
cmake -G Ninja -S native -B target/native/build -DCMAKE_BUILD_TYPE=Release -DLLVM_DIR="$LLVM_DIR" -DTTW_WASM="$wasm" >/dev/null
cmake --build target/native/build --target ttw
mkdir -p "$out"
cp target/native/build/ttw.node "$out/ttw.node"
cp "$wasm" "$out/ttw.wasm"
# ライセンス: 同梱しているもの
cat native/third_party/llvm-libc/LICENSE.TXT > "$out/LICENSE.LLVM.txt"
if [ $os = darwin ]; then strip -x "$out/ttw.node"; codesign -f -s - "$out/ttw.node" 2>/dev/null; else strip --strip-unneeded "$out/ttw.node" 2>/dev/null || true; fi
ls -la "$out"
