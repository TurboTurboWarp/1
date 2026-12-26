// 作品のコードの生成器。値の使い回し・整数化・範囲検査の省略などの判断は src/codegen.rs と同じで、出すものが違う:
// 型と分岐の偏りと、重ならない場所の情報 (変数ごと、リストごと、スプライトの属性、文字列など) を付けた LLVM IR を直接作る。
// 状態機械の区間の番号とスロットの並びは codegen.rs と同じにしてあるので、V8 で動いていた途中からでも続きを動かせる
#include "gen.h"
#include "library.h"
#include "symbols.h"
#include <llvm/IR/IRBuilder.h>
#include <llvm/IR/Intrinsics.h>
#include <llvm/IR/MDBuilder.h>
#include <llvm/TargetParser/Triple.h>
#include <algorithm>
#include <cmath>
#include <functional>
#include <map>
#include <optional>
#include <stdexcept>
using namespace llvm;

namespace {
using V = Value *;
using Block_ = Prog::Block;
using Ex = Prog::Ex; using St = Prog::St; using Con = Prog::Con;
using Iv = std::pair<int64_t, int64_t>;

enum { NUM = 1, NANT = 2, BOOL = 4, STR = 8, ANY = 15 };
enum Op { CONST, VAR, OFVAR, PARAM, BIN, UN, LGET, LLEN, LHAS, LFIND, LTEXT, ATTR_, OFATTR, RT, CALL };
enum BinOp { ADD, SUB, MUL, DIV, MOD, EQ, LT, AND, OR };
enum UnOp { NOT, ROUND, ABS, FLOOR, CEIL, SQRT, SIN, COS, TAN, ASIN, ACOS, ATAN, LN, LOG, EXP, POW10 };
enum At { AX, AY, ARX, ARY, ADIR, ASIZE, ARSIZE, ACOST, AVOL };
enum Stm { SET, LADD, LDEL, LCLEAR, LINS, LREP, IF, REPEAT, WHILE, FOREACH, SCALL, RETURN, STOPALL, DELCLONE, SRT, WAIT, WAITUNTIL, POLL, PROMISE };
enum { C_TRUE = 1, C_STR = 2, C_NUM = 4, C_HEAP = 8, C_WORD = 16, C_MASK = 32, C_TF = 64, C_LONG = 128, C_DOT = 256, C_FRAC = 512 };
constexpr uint64_t T_HEAP = 0xFFF9, T_BOOL = 0xFFFA, T_INL = 0xFFFB, EMPTY = T_INL << 48, FALSE_ = T_BOOL << 48;
constexpr uint32_t NO = UINT32_MAX;
constexpr uint64_t ATTR = uint64_t(1) << 63;
constexpr int64_t EXACT = int64_t(1) << 53;
constexpr double TWO53 = 9007199254740992.0;
constexpr double INF = INFINITY;
uint64_t bit(uint32_t v) { return uint64_t(1) << (v % 63); }
bool has(const std::vector<uint64_t> &s, uint32_t i) { return s[i / 64] >> (i % 64) & 1; }

struct Av { uint32_t key; uint8_t mode; V v; bool operator==(const Av &o) const { return key == o.key && mode == o.mode && v == o.v; } };
/// ループの間だけ局所変数に持つもの。リストなら、先頭の要素の番地と長さ
struct Prom { uint32_t var; AllocaInst *at, *len; bool dirty, through; };
struct IntVar { uint32_t var; AllocaInst *at; Iv now; bool wr; int64_t lo; };
struct Count { uint32_t var; double gain; bool wr, resized; };
struct Inl { std::vector<V> args; BasicBlock *end; size_t from; uint32_t node; };
struct Sure { uint32_t list, key; V at; };
struct Checked { uint32_t list, key; int32_t lo, hi; };
struct Range { uint32_t list, key, x; int32_t lo, hi; };
struct Hit { uint32_t list, key, x; int32_t k; bool wr; };

struct G {
    const Prog &P; Module &M; LLVMContext &C; IRBuilder<> B; void *(*address)(const char *);
    const Prog::Plan &plan;
    Function *F = nullptr; V base = nullptr, target = nullptr, tptr = nullptr, frame = nullptr, fp = nullptr;
    uint32_t root_f, f; bool coro = false;
    Type *i1, *i8, *i32, *i64, *f64, *ptr; MDNode *likely, *unlikely;
    BasicBlock *entry = nullptr;

    std::vector<std::pair<uint32_t, V>> saved; std::vector<Prom> prom; std::vector<Av> avail;
    std::vector<Inl> inl; std::vector<uint32_t> inl_f;
    std::vector<Checked> checked; std::vector<Sure> sure; std::vector<IntVar> im;
    int nocache = 0; uint32_t dup = 1200, idup = 1500, loops = 0; bool stirred = false; std::vector<uint8_t> stirs;
    V shadow = nullptr;
    // 状態機械
    std::vector<BasicBlock *> labels; std::vector<uint32_t> number; std::vector<BasicBlock *> segs; std::vector<std::pair<StoreInst *, uint32_t>> fix; std::vector<uint32_t> cont; uint32_t nslots = 0;

    G(const Prog &p, Module &m, uint32_t which, void *(*a)(const char *)) : P(p), M(m), C(m.getContext()), B(m.getContext()), address(a), plan(p.plans[which]), root_f(which), f(p.plans[which].nodes[0].f), stirs(p.funcs.size()) {
        i1 = B.getInt1Ty(); i8 = B.getInt8Ty(); i32 = B.getInt32Ty(); i64 = B.getInt64Ty(); f64 = B.getDoubleTy(); ptr = PointerType::get(C, 0);
        MDBuilder md(C);
        likely = md.createBranchWeights(1 << 12, 1); unlikely = md.createBranchWeights(1, 1 << 12);
        root = md.createTBAARoot("ttw");
        mine = md.createTBAAScalarTypeNode("project", root); theirs = md.createTBAAScalarTypeNode("runtime", root);
        domain = md.createAnonymousAliasScopeDomain();
    }
    [[noreturn]] void bad(const char *s) { throw std::runtime_error(std::string("作れない: ") + s); }

    // ---- 場所の種類 ----
    // 変数・リストの見出し・リストの中身は、番号ごとに別の場所。実行部の持ち物とも重ならない。
    // クローンの変数は番地が違うだけで、同じ番号なら重なり得るとみなす
    MDNode *root, *mine, *theirs, *domain;
    enum { FRAME = -1, ATTRS = -2, MISC = -3, HEAP = -4 };
    std::map<int64_t, MDNode *> tags; std::map<int64_t, MDNode *> scopes;
    static int64_t of_var(uint32_t v) { return int64_t(v) * 3; }
    static int64_t of_head(uint32_t l) { return int64_t(l) * 3 + 1; }
    static int64_t of_items(uint32_t l) { return int64_t(l) * 3 + 2; }
    MDNode *tag(int64_t k) {
        auto &t = tags[k];
        if (!t) { MDBuilder md(C); auto *n = md.createTBAAScalarTypeNode(std::to_string(k), k < 0 ? theirs : mine); t = md.createTBAAStructTagNode(n, n, 0); }
        return t;
    }
    MDNode *scope(int64_t k) {
        auto &s = scopes[k];
        if (!s) s = MDNode::get(C, {MDBuilder(C).createAnonymousAliasScope(domain)});
        return s;
    }
    template<class I> I *where(I *i, int64_t k) { i->setMetadata(LLVMContext::MD_tbaa, tag(k)); if (k >= 0) i->setMetadata(LLVMContext::MD_alias_scope, scope(k)); return i; }
    /// 実行部の持ち物だけを読み書きする呼び出し
    CallInst *inside(CallInst *c) { MDBuilder md(C); c->setMetadata(LLVMContext::MD_tbaa, md.createTBAAStructTagNode(theirs, theirs, 0)); return c; }
    /// 終わりに、触らない場所を付ける呼び出し: (呼び出し, その番号の場所に触るか)
    std::vector<std::pair<CallInst *, std::function<bool(int64_t)>>> calls;

    // ---- 小さな部品 ----
    V ic(int32_t n) { return B.getInt32(uint32_t(n)); }
    V lc(int64_t n) { return B.getInt64(uint64_t(n)); }
    V fc(double n) { return ConstantFP::get(f64, n); }
    V bits(uint64_t v) { return ConstantFP::get(C, APFloat(APFloat::IEEEdouble(), APInt(64, v))); }
    V i(V d) { return B.CreateBitCast(d, i64); }
    V d(V l) { return B.CreateBitCast(l, f64); }
    V zx(V x) { return B.CreateZExt(x, i64); }
    V fn1(Intrinsic::ID id, V x) { return B.CreateIntrinsic(id, {x->getType()}, {x}); }
    V fn2(Intrinsic::ID id, V x, V y) { return B.CreateIntrinsic(id, {x->getType()}, {x, y}); }
    V tol(V x) { return B.CreateIntrinsic(Intrinsic::fptosi_sat, {i64, f64}, {x}); }
    V tof(V x) { return B.CreateSIToFP(x, f64); }
    V eq0(V x) { return B.CreateICmpEQ(x, ConstantInt::get(x->getType(), 0)); }
    V ne0(V x) { return B.CreateICmpNE(x, ConstantInt::get(x->getType(), 0)); }
    V ord(V x) { return B.CreateFCmpORD(x, x); }
    V abs_(uint32_t a) { return B.CreateConstGEP1_64(i8, base, a); }
    V off(V p, uint64_t n) { return n ? B.CreateConstGEP1_64(i8, p, n) : p; }
    V at32(V a) { return B.CreateGEP(i8, base, zx(a)); }
    V load(Type *t, V p, int64_t k) { return where(B.CreateAlignedLoad(t, p, Align(t == i8 ? 1 : t == i32 ? 4 : 8)), k); }
    StoreInst *store(V v, V p, int64_t k) { return where(B.CreateAlignedStore(v, p, Align(v->getType() == i32 ? 4 : 8)), k); }
    AllocaInst *local(Type *t) { IRBuilder<> b(entry, entry->begin()); return b.CreateAlloca(t); }
    V get(AllocaInst *a) { return B.CreateLoad(a->getAllocatedType(), a); }
    void set(AllocaInst *a, V v) { B.CreateStore(v, a); }
    BasicBlock *bb(const char *n = "") { return BasicBlock::Create(C, n, F); }
    void go(BasicBlock *b) { B.CreateBr(b); }
    void on(BasicBlock *b) { B.SetInsertPoint(b); }
    /// 以降は届かない所
    void dead() { on(bb("dead")); }
    void br_if(V c, BasicBlock *to, MDNode *w = nullptr) { auto *n = bb(); B.CreateCondBr(c, to, n, w); on(n); }
    /// 値を選ぶ。どちらの道も、呼ばれた方だけが動く
    template<class A, class D> V pick(V c, A a, D b, MDNode *w = nullptr) {
        auto *t = bb("a"), *e = bb("b"), *j = bb("j");
        B.CreateCondBr(c, t, e, w);
        on(t); V x = a(); auto *te = B.GetInsertBlock(); go(j);
        on(e); V y = b(); auto *ee = B.GetInsertBlock(); go(j);
        on(j);
        auto *p = B.CreatePHI(x->getType(), 2); p->addIncoming(x, te); p->addIncoming(y, ee);
        return p;
    }
    template<class A> void when(V c, A a, MDNode *w = nullptr) { auto *t = bb("if"), *j = bb("fi"); B.CreateCondBr(c, t, j, w); on(t); a(); go(j); on(j); }
    void trap(int code) {
        auto fn = M.getOrInsertFunction("ttw_trap", FunctionType::get(B.getVoidTy(), {i32}, false));
        auto *g = cast<Function>(fn.getCallee());
        g->addFnAttr(Attribute::NoReturn); g->addFnAttr(Attribute::Cold); g->addFnAttr(Attribute::NoUnwind); g->setDSOLocal(true);
        B.CreateCall(fn, {ic(code)}); B.CreateUnreachable(); dead();
    }

