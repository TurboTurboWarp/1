#include "jit.h"
#include "gen.h"
#include "library.h"
#include "llvm.h"
#include "translate.h"
#include "symbols.h"
#include <llvm/ExecutionEngine/RTDyldMemoryManager.h>
#include <llvm/ExecutionEngine/RuntimeDyld.h>
#include <llvm/IR/Verifier.h>
#include <llvm/Object/ObjectFile.h>
#include <llvm/Support/ErrorHandling.h>
#include <llvm/Support/raw_ostream.h>
#include <chrono>
#include <csetjmp>
#include <cstdio>
#include <cstring>
#include <functional>
#include <condition_variable>
#include <mutex>
#include <set>
#include <unordered_map>
#ifdef _WIN32
#include <windows.h>
#else
#include <sys/mman.h>
#include <unistd.h>
#ifdef __APPLE__
#include <libkern/OSCacheControl.h>
#include <pthread.h>
#endif
#endif
using namespace llvm;

static double now_ms() { return std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now().time_since_epoch()).count(); }

// ---- 機械語を置く領域 ----
static uint8_t *code_alloc(size_t n) {
#ifdef _WIN32
    return (uint8_t *)VirtualAlloc(nullptr, n, MEM_RESERVE | MEM_COMMIT, PAGE_EXECUTE_READWRITE);
#else
    int fl = MAP_PRIVATE | MAP_ANON;
#ifdef __APPLE__
    fl |= MAP_JIT;
#endif
    void *p = mmap(nullptr, n, PROT_READ | PROT_WRITE | PROT_EXEC, fl, -1, 0);
    return p == MAP_FAILED ? nullptr : (uint8_t *)p;
#endif
}
static void code_free(uint8_t *p, size_t n) {
#ifdef _WIN32
    VirtualFree(p, 0, MEM_RELEASE);
#else
    munmap(p, n);
#endif
}
static void writable(bool on) {
#if defined(__APPLE__) && defined(__aarch64__)
    pthread_jit_write_protect_np(!on);
#else
    (void)on;
#endif
}
static void flush(uint8_t *p, size_t n) {
#ifdef __APPLE__
    sys_icache_invalidate(p, n);
#elif defined(_WIN32)
    FlushInstructionCache(GetCurrentProcess(), p, n);
#else
    __builtin___clear_cache((char *)p, (char *)p + n);
#endif
}
Code::~Code() { if (at) code_free(at, size); }

namespace {
/// 1つの続いた領域から切り出す
class Arena : public RTDyldMemoryManager {
public:
    uint8_t *p, *end;
    bool full = false;
    std::vector<std::unique_ptr<uint8_t[]>> spill;
    const std::unordered_map<std::string, void *> &syms;
    Arena(uint8_t *p, size_t n, const std::unordered_map<std::string, void *> &s) : p(p), end(p + n), syms(s) {}
    uint8_t *take(uintptr_t n, unsigned align) {
        align = std::max(align, 16u);
        auto *a = (uint8_t *)((uintptr_t(p) + align - 1) & ~uintptr_t(align - 1));
        // 足りなければ仮の場所を渡しておき、後で失敗にする
        if (a + n > end) { full = true; spill.push_back(std::make_unique<uint8_t[]>(n + align)); return (uint8_t *)((uintptr_t(spill.back().get()) + align - 1) & ~uintptr_t(align - 1)); }
        p = a + n;
        return a;
    }
    uint8_t *allocateCodeSection(uintptr_t n, unsigned a, unsigned, StringRef) override { return take(n, a); }
    uint8_t *allocateDataSection(uintptr_t n, unsigned a, unsigned, StringRef, bool) override { return take(n, a); }
    void registerEHFrames(uint8_t *, uint64_t, size_t) override {}
    void deregisterEHFrames() override {}
    bool finalizeMemory(std::string *) override { return false; }
    uint64_t getSymbolAddress(const std::string &n) override { auto i = syms.find(n); return i == syms.end() ? 0 : uint64_t(i->second); }
};
}

