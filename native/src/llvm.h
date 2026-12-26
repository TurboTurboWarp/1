// LLVM の使い方の共通部分: 対象の機械と、最適化の段取り
#pragma once
#include <llvm/IR/Module.h>
#include <llvm/Target/TargetMachine.h>
#include <memory>
#include <string>

struct Machine { std::string triple, cpu, features; bool jit = false; };
/// この機械向けの既定。jit: 実行時の生成 (どの OS でも ELF の形で作り、自分で読み込む)
Machine host_machine(bool jit);
std::unique_ptr<llvm::TargetMachine> make_target(const Machine &m, int level);
/// level: 0〜3
void optimize(llvm::Module &m, llvm::TargetMachine &tm, int level);
void emit(llvm::Module &m, llvm::TargetMachine &tm, llvm::SmallVectorImpl<char> &out);