    // ---- 呼び出し ----
    static void self_arg(Function *g) {
        g->setCallingConv(CallingConv::Swift); g->setDSOLocal(true); g->addFnAttr(Attribute::NoUnwind);
        for (auto a : {Attribute::SwiftSelf, Attribute::NoAlias, Attribute::NoUndef, Attribute::NonNull}) g->addParamAttr(0, a);
    }
    uint32_t id(const char *n) { auto it = P.ids.find(n); if (it == P.ids.end()) bad(n); return it->second; }
    bool is(uint32_t r, std::initializer_list<const char *> l) { for (auto *n : l) if (P.rt[r].name == n) return true; return false; }
    Function *runtime(uint32_t r, bool fast = false) {
        auto &t = P.rt[r];
        bool plain = is_math(t.name.c_str());
        std::string n = (plain ? "ttw_math_" : fast ? "ttw_f_fast_" : "ttw_f_") + t.name;
        if (auto *g = M.getFunction(n)) return g;
        std::vector<Type *> a;
        if (!plain) a.push_back(ptr);
        for (char c : t.args) a.push_back(c == 'v' ? i64 : c == 'n' || c == 'm' ? f64 : i32);
        Type *ret = t.ret == ' ' ? B.getVoidTy() : t.ret == 'v' ? i64 : t.ret == 'b' || t.ret == 'i' ? i32 : f64;
        auto *g = Function::Create(FunctionType::get(ret, a, false), GlobalValue::ExternalLinkage, n, M);
        if (plain) { g->setDSOLocal(true); g->addFnAttr(Attribute::NoUnwind); } else self_arg(g);
        // 同じ引数なら同じ答えのもの。文字列は作った後で変わらない (数にした結果や平らにした形を中に覚えることはあるが、外からは見えない)
        static const char *const pure[] = {"fmod", "sin", "cos", "tan", "asin", "acos", "atan", "log", "exp", "pow"};
        static const char *const reads[] = {"tonum", "tobool", "eq", "lt", "eq_s", "eq_n", "length", "contains", "timer", "mouse_x", "mouse_y", "mouse_down", "counter", "tempo", "now"};
        for (auto *p : pure) if (t.name == p) { g->setDoesNotAccessMemory(); g->setWillReturn(); }
        for (auto *p : reads) if (t.name == p) { g->setOnlyReadsMemory(); g->setWillReturn(); }
        if (t.ret == 'b') g->addRangeRetAttr(ConstantRange(APInt(32, 0), APInt(32, 2)));
        return g;
    }
    /// 展開する速い道 (src/fast.rs) があり、使ってよいか。関数が大きくなりすぎるなら、普通に呼ぶ
    bool expand(const std::string &n) { auto k = in_library(n); if (!k || expanded + k > 30000) return false; expanded += k; return true; }
    uint32_t expanded = 0;
    /// 実行部の関数を呼ぶ。真偽は i1 にして返す
    V call(uint32_t r, std::vector<V> a, bool far = false) {
        auto &t = P.rt[r];
        auto *g = runtime(r, !far && expand("fast_" + t.name));
        if (!is_math(t.name.c_str())) a.insert(a.begin(), base);
        auto *c = B.CreateCall(g, a);
        c->setCallingConv(g->getCallingConv());
        if (g->getCallingConv() == CallingConv::Swift) c->addParamAttr(0, Attribute::SwiftSelf);
        // 変数やリストに触るもの
        if (!t.all && !is(r, {"gc", "cloud", "memo_begin", "memo_end"}) && t.name.compare(0, 5, "list_")) inside(c);
        if (P.memo && t.impure) store(ic(1), abs_(P.taint), MISC);
        return t.ret == 'b' ? ne0(c) : (V)c;
    }
    V call(const char *n, std::vector<V> a, bool far = false) { return call(id(n), std::move(a), far); }
    /// 引数が定数なら、前もって済ませられるもの。扱えなければ false
    bool settled(uint32_t r, uint32_t a) {
        if (is(r, {"pen_color"}) && is_const(P.arg[a]) && con(P.arg[a]).key && expand("fast_pen_ink")) {
            auto &c = con(P.arg[a]);
            extern_("ttw_f_fast_pen_ink", B.getVoidTy(), {i32, i32, i32}, {target, ic(int32_t(c.key)), ic(int32_t(c.ink))});
        } else if (is(r, {"pen_param"}) && is_const(P.arg[a]) && con(P.arg[a]).pen < 4 && expand("fast_pen_param")) {
            V v = num(P.arg[a + 1]), add = B.CreateZExt(truth(P.arg[a + 2]), i32);
            extern_("ttw_f_fast_pen_param", B.getVoidTy(), {i32, i32, f64, i32}, {target, ic(int32_t(con(P.arg[a]).pen)), v, add});
        } else return false;
        if (P.memo && P.rt[r].impure) store(ic(1), abs_(P.taint), MISC);
        return true;
    }
    CallInst *extern_(const char *n, Type *ret, std::vector<Type *> t, std::vector<V> a) {
        t.insert(t.begin(), ptr); a.insert(a.begin(), base);
        auto fn = M.getOrInsertFunction(n, FunctionType::get(ret, t, false));
        self_arg(cast<Function>(fn.getCallee()));
        auto *c = B.CreateCall(fn, a); c->setCallingConv(CallingConv::Swift); c->addParamAttr(0, Attribute::SwiftSelf);
        return c;
    }
    Function *function(uint32_t g) {
        bool pred = g >= P.funcs.size();
        auto n = P.symbol(g);
        if (auto *x = M.getFunction(n)) return x;
        std::vector<Type *> a{ptr};
        Type *ret = i32;
        if (pred) a.push_back(i32);
        else if (P.funcs[g].yields) { a.push_back(i32); a.push_back(i32); }
        else { a.push_back(i32); for (uint32_t k = 0; k < P.funcs[g].nparams; k++) a.push_back(f64); if (!P.funcs[g].retires) ret = B.getVoidTy(); }
        auto *x = Function::Create(FunctionType::get(ret, a, false), GlobalValue::ExternalLinkage, n, M);
        self_arg(x);
        return x;
    }

    // ---- 計算済みの値の再利用 ----
    const Ex &ex(uint32_t e) const { return P.ex[e]; }
    const Con &con(uint32_t e) const { return P.con[P.ex[e].a]; }
    bool is_const(uint32_t e) const { return ex(e).op == CONST; }
    bool cf(uint32_t e, uint32_t fl) const { return is_const(e) && con(e).fl & fl; }
    template<class Fn> void kids(uint32_t e, Fn fn) const {
        auto &x = ex(e);
        if (x.op == BIN) { fn(x.a); fn(x.b); } else if (x.op == UN) fn(x.a); else if (x.op == LGET || x.op == LHAS || x.op == LFIND) fn(x.b);
        else if (x.op == RT) { uint32_t k = x.a; for (char c : P.rt[x.b].args) if (c != 't') fn(P.arg[k++]); } else if (x.op == CALL) for (uint32_t i = 0; i < P.funcs[x.b].nparams; i++) fn(P.arg[x.a + i]);
    }
    template<class Fn> void exprs(const St &s, Fn fn) const {
        switch (s.op) {
        case SET: case LADD: case LDEL: fn(s.b); break;
        case LINS: case LREP: fn(s.b); fn(s.c); break;
        case IF: case REPEAT: case WHILE: case FOREACH: case WAIT: case WAITUNTIL: fn(s.a); break;
        case RETURN: if (s.fl) fn(s.a); break;
        case SCALL: for (uint32_t i = 0; i < P.funcs[s.a].nparams; i++) fn(P.arg[s.b + i]); break;
        case SRT: case POLL: case PROMISE: { uint32_t k = s.b; for (char c : P.rt[s.a].args) if (c != 't') fn(P.arg[k++]); break; }
        }
    }
    template<class Fn> void blocks(const St &s, Fn fn) const {
        if (s.op == IF) { fn(Block_{s.b, s.c}); fn(Block_{s.d, s.e}); } else if (s.op == REPEAT || s.op == WHILE || s.op == FOREACH) fn(Block_{s.b, s.c});
    }
    uint8_t ty(uint32_t e) const { return ex(e).op == VAR && int_of(ex(e).a) >= 0 ? uint8_t(NUM) : ex(e).ty; }
    uint32_t key(uint32_t e) const {
        // 添字が文字列 "random" になり得るなら毎回読む
        if (P.has_random && ex(e).op == LGET && ty(ex(e).b) & STR) return NO;
        return ex(e).canon;
    }
    V find(uint32_t k, uint8_t mode) const { if (k != NO) for (size_t i = avail.size(); i--;) if (avail[i].key == k && avail[i].mode == mode) return avail[i].v; return nullptr; }
    bool keep(uint32_t k, uint8_t mode, V v) {
        if (k == NO || nocache) return false;
        // 数値に直した値は、あると分かったうえで検査を省いた式が後で使うので、追い出さない
        if (avail.size() >= 40) for (size_t i = 0; i < avail.size(); i++) if (avail[i].mode != 3) { avail.erase(avail.begin() + i); break; }
        avail.push_back({k, mode, v});
        return true;
    }
    void kill(uint64_t mask) {
        std::erase_if(checked, [&](auto &c) { return P.deps[c.key] & mask; });
        std::erase_if(avail, [&](auto &a) { return P.deps[a.key] & mask; });
    }
    /// 分岐やループの終わり。base のうち今も有効なものだけ残す
    void rejoin(const std::vector<Av> &base) { std::erase_if(avail, [&](auto &a) { return std::find(base.begin(), base.end(), a) == base.end(); }); }
    void kill_params() { std::erase_if(avail, [&](auto &a) { return P.has_param[a.key]; }); }
    uint64_t mask_of(Block_ b) const {
        uint64_t m = 0;
        for (uint32_t i = b.a; i < b.a + b.n; i++) {
            auto &s = P.st[i];
            if (s.op <= LREP) m |= bit(s.a); else if (s.op == FOREACH) m |= bit(s.d); else if (s.op == SCALL) m |= P.funcs[s.a].mask; else if (s.op == SRT) m |= ATTR;
            blocks(s, [&](Block_ c) { m |= mask_of(c); });
        }
        return m;
    }
    /// ループ内で変わらない部分式をループの前で計算しておく
    void hoist(Block_ b, uint32_t cond, uint64_t mask) {
        std::vector<std::pair<uint32_t, bool>> v, seen;
        if (cond != NO) hoistable(cond, mask, false, v);
        hoist_block(b, mask, true, v);
        for (auto [e, num] : v) {
            std::pair<uint32_t, bool> k{key(e), num};
            if (seen.size() >= 16 || std::find(seen.begin(), seen.end(), k) != seen.end()) continue;
            seen.push_back(k);
            if (num && as_num(e)) continue;
            V x = val(e);
            if (num) keep(k.first, 3, cast(x, ty(e)));
        }
    }
    void hoist_block(Block_ b, uint64_t mask, bool top, std::vector<std::pair<uint32_t, bool>> &out) {
        for (uint32_t i = b.a; i < b.a + b.n; i++) {
            auto &s = P.st[i];
            exprs(s, [&](uint32_t e) { hoistable(e, mask, false, out); });
            if (s.op == IF) { if (top) blocks(s, [&](Block_ c) { hoist_block(c, mask, false, out); }); } else blocks(s, [&](Block_ c) { hoist_block(c, mask, top, out); });
        }
    }
    /// num: 数値として使われるか。数値でないかもしれない値なら、数値に直したものも先に作っておく
    void hoistable(uint32_t e, uint64_t mask, bool num, std::vector<std::pair<uint32_t, bool>> &out) {
        uint32_t k = key(e); auto t = ty(e); auto op = ex(e).op;
        bool still = k != NO && !(P.deps[k] & mask);
        if (num && still && t != NUM && t != BOOL && (op == VAR || op == OFVAR || op == PARAM)) { out.push_back({e, true}); return; }
        if (still && (op == LGET || (is_arith(e) && !(t & (BOOL | STR))))) { if (!is_arith(e) || has_dep(e)) out.push_back({e, false}); return; }
        kids(e, [&](uint32_t c) { hoistable(c, mask, is_arith(e), out); });
    }
    bool has_dep(uint32_t e) const { auto op = ex(e).op; bool r = op == VAR || op == PARAM || op == LGET || op == LLEN || op == ATTR_; kids(e, [&](uint32_t c) { r = r || has_dep(c); }); return r; }

    /// タグ付き値にならない整数 (NaN は可: 添字では 0 と同じ)
    bool int_leaf(uint32_t e) const { return !(ty(e) & (BOOL | STR)) && !ex(e).frac && (is_arith(e) ? !risky(e) : true); }
    bool is_arith(uint32_t e) const { auto &x = ex(e); return x.op == BIN ? x.sub <= MOD : x.op == UN && x.sub != NOT; }
    /// 数値専用リストの読み出し (範囲外は0にできる)
    bool num_item(uint32_t e) const { return ex(e).op == LGET && P.vars[ex(e).a].ty == NUM; }
    /// raw() の結果が「正しい数値でないのに NaN」になり得るか
    bool risky(uint32_t e) const {
        auto &x = ex(e);
        if (x.op == CONST) return false;
        if (is_arith(e)) return x.op == BIN ? x.nan || risky(x.a) || risky(x.b) : ty(e) & NANT || risky(x.a);
        auto t = ty(e);
        return !(t == NUM || t == BOOL || t == STR || num_item(e) || (!P.has_return && as_num(e)));
    }
    /// 数値に直したものを既に持っていれば、それ
    V as_num(uint32_t e) const { if (is_arith(e)) return nullptr; auto k = key(e); if (V v = find(k, 2)) return v; return find(k, 3); }
    /// 演算子のオペランドのどれかが risky か (自分の結果の NaN は正当)
    bool kids_risky(uint32_t e) const { auto &x = ex(e); return x.op == BIN ? risky(x.a) || risky(x.b) : x.op == UN && risky(x.a); }

    // ---- 変数 ----
    bool own(uint32_t v) const { auto t = P.vars[v].target; return P.targets[t].cloneable && t == P.funcs[f].target; }
    V addr(uint32_t v) { return own(v) ? off(tptr, P.vars[v].off) : abs_(P.targets[P.vars[v].target].at + P.vars[v].off); }
    int prom_of(uint32_t v) const { for (size_t i = 0; i < prom.size(); i++) if (prom[i].var == v) return int(i); return -1; }
    int int_of(uint32_t v) const { for (size_t i = 0; i < im.size(); i++) if (im[i].var == v) return int(i); return -1; }
    bool int_on() const { return !im.empty(); }
    V load_var(uint32_t v) { return load(f64, addr(v), of_var(v)); }
    void store_var(uint32_t v, V x) { store(x, addr(v), of_var(v)); }
    V var_get(uint32_t v) {
        auto k = P.vars[v].canon;
        if (int n = int_of(v); n >= 0) {
            if (V x = find(k, 0)) return x;
            V x = tof(get(im[n].at)); keep(k, 0, x);
            return x;
        }
        if (int n = prom_of(v); n >= 0) return get(prom[n].at);
        if (V x = find(k, 0)) return x;
        V x = load_var(v); keep(k, 0, x);
        return x;
    }
    V param(uint32_t p) {
        if (!inl.empty()) { if (p >= inl.back().args.size()) bad("引数"); return inl.back().args[p]; }
        if (coro) return load(f64, off(frame, 16 + 8 * uint64_t(p)), FRAME);
        if (root_f >= P.funcs.size() || p + 2 >= F->arg_size()) bad("引数");
        return F->getArg(2 + p);
    }
    V list_len(uint32_t l) { if (int n = prom_of(l); n >= 0) return get(prom[n].len); return zx(load(i32, off(addr(l), 4), of_head(l))); }
    /// 見出しの番地 (実行部に渡す)
    V list_addr(uint32_t l) { return own(l) ? B.CreateAdd(target, ic(P.vars[l].off)) : ic(P.targets[P.vars[l].target].at + P.vars[l].off); }
    /// 要素の番地。x: 0 始まり、範囲内。先頭の番地を持っていなければ、線形メモリの外へ出ないよう 32bit で計算する
    V item_at(uint32_t l, V x) {
        if (int n = prom_of(l); n >= 0) return B.CreateGEP(f64, get(prom[n].at), x);
        V p = load(i32, addr(l), of_head(l));
        return at32(B.CreateAdd(p, B.CreateShl(B.CreateTrunc(x, i32), 3)));
    }

