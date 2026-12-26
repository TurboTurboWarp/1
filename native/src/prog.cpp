// src/native.rs の表を読む。共有メモリを通って来るので、番号は全て確かめる
#include "gen.h"
#include "translate.h"
#include <cstring>
#include <stdexcept>

namespace {
struct In {
    const std::vector<uint32_t> &v; size_t at = 0;
    uint32_t u() { if (at >= v.size()) throw std::runtime_error("表が短い"); return v[at++]; }
    uint64_t l() { uint64_t a = u(); return a | uint64_t(u()) << 32; }
    double d() { uint64_t x = l(); double r; memcpy(&r, &x, 8); return r; }
    /// 数。残りの長さより多いことは無い
    uint32_t n() { uint32_t k = u(); if (k > v.size()) throw std::runtime_error("表の数がおかしい"); return k; }
};
}
static void need(bool ok) { if (!ok) throw std::runtime_error("表の番号がおかしい"); }

Prog::Prog(const std::vector<uint32_t> &raw) {
    In in{raw};
    need(in.u() == 0x74747731);
    table = in.u();
    uint32_t nrt = in.n(), nt = in.n(), nv = in.n(), nf = in.n(), ne = in.n(), ns = in.n(), na = in.n(), nc = in.n(), nh = in.n(), np = in.n(), fl = in.u();
    has_return = fl & 1; has_random = fl & 2; debug_loops = fl & 4; guard = fl & 8; memo = fl & 16; memo_lists = fl & 32;
    for (auto *p : {&gc_flag, &shadow, &ret, &args, &x, &y, &dir, &size, &volume, &costume, &taint, &busy, &slot, &next, &blind, &ticks, &skip, &skip_last}) *p = in.u();
    need(table < 1 << 24);
    for (uint32_t i = 0; i < nrt; i++) {
        char b[41] = {};
        for (int k = 0; k < 10; k++) { uint32_t w = in.u(); memcpy(b + k * 4, &w, 4); }
        Rt r{std::string(b, strnlen(b, 24)), std::string(b + 24, strnlen(b + 24, 8)), b[32], uint8_t(b[33]), bool(b[34] & 1), bool(b[34] & 2), bool(b[34] & 4)};
        ids[r.name] = i; rt.push_back(r);
    }
    for (uint32_t i = 0; i < nt; i++) { uint32_t a = in.u(); targets.push_back({a, in.u() != 0}); }
    for (uint32_t i = 0; i < nv; i++) { Var v; v.target = in.u(); v.off = in.u(); uint32_t k = in.u(); v.ty = k & 15; v.frac = k >> 8 & 1; v.list = k >> 9 & 1; v.cloud = k >> 10 & 1; v.canon = in.u(); v.id = in.u(); vars.push_back(v); }
    uint32_t words = nv / 64 + 1;
    for (uint32_t i = 0; i < nf; i++) {
        Fun f; f.target = in.u(); uint32_t k = in.u();
        f.warp = k & 1; f.yields = k & 2; f.retires = k & 4; f.allocs = k & 8; f.inl = k & 16; f.outer = k & 32; f.inside = k & 64; f.proc = k & 128;
        f.nparams = in.n(); f.body.a = in.u(); f.body.n = in.u(); f.size = in.u(); f.memo = in.u(); f.slots = in.u(); f.states = in.u(); f.mask = in.l();
        for (uint32_t j = 0; j < f.nparams; j++) { uint32_t p = in.u(); f.ty.push_back(p & 15); f.frac.push_back(p >> 8 & 1); f.num.push_back(p >> 9 & 1); }
        for (auto *s : {&f.reads, &f.writes, &f.items}) for (uint32_t w = 0; w < words; w++) s->push_back(in.l());
        funcs.push_back(std::move(f));
    }
    for (uint32_t i = 0; i < ne; i++) { uint32_t k = in.u(); Ex e; e.op = k & 255; e.sub = k >> 8 & 255; e.ty = k >> 16 & 15; e.frac = k >> 24 & 1; e.nan = k >> 25 & 1; e.a = in.u(); e.b = in.u(); e.canon = in.u(); ex.push_back(e); }
    for (uint32_t i = 0; i < nc; i++) deps.push_back(in.l());
    for (uint32_t i = 0; i < nc; i++) has_param.push_back(in.u());
    for (uint32_t i = 0; i < ns; i++) { uint32_t k = in.u(); St s; s.op = k & 255; s.y = k >> 8 & 1; s.fl = k >> 9 & 1; for (auto *p : {&s.a, &s.b, &s.c, &s.d, &s.e, &s.memo, &s.params}) *p = in.u(); st.push_back(s); }
    for (uint32_t i = 0; i < na; i++) arg.push_back(in.u());
    for (uint32_t i = 0; i < nh; i++) hats.push_back(in.u());
    for (uint32_t i = 0; i < np; i++) { uint32_t f = in.u(); preds.push_back({f, in.u()}); }
    for (uint32_t i = 0, n = in.n(); i < n; i++) { Con c; c.v = in.l(); c.num = in.d(); c.cmp = in.d(); c.mask = in.l(); c.fl = in.u(); c.len = in.u(); c.llen = in.u(); c.key = in.u(); c.ink = in.u(); c.pen = in.u(); con.push_back(c); }
    for (uint32_t i = 0, n = in.n(); i < n; i++) lists.push_back(in.u());
    need(in.u() == 0x74747731);
    check();
    plan();
}

