#include "library.h"
#include "symbols.h"
#include "translate.h"
#include <llvm/IR/MDBuilder.h>
using namespace llvm;

extern "C" {
extern const uint8_t ttw_code[];
extern const uint32_t ttw_code_size;
}
namespace {
struct Library {
    wasm::Module w{ttw_code, ttw_code_size};
    std::vector<bool> loops;
    std::unordered_map<std::string, uint32_t> at;
    Library() : loops(w.funcs.size()) { for (auto &[n, i] : w.exports) if (n.starts_with("fast_")) at[n] = i; }
};
const Library &library() { static const Library l; return l; }
}
uint32_t in_library(const std::string &name) { auto &l = library(); auto i = l.at.find(name); return i == l.at.end() ? 0 : uint32_t(l.w.funcs[i->second].end - l.w.funcs[i->second].code); }
void add_library(Module &m) {
    auto &l = library();
    Naming n;
    n.plain = [&](uint32_t i) { return l.w.funcs[i].imported; };
    // 中身が同じ関数は1つにまとめられ、名前だけが複数あることがある
    std::unordered_map<uint32_t, Function *> used;
    for (auto &[name, i] : l.at) if (auto *f = m.getFunction("ttw_f_" + name)) { auto &u = used[i]; if (u) { f->replaceAllUsesWith(u); f->eraseFromParent(); } else u = f; }
    n.symbol = [&](uint32_t i) {
        if (auto u = used.find(i); u != used.end()) return u->second->getName().str();
        auto &f = l.w.funcs[i];
        if (f.imported) return f.name.starts_with("math.") ? "ttw_math_" + f.name.substr(5) : "ttw_env_" + f.name.substr(4);
        return f.exported.empty() ? "ttw_i" + std::to_string(i) : "ttw_f_" + f.exported;
    };
    n.visible = [](uint32_t) { return true; };
    n.address = [](const char *s) { return symbols().at(s); };
    Translator t(m.getContext(), l.w, m, n);
    t.loops = l.loops;
    // 触るのは実行部の持ち物だけ (gen.cpp の theirs)
    MDBuilder md(m.getContext());
    auto *theirs = md.createTBAAScalarTypeNode("runtime", md.createTBAARoot("ttw"));
    t.tag = md.createTBAAStructTagNode(theirs, theirs, 0);
    for (auto [i, f] : used) {
        t.define(i);
        f->setLinkage(GlobalValue::AvailableExternallyLinkage);
        f->removeParamAttr(0, Attribute::NoAlias);
        f->addFnAttr(Attribute::AlwaysInline);
    }
}