    // ---- 属性 ----
    V attr(uint8_t a, V t) {
        auto g = [&](uint32_t o) { return load(f64, off(t, o), ATTRS); };
        switch (a) {
        case ARX: return g(P.x); case ARY: return g(P.y);
        case AX: case AY: { V l = g(a == AX ? P.x : P.y), r = round(l); return B.CreateSelect(B.CreateFCmpOLT(fn1(Intrinsic::fabs, B.CreateFSub(l, r)), fc(1e-9)), r, l); } // limitPrecision
        case ADIR: return g(P.dir); case ASIZE: return round(g(P.size)); case ARSIZE: return g(P.size); case AVOL: return g(P.volume);
        default: return B.CreateSIToFP(B.CreateAdd(load(i32, off(t, P.costume), ATTRS), ic(1)), f64);
        }
    }
    /// JS の Math.round: 半分は大きい方へ。0 になるときの符号は x と同じ
    V round(V x) {
        // 0 から遠い方へ丸めておき、負でちょうど半分だったときだけ1戻す
        V r = fn1(Intrinsic::round, x), half = B.CreateFCmpOEQ(B.CreateFSub(x, r), fc(0.5));
        return B.CreateSelect(half, B.CreateFNeg(B.CreateFSub(B.CreateFNeg(r), fc(1))), r);
    }
    V nan0(V x) { return B.CreateSelect(ord(x), x, fc(0)); }
    /// 値 (型 t) を正しい数値へ
    V cast(V x, uint8_t t) {
        if (t == NUM) return x;
        if (!(t & (BOOL | STR))) return nan0(x);
        if (!(t & NUM)) return call("tonum", {i(x)}, nocache > 0);
        return pick(ord(x), [&] { return x; }, [&] { return call("tonum", {i(x)}, true); }, likely);
    }

    // ---- 演算 ----
    V arith(uint32_t e, V a, V b) {
        auto &x = ex(e);
        if (x.op == BIN) switch (x.sub) {
        case ADD: return B.CreateFAdd(a, b); case SUB: return B.CreateFSub(a, b); case MUL: return B.CreateFMul(a, b); case DIV: return B.CreateFDiv(a, b);
        default: return modulo(a, b, x.b);
        }
        switch (x.sub) {
        case ROUND: return round(a); case ABS: return fn1(Intrinsic::fabs, a); case FLOOR: return fn1(Intrinsic::floor, a); case CEIL: return fn1(Intrinsic::ceil, a); case SQRT: return fn1(Intrinsic::sqrt, a);
        case SIN: return call("sin", {a}); case COS: return call("cos", {a}); case TAN: return call("tan", {a});
        case ASIN: case ACOS: case ATAN: return B.CreateFDiv(B.CreateFMul(call(x.sub == ASIN ? "asin" : x.sub == ACOS ? "acos" : "atan", {a}), fc(180)), fc(M_PI));
        case LN: return call("log", {a}); case LOG: return B.CreateFDiv(call("log", {a}), fc(M_LN10)); case EXP: return call("exp", {a});
        case POW10: return call("pow", {fc(10), a});
        }
        bad("演算");
    }
    V modulo(V a, V b, uint32_t y) {
        double k = is_const(y) ? con(y).num : 0;
        if (k >= 1 && k <= TWO53 && std::log2(k) == std::floor(std::log2(k)) && std::exp2(std::log2(k)) == k) {
            // 2の冪: a - floor(a/k)*k。結果が0なら a*0 で符号を合わせる
            V q = k == 1 ? fn1(Intrinsic::floor, a) : B.CreateFMul(fn1(Intrinsic::floor, B.CreateFMul(a, fc(1 / k))), fc(k)), r = B.CreateFSub(a, q);
            return B.CreateSelect(B.CreateFCmpUNE(r, fc(0)), r, B.CreateFMul(a, fc(0)));
        }
        // 除数 y が1以上の整数で |n| < 2^53 なら、trunc(|n|/y)*y も引き算の結果も正確に表せる。商が丸めで1ずれた場合だけ直す
        bool lit = k >= 1 && k < TWO53 && k == std::floor(k);
        V m = fn1(Intrinsic::fabs, a), ok = B.CreateFCmpOLT(m, fc(TWO53));
        if (!lit) { ok = B.CreateAnd(ok, B.CreateFCmpOGE(b, fc(1))); ok = B.CreateAnd(ok, B.CreateFCmpOEQ(fn1(Intrinsic::floor, b), b)); ok = B.CreateAnd(ok, B.CreateFCmpOLT(b, fc(TWO53))); }
        return pick(ok, [&] {
            // 引き算まで正確なので、掛け算と1つにまとめても同じ
            V q = fn1(Intrinsic::floor, B.CreateFDiv(m, b));
            V r = Triple(M.getTargetTriple()).isAArch64() ? (V)B.CreateIntrinsic(Intrinsic::fma, {f64}, {B.CreateFNeg(q), b, m}) : B.CreateFSub(m, B.CreateFMul(q, b));
            r = B.CreateSelect(B.CreateFCmpOLT(r, fc(0)), B.CreateFAdd(r, b), r);
            r = fn2(Intrinsic::copysign, r, a);
            return B.CreateSelect(B.CreateFCmpOLT(r, fc(0)), B.CreateFAdd(r, b), r);
        }, [&] { return call("fmod", {a, b}); }, likely);
    }

    /// 投機的な数値。途中に変換が必要な値があれば必ず NaN になる
    V raw(uint32_t e) {
        auto &x = ex(e); bool ar = is_arith(e); uint32_t k = key(e);
        if (int_on() && ar && iv(e)) {
            if (V v = find(k, 0)) return v;
            V v = tof(ie(e)); keep(k, 0, v);
            return v;
        }
        if (V v = as_num(e)) return v;
        auto t = ty(e);
        if ((ar || (t & NUM && t != BOOL)) && !num_item(e)) if (V v = find(k, 0)) return v;
        if (x.op == CONST) return fc(con(e).num);
        if (ar) { V a = raw(x.a), b = x.op == BIN ? raw(x.b) : nullptr; return arith(e, a, b); }
        if ((x.op == VAR || x.op == OFVAR || x.op == PARAM || x.op == ATTR_ || x.op == OFATTR) && t & NUM) return val(e);
        V v;
        if (t == BOOL) v = B.CreateUIToFP(truth(e), f64);
        else if (t == STR) v = cast(val(e), STR);
        else if (num_item(e)) { v = item(x.a, x.b, true); if (keep(k, 2, v)) return v; }
        else if (x.op == LGET) {
            // 範囲外は 0 として読む。空文字のまま混ぜると、式全体を計算し直すことになる
            if (V w = find(k, 4)) return w;
            v = item(x.a, x.b, true);
            if (keep(k, 4, v)) return v;
        } else { v = val(e); if (find(k, 0)) return v; }
        saved.push_back({e, v});
        return v;
    }
    V saved_of(uint32_t e) { for (size_t i = saved.size(); i--;) if (saved[i].first == e) return saved[i].second; return nullptr; }
    /// 正確な数値 (変換あり)。raw の後に使う
    V exact(uint32_t e) {
        auto &x = ex(e); auto t = ty(e);
        if (is_arith(e)) if (V v = find(key(e), 0)) return t & NANT ? nan0(v) : v;
        if (x.op == CONST) return raw(e);
        if (is_arith(e)) { V v = exact_op(e); return t & NANT ? nan0(v) : v; }
        if (V v = as_num(e)) return v;
        V v = saved_of(e);
        if (v) { if (t == BOOL || t == STR || num_item(e)) return v; }
        else if (t == BOOL) return B.CreateUIToFP(truth(e), f64);
        else if (V w = find(key(e), 4)) v = w; else v = val(e);
        if (t == NUM) return v;
        return t & (BOOL | STR) ? call("tonum", {i(v)}, true) : nan0(v);
    }
    /// 演算子の正確な結果 (NaN のまま)
    V exact_op(uint32_t e) { auto &x = ex(e); V a = exact(x.a), b = x.op == BIN ? exact(x.b) : nullptr; return arith(e, a, b); }

    /// 演算式を評価。as_num なら NaN→0 も行う
    V whole(uint32_t e, bool num_) {
        size_t n = saved.size(); bool nn = num_ && ty(e) & NANT; uint32_t k = key(e);
        if (V v = find(k, 0)) return nn ? nan0(v) : v;
        V v;
        if (!kids_risky(e)) { v = raw(e); keep(k, 0, v); if (nn) v = nan0(v); }
        else {
            V r = raw(e);
            v = pick(ord(r), [&] { return r; }, [&] { nocache++; V s = exact_op(e); if (nn) s = nan0(s); nocache--; return s; }, likely);
            if (!nn) keep(k, 0, v);
        }
        saved.resize(n);
        return v;
    }
    /// 正しい数値 (NaN にならない)
    V num(uint32_t e) {
        if (is_arith(e)) return whole(e, true);
        if (V v = as_num(e)) return v;
        if (is_const(e)) return raw(e);
        if (num_item(e)) { auto k = key(e); if (V v = find(k, 2)) return v; V v = item(ex(e).a, ex(e).b, true); keep(k, 2, v); return v; }
        auto t = ty(e);
        return t == BOOL ? B.CreateUIToFP(truth(e), f64) : cast(val(e), t);
    }
    /// 値 (種類の印が付き得る)
    V val(uint32_t e) {
        auto &x = ex(e); uint32_t k = key(e);
        switch (x.op) {
        case CONST: return bits(con(e).v);
        case VAR: return var_get(x.a);
        case OFVAR:
            if (int_of(x.a) >= 0) return var_get(x.a);
            if (int n = prom_of(x.a); n >= 0 && !P.targets[P.vars[x.a].target].cloneable) return get(prom[n].at);
            return load(f64, abs_(P.targets[P.vars[x.a].target].at + P.vars[x.a].off), of_var(x.a));
        case PARAM: return param(x.a);
        case LGET: { if (V v = find(k, 0)) return v; V v = item(x.a, x.b, false); keep(k, 0, v); return v; }
        case LLEN: return B.CreateUIToFP(list_len(x.a), f64);
        case LFIND: { V l = list_addr(x.a), v = boxed(x.b); return B.CreateSIToFP(call("list_find", {l, v}), f64); }
        case LTEXT: return d(call("list_text", {list_addr(x.a)}));
        case ATTR_: { if (V v = find(k, 0)) return v; V v = attr(x.sub, tptr); keep(k, 0, v); return v; }
        case OFATTR: return attr(x.sub, abs_(P.targets[x.a].at));
        case CALL: {
            if (stirs_f(x.b)) stir_here();
            store(lc(int64_t(EMPTY)), abs_(P.ret), MISC);
            if (!P.funcs[x.b].yields) plain_call(x.b, x.a, NO);
            return load(f64, abs_(P.ret), MISC);
        }
        case RT: {
            uint32_t r = x.b, a = x.a;
            if (auto j = join_of(r, a)) {
                // 連結してすぐ1文字/長さだけ使うなら、文字列を作らない
                if (is(r, {"length"})) { V p = str_len(j->first), q = str_len(j->second); return B.CreateFAdd(p, q); }
                return letter(P.arg[a], j->first, j->second);
            }
            if (is(r, {"length"})) return str_len(P.arg[a]);
            if (is(r, {"letter"})) return letter(P.arg[a], P.arg[a + 1], NO);
            if (is(r, {"random"})) if (int q = random_kind(a); q >= 0) { stir_here(); V l = num(P.arg[a]), h = num(P.arg[a + 1]); return call(q ? "random_int" : "random_float", {l, h}); }
            if (P.rt[r].ret != 'b') {
                if (!P.rt[r].steady) stir_here();
                V v = call(r, rt_args(r, a));
                return P.rt[r].ret == 'v' ? d(v) : P.rt[r].ret == 'i' ? B.CreateSIToFP(v, f64) : v;
            }
            break;
        }
        }
        if (is_arith(e)) return whole(e, false);
        return d(B.CreateOr(zx(truth(e)), lc(int64_t(FALSE_))));
    }
    V boxed(uint32_t e) { return is_const(e) ? lc(int64_t(con(e).v)) : i(val(e)); }

    // ---- 文字列 ----
    V is_heap(V l) { return B.CreateICmpEQ(B.CreateLShr(l, 48), lc(T_HEAP)); }
    V str_ptr(V l) { return at32(B.CreateTrunc(l, i32)); }
    /// 文字数。長い文字列ならヘッダを直接読む
    V str_len(uint32_t e) {
        if (is_const(e)) return fc(con(e).len);
        V l = boxed(e);
        if (!(ty(e) & STR)) return call("length", {l});
        return pick(is_heap(l), [&] { return B.CreateUIToFP(load(i32, str_ptr(l), HEAP), f64); }, [&] { return call("length", {l}); });
    }
    /// x (続きがあれば x と y の連結) の i 文字目。平らな Latin-1 文字列なら直接読む
    V letter(uint32_t at, uint32_t x, uint32_t y) {
        const char *slow = y != NO ? "letter2" : "letter";
        V n = num(at), l = boxed(x), u = nullptr;
        if (!(ty(x) & STR) || (is_const(x) && !cf(x, C_HEAP))) { std::vector<V> a{n, l}; if (y != NO) a.push_back(boxed(y)); return d(call(slow, a)); }
        if (y != NO) u = boxed(y);
        auto *no = bb("slow"), *j = bb("j");
        br_if(B.CreateNot(is_heap(l)), no);
        V p = str_ptr(l);
        br_if(ne0(load(i8, off(p, 4), HEAP)), no); // 種類が LATIN (0) 以外
        V k = B.CreateSub(tol(n), lc(1));
        br_if(B.CreateICmpUGE(k, zx(load(i32, p, HEAP))), no);
        V c = load(i8, B.CreateGEP(i8, off(p, 16), k), HEAP);
        br_if(eq0(c), no);
        V r = B.CreateOr(zx(c), lc(int64_t(EMPTY)));
        auto *here = B.GetInsertBlock(); go(j);
        on(no);
        std::vector<V> a{n, l}; if (u) a.push_back(u);
        V s = call(slow, a); auto *there = B.GetInsertBlock(); go(j);
        on(j);
        auto *q = B.CreatePHI(i64, 2); q->addIncoming(r, here); q->addIncoming(s, there);
        return d(q);
    }
    /// 乱数の種類が静的に決まるなら 整数か否か (-1: 決まらない)
    int random_kind(uint32_t a) const {
        auto k = [&](uint32_t e) -> int { if (is_const(e)) return cf(e, C_STR) ? !cf(e, C_DOT) : !cf(e, C_FRAC); return !(ty(e) & (STR | BOOL)) && !ex(e).frac ? 1 : -1; };
        int x = k(P.arg[a]), y = k(P.arg[a + 1]);
        return x == 1 && y == 1 ? 1 : x == 0 || y == 0 ? 0 : -1;
    }
    std::optional<std::pair<uint32_t, uint32_t>> join_of(uint32_t r, uint32_t a) {
        if (is(r, {"length"})) {} else if (is(r, {"letter"})) a++; else return {};
        auto &x = ex(P.arg[a]);
        if (x.op == RT && is(x.b, {"join"})) return {{P.arg[x.a], P.arg[x.a + 1]}};
        return {};
    }
    std::vector<V> rt_args(uint32_t r, uint32_t a) {
        std::vector<V> l;
        for (char k : P.rt[r].args) {
            if (k == 't') { l.push_back(target); continue; }
            uint32_t e = P.arg[a++];
            l.push_back(k == 'n' ? num(e) : k == 'm' ? is_arith(e) ? whole(e, false) : num(e) : k == 'b' ? B.CreateZExt(truth(e), i32) : boxed(e));
        }
        return l;
    }

