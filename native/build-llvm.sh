#!/bin/sh
# 同梱する LLVM を、要るものだけに絞って作る (この機械の CPU 向けの生成だけ。外部のライブラリには頼らない)
#   native/build-llvm.sh 置き場所    → 置き場所/build に出来る (インストールはせず、そのまま使う)。初回は数分かかる
set -e
VERSION=23.1.5
SHA=fb50b1eac93ddeb3aa8dab4cfe324dff74f4a9c2bdee6160c9e36188f8d06a6e
DIR=$1
[ -f "$DIR/built" ] && exit 0
mkdir -p "$DIR"
TAR=$DIR/llvm-$VERSION.tar.xz
[ -f "$TAR" ] || { curl -fL --retry 3 -o "$TAR.part" "https://github.com/llvm/llvm-project/releases/download/llvmorg-$VERSION/llvm-project-$VERSION.src.tar.xz"; mv "$TAR.part" "$TAR"; }
echo "$SHA  $TAR" | shasum -a 256 -c - >/dev/null
SRC=$DIR/llvm-project-$VERSION.src
[ -d "$SRC/libc" ] || tar -xf "$TAR" -C "$DIR" "llvm-project-$VERSION.src/llvm" "llvm-project-$VERSION.src/cmake" "llvm-project-$VERSION.src/third-party" "llvm-project-$VERSION.src/libc"
case $(uname -m) in arm64|aarch64) TARGET=AArch64;; *) TARGET=X86;; esac
cmake -G Ninja -S "$SRC/llvm" -B "$DIR/build" \
    -DCMAKE_BUILD_TYPE=Release -DCMAKE_OSX_DEPLOYMENT_TARGET=12.0 \
    -DCMAKE_POSITION_INDEPENDENT_CODE=ON -DCMAKE_CXX_VISIBILITY_PRESET=hidden -DCMAKE_C_VISIBILITY_PRESET=hidden \
    -DLLVM_TARGETS_TO_BUILD=$TARGET -DLLVM_ENABLE_PROJECTS= \
    -DLLVM_ENABLE_ZLIB=OFF -DLLVM_ENABLE_ZSTD=OFF -DLLVM_ENABLE_LIBXML2=OFF -DLLVM_ENABLE_LIBEDIT=OFF -DLLVM_ENABLE_LIBPFM=OFF -DLLVM_ENABLE_CURL=OFF -DLLVM_ENABLE_HTTPLIB=OFF -DLLVM_ENABLE_FFI=OFF -DLLVM_ENABLE_Z3_SOLVER=OFF \
    -DLLVM_ENABLE_ASSERTIONS=OFF -DLLVM_ENABLE_BACKTRACES=OFF -DLLVM_ENABLE_CRASH_OVERRIDES=OFF -DLLVM_ENABLE_PLUGINS=OFF -DLLVM_ENABLE_BINDINGS=OFF \
    -DLLVM_BUILD_TOOLS=OFF -DLLVM_BUILD_UTILS=OFF -DLLVM_INCLUDE_TESTS=OFF -DLLVM_INCLUDE_BENCHMARKS=OFF -DLLVM_INCLUDE_EXAMPLES=OFF -DLLVM_INCLUDE_DOCS=OFF
cmake --build "$DIR/build" --target LLVMPasses LLVM${TARGET}CodeGen LLVMRuntimeDyld LLVMTargetParser
touch "$DIR/built"
