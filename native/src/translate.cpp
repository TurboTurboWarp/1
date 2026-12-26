#include "translate.h"
#include <llvm/IR/Intrinsics.h>
#include <llvm/IR/MDBuilder.h>
#include <llvm/TargetParser/Triple.h>
using namespace llvm;
using wasm::Reader;

Translator::Translator(LLVMContext &ctx, const wasm::Module &w, Module &out, Naming naming) : C(ctx), W(w), M(out), N(std::move(naming)), fns(w.funcs.size()) {}

Type *Translator::ty(wasm::Ty t) {
    switch (t) {
    case wasm::I32: return Type::getInt32Ty(C);
    case wasm::I64: return Type::getInt64Ty(C);
    case wasm::F32: return Type::getFloatTy(C);
    case wasm::F64: return Type::getDoubleTy(C);
    case wasm::V128: return FixedVectorType::get(Type::getInt64Ty(C), 2);
    default: return Type::getVoidTy(C);
    }
}
FunctionType *Translator::type(const wasm::Type &t, bool plain) {
    std::vector<Type *> a;
    if (!plain) a.push_back(PointerType::get(C, 0));
    for (auto x : t.args) a.push_back(ty(x));
    return FunctionType::get(ty(t.ret), a, false);
}
Constant *Translator::global(const char *name, Type *t) {
    if (N.address) return ConstantExpr::getIntToPtr(ConstantInt::get(Type::getInt64Ty(C), uint64_t(N.address(name))), PointerType::get(C, 0));
    if (auto *g = M.getGlobalVariable(name)) return g;
    auto *g = new GlobalVariable(M, t, false, GlobalValue::ExternalLinkage, nullptr, name);
    g->setVisibility(GlobalValue::HiddenVisibility);
    g->setDSOLocal(true);
    return g;
}
Function *Translator::get(uint32_t i) {
    if (fns[i]) return fns[i];
    if (auto *f = M.getFunction(N.symbol(i))) return fns[i] = f;
    bool plain = N.plain(i);
    auto *f = Function::Create(type(W.types[W.funcs[i].type], plain), GlobalValue::ExternalLinkage, N.symbol(i), M);
    f->setDSOLocal(true);
    f->addFnAttr(Attribute::NoUnwind);
    if (!plain) {
        f->setCallingConv(CallingConv::Swift);
        f->addParamAttr(0, Attribute::SwiftSelf);
        f->addParamAttr(0, Attribute::NoAlias);
        f->addParamAttr(0, Attribute::NoUndef);
        f->addParamAttr(0, Attribute::NonNull);
    }
    return fns[i] = f;
}

std::vector<bool> Translator::recursive(const wasm::Module &m) {
    // 直接の呼び出しだけを見る
    std::vector<std::vector<uint32_t>> calls(m.funcs.size());
    for (size_t i = m.imports; i < calls.size(); i++) {
        scan_calls(m.funcs[i], calls[i]);
    }
    return cycles(calls);
}
std::vector<bool> cycles(const std::vector<std::vector<uint32_t>> &calls) {
    // 強連結成分 (Tarjan)
    size_t n = calls.size();
    std::vector<bool> out(n);
    std::vector<int> idx(n, -1), low(n);
    std::vector<char> on(n);
    std::vector<uint32_t> st;
    int next = 0;
    struct F { uint32_t v; size_t k; };
    for (size_t s = 0; s < n; s++) {
        if (idx[s] >= 0) continue;
        std::vector<F> work{{uint32_t(s), 0}};
        while (!work.empty()) {
            auto &[v, k] = work.back();
            if (k == 0) { idx[v] = low[v] = next++; st.push_back(v); on[v] = 1; }
            bool down = false;
            while (k < calls[v].size()) {
                uint32_t w = calls[v][k++];
                if (w == v) out[v] = true;
                if (idx[w] < 0) { work.push_back({w, 0}); down = true; break; }
                if (on[w]) low[v] = std::min(low[v], idx[w]);
            }
            if (down) continue;
            uint32_t x = v;
            if (low[x] == idx[x]) {
                size_t c = 0;
                uint32_t w;
                size_t top = st.size();
                do { w = st[--top]; c++; } while (w != x);
                for (size_t j = top; j < st.size(); j++) { on[st[j]] = 0; if (c > 1) out[st[j]] = true; }
                st.resize(top);
            }
            work.pop_back();
            if (!work.empty()) low[work.back().v] = std::min(low[work.back().v], low[x]);
        }
    }
    return out;
}

/// 命令を1つ読み飛ばす。call なら相手の番号を返す
static int64_t skip(Reader &r) {
    uint8_t o = r.u8();
    switch (o) {
    case 0x02: case 0x03: case 0x04: r.sleb(); break;
    case 0x0C: case 0x0D: r.leb(); break;
    case 0x0E: for (size_t n = r.leb() + 1; n--;) r.leb(); break;
    case 0x10: return r.leb();
    case 0x11: r.leb(); r.leb(); break;
    case 0x1C: for (size_t n = r.leb(); n--;) r.u8(); break;
    case 0x20: case 0x21: case 0x22: case 0x23: case 0x24: r.leb(); break;
    case 0x3F: case 0x40: r.u8(); break;
    case 0x41: case 0x42: r.sleb(); break;
    case 0x43: r.p += 4; break;
    case 0x44: r.p += 8; break;
    case 0xFC: { auto s = r.leb(); if (s == 8) { r.leb(); r.u8(); } else if (s == 10) r.p += 2; else if (s == 11) r.p++; else if (s == 9) r.leb(); break; }
    case 0xFD: {
        auto s = r.leb();
        if (s <= 11 || s == 92 || s == 93) { r.leb(); r.leb(); }
        else if (s == 12 || s == 13) r.p += 16;
        else if (s >= 21 && s <= 34) r.p++;
        else if (s >= 84 && s <= 91) { r.leb(); r.leb(); r.p++; }
        break;
    }
    default: if (o >= 0x28 && o <= 0x3E) { r.leb(); r.leb(); }
    }
    return -1;
}
void scan_calls(const wasm::Func &f, std::vector<uint32_t> &out) {
    Reader r{f.code, f.end};
    for (size_t n = r.leb(); n--;) { r.leb(); r.u8(); }
    while (r.p < r.end) { auto c = skip(r); if (c >= 0) out.push_back(uint32_t(c)); }
}

