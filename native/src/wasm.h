// wasm バイナリの読み取り。扱うのは ttw.wasm (rustc の出力) と、src/codegen.rs が作る作品の wasm だけなので、検査はしない
#pragma once
#include <cstdint>
#include <cstring>
#include <stdexcept>
#include <string>
#include <string_view>
#include <vector>

namespace wasm {

enum Ty : uint8_t { I32 = 0x7F, I64 = 0x7E, F32 = 0x7D, F64 = 0x7C, V128 = 0x7B, VOID = 0x40 };

struct Reader {
    const uint8_t *p, *end;
    uint8_t u8() { if (p >= end) throw std::runtime_error("wasm: 途中で終わっている"); return *p++; }
    uint64_t leb() { uint64_t r = 0; int s = 0; uint8_t b; do { b = u8(); r |= uint64_t(b & 127) << s; s += 7; } while (b & 128); return r; }
    int64_t sleb() { int64_t r = 0; int s = 0; uint8_t b; do { b = u8(); r |= int64_t(b & 127) << s; s += 7; } while (b & 128); if (s < 64 && b & 64) r |= -(int64_t(1) << s); return r; }
    template<class T> T raw() { if (end - p < ptrdiff_t(sizeof(T))) throw std::runtime_error("wasm: 途中で終わっている"); T v; memcpy(&v, p, sizeof v); p += sizeof v; return v; }
    std::string_view str() { size_t n = leb(); if (size_t(end - p) < n) throw std::runtime_error("wasm: 途中で終わっている"); std::string_view s((const char *)p, n); p += n; return s; }
};

struct Type { std::vector<Ty> args; Ty ret = VOID; };
struct Func {
    uint32_t type; std::string name; std::string exported;
    /// 本体 (輸入した関数なら空)。先頭は局所変数の宣言
    const uint8_t *code = nullptr, *end = nullptr;
    /// 分岐ヒント: 本体の先頭からの位置と、条件が真になるのが普通か
    std::vector<std::pair<uint32_t, bool>> hints;
    bool imported = false;
};
struct Global { Ty type; bool mut; int64_t init; };

struct Module {
    std::vector<Type> types;
    std::vector<Func> funcs;
    std::vector<Global> globals;
    uint32_t imports = 0;
    /// 関数テーブルの初期値: 番号 → 関数
    std::vector<std::pair<uint32_t, uint32_t>> elems;
    uint32_t tableSize = 0;
    bool memoryImported = false;

    explicit Module(const uint8_t *data, size_t size) {
        Reader r{data, data + size};
        if (r.raw<uint32_t>() != 0x6D736100 || r.raw<uint32_t>() != 1) throw std::runtime_error("wasm ではない");
        std::vector<uint32_t> decl;
        while (r.p < r.end) {
            uint8_t id = r.u8();
            size_t n = r.leb();
            Reader s{r.p, r.p + n};
            r.p += n;
            switch (id) {
            case 0: custom(s); break;
            case 1:
                for (size_t c = s.leb(); c--;) {
                    s.u8();
                    Type t;
                    for (size_t k = s.leb(); k--;) t.args.push_back(Ty(s.u8()));
                    size_t k = s.leb();
                    if (k > 1) throw std::runtime_error("wasm: 戻り値が2つ以上");
                    if (k) t.ret = Ty(s.u8());
                    types.push_back(t);
                }
                break;
            case 2:
                for (size_t c = s.leb(); c--;) {
                    std::string mod(s.str()), name(s.str());
                    switch (s.u8()) {
                    case 0: { Func f; f.type = s.leb(); f.name = mod + "." + name; f.imported = true; funcs.push_back(f); imports++; break; }
                    case 1: { s.u8(); uint8_t fl = s.u8(); s.leb(); if (fl & 1) s.leb(); break; }
                    case 2: { uint8_t fl = s.u8(); s.leb(); if (fl & 1) s.leb(); memoryImported = true; break; }
                    default: throw std::runtime_error("wasm: 大域変数の輸入には対応していない");
                    }
                }
                break;
            case 3: for (size_t c = s.leb(); c--;) decl.push_back(s.leb()); break;
            case 4: if (s.leb()) { s.u8(); s.u8(); tableSize = s.leb(); } break;
            case 6:
                for (size_t c = s.leb(); c--;) {
                    Global g; g.type = Ty(s.u8()); g.mut = s.u8();
                    uint8_t o = s.u8();
                    if (o == 0x41 || o == 0x42) g.init = s.sleb(); else throw std::runtime_error("wasm: 大域変数の初期値");
                    s.u8();
                    globals.push_back(g);
                }
                break;
            case 7:
                for (size_t c = s.leb(); c--;) { std::string name(s.str()); uint8_t k = s.u8(); uint32_t i = s.leb(); if (k == 0) exports.emplace_back(name, i); }
                break;
            case 9:
                for (size_t c = s.leb(); c--;) {
                    if (s.leb() != 0 || s.u8() != 0x41) throw std::runtime_error("wasm: テーブルの初期値の形");
                    uint32_t at = s.sleb();
                    s.u8();
                    for (size_t k = s.leb(); k--;) elems.emplace_back(at++, s.leb());
                }
                break;
            case 10: {
                size_t c = s.leb();
                for (size_t i = 0; i < c; i++) { size_t k = s.leb(); Func f; f.type = decl[i]; f.code = s.p; f.end = s.p + k; s.p += k; funcs.push_back(f); }
                break;
            }
            default: break; // 初期データは V8 側の実体化で書き込まれる
            }
        }
        for (auto &[n, i] : exports) funcs[i].exported = n;
        for (auto &[i, n] : names) if (i < funcs.size() && funcs[i].name.empty()) funcs[i].name = n;
        for (auto &[i, h] : hints) if (i < funcs.size()) funcs[i].hints = h;
    }
    std::vector<std::pair<std::string, uint32_t>> exports;
private:
    std::vector<std::pair<uint32_t, std::string>> names;
    std::vector<std::pair<uint32_t, std::vector<std::pair<uint32_t, bool>>>> hints;
    void custom(Reader &s) {
        auto name = s.str();
        if (name == "name") {
            while (s.p < s.end) {
                uint8_t id = s.u8();
                size_t n = s.leb();
                Reader q{s.p, s.p + n};
                s.p += n;
                if (id == 1) for (size_t c = q.leb(); c--;) { uint32_t i = q.leb(); names.emplace_back(i, std::string(q.str())); }
            }
        } else if (name == "metadata.code.branch_hint") {
            for (size_t c = s.leb(); c--;) {
                uint32_t f = s.leb();
                std::vector<std::pair<uint32_t, bool>> l;
                for (size_t k = s.leb(); k--;) { uint32_t at = s.leb(); s.leb(); l.emplace_back(at, s.u8()); }
                hints.emplace_back(f, l);
            }
        }
    }
};
/// 初期データと、名前などの付録を除いたもの
inline std::vector<uint8_t> code_only(const std::vector<uint8_t> &in) {
    std::vector<uint8_t> out(in.begin(), in.begin() + 8);
    Reader r{in.data() + 8, in.data() + in.size()};
    while (r.p < r.end) { auto *at = r.p; uint8_t id = r.u8(); size_t n = r.leb(); r.p += n; if (id != 0 && id != 11) out.insert(out.end(), at, r.p); }
    return out;
}
}
