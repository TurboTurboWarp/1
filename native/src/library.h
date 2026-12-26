// 実行部のうち、作品のコードの中へ展開する関数 (src/fast.rs の fast_*)。組み立てのときに、中身 (wasm) を ttw.node に入れておく
#pragma once
#include "wasm.h"
#include <llvm/IR/Module.h>

/// 展開できる形で持っていれば、その大きさ (wasm のバイト数)
uint32_t in_library(const std::string &name);
/// m が呼んでいる fast_* の中身を入れる。別々のファイルには残らず、必ず呼び出し側に展開される
void add_library(llvm::Module &m);