    // ---- リスト ----
    /// 整数の葉 ± 定数 なら (葉, 定数)
    std::optional<std::pair<uint32_t, int32_t>> split(uint32_t e) const {
        auto &x = ex(e);
        auto c = [&](uint32_t e) -> std::optional<int32_t> { if (!is_const(e)) return {}; double n = con(e).num; if (n == std::floor(n) && std::fabs(n) < 1e9) return int32_t(n); return {}; };
        if (x.op != BIN) return {};
        if (x.sub == ADD) { if (auto k = c(x.b)) if (int_leaf(x.a)) return {{x.a, *k}}; if (auto k = c(x.a)) if (int_leaf(x.b)) return {{x.b, *k}}; }
        if (x.sub == SUB) if (auto k = c(x.b)) if (int_leaf(x.a)) return {{x.a, -*k}};
        return {};
    }
    /// 添字 + k (i64)。範囲外なら、符号無しで比べたときにどの長さよりも大きくなる
    V index(uint32_t e, int64_t k) {
        if (cf(e, C_NUM)) { double n = con(e).num; return lc((n != n ? 0 : n < -2147483648.0 ? INT32_MIN : n > 2147483647.0 ? INT32_MAX : int64_t(n)) + k); }
        V v;
        if (int_on() && index_int(e)) v = ie(e);
        else if (auto s = split(e)) return index(s->first, k + s->second);
        else { uint32_t c = key(e); v = find(c, 1); if (!v) { v = tol(raw(e)); keep(c, 1, v); } }
        return k ? B.CreateAdd(v, lc(k)) : v;
    }
    /// 添字の正確な値
    V index_slow(uint32_t e) { if (is_arith(e)) return i(exact_op(e)); if (V v = saved_of(e)) return i(v); return i(val(e)); }
    bool idx_risky(uint32_t e) const {
        // 文字列定数 "last" なども遅い経路へ
        if (int_on() && index_int(e)) return false;
        if (is_const(e)) return !cf(e, C_NUM);
        // NaN は 0 と同じく範囲外なので、タグ付きの値になり得なければ遅い経路は要らない
        return is_arith(e) ? !split(e) && kids_risky(e) : ty(e) & (BOOL | STR);
    }
    /// 添字を (変数の番号, 式, 足す数) に分ける
    struct IK { uint32_t key, x; int32_t k; };
    std::optional<IK> index_key(uint32_t e) const {
        auto s = split(e).value_or(std::pair<uint32_t, int32_t>{e, 0});
        if (ex(s.first).op != VAR || !int_leaf(s.first) || std::abs(s.second) >= 1 << 20) return {};
        auto k = key(s.first);
        if (k == NO) return {};
        return IK{k, s.first, s.second};
    }
    /// 範囲内と分かっている要素の番地
    V checked_at(uint32_t l, uint32_t e) {
        if (checked.empty() && sure.empty()) return nullptr;
        auto q = index_key(e);
        if (!q) return nullptr;
        for (auto &s : sure) if (s.list == l && s.key == q->key) return B.CreateGEP(f64, s.at, index(q->x, q->k));
        for (auto &c : checked) if (c.list == l && c.key == q->key && c.lo <= q->k && q->k <= c.hi) return item_at(l, index(q->x, q->k - 1));
        return nullptr;
    }
    V item(uint32_t l, uint32_t e, bool num_) {
        auto read = [&](V p) { return load(f64, p, of_items(l)); };
        if (V a = checked_at(l, e)) return read(a);
        auto slow = [&](V k) { V h = list_addr(l); return num_ ? call("list_get_num", {h, k}) : d(call("list_get", {h, k})); };
        if ((is_const(e) && !cf(e, C_NUM)) || ty(e) == STR) return slow(boxed(e));
        size_t n = saved.size();
        V x = index(e, -1);
        V v = pick(B.CreateICmpULT(x, list_len(l)), [&] { return read(item_at(l, x)); }, [&]() -> V {
            if (!idx_risky(e)) return num_ ? fc(0) : bits(EMPTY);
            nocache++; V k = index_slow(e); nocache--;
            return slow(k);
        }, likely);
        saved.resize(n);
        return v;
    }
    /// 最内ループの本体で読み書きする添字を集める。範囲検査をまとめる価値があれば、その列
    std::vector<Range> ranges(Block_ b) {
        std::vector<Hit> hits; std::vector<uint32_t> gone; uint32_t size = 0;
        if (nocache || !checked.empty() || !scan(b, hits, gone, size) || size > 160 || size > dup) return {};
        std::vector<Range> out;
        for (auto &h : hits) {
            auto it = std::find_if(out.begin(), out.end(), [&](auto &r) { return r.list == h.list && r.key == h.key; });
            if (it != out.end()) { it->lo = std::min(it->lo, h.k); it->hi = std::max(it->hi, h.k); } else out.push_back({h.list, h.key, h.x, h.k, h.k});
        }
        // 検査が減らないものは外す
        std::erase_if(out, [&](auto &r) { return std::count_if(hits.begin(), hits.end(), [&](auto &h) { return h.list == r.list && h.key == r.key; }) <= 1 + (r.lo != r.hi); });
        int checks = 0, total = 0;
        for (auto &r : out) checks += 1 + (r.lo != r.hi);
        for (auto &h : hits) total += std::any_of(out.begin(), out.end(), [&](auto &r) { return r.list == h.list && r.key == h.key; });
        if (total < checks + 2) out.clear();
        return out;
    }
    /// 偽: ループや呼び出しなど、まとめられない文がある
    bool scan(Block_ b, std::vector<Hit> &hits, std::vector<uint32_t> &gone, uint32_t &size) const {
        auto hit = [&](uint32_t l, uint32_t e, bool w) {
            auto q = index_key(e);
            if (!q || prom_of(l) < 0) return;
            for (auto &s : sure) if (s.list == l && s.key == q->key) return;
            if (std::find(gone.begin(), gone.end(), ex(q->x).a) != gone.end()) return;
            for (auto &h : hits) if (h.list == l && h.key == q->key && h.k == q->k && h.wr == w) return;
            hits.push_back({l, q->key, q->x, q->k, w});
        };
        for (uint32_t i = b.a; i < b.a + b.n; i++) {
            auto &s = P.st[i];
            size++;
            std::vector<uint32_t> todo;
            exprs(s, [&](uint32_t e) { todo.push_back(e); });
            while (!todo.empty()) {
                uint32_t e = todo.back(); todo.pop_back();
                size++;
                if (ex(e).op == LGET) hit(ex(e).a, ex(e).b, false);
                if (ex(e).op == CALL) return false;
                kids(e, [&](uint32_t c) { todo.push_back(c); });
            }
            if (s.op == SET) gone.push_back(s.a);
            else if (s.op == LREP) hit(s.a, s.b, true);
            else if (s.op == IF) { if (!scan({s.b, s.c}, hits, gone, size) || !scan({s.d, s.e}, hits, gone, size)) return false; }
            else if (s.op != SRT) return false;
        }
        return true;
    }
    uint32_t block_size(Block_ b) const { std::vector<Hit> h; std::vector<uint32_t> g; uint32_t n = 0; scan(b, h, g, n); return n; }
    /// ループの本体。添字の範囲を先にまとめて調べ、全て範囲内なら検査のない版を使う
    void body(Block_ b) {
        auto rs = ranges(b);
        if (rs.empty()) return block(b, false);
        dup -= block_size(b);
        V ok = nullptr;
        for (auto &r : rs) for (int32_t k : {r.lo, r.hi}) { V x = index(r.x, int64_t(k) - 1), c = B.CreateICmpULT(x, list_len(r.list)); ok = ok ? B.CreateAnd(ok, c) : c; if (r.lo == r.hi) break; }
        branch(ok, [&] { for (auto &r : rs) checked.push_back({r.list, r.key, r.lo, r.hi}); block(b, false); checked.clear(); }, [&] { block(b, false); }, likely);
    }
    /// 分岐する (c が無ければ、式 cond の真偽で)。どちらの道でも有効なままの値だけを残す
    void branch(V c, const std::function<void()> &a, const std::function<void()> &b, MDNode *w = nullptr, uint32_t cond = NO) {
        auto *t = bb("then"), *e = b ? bb("else") : nullptr, *j = bb("end");
        if (c) B.CreateCondBr(c, t, b ? e : j, w); else jump(cond, t, b ? e : j);
        auto old = avail;
        on(t); a(); go(j);
        if (b) { auto mid = std::move(avail); avail = old; on(e); b(); go(j); rejoin(mid); }
        rejoin(old);
        on(j);
    }

    // ---- 真偽 ----
    struct Fork { BasicBlock *t, *f; };
    std::optional<Fork> fork;
    /// e の真偽で分かれる。比べた所からそれぞれの行き先へ直に飛び、真偽を値にはしない
    void jump(uint32_t e, BasicBlock *t, BasicBlock *f) {
        auto &x = ex(e);
        if (x.op == UN && x.sub == NOT) return jump(x.a, f, t);
        if (x.op == BIN && (x.sub == AND || x.sub == OR) && !cheap(x.b)) {
            auto *m = bb("and");
            if (x.sub == AND) jump(x.a, m, f); else jump(x.a, t, m);
            on(m);
            auto old = avail;
            jump(x.b, t, f);
            return rejoin(old);
        }
        V c;
        if (x.op == BIN && (x.sub == EQ || x.sub == LT)) { fork = Fork{t, f}; c = cmp(x.sub, x.a, x.b); fork.reset(); } else c = truth(e);
        if (c) B.CreateCondBr(c, t, f);
    }
    /// 偽なら to へ
    void unless(uint32_t e, BasicBlock *to) { auto *n = bb(); jump(e, n, to); on(n); }
    V truth(uint32_t e) {
        auto &x = ex(e);
        switch (x.op) {
        case CONST: return B.getInt1(cf(e, C_TRUE));
        case UN: if (x.sub == NOT) return B.CreateNot(truth(x.a)); break;
        case BIN:
            if (x.sub == EQ || x.sub == LT) return cmp(x.sub, x.a, x.b);
            if (x.sub == AND || x.sub == OR) {
                bool an = x.sub == AND;
                V a = truth(x.a);
                if (cheap(x.b)) { V b = truth(x.b); return an ? B.CreateAnd(a, b) : B.CreateOr(a, b); }
                auto old = avail;
                V r = an ? pick(a, [&] { return truth(x.b); }, [&]() -> V { return B.getFalse(); }) : pick(a, [&]() -> V { return B.getTrue(); }, [&] { return truth(x.b); });
                rejoin(old);
                return r;
            }
            break;
        case LHAS: { V l = list_addr(x.a), v = boxed(x.b); return call("list_has", {l, v}); }
        case RT: if (P.rt[x.b].ret == 'b') return call(x.b, rt_args(x.b, x.a)); break;
        }
        auto t = ty(e); V v = val(e);
        if (t == BOOL) return B.CreateTrunc(i(v), i1);
        if (!(t & (BOOL | STR))) return B.CreateFCmpONE(v, fc(0)); // 0 と NaN は偽
        return call("tobool", {i(v)});
    }
    bool cheap(uint32_t e) const {
        auto &x = ex(e);
        if (x.op == UN && x.sub == NOT) return cheap(x.a);
        if (x.op != BIN || (x.sub != EQ && x.sub != LT)) return false;
        auto ok = [&](uint32_t e) { auto &y = ex(e); return (y.op == CONST || y.op == PARAM || y.op == VAR || (y.op == ATTR_ && (y.sub == ADIR || y.sub == ACOST || y.sub == ARX))) && ty(e) == NUM; };
        return ok(x.a) && ok(x.b);
    }
    /// fork があれば、値を返す代わりに、そこへ分かれて nullptr を返すことがある
    V cmp(uint8_t op, uint32_t x, uint32_t y) {
        auto to = fork; fork.reset();
        if (int_on() && iv(x) && iv(y)) { V a = ie(x), b = ie(y); return op == EQ ? B.CreateICmpEQ(a, b) : B.CreateICmpSLT(a, b); }
        const char *full = op == EQ ? "eq" : "lt";
        auto tx = ty(x), ty_ = ty(y);
        if (op == EQ) for (int side = 0; side < 2; side++) {
            uint32_t c = side ? y : x, z = side ? x : y; auto tz = side ? tx : ty_;
            if (!is_const(c)) continue;
            auto &k = con(c); double s = k.cmp;
            bool one = ex(z).op == RT && is(ex(z).b, {"letter"});
            if (one && s >= 0) {
                // 1文字以下の文字列と数の比較。数字と等しくなるのはその数字だけ (0 はタブとも等しい)
                if (s > 9 || s != std::floor(s)) { val(z); return B.getFalse(); }
                if (s > 0) return B.CreateICmpEQ(boxed(z), lc(int64_t(EMPTY | (48 + uint64_t(s)))));
            }
            if (std::isfinite(s) && !(tz & NUM)) return call("eq_n", {boxed(z), fc(s)});
            if (s != s && k.fl & C_STR) {
                if (k.fl & C_WORD) break;
                if (!(tz & (BOOL | STR))) { val(z); return B.getFalse(); }
                // 短いASCII文字列: 英字の大小のビットを揃えてビット列を比べるだけでよい。
                // 小文字にすると k になる非Latin-1の文字があるので k は除く
                if (k.fl & C_MASK && !(tz & BOOL && k.fl & C_TF)) return B.CreateICmpEQ(B.CreateOr(boxed(z), lc(int64_t(k.mask))), lc(int64_t(k.v | k.mask)));
                if (k.fl & C_LONG) return eq_long(z, k.v, k.llen);
                V l = boxed(z), v = lc(int64_t(k.v));
                if (!(tz & NUM)) return call("eq_s", {l, v});
                // 数値なら必ず偽
                return pick(ord(d(l)), [&]() -> V { return B.getFalse(); }, [&] { return call("eq_s", {l, v}); });
            }
        }
        auto nonnum = [&](uint32_t e, uint8_t t) { return !(t & NUM) && !(is_const(e) && con(e).cmp == con(e).cmp); };
        if (nonnum(x, tx) || nonnum(y, ty_)) { V a = boxed(x), b = boxed(y); return call(full, {a, b}); }
        size_t n = saved.size();
        auto safe = [&](uint32_t e) { return is_const(e) || ((is_arith(e) ? !kids_risky(e) : true) && ty(e) == NUM); };
        bool ok = safe(x) && safe(y);
        auto eval = [&](uint32_t e) { return is_arith(e) || is_const(e) ? raw(e) : val(e); };
        V a = eval(x), b = eval(y);
        auto fast = [&] { return op == EQ ? B.CreateFCmpOEQ(a, b) : B.CreateFCmpOLT(a, b); };
        if (ok) { saved.resize(n); return fast(); }
        auto slow = [&] {
            nocache++;
            auto again = [&](uint32_t e, V v) { return is_const(e) ? lc(int64_t(con(e).v)) : i(is_arith(e) ? exact_op(e) : v); };
            auto fin = [&](uint32_t e) { return is_const(e) && std::isfinite(con(e).cmp); };
            V q;
            // 定数の数との比較は専用の関数へ
            if (op == EQ && fin(y)) q = call("eq_n", {again(x, a), fc(con(y).cmp)});
            else if (op == EQ && fin(x)) q = call("eq_n", {again(y, b), fc(con(x).cmp)});
            else { V p = again(x, a), s = again(y, b); q = call(full, {p, s}); }
            nocache--;
            return q;
        };
        V r = nullptr;
        if (to) {
            auto *no = bb("slow"), *yes = bb("num");
            B.CreateCondBr(B.CreateFCmpORD(a, b), yes, no, likely);
            on(yes); B.CreateCondBr(fast(), to->t, to->f);
            on(no); B.CreateCondBr(slow(), to->t, to->f);
        } else r = pick(B.CreateFCmpORD(a, b), fast, slow, likely);
        saved.resize(n);
        return r;
    }
    /// 数でも真偽値でもない7文字以上の ASCII 文字列 v (n 文字) と等しいか。ほとんどは、長い文字列でないか長さが違うことで決まる
    V eq_long(uint32_t z, uint64_t v, uint32_t n) {
        V l = boxed(z);
        auto *j = bb("j"); std::vector<std::pair<V, BasicBlock *>> in;
        auto leave = [&](V c, bool r) { in.push_back({B.getInt1(r), B.GetInsertBlock()}); br_if(c, j); };
        leave(B.CreateNot(is_heap(l)), false);
        leave(B.CreateICmpEQ(l, lc(int64_t(v))), true);
        // 種類 (LATIN = 0) と長さ
        V p = str_ptr(l);
        leave(B.CreateAnd(eq0(load(i8, off(p, 4), HEAP)), B.CreateICmpNE(load(i32, p, HEAP), ic(n))), false);
        V r = call("eq_s", {l, lc(int64_t(v))});
        in.push_back({r, B.GetInsertBlock()}); go(j);
        on(j);
        auto *q = B.CreatePHI(i1, in.size());
        for (auto &[x, b] : in) q->addIncoming(x, b);
        return q;
    }