void Prog::check() const {
    uint32_t nv = vars.size(), nf = funcs.size(), ne = ex.size(), ns = st.size(), nr = rt.size();
    for (auto &v : vars) { need(v.target < targets.size() && v.off < 1 << 28 && (v.canon == UINT32_MAX || v.canon < deps.size())); }
    // 引数の並びは、それを使う式や文より前に作られた式だけを指す
    auto args = [&](uint32_t a, size_t n, uint32_t before) { need(a <= arg.size() && n <= arg.size() - a); for (size_t i = 0; i < n; i++) need(arg[a + i] < before); };
    auto count = [&](uint32_t r) { need(r < nr); size_t n = 0; for (char c : rt[r].args) n += c != 't'; return n; };
    auto list = [&](uint32_t l) { need(l < nv && vars[l].list); };
    auto scalar = [&](uint32_t v) { need(v < nv && !vars[v].list); };
    for (uint32_t i = 0; i < ne; i++) {
        auto &e = ex[i];
        need(e.canon == UINT32_MAX || e.canon < deps.size());
        switch (e.op) {
        case 0: need(e.a < con.size()); break;
        case 1: case 2: scalar(e.a); break;
        case 3: break;
        case 4: need(e.sub < 9 && e.a < i && e.b < i); break;
        case 5: need(e.sub < 16 && e.a < i); break;
        case 6: case 8: case 9: list(e.a); need(e.b < i); break;
        case 7: case 10: list(e.a); break;
        case 11: need(e.sub < 9); break;
        case 12: need(e.sub < 9 && e.a < targets.size()); break;
        case 13: args(e.a, count(e.b), i); need(rt[e.b].ret != ' '); break;
        case 14: need(e.b < nf); args(e.a, funcs[e.b].nparams, i); break;
        default: need(false);
        }
    }
    for (uint32_t i = 0; i < ns; i++) {
        auto &s = st[i];
        auto expr = [&](uint32_t e) { need(e < ne); };
        // 中の文は必ず先に来る
        auto block = [&](uint32_t a, uint32_t n) { need(n == 0 || (a < i && n <= i - a)); };
        switch (s.op) {
        case 0: scalar(s.a); expr(s.b); break;
        case 1: case 2: list(s.a); expr(s.b); break;
        case 3: list(s.a); break;
        case 4: case 5: list(s.a); expr(s.b); expr(s.c); break;
        case 6: expr(s.a); block(s.b, s.c); block(s.d, s.e); break;
        case 7: case 8: expr(s.a); block(s.b, s.c); break;
        case 9: expr(s.a); block(s.b, s.c); scalar(s.d); break;
        case 10: need(s.a < nf); args(s.b, funcs[s.a].nparams, ne); break;
        case 11: if (s.fl) expr(s.a); break;
        case 12: case 13: break;
        case 14: args(s.b, count(s.a), ne); break;
        case 17: case 18: args(s.b, count(s.a), ne); need(rt[s.a].ret == 'i'); break;
        case 15: case 16: expr(s.a); break;
        default: need(false);
        }
        if (s.memo) { need(s.params < lists.size() && lists[s.params] <= 32 && lists.size() - s.params > lists[s.params]); }
    }
    for (auto &f : funcs) { need(f.target < targets.size() && f.body.a <= ns && f.body.n <= ns - f.body.a && f.nparams < 4096); need(!f.memo || f.nparams <= 32); }
    for (auto h : hats) need(h < nf);
    for (auto &p : preds) need(p.first < nf && p.second < ne);
}