struct Block { uint8_t op; BasicBlock *to; BasicBlock *els; PHINode *phi; Type *ret; size_t height; bool dead, elseSeen; };

struct Body {
    Translator &T;
    LLVMContext &C;
    Function *F;
    const wasm::Func &W;
    IRBuilder<> B;
    BasicBlock *entry;
    Value *base;
    std::vector<AllocaInst *> locals;
    std::vector<Value *> st;
    std::vector<Block> ctl;
    bool dead = false;
    int skipDepth = 0;
    Type *i1, *i8, *i16, *i32, *i64, *f32, *f64, *v2i64;
    PointerType *ptr;
    MDNode *tbaa[2] = {};
    MDNode *likely, *unlikely;
    size_t hint = 0;

    Body(Translator &t, Function *f, const wasm::Func &w) : T(t), C(t.C), F(f), W(w), B(t.C) {
        i1 = B.getInt1Ty(); i8 = B.getInt8Ty(); i16 = B.getInt16Ty(); i32 = B.getInt32Ty(); i64 = B.getInt64Ty(); f32 = B.getFloatTy(); f64 = B.getDoubleTy();
        v2i64 = FixedVectorType::get(i64, 2); ptr = PointerType::get(C, 0);
        MDBuilder md(C);
        likely = md.createBranchWeights(1 << 12, 1); unlikely = md.createBranchWeights(1, 1 << 12);
        if (T.program) {
            auto *root = md.createTBAARoot("ttw");
            for (int k = 0; k < 2; k++) { auto *n = md.createTBAAScalarTypeNode(k ? "num" : "int", root); tbaa[k] = md.createTBAAStructTagNode(n, n, 0); }
        }
    }
    [[noreturn]] void bad(const std::string &s) { throw std::runtime_error("変換できない命令: " + s + " (" + W.name + ")"); }

    Value *pop() { if (st.empty()) bad("スタックが空"); auto *v = st.back(); st.pop_back(); return v; }
    void push(Value *v) { st.push_back(v); }
    Value *intr(Intrinsic::ID id, ArrayRef<Type *> tys, ArrayRef<Value *> args) { return B.CreateIntrinsic(id, tys, args); }

    // ---- メモリ ----
    Value *addr(Value *a, uint64_t off) {
        if (auto *c = dyn_cast<ConstantInt>(a)) return B.CreateConstGEP1_64(i8, base, c->getZExtValue() + off);
        Value *p = B.CreateGEP(i8, base, B.CreateZExt(a, i64));
        return off ? B.CreateConstGEP1_64(i8, p, off) : p;
    }
    /// 数か、整数か。作品のコードでは、変数と要素は 8 バイトの数、見出しと状態は整数で、重ならない
    int alias(Type *t) { return t == f64 || t == i64; }
    Value *load(Type *t, uint64_t off) {
        auto *l = B.CreateAlignedLoad(t, addr(pop(), off), Align(1));
        if (auto *n = T.tag ? T.tag : T.program ? tbaa[alias(t)] : nullptr) l->setMetadata(LLVMContext::MD_tbaa, n);
        return l;
    }
    void store(Value *v, uint64_t off) {
        auto *s = B.CreateAlignedStore(v, addr(pop(), off), Align(1));
        if (auto *n = T.tag ? T.tag : T.program ? tbaa[alias(v->getType())] : nullptr) s->setMetadata(LLVMContext::MD_tbaa, n);
    }

    // ---- 分岐 ----
    BasicBlock *bb(const char *n = "") { return BasicBlock::Create(C, n, F); }
    void leave(Block &b) { if (b.phi) b.phi->addIncoming(st.back(), B.GetInsertBlock()); }
    void br(uint32_t d) {
        if (d == ctl.size() - 1) { ret(); return; }
        auto &b = ctl[ctl.size() - 1 - d];
        leave(b);
        B.CreateBr(b.to);
    }
    void ret() { if (F->getReturnType()->isVoidTy()) B.CreateRetVoid(); else B.CreateRet(st.back()); }
    /// 分岐表などで、値を渡しながら外へ出るための行き先
    BasicBlock *target(uint32_t d) {
        if (d == ctl.size() - 1) { auto *k = bb("ret"); IRBuilder<>::InsertPointGuard g(B); B.SetInsertPoint(k); ret(); return k; }
        auto &b = ctl[ctl.size() - 1 - d];
        if (b.phi) b.phi->addIncoming(st.back(), B.GetInsertBlock());
        return b.to;
    }
    void trap(int code) { B.CreateCall(trapFn(), {B.getInt32(code)}); B.CreateUnreachable(); }
    FunctionCallee trapFn() {
        auto f = T.M.getOrInsertFunction("ttw_trap", FunctionType::get(B.getVoidTy(), {i32}, false));
        auto *fn = cast<Function>(f.getCallee());
        fn->addFnAttr(Attribute::NoReturn); fn->addFnAttr(Attribute::Cold); fn->addFnAttr(Attribute::NoUnwind); fn->setDSOLocal(true);
        return f;
    }
    void unless(Value *ok, int code) {
        auto *a = bb("ok"), *t = bb("trap");
        B.CreateCondBr(ok, a, t, likely);
        B.SetInsertPoint(t); trap(code);
        B.SetInsertPoint(a);
    }
    MDNode *weights(const uint8_t *at) {
        uint32_t p = at - W.code;
        while (hint < W.hints.size() && W.hints[hint].first < p) hint++;
        return hint < W.hints.size() && W.hints[hint].first == p ? (W.hints[hint].second ? likely : unlikely) : nullptr;
    }
    /// 以降は届かない
    void die() { dead = true; skipDepth = 0; }

