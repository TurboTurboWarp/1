// 作品の wasm を実行時に機械語にする
#pragma once
#include <atomic>
#include <cstdint>
#include <memory>
#include <string>
#include <thread>
#include <vector>

/// 出来上がった機械語。壊すと領域も返す
struct Code {
    uint8_t *at = nullptr; size_t size = 0;
    /// 関数テーブルに入れるもの: 番号 → 番地
    std::vector<std::pair<uint32_t, void *>> table;
    double ms = 0; size_t bytes = 0;
    /// Ir から直接作ったか / 作れずに V8 用の生成物から作ったときの理由
    bool direct = false; std::string why;
    ~Code();
};
/// 1回のコンパイル。裏のスレッドで進む。壊すとやめさせるが、止まるのは待たない (区切りまでは裏で動く)
class Build {
public:
    /// ir: src/native.rs の表 (空なら wasm から作る)
    Build(std::vector<uint8_t> wasm, std::vector<uint32_t> ir, int level, int jobs);
    ~Build() { w->cancel = true; }
    /// 0: まだ, 1: 出来た, -1: 失敗 (error)
    int state() const { return w->state.load(std::memory_order_acquire); }
    const std::string &error() const { return w->error; }
    std::unique_ptr<Code> take() { return std::move(w->code); }
    void wait() const { w->state.wait(0); }
    struct Work {
        std::atomic<int> state{0};
        std::atomic<bool> cancel{false};
        std::string error;
        std::unique_ptr<Code> code;
    };
private:
    std::shared_ptr<Work> w = std::make_shared<Work>();
};
/// 使う前に1度だけ呼ぶと、LLVM の用意を裏で済ませておく
void warm_up();