static thread_local jmp_buf *rescue = nullptr;
static thread_local std::string fatal;
static void on_fatal(void *, const char *why, bool) { if (rescue) { fatal = why; longjmp(*rescue, 1); } }

namespace {
/// 作るものの一覧: それぞれの重さと、モジュールに入れる方法
struct Source {
    std::vector<size_t> weight;
    std::function<void(Module &, const std::vector<uint32_t> &)> fill;
    /// 関数テーブルに入れるもの: 番号 → 記号
    std::vector<std::pair<uint32_t, std::string>> table;
    size_t least = 3000; bool direct = false;
};
/// 作品の wasm から
Source from_wasm(std::shared_ptr<wasm::Module> w) {
    if (!w->globals.empty()) throw std::runtime_error("ttw の生成物でない");
    auto rec = Translator::recursive(*w);
    Source s;
    // 呼ばれない関数は unreachable だけなので作らない。呼ぶ側も無い
    auto fs = std::make_shared<std::vector<uint32_t>>();
    for (uint32_t i = w->imports; i < w->funcs.size(); i++) { size_t n = w->funcs[i].end - w->funcs[i].code; if (n > 3) { fs->push_back(i); s.weight.push_back(n); } }
    s.fill = [w, rec, fs](Module &m, const std::vector<uint32_t> &l) {
        Naming n;
        n.plain = [&](uint32_t i) { return w->funcs[i].imported && is_math(w->funcs[i].name.c_str() + 2); };
        n.symbol = [&](uint32_t i) { auto &f = w->funcs[i]; return !f.imported ? "p" + std::to_string(i) : is_math(f.name.c_str() + 2) ? "ttw_math_" + f.name.substr(2) : "ttw_f_" + f.name.substr(2); };
        n.visible = [](uint32_t) { return true; };
        n.address = [](const char *s) { return symbols().at(s); };
        Translator t(m.getContext(), *w, m, n);
        t.loops = rec;
        t.program = true;
        for (auto i : l) t.define((*fs)[i]);
    };
    for (auto [at, f] : w->elems) s.table.emplace_back(at, "p" + std::to_string(f));
    return s;
}
/// Ir から直接
Source from_ir(std::shared_ptr<Prog> p) {
    Source s;
    s.least = 300; s.direct = true;
    auto fs = std::make_shared<std::vector<uint32_t>>(p->needed);
    for (uint32_t i = 0; i < p->preds.size(); i++) fs->push_back(p->funcs.size() + i);
    for (auto f : *fs) { s.weight.push_back(p->plans[f].weight + 5); if (f >= p->funcs.size() || p->funcs[f].yields) s.table.emplace_back(p->table + f, p->symbol(f)); }
    s.fill = [p, fs](Module &m, const std::vector<uint32_t> &l) { for (auto i : l) generate(*p, m, (*fs)[i], [](const char *s) { return symbols().at(s); }); add_library(m); };
    return s;
}
}