    // ---- 計算 ----
    void b2(Instruction::BinaryOps op) { auto *y = pop(), *x = pop(); push(B.CreateBinOp(op, x, y)); }
    void shift(Instruction::BinaryOps op) { auto *y = pop(), *x = pop(); push(B.CreateBinOp(op, x, B.CreateAnd(y, ConstantInt::get(x->getType(), x->getType()->getIntegerBitWidth() - 1)))); }
    void rot(Intrinsic::ID id) { auto *y = pop(), *x = pop(); push(intr(id, {x->getType()}, {x, x, y})); }
    void icmp(CmpInst::Predicate p) { auto *y = pop(), *x = pop(); push(B.CreateZExt(B.CreateICmp(p, x, y), i32)); }
    void fcmp(CmpInst::Predicate p) { auto *y = pop(), *x = pop(); push(B.CreateZExt(B.CreateFCmp(p, x, y), i32)); }
    void fn1(Intrinsic::ID id) { auto *x = pop(); push(intr(id, {x->getType()}, {x})); }
    void fn2(Intrinsic::ID id) { auto *y = pop(), *x = pop(); push(intr(id, {x->getType()}, {x, y})); }
    void sat(Type *to, bool sgn) { auto *x = pop(); push(intr(sgn ? Intrinsic::fptosi_sat : Intrinsic::fptoui_sat, {to, x->getType()}, {x})); }
    Value *cond() {
        auto *v = pop();
        if (auto *z = dyn_cast<ZExtInst>(v)) if (z->getOperand(0)->getType() == i1) return z->getOperand(0);
        return B.CreateICmpNE(v, ConstantInt::get(v->getType(), 0));
    }

