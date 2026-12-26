// Node / Electron から呼ぶ入口と、実行部が外に頼むもの
#include "jit.h"
#include "symbols.h"
#include "vmath.h"
#define NAPI_VERSION 8
#include "../include/node_api.h"
#include <chrono>
#include <cmath>
#include <csetjmp>
#include <cstdio>
#include <cstring>
#include <memory>
#include <string>
#include <thread>
#include <vector>
#ifdef _WIN32
#include <windows.h>
#else
#include <pthread.h>
#include <signal.h>
#include <sys/ucontext.h>
#endif
#ifdef __APPLE__
#include <mach/mach_time.h>
#endif

struct Export { const char *name; void *fn; void (*thunk)(uint8_t *, double *); };
extern "C" {
extern const Export ttw_exports[];
extern const uint32_t ttw_export_count, ttw_elem_count;
extern void *const ttw_elems[];
extern const struct { const char *name; void *fn; } ttw_inner[];
extern const uint32_t ttw_inner_count;
// 今動いている実行環境のもの。入口で差し替える
uint32_t ttw_sp;
void **ttw_table;
uint64_t ttw_stack_limit;
/// 線形メモリの中のスタックが、ここより下まで伸びたらあふれたとみなす
uint32_t ttw_sp_low;
}

enum { H_NOW, H_ELAPSED, H_SKIN, H_PEN_READ, H_PEN_LINES, H_PEN_CLEAR, H_PEN_STAMPS, H_PEN_AGAIN, H_PEN_SETTLE, H_PLAY, H_SOUND, H_NOTE, H_BUBBLE, H_ASK, H_DATE, H_LOUDNESS, H_CLOUD, H_DEBUG, H_TRACE, H_MARK, H_GROW, H_COUNT };

struct Core {
    uint8_t *base = nullptr;
    uint32_t sp = 0;
    std::vector<void *> table;
    napi_env env = nullptr;
    napi_ref host = nullptr, memory = nullptr;
    /// JS に頼んで確保したが、まだ渡していないページ
    uint32_t spare = 0, spareAt = 0;
    /// 最後にコンパイルした作品の表
    std::vector<uint32_t> ir;
    /// JS に頼んだ回数 (調査用)
    uint32_t asked[H_COUNT] = {};
    /// 音の番号 → 鳴らせない (長さ 0) と答えられた入口の回。1回の step() の間に答えは変わらないので、聞き直さない。
    /// 「終わるまで鳴らす」を待つ代わりに使い、1ステップに何千回も頼む作品がある (音が鳴らせないと、すぐに戻るため)
    std::vector<uint32_t> mute; uint32_t turn = 1;
    std::unique_ptr<Build> build;
    std::unique_ptr<Code> code;
    /// 数えるだけの時計 (検証用) / 今のステップの始まり / 最後に聞いた作品の時計と、それを聞いた時刻
    bool ticks = false; double tick = 0, begun = 0, told = 0, heard = -1;
    bool trace = false;
};
static Core *cur = nullptr;
static jmp_buf *out = nullptr;
static const char *why = nullptr;
/// 今、頼まれて動いている JS の中か
static bool away = false;

static double perf() {
#ifdef __APPLE__
    static mach_timebase_info_data_t tb;
    if (!tb.denom) mach_timebase_info(&tb);
    return double(mach_absolute_time()) * tb.numer / tb.denom / 1e6;
#else
    return std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now().time_since_epoch()).count();
#endif
}

/// JS 側の関数を呼ぶ。例外が出たら、実行部を途中で抜けて JS まで持ち帰る
static double ask(int code, std::initializer_list<double> args) {
    cur->asked[code]++;
    napi_env env = cur->env;
    napi_handle_scope sc;
    napi_open_handle_scope(env, &sc);
    napi_value f, undef, v[8], r;
    napi_get_reference_value(env, cur->host, &f);
    napi_get_undefined(env, &undef);
    napi_create_int32(env, code, &v[0]);
    size_t n = 1;
    for (double a : args) napi_create_double(env, a, &v[n++]);
    // 呼び出し先から、また入って来ることがある
    Core *c = cur; auto *o = out; auto sp = ttw_sp, low = ttw_sp_low; auto *t = ttw_table; auto lim = ttw_stack_limit;
    away = true;
    napi_status s = napi_call_function(env, undef, f, n, v, &r);
    away = false;
    cur = c; out = o; ttw_sp = sp; ttw_sp_low = low; ttw_table = t; ttw_stack_limit = lim;
    double d = 0;
    if (s == napi_ok) napi_get_value_double(env, r, &d);
    napi_close_handle_scope(env, sc);
    if (s != napi_ok) { why = nullptr; longjmp(*out, 1); }
    return d;
}