static void compile(Build::Work &self, const Source &src, int level, int jobs) {
    auto &cancel = self.cancel; auto &code = self.code;
    double t0 = now_ms();
        auto mc = host_machine(true);
        // 似た大きさの組に分け、重いものから手の空いたスレッドに渡す
        size_t total = 0;
        for (auto n : src.weight) total += n;
        std::vector<std::vector<uint32_t>> parts;
        std::vector<size_t> heavy;
        size_t each = std::max<size_t>(total / (jobs * 4), src.least), have = each;
        for (uint32_t i = 0; i < src.weight.size(); i++) { if (have >= each) { parts.emplace_back(); heavy.push_back(0); have = 0; } parts.back().push_back(i); have += src.weight[i]; heavy.back() += src.weight[i]; }
        std::vector<size_t> order(parts.size());
        for (size_t i = 0; i < order.size(); i++) order[i] = i;
        std::sort(order.begin(), order.end(), [&](size_t a, size_t b) { return heavy[a] > heavy[b]; });
        std::vector<SmallVector<char, 0>> objs(parts.size());
        std::atomic<size_t> next{0};
        std::mutex lock;
        std::string err;
        auto work = [&] {
            // LLVM は続けられないと分かると、プロセスごと終わらせようとする。ここへ戻って、失敗にする (使っていた分は漏れる)
            jmp_buf back;
            rescue = &back;
            if (setjmp(back)) { rescue = nullptr; std::lock_guard g(lock); err = "LLVM: " + fatal; next = order.size(); return; }
            try {
                auto tm = make_target(mc, level);
                for (size_t k; (k = next++) < order.size();) {
                    if (cancel) return;
                    LLVMContext ctx;
                    Module m("p", ctx);
                    m.setTargetTriple(Triple(mc.triple));
                    m.setDataLayout(tm->createDataLayout());
                    src.fill(m, parts[order[k]]);
                    if (getenv("TTW_VERIFY") && verifyModule(m, &errs())) throw std::runtime_error("IR が正しくない");
                    if (auto *d = getenv("TTW_DUMP_IR")) { std::error_code ec; raw_fd_ostream o(std::string(d) + "/" + std::to_string(k) + ".ll", ec); m.print(o, nullptr); }
                    if (auto *f = getenv("TTW_FAIL"); f && (src.direct || strcmp(f, "ir"))) report_fatal_error("試し");
                    optimize(m, *tm, level);
                    if (cancel) return;
                    emit(m, *tm, objs[order[k]]);
                    if (auto *d = getenv("TTW_DUMP_OBJ")) { std::error_code ec; raw_fd_ostream o(std::string(d) + "/" + std::to_string(k) + ".o", ec); o.write(objs[order[k]].data(), objs[order[k]].size()); }
                }
            } catch (std::exception &e) { std::lock_guard g(lock); err = e.what(); next = order.size(); }
            rescue = nullptr;
        };
        std::vector<std::thread> ts;
        for (int i = 1; i < std::min<int>(jobs, parts.size()); i++) ts.emplace_back([&] {
#ifdef __APPLE__
            pthread_set_qos_class_self_np(QOS_CLASS_USER_INITIATED, 0);
#endif
            work();
        });
        work();
        for (auto &t : ts) t.join();
        if (!err.empty()) throw std::runtime_error(err);
        if (cancel) throw std::runtime_error("取りやめ");
        // スクリプトの無い作品。RuntimeDyld は、1つも読み込まないまま使うと落ちる
        if (objs.empty()) { code = std::make_unique<Code>(); code->ms = now_ms() - t0; return; }

        size_t size = 1 << 16, n = 0;
        for (auto &o : objs) { size += o.size() * 2 + 8192; n += o.size(); }
        size = (size + 65535) & ~size_t(65535);
        code = std::make_unique<Code>();
        code->at = code_alloc(size);
        if (!code->at) throw std::runtime_error("実行できるメモリを確保できない");
        code->size = size; code->bytes = n;
        writable(true);
        Arena arena(code->at, size, symbols());
        RuntimeDyld dl(arena, arena);
        std::vector<std::unique_ptr<object::ObjectFile>> files;
        for (auto &o : objs) {
            auto f = object::ObjectFile::createObjectFile(MemoryBufferRef(StringRef(o.data(), o.size()), "p"));
            if (!f) { writable(false); throw std::runtime_error(toString(f.takeError())); }
            files.push_back(std::move(*f));
            dl.loadObject(*files.back());
        }
        if (!arena.full) dl.resolveRelocations();
        writable(false);
        if (arena.full) throw std::runtime_error("機械語の領域が足りない");
        if (dl.hasError()) throw std::runtime_error(dl.getErrorString().str());
        flush(code->at, size);
        for (auto &[at, f] : src.table) if (auto a = dl.getSymbol(f).getAddress()) code->table.emplace_back(at, (void *)a);
        // 調査用: 番地と関数の対応を書き出す
        if (auto *d = getenv("TTW_MAP")) if (auto *f = fopen(d, "w")) {
            for (auto &[n, e] : dl.getSymbolTable()) fprintf(f, "%llx %s\n", (unsigned long long)e.getAddress(), n.str().c_str());
            fclose(f);
        }
        code->ms = now_ms() - t0;
}
/// まず Ir から直接作り、作れなければ V8 用の生成物から作る
static void run(Build::Work &self, std::vector<uint8_t> bytes, std::vector<uint32_t> ir, int level, int jobs) {
    static std::once_flag once;
    std::call_once(once, [] { install_fatal_error_handler(on_fatal); });
    const char *only = getenv("TTW_VIA"); // 比べるため: ir, wasm
    std::string why;
    try {
        if (!ir.empty() && !(only && !strcmp(only, "wasm"))) {
            try {
                double t0 = now_ms();
                auto p = std::make_shared<Prog>(ir);
                compile(self, from_ir(p), level, jobs);
                self.code->direct = true; self.code->ms = now_ms() - t0;
            } catch (std::exception &e) { self.code.reset(); why = e.what(); if (self.cancel || (only && !strcmp(only, "ir"))) throw; }
        }
        if (!self.code) { compile(self, from_wasm(std::make_shared<wasm::Module>(bytes.data(), bytes.size())), level, jobs); self.code->why = why; }
        self.state.store(1, std::memory_order_release);
    } catch (std::exception &e) { self.error = e.what(); self.state.store(-1, std::memory_order_release); }
    self.state.notify_all();
}