    // ---- SIMD ----
    FixedVectorType *V(Type *e) { return FixedVectorType::get(e, 128 / e->getPrimitiveSizeInBits()); }
    Value *as(Value *v, Type *e) { return B.CreateBitCast(v, V(e)); }
    void vpush(Value *v) { push(B.CreateBitCast(v, v2i64)); }
    Value *vpop(Type *e) { return as(pop(), e); }
    void v2(Instruction::BinaryOps op, Type *e) { auto *y = vpop(e), *x = vpop(e); vpush(B.CreateBinOp(op, x, y)); }
    void vi(Intrinsic::ID id, Type *e) { auto *y = vpop(e), *x = vpop(e); vpush(intr(id, {V(e)}, {x, y})); }
    void vf(Intrinsic::ID id, Type *e) { auto *x = vpop(e); vpush(intr(id, {V(e)}, {x})); }
    void vcmp(CmpInst::Predicate p, Type *e) {
        auto *y = vpop(e), *x = vpop(e);
        Type *r = e == f32 ? i32 : e == f64 ? i64 : e;
        vpush(B.CreateSExt(CmpInst::isFPPredicate(p) ? B.CreateFCmp(p, x, y) : B.CreateICmp(p, x, y), V(r)));
    }
    void vshift(Instruction::BinaryOps op, Type *e) {
        auto *n = pop(), *x = vpop(e);
        unsigned w = e->getIntegerBitWidth();
        n = B.CreateAnd(n, B.getInt32(w - 1));
        vpush(B.CreateBinOp(op, x, B.CreateVectorSplat(128 / w, B.CreateZExtOrTrunc(n, e))));
    }
    void extend(Type *from, bool high, bool sgn) {
        auto *x = vpop(from);
        int n = 128 / from->getIntegerBitWidth() / 2;
        std::vector<int> m;
        for (int i = 0; i < n; i++) m.push_back(i + (high ? n : 0));
        auto *h = B.CreateShuffleVector(x, m);
        auto *to = V(IntegerType::get(C, from->getIntegerBitWidth() * 2));
        push(B.CreateBitCast(sgn ? B.CreateSExt(h, to) : B.CreateZExt(h, to), v2i64));
    }
    void extmul(Type *from, bool high, bool sgn) { auto *y = pop(); extend(from, high, sgn); auto *a = pop(); push(y); extend(from, high, sgn); auto *b = pop(); Type *t = IntegerType::get(C, from->getIntegerBitWidth() * 2); vpush(B.CreateMul(as(a, t), as(b, t))); }
    void narrow(Type *from, bool sgn) {
        auto *y = vpop(from), *x = vpop(from);
        unsigned w = from->getIntegerBitWidth(), n = 128 / w;
        auto *to = IntegerType::get(C, w / 2);
        auto lim = [&](APInt v) { return ConstantVector::getSplat(ElementCount::getFixed(n), ConstantInt::get(C, v)); };
        auto one = [&](Value *v) {
            APInt lo = sgn ? APInt::getSignedMinValue(w / 2).sext(w) : APInt(w, 0), hi = sgn ? APInt::getSignedMaxValue(w / 2).sext(w) : APInt::getMaxValue(w / 2).zext(w);
            v = intr(Intrinsic::smax, {V(from)}, {v, lim(lo)});
            v = intr(Intrinsic::smin, {V(from)}, {v, lim(hi)});
            return B.CreateTrunc(v, FixedVectorType::get(to, n));
        };
        std::vector<int> m;
        for (unsigned i = 0; i < 2 * n; i++) m.push_back(i);
        vpush(B.CreateShuffleVector(one(x), one(y), m));
    }
    void splat(Type *e) { auto *x = pop(); if (e->isIntegerTy() && e != x->getType()) x = B.CreateTrunc(x, e); vpush(B.CreateVectorSplat(128 / e->getPrimitiveSizeInBits(), x)); }
    void lane(Reader &r, Type *e, int k) { // k: 0 取り出す (符号付き) 1 取り出す (符号無し) 2 差し替える
        unsigned i = r.u8();
        if (k < 2) { auto *x = B.CreateExtractElement(vpop(e), i); if (e == i8 || e == i16) x = k ? B.CreateZExt(x, i32) : B.CreateSExt(x, i32); return push(x); }
        auto *y = pop(); auto *x = vpop(e);
        if (e == i8 || e == i16) y = B.CreateTrunc(y, e);
        vpush(B.CreateInsertElement(x, y, i));
    }
    void bitmask(Type *e) { auto *x = vpop(e); unsigned n = 128 / e->getIntegerBitWidth(); auto *m = B.CreateBitCast(B.CreateICmpSLT(x, Constant::getNullValue(x->getType())), IntegerType::get(C, n)); push(B.CreateZExt(m, i32)); }
    void allTrue(Type *e) { auto *x = vpop(e); push(B.CreateZExt(B.CreateAndReduce(B.CreateICmpNE(x, Constant::getNullValue(x->getType()))), i32)); }
    void pick(CmpInst::Predicate p, Type *e) { auto *y = vpop(e), *x = vpop(e); vpush(p == CmpInst::FCMP_OGT ? B.CreateSelect(B.CreateFCmpOLT(y, x), y, x) : B.CreateSelect(B.CreateFCmpOLT(x, y), y, x)); }
    void simd(Reader &r) {
        auto s = r.leb();
        auto mem = [&] { r.leb(); return r.leb(); };
        using I = Instruction; using P = CmpInst;
        static const P::Predicate ip[] = {P::ICMP_EQ, P::ICMP_NE, P::ICMP_SLT, P::ICMP_ULT, P::ICMP_SGT, P::ICMP_UGT, P::ICMP_SLE, P::ICMP_ULE, P::ICMP_SGE, P::ICMP_UGE};
        static const P::Predicate fp[] = {P::FCMP_OEQ, P::FCMP_UNE, P::FCMP_OLT, P::FCMP_OGT, P::FCMP_OLE, P::FCMP_OGE};
        static const P::Predicate lp[] = {P::ICMP_EQ, P::ICMP_NE, P::ICMP_SLT, P::ICMP_SGT, P::ICMP_SLE, P::ICMP_SGE};
        if (s >= 35 && s <= 64) return vcmp(ip[(s - 35) % 10], s < 45 ? i8 : s < 55 ? i16 : i32);
        if (s >= 65 && s <= 76) return vcmp(fp[(s - 65) % 6], s < 71 ? f32 : f64);
        if (s >= 214 && s <= 219) return vcmp(lp[s - 214], i64);
        switch (s) {
        case 0: { auto o = mem(); return push(load(v2i64, o)); }
        case 1: case 2: case 3: case 4: case 5: case 6: {
            auto o = mem(); Type *e = s < 3 ? i8 : s < 5 ? i16 : i32; unsigned n = 64 / e->getIntegerBitWidth();
            auto *x = load(FixedVectorType::get(e, n), o); auto *to = V(IntegerType::get(C, e->getIntegerBitWidth() * 2));
            return vpush(s & 1 ? B.CreateSExt(x, to) : B.CreateZExt(x, to));
        }
        case 7: case 8: case 9: case 10: { auto o = mem(); Type *e = s == 7 ? i8 : s == 8 ? i16 : s == 9 ? i32 : i64; return vpush(B.CreateVectorSplat(128 / e->getIntegerBitWidth(), load(e, o))); }
        case 11: { auto o = mem(); auto *v = pop(); return store(v, o); }
        case 12: { auto a = r.raw<uint64_t>(), b = r.raw<uint64_t>(); return push(ConstantVector::get({B.getInt64(a), B.getInt64(b)})); }
        case 13: { std::vector<int> m; for (int i = 0; i < 16; i++) m.push_back(r.u8()); auto *y = vpop(i8), *x = vpop(i8); return vpush(B.CreateShuffleVector(x, y, m)); }
        case 15: return splat(i8); case 16: return splat(i16); case 17: return splat(i32); case 18: return splat(i64); case 19: return splat(f32); case 20: return splat(f64);
        case 21: return lane(r, i8, 0); case 22: return lane(r, i8, 1); case 23: return lane(r, i8, 2);
        case 24: return lane(r, i16, 0); case 25: return lane(r, i16, 1); case 26: return lane(r, i16, 2);
        case 27: return lane(r, i32, 0); case 28: return lane(r, i32, 2); case 29: return lane(r, i64, 0); case 30: return lane(r, i64, 2);
        case 31: return lane(r, f32, 0); case 32: return lane(r, f32, 2); case 33: return lane(r, f64, 0); case 34: return lane(r, f64, 2);
        case 77: return push(B.CreateNot(pop()));
        case 78: return b2(I::And);
        case 79: { auto *y = pop(), *x = pop(); return push(B.CreateAnd(x, B.CreateNot(y))); }
        case 80: return b2(I::Or); case 81: return b2(I::Xor);
        case 82: { auto *c = pop(), *y = pop(), *x = pop(); return push(B.CreateOr(B.CreateAnd(x, c), B.CreateAnd(y, B.CreateNot(c)))); }
        case 83: { auto *x = pop(); return push(B.CreateZExt(B.CreateICmpNE(B.CreateBitCast(x, B.getInt128Ty()), ConstantInt::get(B.getInt128Ty(), 0)), i32)); }
        case 84: case 85: case 86: case 87: { auto o = mem(); unsigned i = r.u8(); Type *e = s == 84 ? i8 : s == 85 ? i16 : s == 86 ? i32 : i64; auto *x = pop(); auto *y = load(e, o); return vpush(B.CreateInsertElement(as(x, e), y, i)); }
        case 88: case 89: case 90: case 91: { auto o = mem(); unsigned i = r.u8(); Type *e = s == 88 ? i8 : s == 89 ? i16 : s == 90 ? i32 : i64; auto *x = pop(); return store(B.CreateExtractElement(as(x, e), i), o); }
        case 92: case 93: { auto o = mem(); Type *e = s == 92 ? i32 : i64; return vpush(B.CreateInsertElement(Constant::getNullValue(V(e)), load(e, o), uint64_t(0))); }
        case 94: { auto *x = B.CreateFPTrunc(vpop(f64), FixedVectorType::get(f32, 2)); return vpush(B.CreateShuffleVector(x, Constant::getNullValue(x->getType()), {0, 1, 2, 3})); }
        case 95: return vpush(B.CreateFPExt(B.CreateShuffleVector(vpop(f32), {0, 1}), V(f64)));
        case 96: case 128: case 160: case 192: { Type *e = s == 96 ? i8 : s == 128 ? i16 : s == 160 ? i32 : i64; return vpush(intr(Intrinsic::abs, {V(e)}, {vpop(e), B.getFalse()})); }
        case 97: case 129: case 161: case 193: return vpush(B.CreateNeg(vpop(s == 97 ? i8 : s == 129 ? i16 : s == 161 ? i32 : i64)));
        case 98: return vf(Intrinsic::ctpop, i8);
        case 99: return allTrue(i8); case 131: return allTrue(i16); case 163: return allTrue(i32); case 195: return allTrue(i64);
        case 100: return bitmask(i8); case 132: return bitmask(i16); case 164: return bitmask(i32); case 196: return bitmask(i64);
        case 101: return narrow(i16, true); case 102: return narrow(i16, false); case 133: return narrow(i32, true); case 134: return narrow(i32, false);
        case 103: return vf(Intrinsic::ceil, f32); case 104: return vf(Intrinsic::floor, f32); case 105: return vf(Intrinsic::trunc, f32); case 106: return vf(Intrinsic::roundeven, f32);
        case 116: return vf(Intrinsic::ceil, f64); case 117: return vf(Intrinsic::floor, f64); case 122: return vf(Intrinsic::trunc, f64); case 148: return vf(Intrinsic::roundeven, f64);
        case 107: return vshift(I::Shl, i8); case 108: return vshift(I::AShr, i8); case 109: return vshift(I::LShr, i8);
        case 139: return vshift(I::Shl, i16); case 140: return vshift(I::AShr, i16); case 141: return vshift(I::LShr, i16);
        case 171: return vshift(I::Shl, i32); case 172: return vshift(I::AShr, i32); case 173: return vshift(I::LShr, i32);
        case 203: return vshift(I::Shl, i64); case 204: return vshift(I::AShr, i64); case 205: return vshift(I::LShr, i64);
        case 110: return v2(I::Add, i8); case 142: return v2(I::Add, i16); case 174: return v2(I::Add, i32); case 206: return v2(I::Add, i64);
        case 113: return v2(I::Sub, i8); case 145: return v2(I::Sub, i16); case 177: return v2(I::Sub, i32); case 209: return v2(I::Sub, i64);
        case 149: return v2(I::Mul, i16); case 181: return v2(I::Mul, i32); case 213: return v2(I::Mul, i64);
        case 111: return vi(Intrinsic::sadd_sat, i8); case 112: return vi(Intrinsic::uadd_sat, i8); case 114: return vi(Intrinsic::ssub_sat, i8); case 115: return vi(Intrinsic::usub_sat, i8);
        case 143: return vi(Intrinsic::sadd_sat, i16); case 144: return vi(Intrinsic::uadd_sat, i16); case 146: return vi(Intrinsic::ssub_sat, i16); case 147: return vi(Intrinsic::usub_sat, i16);
        case 118: return vi(Intrinsic::smin, i8); case 119: return vi(Intrinsic::umin, i8); case 120: return vi(Intrinsic::smax, i8); case 121: return vi(Intrinsic::umax, i8);
        case 150: return vi(Intrinsic::smin, i16); case 151: return vi(Intrinsic::umin, i16); case 152: return vi(Intrinsic::smax, i16); case 153: return vi(Intrinsic::umax, i16);
        case 182: return vi(Intrinsic::smin, i32); case 183: return vi(Intrinsic::umin, i32); case 184: return vi(Intrinsic::smax, i32); case 185: return vi(Intrinsic::umax, i32);
        case 135: return extend(i8, false, true); case 136: return extend(i8, true, true); case 137: return extend(i8, false, false); case 138: return extend(i8, true, false);
        case 167: return extend(i16, false, true); case 168: return extend(i16, true, true); case 169: return extend(i16, false, false); case 170: return extend(i16, true, false);
        case 199: return extend(i32, false, true); case 200: return extend(i32, true, true); case 201: return extend(i32, false, false); case 202: return extend(i32, true, false);
        case 156: return extmul(i8, false, true); case 157: return extmul(i8, true, true); case 158: return extmul(i8, false, false); case 159: return extmul(i8, true, false);
        case 188: return extmul(i16, false, true); case 189: return extmul(i16, true, true); case 190: return extmul(i16, false, false); case 191: return extmul(i16, true, false);
        case 220: return extmul(i32, false, true); case 221: return extmul(i32, true, true); case 222: return extmul(i32, false, false); case 223: return extmul(i32, true, false);
        case 186: {
            auto *y = B.CreateSExt(vpop(i16), FixedVectorType::get(i32, 8)), *x = B.CreateSExt(vpop(i16), FixedVectorType::get(i32, 8)), *m = B.CreateMul(x, y);
            return vpush(B.CreateAdd(B.CreateShuffleVector(m, {0, 2, 4, 6}), B.CreateShuffleVector(m, {1, 3, 5, 7})));
        }
        case 224: return vf(Intrinsic::fabs, f32); case 236: return vf(Intrinsic::fabs, f64);
        case 225: return vpush(B.CreateFNeg(vpop(f32))); case 237: return vpush(B.CreateFNeg(vpop(f64)));
        case 227: return vf(Intrinsic::sqrt, f32); case 239: return vf(Intrinsic::sqrt, f64);
        case 228: return v2(I::FAdd, f32); case 229: return v2(I::FSub, f32); case 230: return v2(I::FMul, f32); case 231: return v2(I::FDiv, f32);
        case 240: return v2(I::FAdd, f64); case 241: return v2(I::FSub, f64); case 242: return v2(I::FMul, f64); case 243: return v2(I::FDiv, f64);
        case 232: return vi(Intrinsic::minimum, f32); case 233: return vi(Intrinsic::maximum, f32); case 244: return vi(Intrinsic::minimum, f64); case 245: return vi(Intrinsic::maximum, f64);
        case 234: return pick(P::FCMP_OGT, f32); case 235: return pick(P::FCMP_OLT, f32); case 246: return pick(P::FCMP_OGT, f64); case 247: return pick(P::FCMP_OLT, f64);
        case 248: case 249: return vpush(intr(s == 248 ? Intrinsic::fptosi_sat : Intrinsic::fptoui_sat, {V(i32), V(f32)}, {vpop(f32)}));
        case 250: return vpush(B.CreateSIToFP(vpop(i32), V(f32))); case 251: return vpush(B.CreateUIToFP(vpop(i32), V(f32)));
        case 252: case 253: { auto *h = FixedVectorType::get(i32, 2); auto *x = intr(s == 252 ? Intrinsic::fptosi_sat : Intrinsic::fptoui_sat, {h, V(f64)}, {vpop(f64)}); return vpush(B.CreateShuffleVector(x, Constant::getNullValue(h), {0, 1, 2, 3})); }
        case 254: return vpush(B.CreateSIToFP(B.CreateShuffleVector(vpop(i32), {0, 1}), V(f64))); case 255: return vpush(B.CreateUIToFP(B.CreateShuffleVector(vpop(i32), {0, 1}), V(f64)));
        }
        bad("simd " + std::to_string(s));
    }

