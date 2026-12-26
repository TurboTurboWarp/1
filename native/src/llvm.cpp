#include "llvm.h"
#include <llvm/Analysis/TargetLibraryInfo.h>
#include <llvm/IR/LegacyPassManager.h>
#include <llvm/IR/Verifier.h>
#include <llvm/MC/TargetRegistry.h>
#include <llvm/Passes/PassBuilder.h>
#include <llvm/Support/TargetSelect.h>
#include <llvm/Support/raw_ostream.h>
#include <llvm/TargetParser/Host.h>
#include <llvm/Support/CommandLine.h>
#include <mutex>
using namespace llvm;

static void init() {
    static std::once_flag once;
    std::call_once(once, [] {
#if defined(__aarch64__) || defined(_M_ARM64)
        LLVMInitializeAArch64TargetInfo(); LLVMInitializeAArch64Target(); LLVMInitializeAArch64TargetMC(); LLVMInitializeAArch64AsmPrinter();
#else
        LLVMInitializeX86TargetInfo(); LLVMInitializeX86Target(); LLVMInitializeX86TargetMC(); LLVMInitializeX86AsmPrinter();
#endif
        // 命令の数だけを見て分岐を選択命令に替える段は、偏りの大きい分岐 (NaN かどうか等) まで替え、ループの前後をつなぐ待ちを増やす
        if (auto *o = cl::getRegisteredOptions().lookup("aarch64-enable-early-ifcvt")) *static_cast<cl::opt<bool> *>(o) = false;
    });
}
Machine host_machine(bool jit) {
    Machine m;
    m.jit = jit;
#if defined(__aarch64__) || defined(_M_ARM64)
    m.triple = "aarch64-unknown-linux-gnu"; m.features = "+reserve-x18";
#ifdef __APPLE__
    m.cpu = "apple-m1";
    if (!jit) m.triple = "arm64-apple-macosx12.0.0";
#else
    m.cpu = "generic";
#endif
#else
    m.triple = "x86_64-unknown-linux-gnu"; m.cpu = "x86-64-v2";
#ifdef __APPLE__
    if (!jit) m.triple = "x86_64-apple-macosx12.0.0";
#elif defined(_WIN32)
    if (!jit) m.triple = "x86_64-pc-windows-msvc";
#endif
    if (jit) m.cpu = sys::getHostCPUName().str();
#endif
    return m;
}
std::unique_ptr<TargetMachine> make_target(const Machine &m, int level) {
    init();
    std::string err;
    Triple t(m.triple);
    auto *target = TargetRegistry::lookupTarget(t, err);
    if (!target) throw std::runtime_error(err);
    TargetOptions o;
    // 掛け算と足し算を1つにまとめると丸めが変わる
    o.AllowFPOpFusion = FPOpFusion::Strict;
    auto lv = level >= 3 ? CodeGenOptLevel::Aggressive : level == 2 ? CodeGenOptLevel::Default : level == 1 ? CodeGenOptLevel::Less : CodeGenOptLevel::None;
    return std::unique_ptr<TargetMachine>(target->createTargetMachine(t, m.cpu, m.features, o, Reloc::PIC_, CodeModel::Small, lv, m.jit));
}
void optimize(Module &m, TargetMachine &tm, int level) {
    PipelineTuningOptions o;
    o.LoopVectorization = level >= 3; o.SLPVectorization = level >= 3; o.LoopInterleaving = level >= 3;
    PassBuilder pb(&tm, o);
    LoopAnalysisManager lam; FunctionAnalysisManager fam; CGSCCAnalysisManager cam; ModuleAnalysisManager mam;
    pb.registerModuleAnalyses(mam); pb.registerCGSCCAnalyses(cam); pb.registerFunctionAnalyses(fam); pb.registerLoopAnalyses(lam);
    pb.crossRegisterProxies(lam, fam, cam, mam);
    auto lv = level >= 3 ? OptimizationLevel::O3 : level == 2 ? OptimizationLevel::O2 : level == 1 ? OptimizationLevel::O1 : OptimizationLevel::O0;
    auto pm = level ? pb.buildPerModuleDefaultPipeline(lv) : pb.buildO0DefaultPipeline(lv);
    pm.run(m, mam);
}
void emit(Module &m, TargetMachine &tm, SmallVectorImpl<char> &out) {
    raw_svector_ostream os(out);
    legacy::PassManager pm;
    if (tm.addPassesToEmitFile(pm, os, nullptr, CodeGenFileType::ObjectFile)) throw std::runtime_error("機械語を出せない");
    pm.run(m);
}
