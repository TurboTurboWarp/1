// 組み立てのときに1度だけ使う道具: 実行部 (ttw.wasm) を、前もって機械語にしておく
//   aot ttw.wasm 出力.o [最適化の段]
#include "llvm.h"
#include "translate.h"
#include <llvm/IR/Verifier.h>
#include <llvm/Support/raw_ostream.h>
#include <fstream>
#include <iostream>
#include <iterator>
#include <set>
using namespace llvm;

int main(int argc, char **argv) {
    std::ifstream in(argv[1], std::ios::binary);
    std::vector<uint8_t> bytes((std::istreambuf_iterator<char>(in)), {});
    wasm::Module w(bytes.data(), bytes.size());
    LLVMContext ctx;
    Module m("ttw", ctx);
    auto mc = host_machine(false);
    int level = argc > 3 ? atoi(argv[3]) : 3;
    auto tm = make_target(mc, level);
    m.setTargetTriple(Triple(mc.triple));
    m.setDataLayout(tm->createDataLayout());
    Naming n;
    n.plain = [&](uint32_t i) { return w.funcs[i].imported; };
    n.symbol = [&](uint32_t i) {
        auto &f = w.funcs[i];
        if (f.imported) return f.name.starts_with("math.") ? "ttw_math_" + f.name.substr(5) : "ttw_env_" + f.name.substr(4);
        return f.exported.empty() ? "ttw_i" + std::to_string(i) : "ttw_f_" + f.exported;
    };
    n.visible = [&](uint32_t i) { return w.funcs[i].imported || !w.funcs[i].exported.empty(); };
    Translator t(ctx, w, m, n);
    t.loops = Translator::recursive(w);
    for (uint32_t i = w.imports; i < w.funcs.size(); i++) t.define(i);

    IRBuilder<> b(ctx);
    auto *ptr = PointerType::get(ctx, 0);
    auto *f64 = b.getDoubleTy();
    auto name = [&](const std::string &s) { auto *c = ConstantDataArray::getString(ctx, s); auto *g = new GlobalVariable(m, c->getType(), true, GlobalValue::PrivateLinkage, c, "s"); return g; };
    auto array = [&](const char *sym, std::vector<Constant *> v) {
        auto *a = ArrayType::get(v.empty() ? (Type *)ptr : v[0]->getType(), v.size());
        new GlobalVariable(m, a, true, GlobalValue::ExternalLinkage, ConstantArray::get(a, v), sym);
    };
    // C++ から呼ぶ入口: void (基準番地, 引数と戻り値を入れる double の列)
    auto *row = StructType::get(ctx, {ptr, ptr, ptr});
    std::vector<Constant *> ex;
    // 中身が同じ関数は1つにまとめられ、名前だけが複数あることがある
    for (auto &[exported, i] : w.exports) {
        auto &f = w.funcs[i];
        auto &ty = w.types[f.type];
        bool ok = ty.ret != wasm::I64 && ty.ret != wasm::V128;
        for (auto a : ty.args) ok &= a != wasm::I64 && a != wasm::V128;
        Constant *thunk = ConstantPointerNull::get(ptr);
        if (ok) {
            auto *k = Function::Create(FunctionType::get(b.getVoidTy(), {ptr, ptr}, false), GlobalValue::InternalLinkage, "ttw_x_" + exported, m);
            b.SetInsertPoint(BasicBlock::Create(ctx, "", k));
            std::vector<Value *> a{k->getArg(0)};
            for (size_t j = 0; j < ty.args.size(); j++) {
                Value *v = b.CreateLoad(f64, b.CreateConstGEP1_32(f64, k->getArg(1), j));
                // JS の数 → i32 は、符号付きでも符号無しでも来る
                if (ty.args[j] == wasm::I32) v = b.CreateTrunc(b.CreateIntrinsic(Intrinsic::fptosi_sat, {b.getInt64Ty(), f64}, {v}), b.getInt32Ty());
                else if (ty.args[j] == wasm::F32) v = b.CreateFPTrunc(v, b.getFloatTy());
                a.push_back(v);
            }
            auto *c = b.CreateCall(t.get(i), a);
            c->setCallingConv(CallingConv::Swift); c->addParamAttr(0, Attribute::SwiftSelf);
            if (ty.ret != wasm::VOID) { Value *v = c; if (ty.ret == wasm::I32) v = b.CreateSIToFP(v, f64); else if (ty.ret == wasm::F32) v = b.CreateFPExt(v, f64); b.CreateStore(v, k->getArg(1)); }
            b.CreateRetVoid();
            thunk = k;
        }
        ex.push_back(ConstantStruct::get(row, {name(exported), t.get(i), thunk}));
    }
    array("ttw_exports", ex);
    new GlobalVariable(m, b.getInt32Ty(), true, GlobalValue::ExternalLinkage, b.getInt32(ex.size()), "ttw_export_count");
    std::vector<Constant *> el(w.tableSize, ConstantPointerNull::get(ptr));
    for (auto [i, f] : w.elems) el[i] = t.get(f);
    array("ttw_elems", el);
    new GlobalVariable(m, b.getInt32Ty(), true, GlobalValue::ExternalLinkage, b.getInt32(el.size()), "ttw_elem_count");

    // 作品のコードに展開する関数 (src/library.cpp) のために、中身と、そこから呼ぶ関数の番地を入れておく
    std::set<uint32_t> inner;
    for (auto &[exported, i] : w.exports) if (exported.starts_with("fast_")) { std::vector<uint32_t> l; scan_calls(w.funcs[i], l); for (auto f : l) if (!w.funcs[f].imported && w.funcs[f].exported.empty()) inner.insert(f); }
    std::vector<Constant *> shown;
    for (auto i : inner) shown.push_back(ConstantStruct::get(StructType::get(ctx, {ptr, ptr}), {name("ttw_i" + std::to_string(i)), t.get(i)}));
    array("ttw_inner", shown);
    new GlobalVariable(m, b.getInt32Ty(), true, GlobalValue::ExternalLinkage, b.getInt32(shown.size()), "ttw_inner_count");
    auto code = wasm::code_only(bytes);
    auto *raw = ConstantDataArray::get(ctx, ArrayRef<uint8_t>(code));
    new GlobalVariable(m, raw->getType(), true, GlobalValue::ExternalLinkage, raw, "ttw_code");
    new GlobalVariable(m, b.getInt32Ty(), true, GlobalValue::ExternalLinkage, b.getInt32(code.size()), "ttw_code_size");

    if (verifyModule(m, &errs())) return 1;
    if (getenv("TTW_DUMP")) { std::error_code ec; raw_fd_ostream o(getenv("TTW_DUMP"), ec); m.print(o, nullptr); }
    optimize(m, *tm, level);
    SmallVector<char, 0> obj;
    emit(m, *tm, obj);
    std::ofstream(argv[2], std::ios::binary).write(obj.data(), obj.size());
    return 0;
}