    // ---- 呼び出し ----
    void call(Function *f, const wasm::Type &t, bool plain) {
        std::vector<Value *> a(t.args.size());
        for (size_t i = a.size(); i--;) a[i] = pop();
        if (!plain) a.insert(a.begin(), base);
        auto *c = B.CreateCall(f, a);
        finish(c, plain, t);
    }
    void finish(CallInst *c, bool plain, const wasm::Type &t) {
        c->addFnAttr(Attribute::NoUnwind);
        if (!plain) { c->setCallingConv(CallingConv::Swift); c->addParamAttr(0, Attribute::SwiftSelf); }
        if (t.ret != wasm::VOID) push(c);
    }
    void indirect(uint32_t type) {
        auto &t = T.W.types[type];
        auto *i = pop();
        auto *table = B.CreateLoad(ptr, T.global("ttw_table", ptr));
        table->setMetadata(LLVMContext::MD_invariant_load, MDNode::get(C, {}));
        auto *f = B.CreateLoad(ptr, B.CreateGEP(ptr, table, B.CreateZExt(i, i64)));
        std::vector<Value *> a(t.args.size());
        for (size_t k = a.size(); k--;) a[k] = pop();
        a.insert(a.begin(), base);
        finish(B.CreateCall(T.type(t, false), f, a), false, t);
    }