extern "C" {
[[noreturn]] void ttw_trap(int32_t code) { why = code == 2 ? "Maximum call stack size exceeded" : code == 3 ? "memory access out of bounds" : "unreachable"; longjmp(*out, 1); }
uint32_t ttw_memory_grow(uint32_t n) {
    if (cur->spare < n) {
        // 小さく何度も頼まずに済むよう、多めに取っておく
        uint32_t want = std::max(n, 128u);
        double at = ask(H_GROW, {double(want)});
        if (at < 0 && want > n) at = ask(H_GROW, {double(want = n)});
        if (at < 0) return UINT32_MAX;
        // 間に JS 側が伸ばしていれば、続きの番地にはならない
        if (uint32_t(at) == cur->spareAt + cur->spare) cur->spare += want; else { cur->spareAt = uint32_t(at); cur->spare = want; }
    }
    uint32_t at = cur->spareAt;
    cur->spareAt += n; cur->spare -= n;
    return at;
}
/// メモ化 (src/memo.rs) が手続きの重さを測る時計。控えの手間を V8 での µs で見積もっているので、それに揃える。
/// 合わせないと、本体が速くなった分だけ「控えるほどでもない」と判断され、メモの効く作品がかえって遅くなる
static const double MEMO = getenv("TTW_MEMO") ? atof(getenv("TTW_MEMO")) : 6;
double ttw_env_js_perf() { return perf() * MEMO; }
double ttw_env_js_now() {
    // 1ms 未満の間に何度も聞かれたら、前の答えを使う
    double t = perf();
    if (cur->heard < 0 || t - cur->heard > 0.2) { cur->told = ask(H_NOW, {}); cur->heard = perf(); }
    return cur->told;
}
double ttw_env_js_elapsed(uint32_t start) {
    if (cur->ticks) return start ? (cur->tick = 0) : cur->tick++;
    if (start) { cur->begun = perf(); return 0; }
    return perf() - cur->begun;
}
uint32_t ttw_env_js_load_skin(uint32_t id, double scale, uint32_t dim) { return uint32_t(int64_t(ask(H_SKIN, {double(id), scale, double(dim)}))); }
void ttw_env_js_pen_read(uint32_t p) { ask(H_PEN_READ, {double(p)}); }
void ttw_env_js_pen_lines(uint32_t p, uint32_t n) { ask(H_PEN_LINES, {double(p), double(n)}); }
void ttw_env_js_pen_clear() { ask(H_PEN_CLEAR, {}); }
void ttw_env_js_pen_stamps(uint32_t p, uint32_t n) { ask(H_PEN_STAMPS, {double(p), double(n)}); }
uint32_t ttw_env_js_pen_again(uint32_t k) { return uint32_t(ask(H_PEN_AGAIN, {double(k)})); }
void ttw_env_js_pen_settle() { ask(H_PEN_SETTLE, {}); }
double ttw_env_js_play(uint32_t s, uint32_t t, double v, double p, double a) {
    auto &m = cur->mute;
    if (s < m.size() && m[s] == cur->turn) return 0;
    double d = ask(H_PLAY, {double(s), double(t), v, p, a});
    if (d == 0 && s < 1 << 20) { if (s >= m.size()) m.resize(s + 1); m[s] = cur->turn; }
    return d;
}
void ttw_env_js_sound(uint32_t c, uint32_t t, double v, double p, double a) { ask(H_SOUND, {double(c), double(t), v, p, a}); }
void ttw_env_js_note(uint32_t k, double a, double b, double v, double i) { ask(H_NOTE, {double(k), a, b, v, i}); }
void ttw_env_js_bubble(uint32_t t, uint32_t k, uint32_t p, uint32_t n, uint32_t r, uint32_t s) { ask(H_BUBBLE, {double(t), double(k), double(p), double(n), double(r), double(s)}); }
void ttw_env_js_ask(uint32_t p, uint32_t n, uint32_t s) { ask(H_ASK, {double(p), double(n), double(s)}); }
double ttw_env_js_date(uint32_t k) { return ask(H_DATE, {double(k)}); }
double ttw_env_js_loudness() { return ask(H_LOUDNESS, {}); }
void ttw_env_js_cloud(uint32_t v) { ask(H_CLOUD, {double(v)}); }
void ttw_env_js_debug(uint32_t p, uint32_t n) { if (cur->trace) ask(H_DEBUG, {double(p), double(n)}); }
void ttw_env_js_trace(double n) { if (cur->trace) ask(H_TRACE, {n}); }
void ttw_env_js_mark(uint32_t s) { ask(H_MARK, {double(s)}); }
}

