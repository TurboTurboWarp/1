// wasm → LLVM IR
#pragma once
#include "wasm.h"
#include <llvm/IR/IRBuilder.h>
#include <llvm/IR/LLVMContext.h>
#include <llvm/IR/Module.h>
#include <functional>
#include <set>

/// 関数の番号 → 記号の名前。実体の無い関数 (輸入したもの) も、これで外の記号に結び付ける
struct Naming {
    std::function<std::string(uint32_t)> symbol;
    /// C の呼び出し規約で呼ぶ関数か (実行部でなく C++ で書いたもの)
    std::function<bool(uint32_t)> plain;
    /// 外から見える関数か
    std::function<bool(uint32_t)> visible;
    /// 大域変数の番地が前もって分かっていれば、それを埋め込む (実行時の生成)
    std::function<void *(const char *)> address = nullptr;
};

/// f が直に呼ぶ関数
void scan_calls(const wasm::Func &f, std::vector<uint32_t> &out);
/// 呼び出しの関係から、入れ子に戻って来得るものを選ぶ
std::vector<bool> cycles(const std::vector<std::vector<uint32_t>> &calls);

/// 線形メモリの基準番地は、全ての関数が swiftself の引数として受け取る。arm64 では x20、x64 では r13 に居続けるので、呼び出しのたびに渡し直さずに済む
class Translator {
public:
    Translator(llvm::LLVMContext &ctx, const wasm::Module &wasm, llvm::Module &out, Naming naming);
    llvm::Function *get(uint32_t f);
    void define(uint32_t f);
    /// 入れ子に戻って来得る関数 (スタックがあふれていないかを入口で確かめる)
    static std::vector<bool> recursive(const wasm::Module &m);
    std::vector<bool> loops;
    /// 作品のコードか。数 (f64/i64) と、整数 (i32) や文字は、違う場所にあると分かっている
    bool program = false;
    /// あれば、全ての読み書きに付ける場所の種類
    llvm::MDNode *tag = nullptr;
private:
    friend struct Body;
    llvm::LLVMContext &C;
    const wasm::Module &W;
    llvm::Module &M;
    Naming N;
    std::vector<llvm::Function *> fns;
    llvm::Type *ty(wasm::Ty t);
    llvm::FunctionType *type(const wasm::Type &t, bool plain);
    llvm::Constant *global(const char *name, llvm::Type *t);
};