    // ---- 整数の区間 (src/ints.rs) ----
    static std::optional<int64_t> const_int(const Con &c) { double n = c.num; if (!(c.fl & C_NUM) || n != std::floor(n) || std::fabs(n) >= 1e15 || (n == 0 && std::signbit(n))) return {}; return int64_t(n); }
    std::optional<int64_t> cint(uint32_t e) const { if (!is_const(e)) return {}; return const_int(con(e)); }
    /// 式の値が必ず正確な整数 (-0 を除く) なら、その区間
    std::optional<Iv> iv(uint32_t e) const {
        if (im.empty()) return {};
        auto &x = ex(e); Iv r;
        switch (x.op) {
        case CONST: { auto n = cint(e); if (!n) return {}; r = {*n, *n}; break; }
        case VAR: { int n = int_of(x.a); if (n < 0) return {}; r = im[n].now; break; }
        case LLEN: r = {0, UINT32_MAX}; break;
        case BIN: {
            if (x.sub > MOD || x.sub == DIV) return {};
            auto a = iv(x.a); if (!a) return {};
            auto b = iv(x.b); if (!b) return {};
            if (x.sub == ADD) r = {a->first + b->first, a->second + b->second};
            else if (x.sub == SUB) r = {a->first - b->second, a->second - b->first};
            else if (x.sub == MUL) {
                // 0 × 負 は -0
                auto zero = [](Iv a) { return a.first <= 0 && a.second >= 0; };
                if ((zero(*a) && b->first < 0) || (zero(*b) && a->first < 0)) return {};
                double p[] = {double(a->first) * b->first, double(a->first) * b->second, double(a->second) * b->first, double(a->second) * b->second};
                double lo = *std::min_element(p, p + 4), hi = *std::max_element(p, p + 4);
                if (lo <= -double(EXACT) || hi >= double(EXACT)) return {};
                r = {int64_t(lo), int64_t(hi)};
            } else { if (a->first < 0 || b->first < 1) return {}; r = {0, std::min(a->second, b->second - 1)}; }
            break;
        }
        case UN: {
            if (x.sub == FLOOR || x.sub == ROUND || x.sub == CEIL) {
                auto q = quotient(x.a);
                // 整数 ÷ 正の定数。x < 2^52 なら、丸めた商の切り捨て・四捨五入は正確な商のものと同じ
                if (q && x.sub != CEIL) { auto a = iv(q->first); if (!a || a->first < 0 || a->second >= EXACT / 4 || q->second >= int64_t(1) << 31) return {}; r = {0, a->second / q->second + 1}; }
                else { auto a = iv(x.a); if (!a) return {}; r = *a; }
            } else if (x.sub == ABS) { auto a = iv(x.a); if (!a) return {}; r = {0, std::max(std::abs(a->first), std::abs(a->second))}; }
            else return {};
            break;
        }
        default: return {};
        }
        if (r.first <= -EXACT || r.second >= EXACT) return {};
        return r;
    }
    std::optional<std::pair<uint32_t, int64_t>> quotient(uint32_t e) const {
        if (ex(e).op == BIN && ex(e).sub == DIV) if (auto c = cint(ex(e).b)) if (*c >= 1) return {{ex(e).a, *c}};
        return {};
    }
    /// iv(e) がある式を i64 で計算する
    V ie(uint32_t e) {
        auto &x = ex(e);
        switch (x.op) {
        case CONST: return lc(*cint(e));
        case VAR: return get(im[int_of(x.a)].at);
        case LLEN: return list_len(x.a);
        case BIN: { V a = ie(x.a), b = ie(x.b); return x.sub == ADD ? B.CreateNSWAdd(a, b) : x.sub == SUB ? B.CreateNSWSub(a, b) : x.sub == MUL ? B.CreateNSWMul(a, b) : B.CreateURem(a, b); }
        case UN:
            if (x.sub == ABS) return B.CreateIntrinsic(Intrinsic::abs, {i64}, {ie(x.a), B.getTrue()});
            if (auto q = quotient(x.a)) { V n = ie(q->first); return x.sub == ROUND ? B.CreateUDiv(B.CreateNUWAdd(B.CreateNUWMul(n, lc(2)), lc(q->second)), lc(2 * q->second)) : B.CreateUDiv(n, lc(q->second)); }
            return ie(x.a);
        }
        bad("整数");
    }
    /// 添字に使う整数
    bool index_int(uint32_t e) const { if (is_const(e)) return false; auto r = iv(e); return r && r->first > -(int64_t(1) << 31) && r->second < int64_t(1) << 32; }
    void int_join(const std::vector<IntVar> &o) { for (size_t i = 0; i < im.size() && i < o.size(); i++) im[i].now = {std::min(im[i].now.first, o[i].now.first), std::max(im[i].now.second, o[i].now.second)}; }
    /// 文を順に追い、区間と損得を数える。整数で持てない変数が見つかったら、その番号
    uint32_t int_walk(Block_ b, int &score) {
        for (uint32_t i = b.a; i < b.a + b.n; i++) {
            auto &s = P.st[i];
            if (s.op == SET) {
                int k = int_of(s.a);
                if (k >= 0) { auto r = iv(s.b); if (!r) return s.a; gain(s.b, true, score); im[k].now = *r; } else gain(s.b, false, score);
            } else if (s.op == IF) {
                gain(s.a, false, score);
                auto old = im;
                if (auto v = int_walk({s.b, s.c}, score); v != NO) return v;
                std::swap(im, old);
                if (auto v = int_walk({s.d, s.e}, score); v != NO) return v;
                int_join(old);
            } else { exprs(s, [&](uint32_t e) { gain(e, false, score); }); if (s.op == LREP && index_int(s.b)) score += 3; }
        }
        return NO;
    }
    /// 整数にしたときの得 (おおよそのサイクル数)。want: 整数のまま使われるか
    void gain(uint32_t e, bool want, int &score) const {
        auto &x = ex(e); bool in = bool(iv(e));
        if (in && !want && x.op != CONST) score -= 3;
        if (x.op == BIN && (x.sub == EQ || x.sub == LT)) { bool k = iv(x.a) && iv(x.b); gain(x.a, k, score); gain(x.b, k, score); }
        else if (x.op == BIN && in) { score += x.sub == MOD ? 8 : x.sub == MUL ? 0 : 2; gain(x.a, true, score); gain(x.b, true, score); }
        else if (x.op == UN && in) { if (auto q = quotient(x.a)) { score += 4; gain(q->first, true, score); } else { score += 2; gain(x.a, true, score); } }
        else if (x.op == LGET) { bool k = index_int(x.b); if (k) score += 3; gain(x.b, k, score); }
        else kids(e, [&](uint32_t c) { gain(c, false, score); });
    }
    /// 中に別のループ・呼び出し・途中で抜ける文がなく、小さいか
    bool int_ok(Block_ b, uint32_t &size) const {
        for (uint32_t i = b.a; i < b.a + b.n; i++) {
            auto &s = P.st[i];
            size++;
            bool ok = true;
            std::vector<uint32_t> todo;
            exprs(s, [&](uint32_t e) { todo.push_back(e); });
            while (!todo.empty()) { uint32_t e = todo.back(); todo.pop_back(); size++; ok &= ex(e).op != CALL && !(ex(e).op == RT && P.rt[ex(e).b].all); kids(e, [&](uint32_t c) { todo.push_back(c); }); }
            if (!ok || size >= 200) return false;
            if (s.op <= LREP) continue;
            if (s.op == IF) { if (!int_ok({s.b, s.c}, size) || !int_ok({s.d, s.e}, size)) return false; }
            else if (s.op != SRT || P.rt[s.a].all) return false;
        }
        return true;
    }
    template<class Fn> void each_stmt(Block_ b, Fn fn) const { for (uint32_t i = b.a; i < b.a + b.n; i++) { fn(P.st[i]); blocks(P.st[i], [&](Block_ c) { each_stmt(c, fn); }); } }
    uint32_t writes(Block_ b, uint32_t v) const { uint32_t n = 0; each_stmt(b, [&](const St &s) { n += s.op == SET && s.a == v; }); return n; }
    bool uses(Block_ b, uint32_t c, uint32_t v) const {
        std::vector<uint32_t> todo; bool r = false;
        if (c != NO) todo.push_back(c);
        each_stmt(b, [&](const St &s) { r |= s.op == SET && s.a == v; exprs(s, [&](uint32_t e) { todo.push_back(e); }); });
        while (!r && !todo.empty()) { uint32_t e = todo.back(); todo.pop_back(); r |= ex(e).op == VAR && ex(e).a == v; kids(e, [&](uint32_t c) { todo.push_back(c); }); }
        return r;
    }
    struct IntPlan { std::vector<IntVar> vars; uint32_t bits; };
    /// ループで整数にする変数と範囲 (幅のビット数)。得にならなければ無し。each: for each が書く変数
    std::optional<IntPlan> int_plan(Block_ b, uint32_t c, uint32_t each) {
        uint32_t size = 0;
        if (int_on() || nocache || !int_ok(b, size) || size > idup) return {};
        std::vector<IntVar> cand;
        for (auto &p : prom) { auto &x = P.vars[p.var]; if (!x.list && !x.cloud) cand.push_back({p.var, nullptr, {0, 0}, p.var == each || writes(b, p.var) > 0, 0}); }
        if (cand.empty()) return {};
        // 割る数に使う変数は 0 を除く
        std::vector<uint32_t> div, todo;
        if (c != NO) todo.push_back(c);
        each_stmt(b, [&](const St &s) { exprs(s, [&](uint32_t e) { todo.push_back(e); }); });
        while (!todo.empty()) { uint32_t e = todo.back(); todo.pop_back(); if (ex(e).op == BIN && ex(e).sub == MOD && ex(ex(e).b).op == VAR) div.push_back(ex(ex(e).b).a); kids(e, [&](uint32_t c) { todo.push_back(c); }); }
        auto start = [&](IntVar &v, uint32_t bits) { v.now = v.var == each ? Iv{1, int64_t(1) << 31} : Iv{v.lo, v.lo + (int64_t(1) << bits) - 1}; };
        std::optional<IntPlan> best; int top = 0;
        // 負も許す範囲、0以上だけ、小さめの順に試す
        for (auto [lo, bits] : {std::pair<int64_t, uint32_t>{-(int64_t(1) << 31), 32}, {0, 31}, {0, 26}}) {
            auto vars = cand; int score = 0;
            for (;;) {
                for (auto &v : vars) { v.lo = std::find(div.begin(), div.end(), v.var) != div.end() ? std::max<int64_t>(lo, 1) : lo; start(v, bits); }
                im = vars; score = 0;
                if (vars.empty()) break;
                if (c != NO) gain(c, false, score);
                uint32_t v = int_walk(b, score);
                if (v == NO) break;
                std::erase_if(vars, [&](auto &x) { return x.var == v; });
            }
            // 使われないものは持ち込まない
            std::erase_if(vars, [&](auto &x) { return !uses(b, c, x.var); });
            if ((std::any_of(vars.begin(), vars.end(), [](auto &x) { return x.wr; }) || score > 6) && score > 0 && (!best || score > top)) { best = IntPlan{vars, bits}; top = score; }
        }
        im.clear();
        if (!best) return {};
        for (auto &v : best->vars) { start(v, best->bits); v.at = local(i64); }
        idup -= size;
        return best;
    }
    struct Each { uint32_t var; AllocaInst *n; uint32_t count; };
    /// 整数版のループを出す。done: 終わったとき, slow: 小数のままの版へ移るとき
    void int_loop(IntPlan &m, Block_ b, uint32_t c, AllocaInst *count, const Each *each, const std::vector<Av> &old, BasicBlock *done, BasicBlock *slow) {
        for (auto &v : m.vars) {
            if (each && v.var == each->var) continue;
            // 整数でない・大きすぎる・-0・数値でない (NaN の仲間) なら小数版へ
            V x = get(prom[prom_of(v.var)].at), n = tol(x);
            br_if(B.CreateICmpNE(i(tof(n)), i(x)), slow, unlikely);
            if (!v.wr) br_if(B.CreateICmpUGT(B.CreateSub(n, lc(v.lo)), lc((int64_t(1) << m.bits) - 1)), slow, unlikely);
            set(v.at, n);
        }
        AllocaInst *k = nullptr;
        if (each) { k = local(i64); set(k, tol(get(each->n))); }
        // 回数の決まったループで、一定の幅で進む変数の添字が最後まで範囲内なら、検査の無い版を回す
        if (count) {
            im = m.vars;
            std::vector<std::pair<uint32_t, int64_t>> steps; std::vector<SureRange> ranges;
            sure_ranges(b, steps, ranges);
            uint32_t size = block_size(b);
            if (!ranges.empty() && size <= idup) {
                idup -= size;
                auto *no = bb("unsure");
                V n = get(count);
                br_if(ne0(B.CreateLShr(n, 32)), no);
                struct Last { uint32_t var; V first, last; };
                std::vector<Last> lasts;
                for (auto &v : m.vars) {
                    auto st = std::find_if(steps.begin(), steps.end(), [&](auto &s) { return s.first == v.var; });
                    if (st == steps.end() && std::none_of(ranges.begin(), ranges.end(), [&](auto &r) { return r.var == v.var; })) continue;
                    // 始めの値と、最後の周の値
                    V x = get(v.at);
                    br_if(ne0(B.CreateLShr(x, 32)), no);
                    V last = B.CreateAdd(x, B.CreateMul(B.CreateSub(n, lc(1)), lc(st == steps.end() ? 0 : st->second)));
                    br_if(B.CreateICmpSGE(last, lc(v.lo + (int64_t(1) << m.bits))), no);
                    br_if(B.CreateICmpSLT(x, lc(v.lo)), no);
                    lasts.push_back({v.var, x, last});
                }
                std::vector<Sure> list;
                for (auto &r : ranges) {
                    auto &l = *std::find_if(lasts.begin(), lasts.end(), [&](auto &x) { return x.var == r.var; });
                    br_if(B.CreateICmpSLT(l.first, lc(1 - r.lo)), no);
                    br_if(B.CreateICmpSLT(list_len(r.list), B.CreateAdd(l.last, lc(r.hi))), no);
                    // 1番目の要素の手前
                    list.push_back({r.list, r.key, B.CreateGEP(f64, get(prom[prom_of(r.list)].at), lc(-1))});
                }
                sure = list;
                int_body(m, b, c, count, each, k, steps, done, slow);
                sure.clear();
                on(no);
                avail = old;
            }
        }
        int_body(m, b, c, count, each, k, {}, done, slow);
    }
    struct SureRange { uint32_t list, var, key; int64_t lo, hi; };
    /// 必ず範囲内になると入口で確かめられる添字を集める。steps: 毎周一定の幅だけ進む変数と、その幅
    void sure_ranges(Block_ b, std::vector<std::pair<uint32_t, int64_t>> &steps, std::vector<SureRange> &out) const {
        std::vector<uint32_t> where;
        // 一番外の並びで1度だけ、定数を足す変数
        for (uint32_t i = b.a; i < b.a + b.n; i++) {
            auto &s = P.st[i];
            if (s.op != SET || ex(s.b).op != BIN || ex(s.b).sub != ADD) continue;
            uint32_t x = ex(s.b).a, y = ex(s.b).b;
            auto k = ex(x).op == VAR && ex(x).a == s.a ? cint(y) : ex(y).op == VAR && ex(y).a == s.a ? cint(x) : std::nullopt;
            if (k && *k >= 1 && *k < 1 << 20 && int_of(s.a) >= 0 && writes(b, s.a) == 1) { steps.push_back({s.a, *k}); where.push_back(i); }
        }
        for (uint32_t i = b.a; i < b.a + b.n; i++) {
            auto hit = [&](uint32_t l, uint32_t e) {
                auto q = index_key(e);
                if (!q || prom_of(l) < 0) return;
                uint32_t v = ex(q->x).a;
                if (int_of(v) < 0) return;
                int64_t k = q->k; bool found = false;
                for (size_t j = 0; j < steps.size(); j++) if (steps[j].first == v) { found = true; if (i > where[j]) k += steps[j].second; }
                if (!found && writes(b, v)) return;
                for (auto &r : out) if (r.list == l && r.var == v) { r.lo = std::min(r.lo, k); r.hi = std::max(r.hi, k); return; }
                out.push_back({l, v, q->key, k, k});
            };
            each_stmt({i, 1}, [&](const St &s) {
                std::vector<uint32_t> todo;
                exprs(s, [&](uint32_t e) { todo.push_back(e); });
                while (!todo.empty()) { uint32_t e = todo.back(); todo.pop_back(); if (ex(e).op == LGET) hit(ex(e).a, ex(e).b); kids(e, [&](uint32_t c) { todo.push_back(c); }); }
                if (s.op == LREP) hit(s.a, s.b);
            });
        }
        if (std::none_of(out.begin(), out.end(), [&](auto &r) { return std::any_of(steps.begin(), steps.end(), [&](auto &s) { return s.first == r.var; }); })) out.clear();
    }
    void int_body(const IntPlan &m, Block_ b, uint32_t c, AllocaInst *count, const Each *each, AllocaInst *k, const std::vector<std::pair<uint32_t, int64_t>> &steps, BasicBlock *done, BasicBlock *slow) {
        im = m.vars;
        auto *exit = bb("exit"), *spill = bb("spill"), *top = bb("iloop");
        go(top); on(top);
        V w = nullptr;
        auto check = [&](V x) { w = w ? B.CreateOr(w, x) : x; };
        for (auto &v : m.vars) if (v.wr && !(each && v.var == each->var) && std::none_of(steps.begin(), steps.end(), [&](auto &s) { return s.first == v.var; })) check(B.CreateSub(get(v.at), lc(v.lo)));
        if (k) check(get(k));
        if (w) br_if(ne0(B.CreateLShr(w, m.bits)), spill, unlikely);
        if (c != NO && !cf(c, C_TRUE)) unless(c, exit);
        if (each) {
            V n = get(k);
            if (iv(each->count)) br_if(B.CreateICmpSGE(n, ie(each->count)), exit); else br_if(B.CreateNot(B.CreateFCmpOLT(tof(n), num(each->count))), exit);
            // 整数にする得がなかった変数なら小数のまま書く
            int o = int_of(each->var);
            if (o < 0) { set(each->n, tof(n)); inc_foreach(each->var, each->n); }
            n = B.CreateNSWAdd(n, lc(1)); set(k, n);
            if (o >= 0) { set(im[o].at, n); kill(bit(each->var)); }
        }
        body(b);
        backedge(b, c);
        if (count) { V n = B.CreateSub(get(count), lc(1)); set(count, n); B.CreateCondBr(ne0(n), top, exit); } else go(top);
        im.clear();
        // for each の変数は、1周もしなければ元の値のまま
        for (auto *at : {spill, exit}) {
            on(at);
            if (k) set(each->n, tof(get(k)));
            for (auto &v : m.vars) if (v.wr) {
                auto &p = prom[prom_of(v.var)];
                V x = tof(get(v.at));
                if (each && v.var == each->var) x = B.CreateSelect(ne0(get(k)), x, get(p.at));
                set(p.at, x);
                if (p.through) store_var(v.var, x);
            }
            go(at == spill ? slow : done);
        }
    }