static const char *const MATH[] = {"asin", "acos", "atan", "log", "exp", "pow"};
bool is_math(const char *n) { for (auto *m : MATH) if (!strcmp(m, n)) return true; return false; }

const std::unordered_map<std::string, void *> &symbols() {
    static const auto *m = [] {
        auto *m = new std::unordered_map<std::string, void *>;
        for (uint32_t i = 0; i < ttw_export_count; i++) (*m)[std::string("ttw_f_") + ttw_exports[i].name] = ttw_exports[i].fn;
        for (uint32_t i = 0; i < ttw_inner_count; i++) (*m)[ttw_inner[i].name] = ttw_inner[i].fn;
        auto &t = *m;
        t["ttw_math_asin"] = (void *)ttw_math_asin; t["ttw_math_acos"] = (void *)ttw_math_acos; t["ttw_math_atan"] = (void *)ttw_math_atan;
        t["ttw_math_log"] = (void *)ttw_math_log; t["ttw_math_exp"] = (void *)ttw_math_exp; t["ttw_math_pow"] = (void *)ttw_math_pow;
        t["ttw_trap"] = (void *)ttw_trap; t["ttw_sp"] = &ttw_sp; t["ttw_table"] = &ttw_table; t["ttw_stack_limit"] = &ttw_stack_limit; t["ttw_sp_low"] = &ttw_sp_low;
        t["memmove"] = (void *)memmove; t["memcpy"] = (void *)memcpy; t["memset"] = (void *)memset; t["bzero"] = (void *)(void (*)(void *, size_t))[](void *p, size_t n) { memset(p, 0, n); };
        t["floor"] = (void *)(double (*)(double))floor; t["ceil"] = (void *)(double (*)(double))ceil; t["trunc"] = (void *)(double (*)(double))trunc;
        return m;
    }();
    return *m;
}

// ---- 入口 ----
static std::vector<std::unique_ptr<Core>> cores;

/// このスレッドのスタックの下端
static uint64_t stack_low() {
#if defined(__APPLE__)
    auto me = pthread_self();
    return uint64_t(pthread_get_stackaddr_np(me)) - pthread_get_stacksize_np(me);
#elif defined(_WIN32)
    ULONG_PTR low, high;
    GetCurrentThreadStackLimits(&low, &high);
    return low;
#else
    pthread_attr_t a; void *p = nullptr; size_t n = 0;
    pthread_getattr_np(pthread_self(), &a); pthread_attr_getstack(&a, &p, &n); pthread_attr_destroy(&a);
    return uint64_t(p);
#endif
}
/// 線形メモリの中のスタックの大きさ (web/native.js の STACK) と、入れ子にならない関数のために残す分
static constexpr uint32_t SHADOW = 1 << 20, SPARE = 192 << 10;
struct Enter {
    Core *c0 = cur; jmp_buf *o0 = out; uint32_t sp0 = ttw_sp, w0 = ttw_sp_low; void **t0 = ttw_table; uint64_t l0 = ttw_stack_limit; bool a0 = away;
    Enter(Core &c, jmp_buf &b) {
        // 戻って来た先からまた入るときは、使っている所の続きから
        ttw_sp = cur == &c ? ttw_sp : c.sp;
        cur = &c; out = &b; away = false; ttw_sp_low = c.sp - SHADOW + SPARE; ttw_table = c.table.data();
        static const uint64_t low = stack_low();
        // JS を呼び返す分と、V8 自身が使う分を残す
        ttw_stack_limit = std::max(low + (384 << 10), uint64_t(&b) - (6 << 20));
    }
    ~Enter() { cur = c0; out = o0; ttw_sp = sp0; ttw_sp_low = w0; ttw_table = t0; ttw_stack_limit = l0; away = a0; }
};