/// どの呼び出しを展開するかと、残りの呼び出しから必要になる関数を決める。codegen.rs の can_inline と同じ基準
void Prog::plan() {
    uint32_t nf = funcs.size();
    plans.resize(nf + preds.size());
    std::vector<char> seen(nf);
    std::vector<uint32_t> todo;
    std::vector<std::vector<uint32_t>> graph(nf + preds.size());
    auto want = [&](Plan &p, uint32_t f) { p.calls.push_back(f); if (!seen[f]) { seen[f] = 1; todo.push_back(f); } };
    auto kids = [&](const Ex &e, auto &&f) {
        if (e.op == 4) { f(e.a); f(e.b); } else if (e.op == 5) f(e.a); else if (e.op == 6 || e.op == 8 || e.op == 9) f(e.b);
        else if (e.op == 13) { uint32_t k = e.a; for (char c : rt[e.b].args) if (c != 't') f(arg[k++]); } else if (e.op == 14) for (uint32_t i = 0; i < funcs[e.b].nparams; i++) f(arg[e.a + i]);
    };
    auto calls = [&](Plan &p, uint32_t e, auto &&self) -> void { if (ex[e].op == 14 && !funcs[ex[e].b].yields) want(p, ex[e].b); kids(ex[e], [&](uint32_t c) { self(p, c, self); }); };
    for (uint32_t i = 0; i < preds.size(); i++) {
        auto &p = plans[nf + i];
        p.nodes.push_back({preds[i].first, {}}); p.weight = 10;
        if (has_return) calls(p, preds[i].second, calls);
    }
    for (size_t i = hats.size(); i--;) if (!seen[hats[i]]) { seen[hats[i]] = 1; todo.push_back(hats[i]); }
    while (!todo.empty()) {
        uint32_t f = todo.back(); todo.pop_back();
        needed.push_back(f);
        auto &p = plans[f];
        p.nodes.push_back({f, {}}); p.weight = funcs[f].size;
        uint32_t budget = 1500;
        std::vector<uint32_t> chain;
        bool coro = funcs[f].yields;
        auto walk = [&](uint32_t node, Block b, uint32_t loops, auto &&self) -> void {
            for (uint32_t i = b.a; i < b.a + b.n; i++) {
                auto &s = st[i];
                bool y = coro && s.y;
                if (has_return) {
                    auto each = [&](uint32_t e) { calls(p, e, calls); };
                    switch (s.op) {
                    case 0: case 1: case 2: each(s.b); break;
                    case 4: case 5: each(s.b); each(s.c); break;
                    case 6: case 7: case 8: case 9: case 15: case 16: each(s.a); break;
                    case 10: for (uint32_t k = 0; k < funcs[s.a].nparams; k++) each(arg[s.b + k]); break;
                    case 11: if (s.fl) each(s.a); break;
                    case 14: case 17: case 18: { uint32_t k = s.b; for (char c : rt[s.a].args) if (c != 't') each(arg[k++]); break; }
                    }
                }
                uint32_t inner = loops + (s.op >= 7 && s.op <= 9 && !y);
                if (s.op == 6) { self(node, {s.b, s.c}, inner, self); self(node, {s.d, s.e}, inner, self); }
                else if (s.op >= 7 && s.op <= 9) self(node, {s.b, s.c}, inner, self);
                else if (s.op == 10) {
                    auto &q = funcs[s.a];
                    uint32_t cur = p.nodes[node].f;
                    bool memoed = loops == 0 && funcs[cur].outer && q.memo;
                    bool ok = !y && !memoed && q.inl && cur != s.a && chain.size() < 6 && budget >= q.size;
                    for (auto c : chain) ok &= c != s.a;
                    if (!ok) { want(p, s.a); continue; }
                    budget -= q.size; p.weight += q.size;
                    uint32_t k = p.nodes.size();
                    p.nodes[node].kids[i] = k;
                    p.nodes.push_back({s.a, {}});
                    chain.push_back(cur);
                    self(k, q.body, loops, self);
                    chain.pop_back();
                }
            }
        };
        walk(0, funcs[f].body, 0, walk);
    }
    for (uint32_t f = 0; f < plans.size(); f++) graph[f] = plans[f].calls;
    loops = cycles(graph);
}