    // ---- 文 ----
    bool stmt_y(uint32_t i) const { return coro && P.st[i].y; }
    void var_set(uint32_t v, uint32_t e) {
        if (int n = int_of(v); n >= 0) { auto r = iv(e); if (!r) bad("整数の区間"); V x = ie(e); set(im[n].at, x); im[n].now = *r; kill(bit(v)); return; }
        V x = val(e);
        kill(bit(v));
        if (int n = prom_of(v); n >= 0) { set(prom[n].at, x); if (prom[n].through) store_var(v, x); }
        else { keep(P.vars[v].canon, 0, x); store_var(v, x); }
        if (P.vars[v].cloud) call("cloud", {ic(v)});
    }
    void flush(uint32_t only = NO, size_t from = 0) {
        for (size_t i = from; i < prom.size(); i++) {
            auto &p = prom[i];
            if (!p.dirty || p.through || (only != NO && !has(P.funcs[only].reads, p.var) && !has(P.funcs[only].writes, p.var))) continue;
            store_var(p.var, get(p.at));
        }
    }
    void reload(uint32_t g) { for (auto &p : prom) if (!P.vars[p.var].list && has(P.funcs[g].writes, p.var)) set(p.at, load_var(p.var)); }
    /// 関数を抜ける。code: 状態機械の戻り値 (それ以外では、途中でやめるとき 3)
    void leave(int code) {
        flush();
        if (shadow) store(shadow, abs_(P.shadow), MISC);
        if (coro) B.CreateRet(ic(code)); else if (F->getReturnType()->isVoidTy()) B.CreateRetVoid(); else B.CreateRet(ic(code == 3));
        dead();
    }
    uint32_t node() const { return inl.empty() ? 0 : inl.back().node; }
    /// この場所での呼び出しを再利用の対象にするなら、その番号
    uint32_t memo_at(uint32_t p) const { return loops == 0 && P.funcs[f].outer && P.funcs[p].memo ? P.funcs[p].memo - 1 : NO; }
    V arg(uint32_t p, uint32_t a, uint32_t i) { return P.funcs[p].num[i] ? num(P.arg[a + i]) : val(P.arg[a + i]); }
    void inline_call(uint32_t p, uint32_t a, uint32_t k) {
        std::vector<V> l;
        for (uint32_t i = 0; i < P.funcs[p].nparams; i++) l.push_back(arg(p, a, i));
        kill_params();
        auto b = P.funcs[p].body;
        bool early = returns(b);
        auto old = avail;
        auto *end = early ? bb("ret") : nullptr;
        inl.push_back({std::move(l), end, prom.size(), k});
        std::swap(f, p);
        block(b, false);
        std::swap(f, p);
        inl.pop_back();
        if (early) { go(end); on(end); rejoin(old); kill(P.funcs[p].mask); } // 途中で抜けた場合に古くなり得るものを捨てる
        kill_params();
    }
    bool returns(Block_ b) const { bool r = false; each_stmt(b, [&](const St &s) { r |= s.op == RETURN; }); return r; }
    CallInst *invoke(uint32_t p, const std::vector<V> &l) {
        std::vector<V> a{base, target};
        a.insert(a.end(), l.begin(), l.end());
        auto *g = function(p);
        auto *c = B.CreateCall(g, a); c->setCallingConv(CallingConv::Swift); c->addParamAttr(0, Attribute::SwiftSelf);
        // 呼び出し先が読みも書きもしない変数。文字列を持ち得るものは、途中で GC が読むことがある
        auto &q = P.funcs[p];
        if (!q.inside) calls.push_back({c, [this, &q](int64_t k) { if (k % 3) return true; uint32_t v = uint32_t(k / 3); return has(q.reads, v) || has(q.writes, v) || (q.allocs && P.vars[v].ty & STR); }});
        return c;
    }
    /// at: 文としての呼び出しなら、その番号
    void plain_call(uint32_t p, uint32_t a, uint32_t at) {
        if (at != NO) { auto &k = plan.nodes[node()].kids; if (auto it = k.find(at); it != k.end()) return inline_call(p, a, it->second); }
        auto &q = P.funcs[p];
        if (q.yields) bad("呼び出し");
        std::vector<V> l;
        for (uint32_t i = 0; i < q.nparams; i++) l.push_back(arg(p, a, i));
        // 引数の評価後に書き戻す
        flush(p);
        if (uint32_t id = at == NO ? NO : memo_at(p); id != NO) {
            for (uint32_t i = 0; i < l.size(); i++) store(l[i], abs_(P.args + 8 * i), MISC);
            V r = memo_begin(id);
            when(B.CreateICmpNE(r, ic(1)), [&] { invoke(p, l); when(ne0(r), [&] { call("memo_end", {ic(id)}); }); });
            reload(p);
            return kill(q.mask | ATTR);
        }
        auto *c = invoke(p, l);
        // 呼び出し先が変えた変数は既にメモリにあるので、書き戻しで壊さないよう読み直す
        if (q.retires) when(ne0(c), [&] { reload(p); leave(3); }, unlikely);
        reload(p);
        kill(q.mask);
    }
    void gc_check() { if (!P.has_return) when(ne0(load(i32, abs_(P.gc_flag), MISC)), [&] { call("gc", {}); }, unlikely); }