// ---- 範囲外の読み書き ----
// 確かめながら動く実行部では起きないはずだが、起きたら wasm と同じく例外にする。V8 が共有メモリの後ろに取っている
// 読み書きできない領域に当たるので、その信号を受けて ttw_trap に飛ばす。自分のものでなければ、元の受け手に渡す
#ifndef _WIN32
static struct sigaction old_segv, old_bus;
static void on_fault(int sig, siginfo_t *si, void *uc) {
    uint64_t at = uint64_t(si->si_addr), base = cur ? uint64_t(cur->base) : 0;
    if (cur && !away && at >= base && at < base + (uint64_t(8) << 30) + 65536) {
#if defined(__APPLE__) && defined(__aarch64__)
        auto &r = ((ucontext_t *)uc)->uc_mcontext->__ss;
        r.__pc = uint64_t(&ttw_trap); r.__x[0] = 3;
#elif defined(__APPLE__)
        auto &r = ((ucontext_t *)uc)->uc_mcontext->__ss;
        r.__rip = uint64_t(&ttw_trap); r.__rdi = 3; r.__rsp = (r.__rsp & ~uint64_t(15)) - 8;
#elif defined(__aarch64__)
        auto &r = ((ucontext_t *)uc)->uc_mcontext;
        r.pc = uint64_t(&ttw_trap); r.regs[0] = 3;
#else
        auto &r = ((ucontext_t *)uc)->uc_mcontext;
        r.gregs[REG_RIP] = int64_t(&ttw_trap); r.gregs[REG_RDI] = 3; r.gregs[REG_RSP] = (r.gregs[REG_RSP] & ~int64_t(15)) - 8;
#endif
        return;
    }
    auto &o = sig == SIGBUS ? old_bus : old_segv;
    if (o.sa_flags & SA_SIGINFO) o.sa_sigaction(sig, si, uc);
    else if (o.sa_handler == SIG_DFL) sigaction(sig, &o, nullptr); // 戻ると同じ命令でもう一度起き、既定の動作になる
    else if (o.sa_handler != SIG_IGN) o.sa_handler(sig);
}
static void catch_faults() {
    struct sigaction a = {};
    a.sa_sigaction = on_fault; a.sa_flags = SA_SIGINFO | SA_ONSTACK; sigemptyset(&a.sa_mask);
    sigaction(SIGSEGV, &a, &old_segv); sigaction(SIGBUS, &a, &old_bus);
}
#else
static void catch_faults() {} // Windows では未対応: 範囲外の読み書きは、そのまま落ちる
#endif

static napi_value fail(napi_env e, const std::string &s) { napi_throw_error(e, nullptr, s.c_str()); return nullptr; }
/// メインのスレッドからだけ使える
static const auto home = std::this_thread::get_id();
struct Args { napi_value v[12]; size_t n = 12; Args(napi_env e, napi_callback_info i) { napi_get_cb_info(e, i, &n, v, nullptr, nullptr); } };
static double num(napi_env e, napi_value v) { double d = 0; napi_get_value_double(e, v, &d); return d; }
static napi_value js(napi_env e, double d) { napi_value v; napi_create_double(e, d, &v); return v; }
static Core *core(napi_env e, napi_value v) { size_t i = size_t(num(e, v)); return i < cores.size() ? cores[i].get() : nullptr; }