    Type *blockType(Reader &r) {
        auto t = r.sleb();
        if (t >= 0) bad("ブロックの引数");
        return T.ty(wasm::Ty(t & 127));
    }
    void open(uint8_t op, Reader &r, const uint8_t *at) {
        Type *t = blockType(r);
        Block b{op, nullptr, nullptr, nullptr, t, 0, false, false};
        if (op == 0x03) { b.to = bb("loop"); B.CreateBr(b.to); B.SetInsertPoint(b.to); b.height = st.size(); ctl.push_back(b); return; }
        Value *c = op == 0x04 ? cond() : nullptr;
        b.height = st.size();
        b.to = BasicBlock::Create(C, "end");
        if (!t->isVoidTy()) b.phi = PHINode::Create(t, 2, "", b.to);
        if (c) {
            auto *a = bb("then");
            b.els = BasicBlock::Create(C, "else");
            B.CreateCondBr(c, a, b.els, weights(at));
            B.SetInsertPoint(a);
        }
        ctl.push_back(b);
    }
    void otherwise() {
        auto &b = ctl.back();
        if (!dead) { leave(b); B.CreateBr(b.to); }
        dead = false;
        b.elseSeen = true;
        st.resize(b.height);
        F->insert(F->end(), b.els);
        B.SetInsertPoint(b.els);
    }
    void end() {
        Block b = ctl.back();
        if (ctl.size() == 1) { if (!dead) ret(); ctl.pop_back(); return; }
        if (b.op == 0x03) { ctl.pop_back(); return; } // ループの値は、そのままスタックに残る
        if (!dead) { leave(b); B.CreateBr(b.to); }
        if (b.els && !b.elseSeen) { F->insert(F->end(), b.els); B.SetInsertPoint(b.els); B.CreateBr(b.to); }
        ctl.pop_back();
        st.resize(b.height);
        F->insert(F->end(), b.to);
        B.SetInsertPoint(b.to);
        dead = false;
        if (b.phi) { if (b.phi->getNumIncomingValues() == 0) { b.phi->replaceAllUsesWith(PoisonValue::get(b.ret)); b.phi->eraseFromParent(); push(PoisonValue::get(b.ret)); } else push(b.phi); }
        // どこからも来ない
        if (pred_empty(b.to)) { B.CreateUnreachable(); die(); }
    }
    static bool pred_empty(BasicBlock *b) { return b->use_empty(); }

