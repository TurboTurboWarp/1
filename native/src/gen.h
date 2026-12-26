// 作品のコードを、Ir と Analysis (src/native.rs の表) から直接 LLVM IR にする
#pragma once
#include <llvm/IR/Module.h>
#include <cstdint>
#include <string>
#include <unordered_map>
#include <vector>

/// 表を読んだもの。番号は全て範囲を確かめてある
struct Prog {
    struct Rt { std::string name, args; char ret; uint8_t ty; bool impure, steady, all; };
    struct Tgt { uint32_t at; bool cloneable; };
    struct Var { uint32_t target, off; uint8_t ty; bool frac, list, cloud; uint32_t canon, id; };
    struct Block { uint32_t a = 0, n = 0; };
    struct Fun {
        uint32_t target; bool warp, yields, retires, allocs, inl, outer, inside, proc; uint32_t nparams; Block body; uint32_t size, memo, slots, states; uint64_t mask;
        std::vector<uint8_t> ty; std::vector<bool> frac, num;
        std::vector<uint64_t> reads, writes, items;
    };
    struct Ex { uint8_t op, sub, ty; bool frac, nan; uint32_t a, b, canon; };
    /// key, ink: 色として使うときの、元の色と変換した色 (不透明でなければ 0) / pen: ペンの何を指す名前か (4: どれでもない)
    struct Con { uint64_t v; double num, cmp; uint64_t mask; uint32_t fl, len, llen, key, ink, pen; };
    struct St { uint8_t op; bool y, fl; uint32_t a, b, c, d, e, memo, params; };
    uint32_t table; bool has_return, has_random, debug_loops, guard, memo, memo_lists;
    uint32_t gc_flag, shadow, ret, args, x, y, dir, size, volume, costume, taint, busy, slot, next, blind, ticks, skip, skip_last;
    std::vector<Rt> rt; std::vector<Tgt> targets; std::vector<Var> vars; std::vector<Fun> funcs; std::vector<Ex> ex; std::vector<St> st; std::vector<uint32_t> arg;
    std::vector<uint64_t> deps; std::vector<bool> has_param; std::vector<uint32_t> hats; std::vector<std::pair<uint32_t, uint32_t>> preds; std::vector<Con> con; std::vector<uint32_t> lists;
    std::unordered_map<std::string, uint32_t> ids;

    explicit Prog(const std::vector<uint32_t> &raw);

    /// 展開する呼び出し。0 が元の関数で、文の番号から、展開した先の番号へ
    struct Node { uint32_t f; std::unordered_map<uint32_t, uint32_t> kids; };
    struct Plan { std::vector<Node> nodes; uint32_t weight = 0; std::vector<uint32_t> calls; };
    /// 作る関数と、その展開の計画 (条件は funcs の後ろの番号)
    std::vector<uint32_t> needed; std::vector<Plan> plans;
    /// 入れ子に戻って来得るか
    std::vector<bool> loops;
    std::string symbol(uint32_t f) const { return "p" + std::to_string(rt.size() + 2 + f); }
private:
    void check() const;
    void plan();
};

/// f: 関数の番号。funcs の数以上なら、その次から並ぶ条件
void generate(const Prog &p, llvm::Module &m, uint32_t f, void *(*address)(const char *));