/// create(メモリ全体の Uint8Array, host(番号, ...数), 実行部が使うスタックの先頭) → 番号
static napi_value create(napi_env e, napi_callback_info info) {
    Args a(e, info);
    if (std::this_thread::get_id() != home) return fail(e, "Worker からは使えない");
    static bool once = (catch_faults(), true); (void)once;
    void *data = nullptr; size_t len = 0; napi_typedarray_type ty;
    if (napi_get_typedarray_info(e, a.v[0], &ty, &len, &data, nullptr, nullptr) != napi_ok || !data) return fail(e, "共有メモリを読めない");
    auto c = std::make_unique<Core>();
    c->base = (uint8_t *)data; c->env = e;
    c->sp = uint32_t(num(e, a.v[2]));
    c->table.assign(1 << 16, (void *)ttw_trap);
    for (uint32_t i = 0; i < ttw_elem_count; i++) if (ttw_elems[i]) c->table[i] = ttw_elems[i];
    napi_create_reference(e, a.v[1], 1, &c->host);
    napi_create_reference(e, a.v[0], 1, &c->memory);
    size_t i = 0;
    while (i < cores.size() && cores[i]) i++;
    if (i == cores.size()) cores.emplace_back();
    cores[i] = std::move(c);
    return js(e, double(i));
}
static napi_value destroy(napi_env e, napi_callback_info info) {
    Args a(e, info);
    if (auto *c = core(e, a.v[0])) { if (c == cur) return fail(e, "動いている間は壊せない"); napi_delete_reference(e, c->host); napi_delete_reference(e, c->memory); cores[size_t(num(e, a.v[0]))].reset(); }
    return nullptr;
}
static uint32_t exported(const char *n) { for (uint32_t i = 0; i < ttw_export_count; i++) if (!strcmp(ttw_exports[i].name, n)) return i; return UINT32_MAX; }
/// 直接作るための表を、共有メモリの外へ写す
static void take_ir(Core &c) {
    static const uint32_t at = exported("native_ir"), len = exported("native_ir_len"), drop = exported("native_ir_free");
    c.ir.clear();
    if (at == UINT32_MAX) return;
    double p[10] = {}, n[10] = {};
    ttw_exports[at].thunk(c.base, p); ttw_exports[len].thunk(c.base, n);
    uint64_t from = uint32_t(int64_t(p[0])), size = uint32_t(int64_t(n[0]));
    if (from + size * 4 <= uint64_t(1) << 32) c.ir.assign((uint32_t *)(c.base + from), (uint32_t *)(c.base + from) + size);
    ttw_exports[drop].thunk(c.base, p);
}
/// call(番号, 関数の番号, ...引数)
static napi_value call(napi_env e, napi_callback_info info) {
    Args a(e, info);
    auto *c = core(e, a.v[0]);
    uint32_t k = uint32_t(num(e, a.v[1]));
    if (!c || k >= ttw_export_count || !ttw_exports[k].thunk) return fail(e, "無い関数");
    double x[10] = {};
    for (size_t i = 2; i < a.n && i < 12; i++) x[i - 2] = num(e, a.v[i]);
    c->env = e; c->heard = -1; c->turn++;
    jmp_buf b;
    Enter in(*c, b);
    if (!setjmp(b)) {
        ttw_exports[k].thunk(c->base, x);
        static const uint32_t made = exported("compile");
        if (k == made && x[0] != 0) take_ir(*c);
        return js(e, x[0]);
    }
    // 理由が無ければ、JS 側で出た例外を持ち帰っている途中
    if (why) { auto *w = why; why = nullptr; return fail(e, w); }
    return nullptr;
}
/// build(番号, wasm (検査済みの写し), 段, スレッドの数)。直前にコンパイルした作品の表があれば、そちらから作る
static napi_value build(napi_env e, napi_callback_info info) {
    Args a(e, info);
    auto *c = core(e, a.v[0]);
    if (!c) return fail(e, "無い番号");
    void *p = nullptr; size_t len = 0; napi_typedarray_type ty;
    if (napi_get_typedarray_info(e, a.v[1], &ty, &len, &p, nullptr, nullptr) != napi_ok || ty != napi_uint8_array) return fail(e, "Uint8Array でない");
    c->build = std::make_unique<Build>(std::vector<uint8_t>((uint8_t *)p, (uint8_t *)p + len), std::move(c->ir), int(num(e, a.v[2])), std::max(1, int(num(e, a.v[3]))));
    return nullptr;
}
/// state(番号, 待つか) → 0: まだ, 1: 出来た。失敗なら例外
static napi_value state(napi_env e, napi_callback_info info) {
    Args a(e, info);
    auto *c = core(e, a.v[0]);
    if (!c) return fail(e, "無い番号");
    if (c->build) {
        if (a.n > 1 && num(e, a.v[1])) c->build->wait();
        int s = c->build->state();
        if (s < 0) { auto m = c->build->error(); c->build.reset(); return fail(e, m); }
        if (s > 0) { c->code = c->build->take(); for (auto [i, f] : c->code->table) { if (i >= c->table.size()) c->table.resize(i + 1024, (void *)ttw_trap); c->table[i] = f; } c->build.reset(); }
    }
    return js(e, c->code ? 1 : 0);
}
static napi_value stats(napi_env e, napi_callback_info info) {
    Args a(e, info);
    auto *c = core(e, a.v[0]);
    napi_value o; napi_create_object(e, &o);
    if (c && c->code) { napi_set_named_property(e, o, "ms", js(e, c->code->ms)); napi_set_named_property(e, o, "bytes", js(e, double(c->code->bytes))); napi_set_named_property(e, o, "at", js(e, double(uintptr_t(c->code->at)))); napi_set_named_property(e, o, "direct", js(e, c->code->direct)); napi_value w; napi_create_string_utf8(e, c->code->why.c_str(), NAPI_AUTO_LENGTH, &w); napi_set_named_property(e, o, "why", w); }
    if (c) { napi_value l; napi_create_array(e, &l); for (int i = 0; i < H_COUNT; i++) napi_set_element(e, l, i, js(e, c->asked[i])); napi_set_named_property(e, o, "asked", l); }
    return o;
}
/// option(番号, 0: 数えるだけの時計 / 1: 検証用の記録も渡す, 値)
static napi_value option(napi_env e, napi_callback_info info) {
    Args a(e, info);
    if (auto *c = core(e, a.v[0])) { if (num(e, a.v[1]) == 0) c->ticks = num(e, a.v[2]); else c->trace = num(e, a.v[2]); }
    return nullptr;
}
/// 実行部の関数の名前 (番号順)
static napi_value names(napi_env e, napi_callback_info) {
    napi_value l; napi_create_array(e, &l);
    for (uint32_t i = 0; i < ttw_export_count; i++) { napi_value s; napi_create_string_utf8(e, ttw_exports[i].thunk ? ttw_exports[i].name : "", NAPI_AUTO_LENGTH, &s); napi_set_element(e, l, i, s); }
    return l;
}
static napi_value math(napi_env e, napi_callback_info info) {
    Args a(e, info);
    double x = num(e, a.v[1]), y = a.n > 2 ? num(e, a.v[2]) : 0;
    switch (int(num(e, a.v[0]))) {
    case 0: return js(e, ttw_math_sin(x)); case 1: return js(e, ttw_math_cos(x)); case 2: return js(e, ttw_math_tan(x)); case 3: return js(e, ttw_math_atan2(x, y)); case 4: return js(e, ttw_math_pow(x, y));
    case 5: return js(e, ttw_math_asin(x)); case 6: return js(e, ttw_math_acos(x)); case 7: return js(e, ttw_math_atan(x)); case 8: return js(e, ttw_math_log(x)); default: return js(e, ttw_math_exp(x));
    }
}
extern "C" __attribute__((visibility("default"))) napi_value napi_register_module_v1(napi_env e, napi_value ex) {
    for (auto [n, f] : std::initializer_list<std::pair<const char *, napi_callback>>{{"create", create}, {"destroy", destroy}, {"call", call}, {"build", build}, {"state", state}, {"stats", stats}, {"option", option}, {"names", names}, {"math", math}}) {
        napi_value v; napi_create_function(e, n, NAPI_AUTO_LENGTH, f, nullptr, &v); napi_set_named_property(e, ex, n, v);
    }
    static bool once = (warm_up(), true); (void)once;
    // 画面が読み直されると、この環境は捨てられる。残っている作業と機械語を片付ける
    napi_add_env_cleanup_hook(e, [](void *p) { for (auto &c : cores) if (c && c->env == napi_env(p)) c.reset(); }, e);
    return ex;
}
extern "C" __attribute__((visibility("default"))) int32_t node_api_module_get_api_version_v1() { return 8; }