    void block(Block_ b, bool last) {
        bool was = stirred; int sets = 0;
        for (uint32_t i = b.a; i < b.a + b.n; i++) sets += P.st[i].op == SET;
        for (uint32_t i = b.a; i < b.a + b.n; i++) {
            auto &s = P.st[i];
            V old = stir(i, s, sets);
            if (loops == 0 && s.memo && !stmt_y(i)) { memo_loop(i, s); continue; }
            if (loops == 0 && P.memo_lists && P.funcs[f].outer) touch_lists(i, s);
            if (stmt_y(i)) ystmt(s, last && i + 1 == b.a + b.n); else stmt(s, i);
            // 代入なら、前と同じ値かを比べる
            if (old) { V p = abs_(P.busy); store(B.CreateOr(load(i32, p, MISC), B.CreateZExt(B.CreateICmpNE(load(i64, addr(s.a), of_var(s.a)), old), i32)), p, MISC); }
        }
        stirred &= was;
    }
    /// 状態機械の中で、文 i が何かを変え得るなら BUSY を立てる (codegen.rs の stir)
    V stir(uint32_t i, const St &s, int sets) {
        if (!coro || loops > 0 || stirred) return nullptr;
        switch (s.op) {
        case IF: case WAITUNTIL: return nullptr;
        case REPEAT: case WHILE: case FOREACH: if (stmt_y(i)) return nullptr; break;
        case WAIT: stir_slot(); return nullptr;
        case SCALL: if (stmt_y(i) || plan.nodes[node()].kids.count(i)) return nullptr; break;
        case SRT: if (is(s.a, {"play"})) return nullptr; break;
        case PROMISE: if (is(s.a, {"set_volume", "change_volume", "sound_effect", "play_wait"})) return nullptr; break;
        case DELCLONE: case STOPALL: return nullptr;
        case SET: if (sets <= 6 && !P.vars[s.a].cloud && prom_of(s.a) < 0 && !int_on() && !stirs_e(s.b)) return load(i64, addr(s.a), of_var(s.a)); break;
        }
        if (stirs_s(s)) { stir_here(); stirred = true; }
        return nullptr;
    }
    /// スレッドのスタックだけを変える
    void stir_slot() { store(ic(1), abs_(P.slot), MISC); }
    void stir_here() { if (coro && !stirred) store(ic(1), abs_(P.busy), MISC); }
    bool stirs_s(const St &s) {
        auto args = [&] { bool r = false; exprs(s, [&](uint32_t e) { r = r || stirs_e(e); }); return r; };
        auto in = [&] { bool r = false; blocks(s, [&](Block_ b) { r = r || stirs_b(b); }); return r; };
        switch (s.op) {
        case IF: case REPEAT: return args() || in();
        case WHILE: return s.fl || args() || in();
        case SCALL: return args() || stirs_f(s.a);
        case RETURN: case WAITUNTIL: return args();
        }
        return true;
    }
    bool stirs_b(Block_ b) { for (uint32_t i = b.a; i < b.a + b.n; i++) if (stirs_s(P.st[i])) return true; return false; }
    bool stirs_f(uint32_t p) {
        // 再帰は、変わり得るものとして扱う
        if (!stirs[p]) { stirs[p] = 1; if (!P.funcs[p].yields && !stirs_b(P.funcs[p].body)) stirs[p] = 2; }
        return stirs[p] == 1;
    }
    bool stirs_e(uint32_t e) {
        if (ex(e).op == RT ? !P.rt[ex(e).b].steady : ex(e).op == CALL && stirs_f(ex(e).b)) return true;
        bool r = false; kids(e, [&](uint32_t c) { r = r || stirs_e(c); }); return r;
    }
    /// 文 i が書き得るリストに新しい内容番号を振る。呼び出し先や分岐の中では、そこで振る
    void touch_lists(uint32_t i, const St &s) {
        std::vector<uint32_t> w;
        if (s.op >= LADD && s.op <= LREP) w.push_back(s.a);
        else if ((s.op == REPEAT || s.op == WHILE || s.op == FOREACH) && !stmt_y(i)) lists_in({s.b, s.c}, w);
        else if (s.op == SCALL && !P.funcs[s.a].outer) lists_in({i, 1}, w);
        else return;
        std::sort(w.begin(), w.end()); w.erase(std::unique(w.begin(), w.end()), w.end());
        std::erase_if(w, [&](uint32_t l) { return !P.vars[l].id; });
        if (w.empty()) return;
        V n = load(i64, abs_(P.next), MISC);
        for (auto l : w) store(n, abs_(P.vars[l].id), MISC);
        store(B.CreateAdd(n, lc(1)), abs_(P.next), MISC);
    }
    void lists_in(Block_ b, std::vector<uint32_t> &w) const {
        each_stmt(b, [&](const St &s) {
            if (s.op >= LADD && s.op <= LREP) w.push_back(s.a);
            else if (s.op == SCALL) for (uint32_t l = 0; l < P.vars.size(); l++) if (P.vars[l].id && (has(P.funcs[s.a].writes, l) || has(P.funcs[s.a].items, l))) w.push_back(l);
        });
    }
    /// クローンが動かしているときは再利用しない
    V memo_begin(uint32_t id) {
        auto t = P.funcs[f].target;
        uint32_t at = id * 4 < P.skip_last - P.skip ? P.skip + id * 4 : P.skip_last;
        // 当分控えないと決まっている間は、残りの回数を減らすだけで済ませる
        auto ask = [&] { V p = abs_(at), k = load(i32, p, MISC); return pick(ne0(k), [&]() -> V { store(B.CreateSub(k, ic(1)), p, MISC); return ic(0); }, [&] { return call("memo_begin", {ic(id)}); }); };
        return P.targets[t].cloneable ? pick(B.CreateICmpEQ(target, ic(P.targets[t].at)), ask, [&]() -> V { return ic(0); }) : ask();
    }
    /// ループを1つ、前回と同じ入力なら結果を書き戻して済ませる
    void memo_loop(uint32_t i, const St &s) {
        uint32_t id = s.memo - 1, n = P.lists[s.params];
        for (uint32_t k = 0; k < n; k++) store(param(P.lists[s.params + 1 + k]), abs_(P.args + 8 * k), MISC);
        V r = memo_begin(id);
        branch(B.CreateICmpNE(r, ic(1)), [&] { touch_lists(i, s); stmt(s, i); when(ne0(r), [&] { call("memo_end", {ic(id)}); }); }, nullptr);
        kill(mask_of({i, 1}) | ATTR);
    }
    bool calls_memo(Block_ b) const { bool r = false; each_stmt(b, [&](const St &s) { r |= s.op == SCALL && P.funcs[s.a].inside; }); return r; }
    void stmt(const St &s, uint32_t i) {
        bool l = s.op == REPEAT || s.op == WHILE || s.op == FOREACH, blind = l && loops == 0 && P.funcs[f].outer && calls_memo({s.b, s.c});
        V old = nullptr;
        // 途中で抜けた場合は立ったままになるが、再利用しなくなるだけで、次にスレッドが動くときに戻る
        if (blind) { old = load(i32, abs_(P.blind), MISC); store(ic(1), abs_(P.blind), MISC); }
        loops += l;
        stmt_in(s, i);
        loops -= l;
        if (blind) store(old, abs_(P.blind), MISC);
    }
    /// 数えながら回るループの前後
    template<class Fn> void loop(Fn fn) {
        auto old = avail;
        auto *done = bb("done");
        fn(done, old);
        on(done);
        rejoin(old);
    }
    void stmt_in(const St &s, uint32_t at) {
        auto list = [&](const char *n, std::vector<V> a) { a.insert(a.begin(), list_addr(s.a)); touch(call_raw(n, a), s.a); kill(bit(s.a)); };
        switch (s.op) {
        case SET: return var_set(s.a, s.b);
        case LADD: {
            V v = val(s.b), h = addr(s.a), n = load(i32, off(h, 4), of_head(s.a));
            auto *slow = bb("grow"), *ok = bb("add"), *j = bb("j");
            B.CreateCondBr(B.CreateICmpULT(n, load(i32, off(h, 8), of_head(s.a))), ok, slow, likely);
            on(ok); store(v, item_at(s.a, zx(n)), of_items(s.a)); store(B.CreateAdd(n, ic(1)), off(h, 4), of_head(s.a)); go(j);
            on(slow); touch(call_raw("list_add", {list_addr(s.a), i(v)}), s.a); go(j);
            on(j);
            return kill(bit(s.a));
        }
        case LDEL: return list("list_del", {boxed(s.b)});
        case LCLEAR: return list("list_clear", {});
        case LINS: { V x = boxed(s.b), v = boxed(s.c); return list("list_ins", {x, v}); }
        case LREP: {
            if (ty(s.b) == STR || (is_const(s.b) && !cf(s.b, C_NUM))) { V x = boxed(s.b), v = boxed(s.c); return list("list_set", {x, v}); }
            size_t n = saved.size();
            V v = val(s.c);
            if (V a = checked_at(s.a, s.b)) { store(v, a, of_items(s.a)); return kill(bit(s.a)); }
            V x = index(s.b, -1), in = B.CreateICmpULT(x, list_len(s.a));
            auto *ok = bb("set"), *no = bb("out"), *j = bb("j");
            B.CreateCondBr(in, ok, no, likely);
            on(ok); store(v, item_at(s.a, x), of_items(s.a)); go(j);
            on(no);
            if (idx_risky(s.b)) { nocache++; V k = index_slow(s.b); nocache--; touch(call_raw("list_set", {list_addr(s.a), k, i(v)}), s.a); }
            go(j);
            on(j);
            saved.resize(n);
            return kill(bit(s.a));
        }
        case IF: {
            Block_ a{s.b, s.c}, b{s.d, s.e};
            if (is_const(s.a)) return block(cf(s.a, C_TRUE) ? a : b, false);
            // 整数の区間は、分かれた両方の道のものを合わせる
            auto old = im, mid = im;
            branch(nullptr, [&] { block(a, false); mid = im; im = old; }, b.n ? std::function<void()>([&] { block(b, false); }) : nullptr, nullptr, s.a);
            return int_join(mid);
        }
        case REPEAT: {
            // 回数は丸めた整数なので i64 で数える (∞ は実質終わらない回数になる)
            auto *n = local(i64); Block_ b{s.b, s.c};
            set(n, tol(round(num(s.a))));
            size_t np = promote(b, NO, NO);
            uint64_t m = mask_of(b); kill(m); hoist(b, NO, m);
            loop([&](BasicBlock *done, auto &old) {
                br_if(B.CreateICmpSLT(get(n), lc(1)), done);
                if (auto p = int_plan(b, NO, NO)) { auto *slow = bb("slow"); int_loop(*p, b, NO, n, nullptr, old, done, slow); on(slow); avail = old; }
                auto *top = bb("loop"); go(top); on(top);
                body(b); backedge(b, NO);
                V k = B.CreateSub(get(n), lc(1)); set(n, k);
                B.CreateCondBr(ne0(k), top, done);
            });
            return demote(np);
        }
        case WHILE: {
            Block_ b{s.b, s.c};
            size_t np = promote(b, s.a, NO);
            uint64_t m = mask_of(b); kill(m); hoist(b, s.a, m);
            loop([&](BasicBlock *done, auto &old) {
                if (auto p = int_plan(b, s.a, NO)) { auto *slow = bb("slow"); int_loop(*p, b, s.a, nullptr, nullptr, old, done, slow); on(slow); avail = old; }
                auto *top = bb("loop"); go(top); on(top);
                if (!cf(s.a, C_TRUE)) unless(s.a, done);
                body(b); backedge(b, s.a);
                go(top);
            });
            return demote(np);
        }
        case FOREACH: {
            Block_ b{s.b, s.c};
            auto *n = local(f64);
            size_t np = promote(b, s.a, s.d);
            kill(mask_of(b) | bit(s.d));
            set(n, fc(0));
            loop([&](BasicBlock *done, auto &old) {
                if (auto p = int_plan(b, s.a, s.d)) { Each e{s.d, n, s.a}; auto *slow = bb("slow"); int_loop(*p, b, NO, nullptr, &e, old, done, slow); on(slow); avail = old; }
                auto *top = bb("loop"); go(top); on(top);
                V k = get(n), c = num(s.a);
                br_if(B.CreateNot(B.CreateFCmpOLT(k, c)), done);
                inc_foreach(s.d, n);
                body(b); backedge(b, s.a);
                go(top);
            });
            return demote(np);
        }
        case SCALL: return plain_call(s.a, s.b, at);
        case RETURN:
            if (!inl.empty()) { flush(NO, inl.back().from); go(inl.back().end); return dead(); }
            if (s.fl) { V v = val(s.a); store(v, abs_(P.ret), MISC); }
            return leave(0);
        case STOPALL: flush(); extern_("ttw_f_stop_all", B.getVoidTy(), {}, {}); return leave(3);
        case DELCLONE: { flush(); V c = extern_("ttw_f_delete_clone", i32, {i32}, {target}); return when(ne0(c), [&] { leave(3); }); }
        case SRT: { if (P.rt[s.a].all) flush(); if (settled(s.a, s.b)) return kill(ATTR); auto a = rt_args(s.a, s.b); call(s.a, a); return kill(ATTR); }
        }
    }
    /// リストに触る呼び出し
    CallInst *call_raw(const char *n, const std::vector<V> &a) { return cast<CallInst>(call(n, a)); }
    void touch(CallInst *c, uint32_t l) { calls.push_back({c, [l](int64_t k) { return k == of_head(l) || k == of_items(l); }}); }
    void inc_foreach(uint32_t v, AllocaInst *n) {
        kill(bit(v));
        V x = B.CreateFAdd(get(n), fc(1)); set(n, x);
        int p = prom_of(v);
        if (p >= 0) set(prom[p].at, x);
        if (p < 0 || prom[p].through) store_var(v, x);
    }
    void backedge(Block_ b, uint32_t c) {
        if (P.debug_loops) { V s = call("is_stuck", {}); when(s, [&] { trap(1); }); }
        if (P.guard) {
            V p = abs_(P.ticks), n = B.CreateAdd(load(i32, p, MISC), ic(1)); store(n, p, MISC);
            when(eq0(B.CreateAnd(n, ic(1023))), [&] { call("watch_loop", {}); }, unlikely);
        }
        if (block_allocs(b) || (c != NO && ex_allocs(c))) gc_check();
    }
    bool ex_allocs(uint32_t e) const {
        auto &x = ex(e);
        bool r = x.op == RT ? P.rt[x.b].ret == 'v' : x.op == LTEXT || (x.op == CALL && P.funcs[x.b].allocs);
        kids(e, [&](uint32_t c) { r = r || ex_allocs(c); });
        return r;
    }
    // 呼び出し先が割り当てるなら、その関数の入口で検査される
    bool block_allocs(Block_ b) const { bool r = false; each_stmt(b, [&](const St &s) { exprs(s, [&](uint32_t e) { r = r || ex_allocs(e); }); }); return r; }