// ---- 裏のスレッドの管理 ----
// プロセスが終わるときは、LLVM の大域変数が先に壊される。動いているスレッドが残っていると落ちるので、止まるのを待つ
namespace {
std::mutex gate;
std::condition_variable quiet;
std::set<Build::Work *> active;
bool quitting = false;
void at_exit() {
    std::unique_lock g(gate);
    quitting = true;
    for (auto *w : active) w->cancel = true;
    quiet.wait_for(g, std::chrono::seconds(3), [] { return active.empty(); });
}
void start(std::shared_ptr<Build::Work> w, std::vector<uint8_t> wasm, std::vector<uint32_t> ir, int level, int jobs) {
    {
        std::lock_guard g(gate);
        if (quitting) { w->error = "終了中"; w->state = -1; return; }
        active.insert(w.get());
    }
    // 後から登録したものほど先に呼ばれる。LLVM が使いながら作る大域変数より後に登録し直す
    std::atexit(at_exit);
    std::thread([w = std::move(w), wasm = std::move(wasm), ir = std::move(ir), level, jobs]() mutable {
#ifdef __APPLE__
        pthread_set_qos_class_self_np(QOS_CLASS_USER_INITIATED, 0);
#endif
        run(*w, std::move(wasm), std::move(ir), level, jobs);
        std::lock_guard g(gate);
        active.erase(w.get());
        quiet.notify_all();
    }).detach();
}
}
Build::Build(std::vector<uint8_t> wasm, std::vector<uint32_t> ir, int level, int jobs) { start(w, std::move(wasm), std::move(ir), level, jobs); }
void warm_up() {
    // (func (export なし) (param f64 f64) (result f64) local.get 0 local.get 1 f64.add)
    static const uint8_t tiny[] = {0, 'a', 's', 'm', 1, 0, 0, 0, 1, 7, 1, 0x60, 2, 0x7C, 0x7C, 1, 0x7C, 3, 2, 1, 0, 10, 9, 1, 7, 0, 0x20, 0, 0x20, 1, 0xA0, 0x0B};
    start(std::make_shared<Build::Work>(), std::vector<uint8_t>(tiny, tiny + sizeof tiny), {}, 1, 1);
}