    void run() {
        entry = BasicBlock::Create(C, "entry", F);
        B.SetInsertPoint(entry);
        base = F->getArg(0);
        base->setName("m");
        auto &t = T.W.types[W.type];
        auto local = [&](Type *ty, Value *v) { auto *a = B.CreateAlloca(ty); locals.push_back(a); B.CreateStore(v, a); };
        for (size_t i = 0; i < t.args.size(); i++) local(F->getArg(i + 1)->getType(), F->getArg(i + 1));
        Reader r{W.code, W.end};
        for (size_t n = r.leb(); n--;) { size_t k = r.leb(); Type *ty = T.ty(wasm::Ty(r.u8())); while (k--) local(ty, Constant::getNullValue(ty)); }
        if (T.loops[&W - T.W.funcs.data()]) {
            // 無限の再帰は、スタックを使い切る前に止める
            auto *md = MetadataAsValue::get(C, MDNode::get(C, {MDString::get(C, Triple(T.M.getTargetTriple()).isAArch64() ? "sp" : "rsp")}));
            auto *sp = intr(Intrinsic::read_register, {i64}, {md});
            unless(B.CreateICmpUGT(sp, B.CreateLoad(i64, T.global("ttw_stack_limit", i64))), 2);
            // 実行部は、線形メモリの中のスタックも使う
            if (!T.program) unless(B.CreateICmpUGT(B.CreateLoad(i32, T.global("ttw_sp", i32)), B.CreateLoad(i32, T.global("ttw_sp_low", i32))), 2);
        }
        ctl.push_back({0, nullptr, nullptr, nullptr, F->getReturnType(), 0, false, false});
        while (!ctl.empty()) op(r);
    }
    void op(Reader &r) {
        const uint8_t *at = r.p;
        if (dead) {
            // 届かないコードは、対応する end か else まで読み飛ばす
            uint8_t o = *r.p;
            if (o == 0x02 || o == 0x03 || o == 0x04) { skipDepth++; skip(r); return; }
            if (o == 0x0B && skipDepth) { skipDepth--; r.p++; return; }
            if ((o == 0x05 && skipDepth) || (o != 0x0B && o != 0x05)) { skip(r); return; }
        }
        uint8_t o = r.u8();
        using I = Instruction; using P = CmpInst;
        auto off = [&] { r.leb(); return r.leb(); };
        switch (o) {
        case 0x00: trap(1); return die();
        case 0x01: return;
        case 0x02: case 0x03: case 0x04: return open(o, r, at);
        case 0x05: return otherwise();
        case 0x0B: return end();
        case 0x0C: br(r.leb()); return die();
        case 0x0D: {
            auto d = r.leb(); auto *c = cond();
            auto *next = BasicBlock::Create(C, "", F);
            auto *to = target(d);
            B.CreateCondBr(c, to, next, weights(at));
            B.SetInsertPoint(next);
            return;
        }
        case 0x0E: {
            std::vector<uint32_t> l;
            for (size_t n = r.leb() + 1; n--;) l.push_back(r.leb());
            auto *i = pop();
            // 同じ行き先が何度も現れても、値を渡す口は1回ずつ要る
            auto *sw = B.CreateSwitch(i, target(l.back()), l.size() - 1);
            for (size_t k = 0; k + 1 < l.size(); k++) sw->addCase(B.getInt32(k), target(l[k]));
            return die();
        }
        case 0x0F: ret(); return die();
        case 0x10: { auto f = r.leb(); auto *fn = T.get(f); return call(fn, T.W.types[T.W.funcs[f].type], T.N.plain(f)); }
        case 0x11: { auto t2 = r.leb(); r.leb(); return indirect(t2); }
        case 0x1A: pop(); return;
        case 0x1C: { for (size_t n = r.leb(); n--;) r.u8(); } [[fallthrough]];
        case 0x1B: { auto *c = cond(); auto *y = pop(), *x = pop(); return push(B.CreateSelect(c, x, y)); }
        case 0x20: { auto *a = locals[r.leb()]; return push(B.CreateLoad(a->getAllocatedType(), a)); }
        case 0x21: { auto *a = locals[r.leb()]; B.CreateStore(pop(), a); return; }
        case 0x22: { auto *a = locals[r.leb()]; B.CreateStore(st.back(), a); return; }
        case 0x23: { r.leb(); return push(B.CreateLoad(i32, T.global("ttw_sp", i32))); }
        case 0x24: { r.leb(); B.CreateStore(pop(), T.global("ttw_sp", i32)); return; }
        case 0x28: return push(load(i32, off())); case 0x29: return push(load(i64, off())); case 0x2A: return push(load(f32, off())); case 0x2B: return push(load(f64, off()));
        case 0x2C: return push(B.CreateSExt(load(i8, off()), i32)); case 0x2D: return push(B.CreateZExt(load(i8, off()), i32)); case 0x2E: return push(B.CreateSExt(load(i16, off()), i32)); case 0x2F: return push(B.CreateZExt(load(i16, off()), i32));
        case 0x30: return push(B.CreateSExt(load(i8, off()), i64)); case 0x31: return push(B.CreateZExt(load(i8, off()), i64)); case 0x32: return push(B.CreateSExt(load(i16, off()), i64)); case 0x33: return push(B.CreateZExt(load(i16, off()), i64));
        case 0x34: return push(B.CreateSExt(load(i32, off()), i64)); case 0x35: return push(B.CreateZExt(load(i32, off()), i64));
        case 0x36: case 0x37: case 0x38: case 0x39: { auto k = off(); auto *v = pop(); return store(v, k); }
        case 0x3A: case 0x3C: { auto k = off(); auto *v = B.CreateTrunc(pop(), i8); return store(v, k); }
        case 0x3B: case 0x3D: { auto k = off(); auto *v = B.CreateTrunc(pop(), i16); return store(v, k); }
        case 0x3E: { auto k = off(); auto *v = B.CreateTrunc(pop(), i32); return store(v, k); }
        case 0x3F: r.u8(); return push(B.CreateCall(T.M.getOrInsertFunction("ttw_memory_size", FunctionType::get(i32, false))));
        case 0x40: r.u8(); return push(B.CreateCall(T.M.getOrInsertFunction("ttw_memory_grow", FunctionType::get(i32, {i32}, false)), {pop()}));
        case 0x41: return push(B.getInt32(uint32_t(r.sleb()))); case 0x42: return push(B.getInt64(uint64_t(r.sleb())));
        case 0x43: return push(ConstantFP::get(C, APFloat(APFloat::IEEEsingle(), APInt(32, r.raw<uint32_t>())))); case 0x44: return push(ConstantFP::get(C, APFloat(APFloat::IEEEdouble(), APInt(64, r.raw<uint64_t>()))));
        case 0x45: case 0x50: { auto *x = pop(); return push(B.CreateZExt(B.CreateICmpEQ(x, ConstantInt::get(x->getType(), 0)), i32)); }
        case 0x46: case 0x51: return icmp(P::ICMP_EQ); case 0x47: case 0x52: return icmp(P::ICMP_NE); case 0x48: case 0x53: return icmp(P::ICMP_SLT); case 0x49: case 0x54: return icmp(P::ICMP_ULT);
        case 0x4A: case 0x55: return icmp(P::ICMP_SGT); case 0x4B: case 0x56: return icmp(P::ICMP_UGT); case 0x4C: case 0x57: return icmp(P::ICMP_SLE); case 0x4D: case 0x58: return icmp(P::ICMP_ULE);
        case 0x4E: case 0x59: return icmp(P::ICMP_SGE); case 0x4F: case 0x5A: return icmp(P::ICMP_UGE);
        case 0x5B: case 0x61: return fcmp(P::FCMP_OEQ); case 0x5C: case 0x62: return fcmp(P::FCMP_UNE); case 0x5D: case 0x63: return fcmp(P::FCMP_OLT); case 0x5E: case 0x64: return fcmp(P::FCMP_OGT); case 0x5F: case 0x65: return fcmp(P::FCMP_OLE); case 0x60: case 0x66: return fcmp(P::FCMP_OGE);
        case 0x67: case 0x79: { auto *x = pop(); return push(intr(Intrinsic::ctlz, {x->getType()}, {x, B.getFalse()})); }
        case 0x68: case 0x7A: { auto *x = pop(); return push(intr(Intrinsic::cttz, {x->getType()}, {x, B.getFalse()})); }
        case 0x69: case 0x7B: return fn1(Intrinsic::ctpop);
        case 0x6A: case 0x7C: return b2(I::Add); case 0x6B: case 0x7D: return b2(I::Sub); case 0x6C: case 0x7E: return b2(I::Mul);
        // rustc は、0 で割るときと桁あふれのときを先に調べる
        case 0x6D: case 0x7F: return b2(I::SDiv); case 0x6E: case 0x80: return b2(I::UDiv); case 0x6F: case 0x81: return b2(I::SRem); case 0x70: case 0x82: return b2(I::URem);
        case 0x71: case 0x83: return b2(I::And); case 0x72: case 0x84: return b2(I::Or); case 0x73: case 0x85: return b2(I::Xor);
        case 0x74: case 0x86: return shift(I::Shl); case 0x75: case 0x87: return shift(I::AShr); case 0x76: case 0x88: return shift(I::LShr); case 0x77: case 0x89: return rot(Intrinsic::fshl); case 0x78: case 0x8A: return rot(Intrinsic::fshr);
        case 0x8B: case 0x99: return fn1(Intrinsic::fabs); case 0x8C: case 0x9A: return push(B.CreateFNeg(pop())); case 0x8D: case 0x9B: return fn1(Intrinsic::ceil); case 0x8E: case 0x9C: return fn1(Intrinsic::floor);
        case 0x8F: case 0x9D: return fn1(Intrinsic::trunc); case 0x90: case 0x9E: return fn1(Intrinsic::roundeven); case 0x91: case 0x9F: return fn1(Intrinsic::sqrt);
        case 0x92: case 0xA0: return b2(I::FAdd); case 0x93: case 0xA1: return b2(I::FSub); case 0x94: case 0xA2: return b2(I::FMul); case 0x95: case 0xA3: return b2(I::FDiv);
        case 0x96: case 0xA4: return fn2(Intrinsic::minimum); case 0x97: case 0xA5: return fn2(Intrinsic::maximum); case 0x98: case 0xA6: return fn2(Intrinsic::copysign);
        case 0xA7: return push(B.CreateTrunc(pop(), i32));
        case 0xA8: case 0xAA: return sat(i32, true); case 0xA9: case 0xAB: return sat(i32, false); case 0xAE: case 0xB0: return sat(i64, true); case 0xAF: case 0xB1: return sat(i64, false);
        case 0xAC: return push(B.CreateSExt(pop(), i64)); case 0xAD: return push(B.CreateZExt(pop(), i64));
        case 0xB2: case 0xB4: return push(B.CreateSIToFP(pop(), f32)); case 0xB3: case 0xB5: return push(B.CreateUIToFP(pop(), f32)); case 0xB6: return push(B.CreateFPTrunc(pop(), f32));
        case 0xB7: case 0xB9: return push(B.CreateSIToFP(pop(), f64)); case 0xB8: case 0xBA: return push(B.CreateUIToFP(pop(), f64)); case 0xBB: return push(B.CreateFPExt(pop(), f64));
        case 0xBC: return push(B.CreateBitCast(pop(), i32)); case 0xBD: return push(B.CreateBitCast(pop(), i64)); case 0xBE: return push(B.CreateBitCast(pop(), f32)); case 0xBF: return push(B.CreateBitCast(pop(), f64));
        case 0xC0: return push(B.CreateSExt(B.CreateTrunc(pop(), i8), i32)); case 0xC1: return push(B.CreateSExt(B.CreateTrunc(pop(), i16), i32));
        case 0xC2: return push(B.CreateSExt(B.CreateTrunc(pop(), i8), i64)); case 0xC3: return push(B.CreateSExt(B.CreateTrunc(pop(), i16), i64)); case 0xC4: return push(B.CreateSExt(B.CreateTrunc(pop(), i32), i64));
        case 0xFC: {
            auto s = r.leb();
            switch (s) {
            case 0: case 2: return sat(i32, true); case 1: case 3: return sat(i32, false); case 4: case 6: return sat(i64, true); case 5: case 7: return sat(i64, false);
            case 10: { r.p += 2; auto *n = pop(), *s2 = pop(), *d = pop(); B.CreateMemMove(addr(d, 0), Align(1), addr(s2, 0), Align(1), B.CreateZExt(n, i64)); return; }
            case 11: { r.p++; auto *n = pop(), *v = pop(), *d = pop(); B.CreateMemSet(addr(d, 0), B.CreateTrunc(v, i8), B.CreateZExt(n, i64), Align(1)); return; }
            }
            bad("fc " + std::to_string(s));
        }
        case 0xFD: return simd(r);
        }
        bad(std::to_string(o));
    }
};

void Translator::define(uint32_t i) {
    auto *f = get(i);
    if (!N.visible(i)) f->setLinkage(GlobalValue::InternalLinkage); else f->setVisibility(GlobalValue::HiddenVisibility);
    Body(*this, f, W.funcs[i]).run();
}