    // ---- 変数のローカル昇格 ----
    static void bump(std::vector<Count> &w, uint32_t v, double k, bool wr, bool rs) { for (auto &x : w) if (x.var == v) { x.gain += k; x.wr |= wr; x.resized |= rs; return; } w.push_back({v, k, wr, rs}); }
    /// each: 毎回書かれる変数 (for each)
    size_t promote(Block_ b, uint32_t cond, uint32_t each) {
        size_t start = prom.size();
        std::vector<Count> w; std::vector<std::pair<uint32_t, double>> cs; double all = 0;
        if (cond != NO) count_ex(cond, 1, w, cs, all);
        count(b, 1, w, cs, all, 0, node());
        if (each != NO) bump(w, each, 1, true, false);
        for (auto &[v, gain, wr, resized] : w) {
            auto &x = P.vars[v];
            if (prom_of(v) >= 0 || x.cloud) continue;
            double g = gain; bool wr2 = wr;
            if (x.list) { if (resized || std::any_of(cs.begin(), cs.end(), [&, v = v](auto &c) { return has(P.funcs[c.first].writes, v); })) continue; }
            else {
                for (auto &c : cs) { bool r = has(P.funcs[c.first].reads, v), t = has(P.funcs[c.first].writes, v); if (t) g -= c.second; if (wr && (r || t)) g -= c.second; wr2 |= t; }
                if (wr) g -= all;
            }
            if (g <= 0.3) continue;
            if (x.list) {
                auto *p = local(ptr), *n = local(i64);
                V h = addr(v), a = load(i32, h, of_head(v)), c = load(i32, off(h, 4), of_head(v));
                // 見出しが壊されていても、要素の番地が線形メモリの外に出ないようにする
                c = fn2(Intrinsic::umin, c, B.CreateLShr(B.CreateNot(a), 3));
                set(p, at32(a)); set(n, zx(c));
                prom.push_back({v, p, n, false, false});
            } else { auto *l = local(f64); set(l, load_var(v)); prom.push_back({v, l, nullptr, wr2, bool(x.ty & STR)}); }
        }
        return start;
    }
    void demote(size_t start) {
        for (size_t i = start; i < prom.size(); i++) if (prom[i].dirty && !prom[i].through) store_var(prom[i].var, get(prom[i].at));
        prom.resize(start);
    }
    void count_ex(uint32_t e, double k, std::vector<Count> &w, std::vector<std::pair<uint32_t, double>> &cs, double &fl) const {
        auto &x = ex(e);
        switch (x.op) {
        case VAR: bump(w, x.a, k, false, false); break;
        case OFVAR: bump(w, x.a, P.targets[P.vars[x.a].target].cloneable ? -1e9 : k, false, false); break;
        case LGET: bump(w, x.a, k * 2, false, false); break;
        case LLEN: bump(w, x.a, k, false, false); break;
        case CALL: cs.push_back({x.b, k}); break;
        case RT: if (P.rt[x.b].all) fl += k; break;
        }
        kids(e, [&](uint32_t c) { count_ex(c, k, w, cs, fl); });
    }
    void count(Block_ b, double k, std::vector<Count> &w, std::vector<std::pair<uint32_t, double>> &cs, double &fl, int depth, uint32_t nd) const {
        for (uint32_t i = b.a; i < b.a + b.n; i++) {
            auto &s = P.st[i]; double kk = k;
            switch (s.op) {
            case SET: bump(w, s.a, k, true, false); break;
            case FOREACH: bump(w, s.d, k * 8, true, false); kk = k * 8; break;
            case LREP: bump(w, s.a, k * 2, false, false); break;
            case LADD: case LDEL: case LCLEAR: case LINS: bump(w, s.a, 0, false, true); break;
            case REPEAT: case WHILE: kk = k * 8; break;
            case IF: kk = k * 0.5; break;
            case SCALL: { auto &n = plan.nodes[nd].kids; auto it = n.find(i); if (it != n.end()) count(P.funcs[s.a].body, k, w, cs, fl, depth + 1, it->second); else cs.push_back({s.a, k}); break; }
            case SRT: if (P.rt[s.a].all) fl += k; break;
            case DELCLONE: case STOPALL: fl += k * 0.01; break;
            }
            double ek = s.op == WHILE || s.op == FOREACH ? kk : k;
            exprs(s, [&](uint32_t e) { count_ex(e, ek, w, cs, fl); });
            blocks(s, [&](Block_ c) { count(c, kk, w, cs, fl, depth, nd); });
        }
    }

    // ---- 状態機械 ----
    // 区間の番号は、codegen.rs と同じく bind の順。飛び先はそのまま飛び、中断から戻るときだけ番号で選ぶ
    uint32_t label() { labels.push_back(bb("seg")); number.push_back(NO); return labels.size() - 1; }
    void bind(uint32_t l) {
        stirred = false; avail.clear(); checked.clear();
        go(labels[l]); on(labels[l]);
        segs.push_back(labels[l]);
        number[l] = segs.size();
    }
    void state(uint32_t l) { fix.push_back({store(ic(0), off(frame, 4), FRAME), l}); }
    void go_to(uint32_t l) { go(labels[l]); dead(); }
    void yield_to(uint32_t l, int code) { state(l); B.CreateRet(ic(code)); dead(); }
    V slot(uint32_t n) { return off(frame, uint64_t(n) * 8); }
    void unless_goto(V c, uint32_t l) { br_if(B.CreateNot(c), labels[l]); }
    void loop_back(uint32_t top) { if (P.funcs[f].warp) go_to(top); else yield_to(top, 1); }
    void ystmt(const St &s, bool last) {
        bool warp = P.funcs[f].warp; Block_ b{s.b, s.c};
        auto wait = [&](uint32_t top) { if (warp) call("stuck", {}); yield_to(top, 1); };
        switch (s.op) {
        case IF: {
            uint32_t l1 = label(), l2 = label();
            unless(s.a, labels[l1]);
            block(b, last);
            if (s.e) go_to(l2);
            bind(l1); block({s.d, s.e}, last); bind(l2);
            return;
        }
        case REPEAT: {
            uint32_t top = label(), end = label(), co = label(), n = nslots++;
            stir_slot();
            store(round(num(s.a)), slot(n), FRAME);
            bind(top);
            unless_goto(B.CreateFCmpOGT(load(f64, slot(n), FRAME), fc(0)), end);
            cont.push_back(co); block(b, true); cont.pop_back();
            auto dec = [&] { stir_slot(); store(B.CreateFAdd(load(f64, slot(n), FRAME), fc(-1)), slot(n), FRAME); };
            dec(); loop_back(top);
            bind(co); dec(); go_to(top);
            bind(end);
            return;
        }
        case WHILE: {
            uint32_t top = label(), end = label(), co = label();
            bind(top);
            if (!cf(s.a, C_TRUE)) unless(s.a, labels[end]);
            cont.push_back(co); block(b, true); cont.pop_back();
            if (s.fl && warp) { V c = call("is_stuck", {}); when(c, [&] { yield_to(top, 1); }); }
            loop_back(top);
            bind(co); go_to(top);
            bind(end);
            return;
        }
        case FOREACH: {
            uint32_t top = label(), end = label(), co = label(), n = nslots++;
            stir_slot();
            store(fc(0), slot(n), FRAME);
            bind(top);
            { V k = load(f64, slot(n), FRAME), c = num(s.a); unless_goto(B.CreateFCmpOLT(k, c), end); }
            auto *l = local(f64);
            set(l, load(f64, slot(n), FRAME));
            stir_here();
            inc_foreach(s.d, l);
            store(get(l), slot(n), FRAME);
            cont.push_back(co); block(b, true); cont.pop_back();
            loop_back(top);
            bind(co); go_to(top);
            bind(end);
            return;
        }
        case WAIT: {
            uint32_t top = label(), end = label(), t = nslots++, u = nslots++;
            { V x = B.CreateFMul(fc(1000), num(s.a)); store(fn2(Intrinsic::maximum, fc(0), x), slot(u), FRAME); }
            store(call("wait_begin", {}), slot(t), FRAME);
            if (!warp) yield_to(top, 1);
            bind(top);
            { V n = call("now", {}); unless_goto(B.CreateFCmpOLT(B.CreateFSub(n, load(f64, slot(t), FRAME)), load(f64, slot(u), FRAME)), end); }
            wait(top);
            bind(end);
            return;
        }
        case WAITUNTIL: {
            uint32_t top = label(), end = label();
            bind(top);
            unless_goto(B.CreateNot(truth(s.a)), end);
            wait(top);
            bind(end);
            return;
        }
        case POLL: {
            uint32_t top = label(), end = label();
            unless_goto(ne0(call(s.a, rt_args(s.a, s.b))), end);
            yield_to(top, 1);
            bind(top);
            unless_goto(ne0(call("poll", {target})), end);
            yield_to(top, 1);
            bind(end);
            return;
        }
        case PROMISE: {
            uint32_t top = label(), end = label();
            unless_goto(ne0(call(s.a, rt_args(s.a, s.b))), end);
            yield_to(top, 1);
            bind(top);
            if (last && !cont.empty()) go_to(cont.back());
            bind(end);
            return;
        }
        case SCALL: {
            uint32_t p = s.a, after = label();
            std::vector<V> l;
            for (uint32_t i = 0; i < P.funcs[p].nparams; i++) l.push_back(arg(p, s.b, i));
            stir_slot();
            state(after);
            V n = at32(call("push", {ic(P.table + p), ic(p)}));
            for (uint32_t i = 0; i < l.size(); i++) store(l[i], off(n, 16 + 8 * uint64_t(i)), FRAME);
            B.CreateRet(ic(p == f && !warp ? 1 : 2)); dead();
            bind(after);
            return;
        }
        }
        bad("中断する文");
    }

    // ---- 関数 ----
    void run() {
        F = function(root_f);
        F->setVisibility(GlobalValue::HiddenVisibility);
        F->addFnAttr(Attribute::NoInline);
        entry = bb("entry");
        auto *start = bb("start");
        on(start);
        base = F->getArg(0);
        bool pred = root_f >= P.funcs.size();
        coro = !pred && P.funcs[f].yields;
        target = F->getArg(coro ? 2 : 1);
        if (coro) { fp = F->getArg(1); frame = at32(fp); }
        tptr = at32(target);
        if (P.loops[root_f]) {
            // 無限の再帰は、スタックを使い切る前に止める
            auto *md = MetadataAsValue::get(C, MDNode::get(C, {MDString::get(C, Triple(M.getTargetTriple()).isAArch64() ? "sp" : "rsp")}));
            V sp = B.CreateIntrinsic(Intrinsic::read_register, {i64}, {md});
            V lim = B.CreateLoad(i64, ConstantExpr::getIntToPtr(ConstantInt::get(i64, uint64_t(address("ttw_stack_limit"))), ptr));
            when(B.CreateICmpULE(sp, lim), [&] { trap(2); }, unlikely);
        }
        if (pred) { B.CreateRet(B.CreateZExt(truth(P.preds[root_f - P.funcs.size()].second), i32)); finish(start); return; }
        auto &fn = P.funcs[f];
        if (coro) {
            nslots = 2 + fn.nparams;
            auto *first = bb("seg0");
            auto *sw = B.CreateSwitch(load(i32, off(frame, 4), FRAME), first);
            on(first);
            block(fn.body, false);
            leave(0);
            sw->addCase(B.getInt32(0), first);
            for (size_t i = 0; i < segs.size(); i++) sw->addCase(B.getInt32(i + 1), segs[i]);
            auto *no = bb("lost"); on(no); trap(1); sw->setDefaultDest(no);
            for (auto &[s, l] : fix) { if (number[l] == NO) bad("行き先"); s->setOperand(0, B.getInt32(number[l])); }
            // V8 用の生成物と同じ形でなければ、途中で入れ替えられない
            if (nslots != fn.slots || segs.size() + 1 != fn.states) bad("状態機械の形が V8 用と違う");
        } else {
            if (fn.allocs && !P.has_return) {
                std::vector<uint32_t> strs;
                for (uint32_t i = 0; i < fn.nparams; i++) if (fn.ty[i] & STR) strs.push_back(i);
                if (!strs.empty()) {
                    shadow = load(i32, abs_(P.shadow), MISC);
                    V p = at32(shadow);
                    for (uint32_t k = 0; k < strs.size(); k++) store(F->getArg(2 + strs[k]), off(p, 8 * uint64_t(k)), MISC);
                    store(B.CreateAdd(shadow, ic(strs.size() * 8)), abs_(P.shadow), MISC);
                }
                gc_check();
            }
            block(fn.body, false);
            leave(0);
        }
        finish(start);
    }
    void finish(BasicBlock *start) {
        on(entry); go(start);
        // 届かない所を閉じる
        for (auto &b : *F) if (!b.hasTerminator()) { on(&b); B.CreateUnreachable(); }
        // 使った場所が出揃ったので、呼び出しが触らない場所を付ける
        std::map<std::vector<int64_t>, MDNode *> lists;
        for (auto &[c, touches] : calls) {
            std::vector<int64_t> k;
            for (auto &[s, _] : scopes) if (!touches(s)) k.push_back(s);
            if (k.empty()) continue;
            auto &l = lists[k];
            if (!l) { std::vector<Metadata *> m; for (auto s : k) m.push_back(scopes[s]->getOperand(0)); l = MDNode::get(C, m); }
            c->setMetadata(LLVMContext::MD_noalias, l);
        }
    }
};
}

void generate(const Prog &p, Module &m, uint32_t f, void *(*address)(const char *)) { G(p, m, f, address).run(); }
